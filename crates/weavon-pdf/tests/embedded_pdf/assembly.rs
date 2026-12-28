use super::*;

#[test]
fn pdf_assembly_prepend_append_watermark_and_bates_continuity() {
    let make_two_page_pdf = |p1: &str, p2: &str| -> Vec<u8> {
        let document = doc(
            &[("title", meta_text("Attachment"))],
            vec![
                Block::Para(vec![Inline::Str(p1.into())]),
                Block::div(
                    Attr::new("", vec!["pb".into()], vec![]),
                    vec![Block::Para(vec![Inline::Str(p2.into())])],
                ),
            ],
        );
        let opts = EmbeddedPdfOptions {
            css: Some(".pb { break-before: page; }".into()),
            page_numbers: false,
            ..EmbeddedPdfOptions::default()
        };
        let mut ctx = Context::pure();
        write_embedded_pdf(&document, &opts, &mut ctx).unwrap()
    };

    let cover_pdf = make_two_page_pdf("COVER_PAGE_ONE", "COVER_PAGE_TWO");
    let exhibit_pdf = make_two_page_pdf("EXHIBIT_PAGE_ONE", "EXHIBIT_PAGE_TWO");

    let body_doc = doc(
        &[
            ("title", meta_text("Main Legal Brief")),
            ("lang", meta_text("en-US")),
        ],
        vec![
            Block::Para(vec![Inline::Str("BODY_PAGE_ONE".into())]),
            Block::div(
                Attr::new("", vec!["pb".into()], vec![]),
                vec![Block::Para(vec![Inline::Str("BODY_PAGE_TWO".into())])],
            ),
        ],
    );
    let opts = EmbeddedPdfOptions {
        css: Some(".pb { break-before: page; }".into()),
        prepend_pdfs: vec![cover_pdf],
        append_pdfs: vec![exhibit_pdf],
        watermark: Some("CONFIDENTIAL".into()),
        bates: Some("CASE-000001".into()),
        ..EmbeddedPdfOptions::default()
    };
    let mut ctx = Context::pure();
    let assembled = write_embedded_pdf(&body_doc, &opts, &mut ctx).unwrap();

    // Verify exact total page count = 2 cover + 2 body + 2 exhibit = 6 pages.
    let surface = weavon_pdf::extract_pdf_audit_surface(&assembled).unwrap();
    assert_eq!(surface.page_count, 6);

    // Verify exact page text order + Bates numbering continuity + watermark on EVERY page.
    let expected_markers = [
        (1, "COVER_PAGE_ONE", "CASE-000001"),
        (2, "COVER_PAGE_TWO", "CASE-000002"),
        (3, "BODY_PAGE_ONE", "CASE-000003"),
        (4, "BODY_PAGE_TWO", "CASE-000004"),
        (5, "EXHIBIT_PAGE_ONE", "CASE-000005"),
        (6, "EXHIBIT_PAGE_TWO", "CASE-000006"),
    ];
    for (page_num, marker, bates) in expected_markers {
        let (_, text) = &surface.page_texts[page_num - 1];
        assert!(
            text.contains(marker),
            "Page {page_num} missing expected marker {marker}; got: {text}"
        );
        assert!(
            text.contains(bates),
            "Page {page_num} missing Bates stamp {bates}; got: {text}"
        );
        assert!(
            text.contains("CONFIDENTIAL"),
            "Page {page_num} missing watermark CONFIDENTIAL; got: {text}"
        );
    }
    let streams = content_streams(&assembled);
    assert!(
        streams
            .iter()
            .filter(|s| s.contains("/Artifact <</Type /Background>> BDC"))
            .count()
            >= 6,
        "Every assembled page watermark must be wrapped in /Artifact Background BDC"
    );
    assert!(
        streams
            .iter()
            .filter(|s| s.contains("/Artifact <</Type /Pagination /Subtype /Footer>> BDC"))
            .count()
            >= 6,
        "Every assembled page Bates stamp must be wrapped in /Artifact Pagination Footer BDC"
    );

    // Verify translucent /ExtGState alpha is written and PDF/A-2u compliance passes.
    let raw_all = String::from_utf8_lossy(&assembled);
    assert!(raw_all.contains("/Type /ExtGState /ca 0.16 /CA 0.16"));
    let report =
        weavon_pdf::check_pdf_compliance(&assembled, weavon_pdf::ComplianceStandard::PdfA2u);
    assert!(
        report.passed,
        "Assembled + stamped PDF should pass PDF/A-2u:\n{}",
        report.format_human()
    );
    let ua_report =
        weavon_pdf::check_pdf_compliance(&assembled, weavon_pdf::ComplianceStandard::PdfUa1);
    assert!(
        ua_report.passed,
        "Assembled + stamped PDF of tagged files should pass PDF/UA-1:\n{}",
        ua_report.format_human()
    );
}

#[test]
fn pdf_assembly_rejects_encrypted_malformed_and_oversized_page_limits() {
    let body = doc(&[], vec![para("Body")]);
    // Malformed PDF
    let bad_opts = EmbeddedPdfOptions {
        prepend_pdfs: vec![b"not a pdf at all".to_vec()],
        ..EmbeddedPdfOptions::default()
    };
    let err = write_embedded_pdf(&body, &bad_opts, &mut Context::pure())
        .unwrap_err()
        .to_string();
    assert!(err.contains("prepended PDF #1"), "{err}");

    // Encrypted PDF (compute exact xref offset so Source::open parses the trailer /Encrypt)
    let mut encrypted_pdf = b"%PDF-1.7\n".to_vec();
    let off1 = encrypted_pdf.len();
    encrypted_pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    let off2 = encrypted_pdf.len();
    encrypted_pdf.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [] /Count 0 >>\nendobj\n");
    let xref_off = encrypted_pdf.len();
    encrypted_pdf.extend_from_slice(
        format!(
            "xref\n0 3\n0000000000 65535 f \n{off1:010} 00000 n \n{off2:010} 00000 n \ntrailer\n<< /Size 3 /Root 1 0 R /Encrypt << /V 2 >> >>\nstartxref\n{xref_off}\n%%EOF\n"
        )
        .as_bytes(),
    );
    let enc_opts = EmbeddedPdfOptions {
        append_pdfs: vec![encrypted_pdf],
        ..EmbeddedPdfOptions::default()
    };
    let err = write_embedded_pdf(&body, &enc_opts, &mut Context::pure())
        .unwrap_err()
        .to_string();
    assert!(err.contains("encrypted"), "{err}");

    // Exceeds max_pages budget across assembled pages
    let one_page =
        write_embedded_pdf(&body, &EmbeddedPdfOptions::default(), &mut Context::pure()).unwrap();
    let over_opts = EmbeddedPdfOptions {
        prepend_pdfs: vec![one_page.clone()],
        append_pdfs: vec![one_page],
        max_pages: 2,
        ..EmbeddedPdfOptions::default()
    };
    let err = write_embedded_pdf(&body, &over_opts, &mut Context::pure())
        .unwrap_err()
        .to_string();
    assert!(err.contains("page limit"), "{err}");
}

#[test]
fn rotated_pages_long_bates_unbalanced_q_isolation_and_stamp_diagnostics() {
    fn build_simple_pdf(objects: &[&str]) -> Vec<u8> {
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (idx, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", idx + 1).as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for off in offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        pdf
    }

    // Imported 3-page PDF with /Rotate 90, 180, 270 and deliberately unbalanced `q q` in page 1!
    let p1_content = "q q 0.1 0 0 0.1 0 0 cm BT (ROT90_UNBALANCED) Tj ET";
    let p1_obj = format!(
        "<< /Length {} >>\nstream\n{p1_content}\nendstream",
        p1_content.len()
    );
    let p2_content = "BT (ROT180_PAGE) Tj ET";
    let p2_obj = format!(
        "<< /Length {} >>\nstream\n{p2_content}\nendstream",
        p2_content.len()
    );
    let p3_content = "BT (ROT270_PAGE) Tj ET";
    let p3_obj = format!(
        "<< /Length {} >>\nstream\n{p3_content}\nendstream",
        p3_content.len()
    );
    let rotated_pdf = build_simple_pdf(&[
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Rotate 90 /Contents 6 0 R >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Rotate 180 /Contents 7 0 R >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Rotate 270 /Contents 8 0 R >>",
        &p1_obj,
        &p2_obj,
        &p3_obj,
    ]);

    let body = doc(&[], vec![para("ASCII body only.")]);
    let long_bates = format!(
        "{}-000001",
        "SUPER-LONG-LITIGATION-DOCKET-IDENTIFIER".repeat(3)
    );
    let mut ctx = Context::pure();
    let opts = EmbeddedPdfOptions {
        prepend_pdfs: vec![rotated_pdf],
        watermark: Some("CONFIDENTIAL".into()),
        bates: Some(long_bates),
        ..EmbeddedPdfOptions::default()
    };
    let assembled = write_embedded_pdf(&body, &opts, &mut ctx).unwrap();
    let streams = content_streams(&assembled);

    // Every stamped imported page wraps imported content in `/WvnImpPage Do` (graphics-state isolation).
    assert!(
        streams
            .iter()
            .filter(|s| s.contains("/WvnImpPage Do"))
            .count()
            >= 3,
        "all 3 stamped imported pages must isolate content via Form XObject"
    );
    // Inverse rotation matrices for Rotate 90 (`0 1 -1 0 300 0 cm`), 180 (`-1 0 0 -1 300 400 cm`), 270 (`0 -1 1 0 0 400 cm`).
    assert!(
        streams.iter().any(|s| s.contains("0 1 -1 0 300 0 cm")),
        "expected inverse /Rotate 90 matrix in stamp stream"
    );
    assert!(
        streams.iter().any(|s| s.contains("-1 0 0 -1 300 400 cm")),
        "expected inverse /Rotate 180 matrix in stamp stream"
    );
    assert!(
        streams.iter().any(|s| s.contains("0 -1 1 0 0 400 cm")),
        "expected inverse /Rotate 270 matrix in stamp stream"
    );
    // Long Bates label must shrink below 9pt (`4 Tf` with horizontal scale) rather than clipping.
    assert!(
        streams.iter().any(|s| s.contains(" 4 Tf ")),
        "expected overlong Bates label to scale font size down cleanly"
    );

    // Stamp-only missing glyph (CJK in watermark on pure ASCII body) must emit W_PDF_GLYPH_MISSING.
    let mut diag_ctx = Context::pure();
    let diag_opts = EmbeddedPdfOptions {
        watermark: Some("机密 CONFIDENTIAL".into()),
        ..EmbeddedPdfOptions::default()
    };
    let _ = write_embedded_pdf(&body, &diag_opts, &mut diag_ctx).unwrap();
    assert!(
        diag_ctx
            .diagnostics()
            .iter()
            .any(|d| d.code == "W_PDF_GLYPH_MISSING"),
        "stamp-only missing glyph must emit W_PDF_GLYPH_MISSING: {:?}",
        diag_ctx.diagnostics()
    );
}

#[test]
fn pdf_assembly_rejects_untagged_files_for_pdfua1_and_cmyk_attachments() {
    let body = doc(
        &[("title", MetaValue::MetaString("Test".into()))],
        vec![para("Body text.")],
    );
    let no_claim = EmbeddedPdfOptions {
        standards: Some(Vec::new()),
        ..EmbeddedPdfOptions::default()
    };
    let no_claim = write_embedded_pdf(&body, &no_claim, &mut Context::pure()).unwrap();

    // 1. Explicit PDF/UA-1 + attachment without the claim must be rejected cleanly.
    let ua_opts = EmbeddedPdfOptions {
        standards: Some(vec![PdfStandard::Ua1]),
        prepend_pdfs: vec![no_claim],
        ..EmbeddedPdfOptions::default()
    };
    let err = write_embedded_pdf(&body, &ua_opts, &mut Context::pure())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("PDF/UA-1"),
        "expected explicit PDF/UA-1 rejection error, got: {err}"
    );

    // 2. DeviceCMYK attachment under PDF/A-2u must be rejected with E_PDF_PDFA_CMYK_ATTACHMENT.
    let cmyk_stream = "0 0 0 1 k 10 10 50 50 re f";
    let mut cmyk_pdf = b"%PDF-1.7\n".to_vec();
    let obj4 = format!(
        "<< /Length {} >>\nstream\n{cmyk_stream}\nendstream",
        cmyk_stream.len()
    );
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        &obj4,
    ];
    let mut offs = Vec::new();
    for (idx, o) in objs.iter().enumerate() {
        offs.push(cmyk_pdf.len());
        cmyk_pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", idx + 1).as_bytes());
    }
    let xref = cmyk_pdf.len();
    cmyk_pdf.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
    for off in offs {
        cmyk_pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    cmyk_pdf.extend_from_slice(
        format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );

    let mut ctx = Context::pure();
    let a2u_opts = EmbeddedPdfOptions {
        standards: Some(vec![PdfStandard::A2u]),
        append_pdfs: vec![cmyk_pdf],
        ..EmbeddedPdfOptions::default()
    };
    let err = write_embedded_pdf(&body, &a2u_opts, &mut ctx)
        .unwrap_err()
        .to_string();
    assert!(err.contains("DeviceCMYK"), "{err}");
    assert!(
        ctx.diagnostics()
            .iter()
            .any(|d| d.code == "E_PDF_PDFA_CMYK_ATTACHMENT"),
        "expected E_PDF_PDFA_CMYK_ATTACHMENT diagnostic"
    );
}

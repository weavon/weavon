use super::*;
use weavon_scene::SceneContext as _;

/// Builds a minimal synthetic `sbix`-only SFNT font file (no `glyf`/`loca`)
/// mapping U+1F469 to glyph 1, portable across macOS, Linux, and Windows CI.
fn synthetic_sbix_only_font() -> Vec<u8> {
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[50..52].copy_from_slice(&1u16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&2u16.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&2u16.to_be_bytes());

    let mut hmtx = Vec::new();
    for adv in [800u16, 1000u16] {
        hmtx.extend_from_slice(&adv.to_be_bytes());
        hmtx.extend_from_slice(&0i16.to_be_bytes());
    }

    // Minimal cmap format 12 mapping U+1F469..=U+1F469 -> glyph 1.
    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
    cmap.extend_from_slice(&0u16.to_be_bytes()); // platformID = Unicode
    cmap.extend_from_slice(&4u16.to_be_bytes()); // encodingID = full repertoire
    cmap.extend_from_slice(&12u32.to_be_bytes()); // offset
    cmap.extend_from_slice(&12u16.to_be_bytes()); // format 12
    cmap.extend_from_slice(&0u16.to_be_bytes()); // reserved
    cmap.extend_from_slice(&28u32.to_be_bytes()); // length
    cmap.extend_from_slice(&0u32.to_be_bytes()); // language
    cmap.extend_from_slice(&1u32.to_be_bytes()); // numGroups
    cmap.extend_from_slice(&0x1F469u32.to_be_bytes()); // startCharCode
    cmap.extend_from_slice(&0x1F469u32.to_be_bytes()); // endCharCode
    cmap.extend_from_slice(&1u32.to_be_bytes()); // startGlyphID

    let tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"cmap", cmap),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"maxp", maxp),
        (*b"sbix", vec![0u8; 16]),
    ];
    let n = tables.len() as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(&64u16.to_be_bytes());
    out.extend_from_slice(&2u16.to_be_bytes());
    out.extend_from_slice(&32u16.to_be_bytes());
    let mut offset = 12usize + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += (data.len() + 3) & !3;
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    out
}

#[test]
fn explicit_bitmap_only_sbix_font_errors_instead_of_emitting_blank_pdf() {
    let sbix_font = synthetic_sbix_only_font();
    for field in ["pdf-font", "mainfont"] {
        let mut ctx = context_with_files(&[("/fonts/emoji-sbix.ttf", sbix_font.clone())]);
        let err = write_embedded_pdf(
            &doc(
                &[(field, meta_text("/fonts/emoji-sbix.ttf"))],
                vec![para("\u{1F469}")],
            ),
            &EmbeddedPdfOptions::default(),
            &mut ctx,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("bitmap-only") && err.contains("vector outlines"),
            "expected actionable bitmap-only error for {field}, got: {err}"
        );
        assert!(
            ctx.diagnostics()
                .iter()
                .any(|d| d.code == "E_PDF_FONT_BITMAP_ONLY"),
            "expected E_PDF_FONT_BITMAP_ONLY for {field}, got: {:?}",
            codes(&ctx)
        );
    }

    // As an automatic font-pack fallback, a bitmap-only font is skipped with
    // W_PDF_FONT_BITMAP_ONLY rather than silently drawing invisible glyphs.
    let pack_paths = weavon_pdf::embedded_font_pack_paths("/user-data");
    let pack_path = pack_paths.first().expect("at least one font pack path");
    let mut fb_ctx = context_with_files(&[(pack_path.as_str(), sbix_font)]);
    fb_ctx.state.user_data_dir = Some("/user-data".into());
    let pdf = write_embedded_pdf(
        &doc(&[], vec![para("\u{1F469}")]),
        &EmbeddedPdfOptions::default(),
        &mut fb_ctx,
    )
    .unwrap();
    check_structure(&pdf);
    let diag_codes = codes(&fb_ctx);
    assert!(
        diag_codes.contains(&"W_PDF_FONT_BITMAP_ONLY".to_owned()),
        "expected W_PDF_FONT_BITMAP_ONLY on bitmap-only font pack, got: {diag_codes:?}"
    );
    assert!(
        diag_codes.contains(&"W_PDF_GLYPH_MISSING".to_owned()),
        "skipped bitmap-only pack must fall back to missing-glyph warning rather than silent blank text: {diag_codes:?}"
    );
}

#[test]
fn a_pdf_claims_pdfua1_only_when_it_passes_the_checks() {
    use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

    let png_bytes = png(1, 1, 8, 2, &[0, 255, 0, 0], &[]);
    let cell = |text: &str| vec![para(text)];
    let table = |spans: [(i64, i64); 2]| {
        let mut table = table_of(
            vec![cell("A"), cell("B")],
            vec![vec![cell("1"), cell("2")], vec![cell("3"), cell("4")]],
        );
        if let Block::Table(table) = &mut table {
            for (cell, (rows, columns)) in table.bodies[0].body[0].cells.iter_mut().zip(spans) {
                cell.row_span = rows;
                cell.col_span = columns;
            }
        }
        table
    };
    let figure = |alt: &str| Block::Para(vec![image("ok.png", alt, &[])]);
    let cases = [
        (
            "levels",
            vec![header(1, "a", "A"), header(2, "b", "B")],
            true,
        ),
        (
            "skipped level",
            vec![header(1, "a", "A"), header(3, "b", "B")],
            true,
        ),
        (
            "first level",
            vec![header(2, "a", "A"), para("Text.")],
            true,
        ),
        (
            "figure",
            vec![header(1, "a", "A"), figure("A square")],
            true,
        ),
        (
            "figure without text",
            vec![header(1, "a", "A"), figure("")],
            false,
        ),
        (
            "figure with a mark",
            vec![header(1, "a", "A"), figure("...")],
            true,
        ),
        ("table", vec![header(1, "a", "A"), table([(1, 1); 2])], true),
        (
            "row span",
            vec![header(1, "a", "A"), table([(2, 1), (1, 1)])],
            true,
        ),
        (
            "link",
            vec![
                header(1, "a", "A"),
                Block::Para(vec![link("https://x.org", "x")]),
            ],
            true,
        ),
        (
            "link without text",
            vec![
                header(1, "a", "A"),
                Block::Para(vec![link("https://x.org", "")]),
            ],
            true,
        ),
        ("no text", vec![], true),
    ];
    for (name, blocks, passes) in cases {
        let mut context = media_context(&[("ok.png", &png_bytes)]);
        let pdf = write_embedded_pdf(
            &doc(&[], blocks),
            &EmbeddedPdfOptions::default(),
            &mut context,
        )
        .unwrap();
        let claims = text(&pdf).contains("<pdfuaid:part>1</pdfuaid:part>");
        let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1);
        assert_eq!(claims, report.passed, "{name}: {}", report.format_human());
        assert_eq!(claims, passes, "{name}");
    }
}

#[test]
fn a_pdf_claims_pdfua1_only_for_a_language_tag() {
    use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

    for (lang, passes) in [("nb-NO", true), ("norwegian", false), ("1-en", false)] {
        let source = doc(
            &[("lang", meta_text(lang))],
            vec![header(1, "a", "A"), para("Text.")],
        );
        let mut context = Context::pure();
        let pdf =
            write_embedded_pdf(&source, &EmbeddedPdfOptions::default(), &mut context).unwrap();
        let claims = text(&pdf).contains("<pdfuaid:part>1</pdfuaid:part>");
        let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1);
        assert_eq!(claims, report.passed, "{lang}: {}", report.format_human());
        assert_eq!(claims, passes, "{lang}");
    }
}

#[test]
fn default_pdf_omits_false_pdfua1_claim_when_ua_checks_fail() {
    let png_bytes = png(
        2,
        2,
        8,
        2,
        &[0, 255, 0, 0, 0, 255, 0, 0, 0, 0, 255, 255, 255, 0],
        &[],
    );
    let bad_ua_doc = doc(
        &[],
        vec![
            header(1, "doc", "Doc"),
            Block::Para(vec![image("ok.png", "", &[])]),
        ],
    );

    // 1. Implicit default preset: succeeds cleanly, claims PDF/A-2u, and MUST NOT
    // stamp `<pdfuaid:part>1</pdfuaid:part>` because the figure has no alt text.
    let mut default_ctx = media_context(&[("ok.png", &png_bytes)]);
    let default_pdf = write_embedded_pdf(
        &bad_ua_doc,
        &EmbeddedPdfOptions::default(),
        &mut default_ctx,
    )
    .unwrap();
    check_structure(&default_pdf);
    let default_body = text(&default_pdf);
    assert!(
        default_body.contains("<pdfaid:part>2</pdfaid:part>"),
        "default PDF should still claim PDF/A-2u"
    );
    assert!(
        !default_body.contains("<pdfuaid:part>1</pdfuaid:part>"),
        "default PDF must NOT stamp false pdfuaid:part=1 when UA-1 checks fail"
    );
    let pdfa_rep =
        weavon_pdf::check_pdf_compliance(&default_pdf, weavon_pdf::ComplianceStandard::PdfA2u);
    assert!(pdfa_rep.passed, "{}", pdfa_rep.format_human());
    let ua_rep =
        weavon_pdf::check_pdf_compliance(&default_pdf, weavon_pdf::ComplianceStandard::PdfUa1);
    assert!(!ua_rep.passed);

    // 2. Explicit `--pdf-standard=ua-1`: emits W_PDF_UA_NONCOMPLIANT describing the
    // failing checks and omits the false `<pdfuaid:part>1</pdfuaid:part>` claim.
    let mut explicit_ctx = media_context(&[("ok.png", &png_bytes)]);
    let explicit_opts = EmbeddedPdfOptions {
        standards: Some(vec![PdfStandard::Ua1]),
        ..EmbeddedPdfOptions::default()
    };
    let explicit_pdf = write_embedded_pdf(&bad_ua_doc, &explicit_opts, &mut explicit_ctx).unwrap();
    check_structure(&explicit_pdf);
    assert!(
        !text(&explicit_pdf).contains("<pdfuaid:part>1</pdfuaid:part>"),
        "explicit UA-1 must not stamp false pdfuaid:part=1 when checks fail"
    );
    let ua_warn = explicit_ctx
        .diagnostics()
        .iter()
        .find(|d| d.code == "W_PDF_UA_NONCOMPLIANT")
        .expect("expected W_PDF_UA_NONCOMPLIANT diagnostic");
    assert!(
        ua_warn
            .help
            .as_deref()
            .is_some_and(|help| help.contains("weavon lint")),
        "{:?}",
        ua_warn.help
    );
    assert!(
        ua_warn.message.contains("pdfua.figure_alt"),
        "{}",
        ua_warn.message
    );

    // 3. Valid UA-1 document still automatically claims PDF/UA-1 and passes all checks.
    let good_ua_doc = doc(
        &[],
        vec![
            header(1, "doc", "Doc"),
            Block::Para(vec![image("ok.png", "Red and green test swatch", &[])]),
            header(2, "sub", "Sub"),
        ],
    );
    let mut good_ctx = media_context(&[("ok.png", &png_bytes)]);
    let good_pdf =
        write_embedded_pdf(&good_ua_doc, &EmbeddedPdfOptions::default(), &mut good_ctx).unwrap();
    assert!(text(&good_pdf).contains("<pdfuaid:part>1</pdfuaid:part>"));
    let all_rep = weavon_pdf::check_pdf_compliance(&good_pdf, weavon_pdf::ComplianceStandard::All);
    assert!(all_rep.passed, "{}", all_rep.format_human());
}

#[test]
fn assembled_pdf_strips_or_rejects_pdfa_when_imported_pages_violate_pdfa() {
    // External PDF with unembedded standard Type1 Helvetica AND a `/S /JavaScript`
    // link annotation on page 1.
    let stream_body = "BT /F1 12 Tf 72 700 Td (External) Tj ET";
    let obj4 = format!(
        "<< /Length {} >>\nstream\n{stream_body}\nendstream",
        stream_body.len()
    );
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Annots [6 0 R] /Contents 4 0 R >>",
        &obj4,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        "<< /Type /Annot /Subtype /Link /Rect [72 690 150 715] /A << /S /JavaScript /JS (app.alert(1)) >> >>",
    ];
    let mut ext_pdf = b"%PDF-1.7\n".to_vec();
    let mut offs = Vec::new();
    for (idx, obj) in objs.iter().enumerate() {
        offs.push(ext_pdf.len());
        ext_pdf.extend_from_slice(format!("{} 0 obj\n{obj}\nendobj\n", idx + 1).as_bytes());
    }
    let xref = ext_pdf.len();
    ext_pdf
        .extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offs {
        ext_pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    ext_pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );

    let body_doc = doc(
        &[("title", MetaValue::MetaString("Report".into()))],
        vec![para("Main body.")],
    );

    // 1. Implicit default preset: strips false PDF/A-2u claim (`pdfaid` and
    // `GTS_PDFA1`) and emits W_PDF_ASSEMBLY_NON_PDFA.
    let mut default_ctx = Context::pure();
    let default_opts = EmbeddedPdfOptions {
        prepend_pdfs: vec![ext_pdf.clone()],
        ..EmbeddedPdfOptions::default()
    };
    let assembled = write_embedded_pdf(&body_doc, &default_opts, &mut default_ctx).unwrap();
    check_structure(&assembled);
    let assembled_text = text(&assembled);
    assert!(
        !assembled_text.contains("<pdfaid:part>"),
        "non-compliant assembled PDF must not claim pdfaid:part"
    );
    assert!(
        !assembled_text.contains("/GTS_PDFA1"),
        "non-compliant assembled PDF must not stamp /GTS_PDFA1 OutputIntent"
    );
    assert!(
        !assembled_text.contains("<pdfuaid:part>"),
        "assembled PDF must not claim pdfuaid:part"
    );
    let non_pdfa_warn = default_ctx
        .diagnostics()
        .iter()
        .find(|d| d.code == "W_PDF_ASSEMBLY_NON_PDFA")
        .expect("expected W_PDF_ASSEMBLY_NON_PDFA");
    assert!(
        non_pdfa_warn.message.contains("pdfa.fonts_embedded")
            || non_pdfa_warn.message.contains("pdfa.no_forbidden_actions"),
        "{}",
        non_pdfa_warn.message
    );

    // 2. Explicit `--pdf-standard=a-2u` / `a-2b`: rejects with error and
    // E_PDF_PDFA_ATTACHMENT_NONCOMPLIANT instead of stamping a false claim.
    for standard in [PdfStandard::A2u, PdfStandard::A2b] {
        let mut exp_ctx = Context::pure();
        let exp_opts = EmbeddedPdfOptions {
            standards: Some(vec![standard]),
            append_pdfs: vec![ext_pdf.clone()],
            ..EmbeddedPdfOptions::default()
        };
        let err = write_embedded_pdf(&body_doc, &exp_opts, &mut exp_ctx)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("pdfa.fonts_embedded") || err.contains("pdfa.no_forbidden_actions"),
            "unexpected error for {standard:?}: {err}"
        );
        assert!(
            exp_ctx
                .diagnostics()
                .iter()
                .any(|d| d.code == "E_PDF_PDFA_ATTACHMENT_NONCOMPLIANT"),
            "expected E_PDF_PDFA_ATTACHMENT_NONCOMPLIANT for {standard:?}"
        );
    }

    // 3. Assembling a PDF/A-2u compliant external PDF keeps the PDF/A-2u claim
    // and passes `check_pdf_compliance(..., PdfA2u)`.
    let clean_ext = write_embedded_pdf(
        &body_doc,
        &EmbeddedPdfOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let mut clean_ctx = Context::pure();
    let clean_opts = EmbeddedPdfOptions {
        standards: Some(vec![PdfStandard::A2u]),
        prepend_pdfs: vec![clean_ext],
        ..EmbeddedPdfOptions::default()
    };
    let clean_assembled = write_embedded_pdf(&body_doc, &clean_opts, &mut clean_ctx).unwrap();
    let clean_body = text(&clean_assembled);
    assert!(clean_body.contains("<pdfaid:part>2</pdfaid:part>"));
    assert!(clean_body.contains("/GTS_PDFA1"));
    let rep =
        weavon_pdf::check_pdf_compliance(&clean_assembled, weavon_pdf::ComplianceStandard::PdfA2u);
    assert!(rep.passed, "{}", rep.format_human());
}

#[test]
fn embedded_pdf_highlights_rust_c_python_code_blocks_and_round_trips_cleanly() {
    let rust_code = concat!(
        "// Rust greeting\n",
        "fn main() {\n",
        "    let msg: &str = \"hello world\";\n",
        "    println!(\"{msg}\");\n",
        "}"
    );
    let c_code = concat!(
        "/* C counter */\n",
        "int add(int a, int b) {\n",
        "    return a + b + 42;\n",
        "}"
    );
    let py_code = concat!(
        "# Python helper\n",
        "def greet(name):\n",
        "    return f\"hi {name}\""
    );
    let document = doc(
        &[("title", meta_text("Syntax Highlighting"))],
        vec![
            header(1, "sec", "Code Samples"),
            Block::code_block(Attr::new("", vec!["rust".into()], vec![]), rust_code.into()),
            Block::code_block(Attr::new("", vec!["c".into()], vec![]), c_code.into()),
            Block::code_block(Attr::new("", vec!["python".into()], vec![]), py_code.into()),
        ],
    );

    let mut ctx = Context::pure();
    let pdf =
        write_embedded_pdf_from_writer_options(&document, &WriterOptions::default(), &mut ctx)
            .unwrap();
    check_structure(&pdf);
    check_pdfa2u_pdfua1(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));

    let body = text(&pdf);
    // Pygments default theme colors (DeviceRGB):
    // Keyword (#007020 -> 0 0.44 0.13), String (#4070a0 -> 0.25 0.44 0.63),
    // Comment (#60a0b0 -> 0.38 0.63 0.69), DataType (#902000 -> 0.56 0.13 0).
    assert!(
        body.contains("0 0.44 0.13 rg"),
        "expected pygments Keyword green RGB in PDF stream"
    );
    assert!(
        body.contains("0.25 0.44 0.63 rg"),
        "expected pygments String blue RGB in PDF stream"
    );
    assert!(
        body.contains("0.38 0.63 0.69 rg"),
        "expected pygments Comment teal RGB in PDF stream"
    );
    assert!(
        body.contains("0.56 0.13 0 rg"),
        "expected pygments DataType rust-red RGB in PDF stream"
    );
    // Light default code-block background preserved for pygments.
    assert!(body.contains("0.95 0.96 0.97 rg"));
    // Oblique monospace comment renders with italic skew matrix (`0.21` / `Tm`).
    assert!(
        body.contains("1 0 0.21 1 "),
        "expected oblique monospace skew for italic comments"
    );

    // Round-trip through the PDF reader: exact unbroken code text with spaces preserved.
    let mut read_ctx = Context::pure();
    let parsed =
        weavon_pdf::read_pdf(&pdf, &weavon_core::ReaderOptions::default(), &mut read_ctx).unwrap();
    let code_blocks: Vec<&str> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::CodeBlock(cb) => Some(cb.1.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        code_blocks.len(),
        3,
        "expected 3 extracted code blocks: {code_blocks:?}"
    );
    assert_eq!(code_blocks[0], rust_code);
    assert_eq!(code_blocks[1], c_code);
    assert_eq!(code_blocks[2], py_code);
}

#[test]
fn embedded_pdf_respects_no_highlight_monochrome_named_themes_and_custom_syntax() {
    let rust_code = "fn main() {\n    let s = \"hello\";\n}";
    let document = doc(
        &[("title", meta_text("Theme Check"))],
        vec![
            header(1, "h", "Themes"),
            Block::code_block(Attr::new("", vec!["rust".into()], vec![]), rust_code.into()),
        ],
    );

    // 1. `--no-highlight` (`highlight_style: None`) -> monochrome without syntax colors.
    let mut no_hl = WriterOptions::default();
    no_hl.highlight_style = None;
    let pdf_none =
        write_embedded_pdf_from_writer_options(&document, &no_hl, &mut Context::pure()).unwrap();
    check_pdfa2u_pdfua1(&pdf_none);
    let body_none = text(&pdf_none);
    assert!(!body_none.contains("0 0.44 0.13 rg"));
    assert!(!body_none.contains("0.25 0.44 0.63 rg"));
    assert!(body_none.contains("0.14 0.16 0.2 rg"));

    // 2. `--syntax-highlighting=none` (`HighlightMethod::None`) -> monochrome.
    let mut method_none = WriterOptions::default();
    method_none.highlight_method = weavon_core::HighlightMethod::None;
    let pdf_mnone =
        write_embedded_pdf_from_writer_options(&document, &method_none, &mut Context::pure())
            .unwrap();
    let body_mnone = text(&pdf_mnone);
    assert!(!body_mnone.contains("0 0.44 0.13 rg"));

    // 3. `monochrome` style -> bold/italic without RGB syntax colors.
    let mut mono_opts = WriterOptions::default();
    mono_opts.highlight_style = Some("monochrome".into());
    let pdf_mono =
        write_embedded_pdf_from_writer_options(&document, &mono_opts, &mut Context::pure())
            .unwrap();
    check_pdfa2u_pdfua1(&pdf_mono);
    let body_mono = text(&pdf_mono);
    assert!(!body_mono.contains("0 0.44 0.13 rg"));
    assert!(!body_mono.contains("0.25 0.44 0.63 rg"));
    assert!(body_mono.contains("0.14 0.16 0.2 rg"));
    // Monochrome bolds Keyword (`fn`, `let`) via synthetic bold (`2 Tr`).
    assert!(body_mono.contains("2 Tr "));

    // 4. Dark theme (`breezedark`) honors dark background (#232629 -> 0.14 0.15 0.16)
    //    and light token foregrounds (String #f44f4f -> 0.96 0.31 0.31).
    let mut dark_opts = WriterOptions::default();
    dark_opts.highlight_style = Some("breezedark".into());
    let pdf_dark =
        write_embedded_pdf_from_writer_options(&document, &dark_opts, &mut Context::pure())
            .unwrap();
    check_pdfa2u_pdfua1(&pdf_dark);
    let body_dark = text(&pdf_dark);
    assert!(
        body_dark.contains("0.14 0.15 0.16 rg"),
        "expected breezedark background fill"
    );
    assert!(
        body_dark.contains("0.96 0.31 0.31 rg"),
        "expected breezedark string color"
    );

    // 5. `idiomatic` method defaults cleanly to colored highlighting.
    let mut idio_opts = WriterOptions::default();
    idio_opts.highlight_method = weavon_core::HighlightMethod::Idiomatic;
    idio_opts.highlight_style = None;
    let pdf_idio =
        write_embedded_pdf_from_writer_options(&document, &idio_opts, &mut Context::pure())
            .unwrap();
    assert!(text(&pdf_idio).contains("0 0.44 0.13 rg"));

    // 6. Custom KDE `.xml` syntax definition via `WriterOptions::syntax_definitions`.
    let custom_xml = br##"<?xml version="1.0" encoding="UTF-8"?>
<language name="MiniLang" section="Other" extensions="*.mini">
  <highlighting>
    <list name="keywords"><item>magic</item></list>
    <contexts>
      <context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <keyword attribute="Keyword" context="#stay" String="keywords"/>
        <Int attribute="Decimal" context="#stay"/>
      </context>
    </contexts>
    <itemDatas>
      <itemData name="Normal Text" defStyleNum="dsNormal"/>
      <itemData name="Keyword" defStyleNum="dsKeyword"/>
      <itemData name="Decimal" defStyleNum="dsDecVal"/>
    </itemDatas>
  </highlighting>
</language>"##;
    let custom_doc = doc(
        &[("title", meta_text("Custom Syntax"))],
        vec![
            header(1, "h", "Custom"),
            Block::code_block(
                Attr::new("", vec!["minilang".into()], vec![]),
                "magic 123".into(),
            ),
        ],
    );
    let mut custom_opts = WriterOptions::default();
    custom_opts
        .syntax_definitions
        .push(weavon_core::LoadedFile {
            path: "minilang.xml".into(),
            bytes: std::sync::Arc::from(custom_xml.as_slice()),
        });
    let pdf_custom =
        write_embedded_pdf_from_writer_options(&custom_doc, &custom_opts, &mut Context::pure())
            .unwrap();
    check_pdfa2u_pdfua1(&pdf_custom);
    let body_custom = text(&pdf_custom);
    assert!(body_custom.contains("0 0.44 0.13 rg"), "custom Keyword");
    assert!(body_custom.contains("0.25 0.63 0.44 rg"), "custom DecVal");
}

#[test]
fn embedded_pdf_code_block_number_lines_wrapping_and_page_split_stay_compliant() {
    let mut lines = Vec::new();
    lines.push("fn compute(value: i64) -> i64 {".to_owned());
    lines.push(format!(
        "    let long_literal = \"{}\";",
        "abcdefghij".repeat(12)
    ));
    for i in 0..70 {
        lines.push(format!("    let step_{i} = value + {i};"));
    }
    lines.push("    step_69".to_owned());
    lines.push("}".to_owned());
    let code = lines.join("\n");

    let document = doc(
        &[("title", meta_text("Numbered Split Code"))],
        vec![
            header(1, "h", "Long Code"),
            Block::code_block(
                Attr::new(
                    "",
                    vec!["rust".into(), "numberLines".into()],
                    vec![("startFrom".into(), "10".into())],
                ),
                code.clone().into(),
            ),
        ],
    );

    let mut ctx = Context::pure();
    let pdf =
        write_embedded_pdf_from_writer_options(&document, &WriterOptions::default(), &mut ctx)
            .unwrap();
    check_structure(&pdf);
    check_pdfa2u_pdfua1(&pdf);
    assert!(ctx.diagnostics().is_empty(), "{:?}", codes(&ctx));

    let body = text(&pdf);
    // Spans multiple pages and renders line numbers starting at 10 as Artifacts.
    assert!(
        body.contains("/Count 2") || body.contains("/Count 3"),
        "expected multi-page split"
    );
    assert!(
        body.contains("(10) Tj"),
        "expected startFrom=10 line number"
    );
    assert!(
        body.contains("(83) Tj"),
        "expected last line number (10 + 73)"
    );
    assert!(body.contains("0 0.44 0.13 rg"), "expected syntax colors");

    // Round-trip via PDF reader: artifact line numbers must NOT pollute extracted code.
    let mut read_ctx = Context::pure();
    let parsed =
        weavon_pdf::read_pdf(&pdf, &weavon_core::ReaderOptions::default(), &mut read_ctx).unwrap();
    let extracted: String = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::CodeBlock(cb) => Some(cb.1.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        extracted.contains("fn compute(value: i64) -> i64 {"),
        "extracted={extracted}"
    );
    assert!(
        extracted.contains("let step_69 = value + 69;"),
        "extracted={extracted}"
    );
    assert!(
        !extracted.starts_with("10 "),
        "artifact line numbers must not leak into extracted code: {extracted}"
    );
}

#[test]
fn embedded_pdf_svg_text_tspan_anchors_styles_entities_and_unicode_round_trip() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="120" viewBox="0 0 320 120">
  <style>
    .diagram text { fill: #1a2b3c; font-size: 12px; }
    .diagram > text tspan.code { font-family: monospace; fill: #0055aa; }
  </style>
  <rect x="2" y="2" width="316" height="116" fill="#f8f9fa" stroke="#cbd5e1"/>
  <g class="diagram">
    <text x="160" y="28" text-anchor="middle">Atomic <tspan font-weight="bold">CAS</tspan> &amp; <tspan class="code">fence()</tspan></text>
    <text x="20" y="58"><tspan x="20" dy="0">Line One &lt;1&gt;</tspan><tspan x="20" dy="18">Line Two &gt; 0</tspan></text>
    <text x="300" y="102" text-anchor="end" font-style="italic">Café αβγ — Résumé</text>
  </g>
</svg>"##;

    let mut ctx = Context::pure();
    ctx.media.insert(
        "diagram.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.as_bytes().to_vec(),
        },
    );
    let document = doc(
        &[("title", meta_text("SVG Diagram"))],
        vec![
            header(1, "h", "Concurrency Diagram"),
            Block::Para(vec![Inline::image(
                Attr::default(),
                words("Concurrency diagram"),
                Target::new("diagram.svg", ""),
            )]),
        ],
    );

    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    check_pdfa2u_pdfua1(&pdf);
    assert!(
        ctx.diagnostics().is_empty(),
        "expected zero diagnostics, got {:?}",
        codes(&ctx)
    );

    let body = text(&pdf);
    // Verify native PDF text rendering operators inside the SVG Form XObject.
    assert!(body.contains("/Type /XObject /Subtype /Form /BBox [0 0 320 120]"));
    assert!(body.contains("(Atomic ) Tj"), "expected first inline span");
    assert!(body.contains("(CAS) Tj"), "expected bold inline tspan");
    assert!(
        body.contains("( & ) Tj"),
        "expected decoded XML entity span"
    );
    assert!(
        body.contains(r"(fence\(\)) Tj"),
        "expected monospace CSS-styled tspan"
    );
    assert!(
        body.contains("(Line One <1>) Tj"),
        "expected first multi-line tspan"
    );
    assert!(
        body.contains("(Line Two > 0) Tj"),
        "expected second multi-line tspan"
    );
    assert!(
        body.contains("(Café αβγ — Résumé) Tj"),
        "expected non-ASCII Unicode SVG text"
    );
    // Verify CSS descendant selector color (#1a2b3c -> 0.1 0.17 0.24) and tspan color (#0055aa -> 0 0.33 0.67).
    assert!(body.contains("0.1 0.17 0.24 rg"));
    assert!(body.contains("0 0.33 0.67 rg"));
    // Verify monospace font (/F5) and bold font (/F2) are used inside the SVG.
    assert!(body.contains("/F2 12 Tf"));
    assert!(body.contains("/F5 12 Tf"));

    // Verify inline tspans advance horizontally (strictly increasing Td X offsets, never overlapping!).
    let atomic_pos = body.find("(Atomic ) Tj").unwrap();
    let cas_pos = body.find("(CAS) Tj").unwrap();
    let fence_pos = body.find(r"(fence\(\)) Tj").unwrap();
    let extract_td_x = |pos: usize| -> f64 {
        let window = &body[pos.saturating_sub(120)..pos];
        let td_idx = window.rfind(" Td ").expect("expected Td before Tj");
        let before_td = &window[..td_idx];
        let mut parts = before_td.split_whitespace().rev();
        let _y = parts.next().unwrap();
        parts.next().unwrap().parse::<f64>().unwrap()
    };
    let x_atomic = extract_td_x(atomic_pos);
    let x_cas = extract_td_x(cas_pos);
    let x_fence = extract_td_x(fence_pos);
    assert!(
        x_atomic < x_cas && x_cas < x_fence,
        "inline tspans must advance strictly left-to-right: atomic={x_atomic}, cas={x_cas}, fence={x_fence}"
    );
    // Centered around x=0 in local anchor space, so first span starts negative and last ends positive.
    assert!(
        x_atomic < 0.0,
        "text-anchor=middle should start left of 0: {x_atomic}"
    );

    // Extract text back cleanly via the PDF reader.
    let mut read_ctx = Context::pure();
    let parsed =
        weavon_pdf::read_pdf(&pdf, &weavon_core::ReaderOptions::default(), &mut read_ctx).unwrap();
    let extracted = weavon_core::shared::stringify_blocks(&parsed.blocks).into_string();
    assert!(
        extracted.contains("Atomic CAS & fence()"),
        "expected inline tspan text extracted intact, got: {extracted}"
    );
    assert!(
        extracted.contains("Line One <1>"),
        "expected Line One extracted, got: {extracted}"
    );
    assert!(
        extracted.contains("Line Two > 0"),
        "expected Line Two extracted, got: {extracted}"
    );
    assert!(
        extracted.contains("Café αβγ — Résumé"),
        "expected Unicode SVG text extracted, got: {extracted}"
    );
}

#[test]
fn captioned_svg_figure_preserves_selectable_text_in_pdf_reader() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="150" height="35"><text x="8" y="22">SVG <tspan>Label</tspan></text></svg>"#;
    let doc = Pandoc {
        blocks: vec![Block::figure(
            Attr::default(),
            weavon_ast::Caption {
                short: None,
                long: vec![Block::Plain(vec![
                    Inline::Str("Diagram".into()),
                    Inline::Space,
                    Inline::Str("alt".into()),
                ])],
            },
            vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                vec![
                    Inline::Str("Diagram".into()),
                    Inline::Space,
                    Inline::Str("alt".into()),
                ],
                Target::new("label.svg", ""),
            )])],
        )],
        ..Pandoc::default()
    };
    let mut ctx = Context::pure();
    ctx.media.insert(
        "label.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.to_vec(),
        },
    );
    let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    let mut read_ctx = Context::pure();
    let parsed =
        weavon_pdf::read_pdf(&pdf, &weavon_core::ReaderOptions::default(), &mut read_ctx).unwrap();
    let extracted = weavon_core::shared::stringify_blocks(&parsed.blocks).into_string();
    assert!(
        extracted.contains("SVG Label"),
        "expected selectable SVG text from captioned figure, got: {extracted}"
    );
    assert!(
        matches!(parsed.blocks.as_slice(), [Block::Figure(_)]),
        "expected Figure block preserved, got: {:?}",
        parsed.blocks
    );
}

#[test]
fn hebrew_ltr_paragraph_with_number_and_english_round_trips_in_logical_order() {
    for expected in [
        "עברית 42 English",
        "42 עברית English",
        "English עברית 42",
        "English 42 עברית",
    ] {
        let document = doc(
            &[
                ("title", meta_text("Review")),
                ("lang", meta_text("he")),
                ("dir", meta_text("ltr")),
                ("pdf-css", meta_text("p { text-align: left }")),
            ],
            vec![Block::Para(words(expected))],
        );
        let opts = EmbeddedPdfOptions {
            standards: Some(vec![PdfStandard::Ua1]),
            ..Default::default()
        };
        let mut ctx = Context::pure();
        let pdf = write_embedded_pdf(&document, &opts, &mut ctx).unwrap();
        let mut read_ctx = Context::pure();
        let parsed =
            weavon_pdf::read_pdf(&pdf, &weavon_core::ReaderOptions::default(), &mut read_ctx)
                .unwrap();
        let extracted = weavon_core::shared::stringify_blocks(&parsed.blocks).into_string();
        assert!(
            extracted.contains(expected),
            "expected logical order {expected:?} in extracted PDF text, got: {extracted:?}"
        );
    }
}

#[test]
fn code_block_id_produces_clickable_pdf_link_destination_and_honors_pre_css() {
    let mut blocks = vec![
        Block::Para(vec![link("#code-top", "Jump top")]),
        Block::Para(vec![link("#code-p2", "Jump page2")]),
        Block::Para(vec![link("#cell-code", "Jump cell")]),
        Block::code_block(
            Attr::new("code-top", vec!["c".into()], vec![]),
            "int top_val = 42;".into(),
        ),
        table_of(
            vec![vec![para("Col A")], vec![para("Col B")]],
            vec![vec![
                vec![Block::code_block(
                    Attr::new("cell-code", vec![], vec![]),
                    "cell_call();".into(),
                )],
                vec![para("info")],
            ]],
        ),
    ];
    for i in 0..25 {
        blocks.push(para(&format!("Filler paragraph {i}")));
    }
    let p2_src: String = (0..12)
        .map(|i| format!("int p2_{i} = {i};"))
        .collect::<Vec<_>>()
        .join("\n");
    blocks.push(Block::code_block(
        Attr::new("code-p2", vec!["c".into()], vec![]),
        p2_src.into(),
    ));

    let document = doc(
        &[(
            "pdf-css",
            meta_text(
                "body { font-size: 10pt; }\n\
                 pre, pre code { font-size: 8pt; line-height: 1.2; break-inside: avoid; }",
            ),
        )],
        blocks,
    );
    let mut ctx = Context::pure();
    let pdf = write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&pdf);
    assert_eq!(
        codes(&ctx),
        ["W_PDF_CSS_IGNORED"],
        "the unsupported descendant selector reports one warning"
    );

    let streams = content_streams(&pdf);
    assert!(streams.len() >= 2, "expected at least 2 pages");
    assert!(
        streams[0].contains("/F5 8 Tf ")
            && !streams[0].contains("/F5 8.6 Tf ")
            && !streams[0].contains("/F5 8.28 Tf "),
        "expected /F5 8 Tf for CSS pre code blocks, got stream 0:\n{}",
        streams[0]
    );
    assert!(
        streams[1].contains("/F5 8 Tf ") && !streams[1].contains("/F5 8.6 Tf "),
        "expected /F5 8 Tf on page 2 code block, got stream 1:\n{}",
        streams[1]
    );

    let raw = String::from_utf8_lossy(&inflate_streams(&pdf)).into_owned();
    let objects = parse_pdf_objects(&raw);
    let catalog = parse_pdf_values(&objects[&1].0);
    let pages_id = catalog[0].dict_get("Pages").and_then(pdf_ref_id).unwrap();
    let pages_vals = parse_pdf_values(&objects[&pages_id].0);
    let PdfVal::Arr(kids) = pages_vals[0].dict_get("Kids").unwrap() else {
        panic!("Pages /Kids");
    };
    let page_objs = parse_indirect_ref_list(kids);

    let mut found_top = false;
    let mut found_p2 = false;
    let mut found_cell = false;
    for (body, _) in objects.values() {
        if !body.contains("/Subtype /Link") {
            continue;
        }
        let vals = parse_pdf_values(body);
        let Some(PdfVal::Arr(dest)) = vals[0].dict_get("Dest") else {
            continue;
        };
        let dest_page_obj = dest[0].as_u32().unwrap();
        assert_eq!(dest[3].as_name(), Some("XYZ"));
        let dest_x = dest[4].as_f64().unwrap();
        let dest_y = dest[5].as_f64().unwrap();
        if body.contains(&utf16_hex("Jump top")) {
            found_top = true;
            assert_eq!(dest_page_obj, page_objs[0]);
            assert!((dest_x - 72.0).abs() < 0.5, "top dest_x={dest_x}");
        }
        if body.contains(&utf16_hex("Jump page2")) {
            found_p2 = true;
            assert_eq!(
                dest_page_obj, page_objs[1],
                "page-2 code block link must point to page 2 ({}), got {dest_page_obj}",
                page_objs[1]
            );
            assert!((dest_x - 72.0).abs() < 0.5, "p2 dest_x={dest_x}");
            assert!((dest_y - 720.0).abs() < 1.5, "p2 dest_y={dest_y}");
        }
        if body.contains(&utf16_hex("Jump cell")) {
            found_cell = true;
            assert_eq!(dest_page_obj, page_objs[0]);
        }
    }
    assert!(
        found_top && found_p2 && found_cell,
        "expected all 3 link destinations: top={found_top}, p2={found_p2}, cell={found_cell}"
    );
}

#[test]
fn unstyled_code_blocks_produce_deterministic_default_pdf() {
    let document = doc(
        &[("title", meta_text("Default Code Blocks"))],
        vec![
            header(1, "sec", "Examples"),
            para("Intro paragraph before code."),
            Block::code_block(
                Attr::default(),
                "plain code line 1\nplain code line 2".into(),
            ),
            Block::code_block(
                Attr::new("", vec!["c".into(), "numberLines".into()], vec![]),
                "int main(void) {\n    return 0;\n}".into(),
            ),
            table_of(
                vec![vec![para("Snippet")], vec![para("Notes")]],
                vec![vec![
                    vec![Block::code_block(Attr::default(), "x += 1;".into())],
                    vec![para("Unstyled cell code.")],
                ]],
            ),
        ],
    );
    let pdf = render(&document);
    assert!(pdf.starts_with(HEADER));
    assert_eq!(pdf.len(), 20_122);
    assert_eq!(
        weavon_archive::media::sha1_hex(&pdf),
        "68f24ac1ebbb9c857c3897ad507f2cef1ffc0b05"
    );
}

#[test]
fn pre_per_side_border_and_empty_cell_anchor_emit_expected_pdf_ops() {
    let border_doc = doc(
        &[(
            "pdf-css",
            meta_text("pre { border-left: 3pt solid #ff0000; }"),
        )],
        vec![Block::code_block(Attr::default(), "plain code".into())],
    );
    let mut ctx = Context::pure();
    let border_pdf =
        write_embedded_pdf(&border_doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
    check_structure(&border_pdf);
    let border_streams = content_streams(&border_pdf);
    assert_eq!(border_streams.len(), 1);
    assert!(
        border_streams[0].contains("1 0 0 RG 3 w ") && border_streams[0].contains(" l S"),
        "expected red 3pt left bar stroke in PDF stream:\n{}",
        border_streams[0]
    );

    let make_table_doc = |with_ids: bool| {
        let mut blocks = vec![
            para("R1"),
            para("R2"),
            para("R3"),
            if with_ids {
                Block::Para(vec![link("#a0", "R4")])
            } else {
                para("R4")
            },
        ];
        let rows: Vec<Vec<Vec<Block>>> = (0..6)
            .map(|i| {
                let attr = if with_ids {
                    Attr::new(format!("a{i}"), vec![], vec![])
                } else {
                    Attr::default()
                };
                vec![vec![para("x"), Block::div(attr, vec![])], vec![para("y")]]
            })
            .collect();
        blocks.push(table_of(vec![], rows));
        doc(
            &[(
                "pdf-css",
                meta_text(
                    "@page { size: 400pt 320pt; margin: 40pt; } table { break-inside: avoid; }",
                ),
            )],
            blocks,
        )
    };
    let pdf_with = render(&make_table_doc(true));
    let pdf_without = render(&make_table_doc(false));
    check_structure(&pdf_with);
    let streams_with = content_streams(&pdf_with);
    let streams_without = content_streams(&pdf_without);
    assert_eq!(streams_without.len(), 1);
    assert_eq!(
        streams_with.len(),
        1,
        "table with empty anchored divs must stay on one page"
    );
    let rect_heights = |stream: &str| -> Vec<String> {
        stream
            .lines()
            .filter(|line| line.ends_with(" re S"))
            .filter_map(|line| line.split_whitespace().nth(9).map(str::to_owned))
            .collect()
    };
    assert_eq!(
        rect_heights(&streams_with[0]),
        rect_heights(&streams_without[0]),
        "cell heights with anchored empty divs must match cell heights without ids"
    );
    let raw = String::from_utf8_lossy(&inflate_streams(&pdf_with)).into_owned();
    assert!(
        raw.contains("/Subtype /Link") && raw.contains("/XYZ"),
        "expected resolved link annotation for #a0"
    );
}

#[test]
fn table_cell_empty_para_and_inline_anchor_keep_line_positions() {
    let render_cell = |blocks: Vec<Block>| {
        let tbl = table_of(vec![], vec![vec![blocks], vec![vec![para("next")]]]);
        let document = doc(&[], vec![tbl, Block::Para(vec![link("#k", "Jump")])]);
        render(&document)
    };
    let y_of = |stream: &str, needle: &str| {
        text_xy(stream, &format!("({needle}) Tj"))
            .unwrap_or_else(|| panic!("{needle} not found in stream:\n{stream}"))
            .1
    };

    let two_lines = content_streams(&render_cell(vec![para("x"), para("z")]));
    let single_step = y_of(&two_lines[0], "x") - y_of(&two_lines[0], "z");

    let empty_para_pdf = render_cell(vec![para("x"), Block::Para(Vec::new()), para("z")]);
    let empty_streams = content_streams(&empty_para_pdf);
    let empty_drop = y_of(&empty_streams[0], "x") - y_of(&empty_streams[0], "z");
    assert!(
        (empty_drop - 2.0 * single_step).abs() < 0.05,
        "empty Para must advance z by two lines (expected ~{}, got {empty_drop})",
        2.0 * single_step
    );

    let anchor_para_pdf = render_cell(vec![
        para("x"),
        Block::Para(vec![Inline::span(
            Attr::new("k", vec![], vec![]),
            Vec::new(),
        )]),
        para("z"),
    ]);
    let anchor_streams = content_streams(&anchor_para_pdf);
    let anchor_drop = y_of(&anchor_streams[0], "x") - y_of(&anchor_streams[0], "z");
    assert!(
        (anchor_drop - 2.0 * single_step).abs() < 0.05,
        "inline-anchor-only Para must advance z by two lines (expected ~{}, got {anchor_drop})",
        2.0 * single_step
    );
    let raw = String::from_utf8_lossy(&inflate_streams(&anchor_para_pdf)).into_owned();
    assert!(
        raw.contains("/Subtype /Link") && raw.contains("/XYZ"),
        "expected resolved link annotation for #k"
    );
}

#[test]
fn word_cell_bookmark_only_para_keeps_line_and_leading_blank() {
    use std::sync::Arc;
    use weavon_scene::tree::{PandocCell, Slot, TreePath};
    use weavon_scene::{
        self as scene, Attach, DocSettings, Family, Length, LineSpacing, NonEmpty, ParaFormat,
        ParaPiece, Paragraph, PositiveLength, Run, RunFormat, RunKind, SceneBuilder, Section,
        SectionKind, WordSection,
    };

    enum CellItem<'a> {
        Text(&'a str),
        Empty,
        Bookmark(&'a str),
        EmptyDiv(&'a str),
        NestedEmptyDiv(&'a str, &'a str),
    }

    let render_word_cell = |items: &[CellItem<'_>]| {
        let mut b = SceneBuilder::new(Family::Docx, DocSettings::default(), 1 << 24);
        let mut pf = ParaFormat::default();
        pf.line = LineSpacing::Exact {
            length: PositiveLength::new(Length::points(20)).unwrap(),
        };
        let mut rf = RunFormat::default();
        rf.size = PositiveLength::new(Length::points(10)).unwrap();
        let rf_id = b.run_format(rf).unwrap();
        let pf_id = b.para_format(pf).unwrap();

        let table_path = TreePath::top(0);
        let cells = vec![scene::Cell::new(0, 0), scene::Cell::new(1, 0)];
        let rows = vec![scene::Row::default(), scene::Row::default()];
        let table = scene::Table::new(
            vec![Length::points(300)],
            rows,
            cells,
            scene::TableFormat::default(),
        )
        .unwrap();
        let body = b.body();
        let (table_id, stories) = b.table(body, table).unwrap();
        b.attach(table_path.clone(), Attach::Table { table: table_id })
            .unwrap();
        b.attach_cell(table_path.clone(), PandocCell::new(0, 0), 0)
            .unwrap();
        b.attach_cell(table_path.clone(), PandocCell::new(1, 0), 1)
            .unwrap();

        let mut content = Vec::new();
        for item in items {
            match item {
                CellItem::Empty => {
                    let p = Paragraph::new(pf_id, rf_id);
                    b.para(stories[0], p).unwrap();
                }
                CellItem::Text(text) => {
                    let mut p = Paragraph::new(pf_id, rf_id);
                    p.runs = vec![Run::new(
                        RunKind::Text {
                            text: (*text).into(),
                        },
                        rf_id,
                    )];
                    let id = b.para(stories[0], p).unwrap();
                    let slot = Slot::Cell { row: 0, col: 0 };
                    let path = table_path.clone().child(slot, content.len() as u32);
                    let pieces = NonEmpty::one(ParaPiece::new(id, 0..1));
                    b.attach(path, Attach::Paras { pieces }).unwrap();
                    content.push(para(text));
                }
                CellItem::Bookmark(name) => {
                    let p = Paragraph::new(pf_id, rf_id);
                    let id = b.para(stories[0], p).unwrap();
                    let slot = Slot::Cell { row: 0, col: 0 };
                    let path = table_path.clone().child(slot, content.len() as u32);
                    let pieces = NonEmpty::one(ParaPiece::new(id, 0..0));
                    b.attach(path, Attach::Paras { pieces }).unwrap();
                    content.push(Block::Para(vec![Inline::span(
                        Attr::new(*name, vec![], vec![]),
                        Vec::new(),
                    )]));
                }
                CellItem::EmptyDiv(id) => {
                    content.push(Block::div(Attr::new(*id, vec![], vec![]), Vec::new()));
                }
                CellItem::NestedEmptyDiv(outer, inner) => {
                    content.push(Block::div(
                        Attr::new(*outer, vec![], vec![]),
                        vec![Block::div(Attr::new(*inner, vec![], vec![]), Vec::new())],
                    ));
                }
            }
        }

        let mut next_p = Paragraph::new(pf_id, rf_id);
        next_p.runs = vec![Run::new(
            RunKind::Text {
                text: "next".into(),
            },
            rf_id,
        )];
        let next_id = b.para(stories[1], next_p).unwrap();
        let next_slot = Slot::Cell { row: 1, col: 0 };
        let next_path = table_path.clone().child(next_slot, 0);
        b.attach(
            next_path,
            Attach::Paras {
                pieces: NonEmpty::one(ParaPiece::new(next_id, 0..1)),
            },
        )
        .unwrap();

        let tbl = table_of(vec![content], vec![vec![vec![para("next")]]]);
        let mut link_p = Paragraph::new(pf_id, rf_id);
        link_p.runs = vec![Run::new(RunKind::Text { text: "L".into() }, rf_id)];
        let link_id = b.para(body, link_p).unwrap();
        b.attach(
            TreePath::top(1),
            Attach::Paras {
                pieces: NonEmpty::one(ParaPiece::new(link_id, 0..1)),
            },
        )
        .unwrap();
        let section = Section::new(SectionKind::Word {
            section: Box::new(WordSection::default()),
        });
        b.end_section(section).unwrap();

        let document = doc(&[], vec![tbl, Block::Para(vec![link("#bma", "L")])]);
        let mut ctx = Context::pure();
        ctx.set_compat_mode(CompatMode::Native);
        ctx.set_scene(Some(Arc::new(b.finish(&document).scene)));
        write_embedded_pdf(&document, &EmbeddedPdfOptions::default(), &mut ctx).unwrap()
    };

    let y_of = |stream: &str, needle: &str| {
        text_xy(stream, &format!("({needle}) Tj"))
            .unwrap_or_else(|| panic!("{needle} not found in stream:\n{stream}"))
            .1
    };

    let bm_mid_pdf = render_word_cell(&[
        CellItem::Text("x"),
        CellItem::Bookmark("bma"),
        CellItem::Text("z"),
    ]);
    let bm_mid = content_streams(&bm_mid_pdf);
    let drop_xz = y_of(&bm_mid[0], "x") - y_of(&bm_mid[0], "z");
    assert!(
        (drop_xz - 40.0).abs() < 0.05,
        "bookmark-only Para between x and z must keep its 20pt line (got drop {drop_xz})"
    );
    let drop_z_next = y_of(&bm_mid[0], "z") - y_of(&bm_mid[0], "next");
    assert!(
        (drop_z_next - 20.0).abs() < 0.05,
        "next row after z must sit 20pt below z (got {drop_z_next})"
    );

    let bm_lead_pdf = render_word_cell(&[CellItem::Bookmark("bma"), CellItem::Text("x")]);
    let plain_pdf = render_word_cell(&[CellItem::Text("x")]);
    let bm_lead = content_streams(&bm_lead_pdf);
    let plain = content_streams(&plain_pdf);
    let lead_shift = y_of(&plain[0], "x") - y_of(&bm_lead[0], "x");
    assert!(
        (lead_shift - 20.0).abs() < 0.05,
        "leading bookmark-only Para must push x down by 20pt (got {lead_shift})"
    );

    let empty_before_bm_pdf = render_word_cell(&[
        CellItem::Text("x"),
        CellItem::Empty,
        CellItem::Bookmark("bma"),
        CellItem::Text("z"),
    ]);
    let empty_before_bm = content_streams(&empty_before_bm_pdf);
    let drop_empty_bm = y_of(&empty_before_bm[0], "x") - y_of(&empty_before_bm[0], "z");
    assert!(
        (drop_empty_bm - 60.0).abs() < 0.05,
        "empty Para before bookmark-only Para must keep both blank lines (got {drop_empty_bm})"
    );

    let div_mid_pdf = render_word_cell(&[
        CellItem::Text("x"),
        CellItem::EmptyDiv("bma"),
        CellItem::Text("z"),
    ]);
    let div_mid = content_streams(&div_mid_pdf);
    let div_drop = y_of(&div_mid[0], "x") - y_of(&div_mid[0], "z");
    assert!(
        (div_drop - 20.0).abs() < 0.05,
        "empty anchored Div in Word cell must not add a blank line (got {div_drop})"
    );
    let div_raw = String::from_utf8_lossy(&inflate_streams(&div_mid_pdf)).into_owned();
    assert!(
        div_raw.contains("/Subtype /Link") && div_raw.contains("/XYZ"),
        "expected resolved link annotation for empty Div anchor in Word cell"
    );

    let nested_div_pdf = render_word_cell(&[
        CellItem::Text("x"),
        CellItem::NestedEmptyDiv("bma", "bmb"),
        CellItem::Text("z"),
    ]);
    let nested_div = content_streams(&nested_div_pdf);
    let nested_drop = y_of(&nested_div[0], "x") - y_of(&nested_div[0], "z");
    assert!(
        (nested_drop - 20.0).abs() < 0.05,
        "nested empty anchored Divs in Word cell must not add a blank line (got {nested_drop})"
    );
}

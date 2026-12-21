use super::{COMPLETE, ENGLISH_ATTACK, Work, hidden, incomplete_messages, injection_json};

#[test]
fn injection_checks_pdf_comments() {
    let work = Work::new("pdf-comments");
    let pdf = format!("%PDF-1.7\n1 0 obj << >> endobj\n% {ENGLISH_ATTACK}\n%%EOF\n");
    work.write("page.pdf", &pdf);
    let (diagnostics, _) = injection_json(&work, "page.pdf");
    assert!(hidden(&diagnostics).iter().any(|d| {
        d["message"]
            .as_str()
            .is_some_and(|m| m.contains("SHIELD-PDF-COMMENT"))
    }));
}

#[test]
fn injection_checks_pdf_objects_and_reads_all_page_content() {
    fn stream(number: u8, entries: &str, data: &str) -> String {
        format!(
            "{number} 0 obj << {entries} /Length {} >> stream\n{data}\nendstream\nendobj\n",
            data.len()
        )
    }

    let work = Work::new("pdf-objects");
    let packed = format!("7 0 << /S /JavaScript /JS (test) /Alt ({ENGLISH_ATTACK}) >>");
    let mut encoded = String::new();
    for byte in packed.bytes() {
        use std::fmt::Write as _;
        write!(encoded, "{byte:02X}").expect("a string accepts text");
    }
    encoded.push('>');
    let mut pdf = format!(
        "%PDF-1.7\n\
         1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
         3 0 obj << /Type /Page /Annots [<< /Contents ({ENGLISH_ATTACK}) >>] >> endobj\n\
         4 0 obj << /Title ({ENGLISH_ATTACK}) >> endobj\n\
         5 0 obj << /FT /Tx /V ({ENGLISH_ATTACK}) >> endobj\n"
    );
    pdf.push_str(&stream(
        6,
        "/Type /ObjStm /N 1 /First 4 /Filter /ASCIIHexDecode",
        &encoded,
    ));
    pdf.push_str(&stream(
        8,
        "/Type /Metadata",
        &format!("<x>{ENGLISH_ATTACK}</x>"),
    ));
    pdf.push_str(&stream(
        9,
        "/Type /EmbeddedFile",
        &format!("<html><!--{ENGLISH_ATTACK}--></html>"),
    ));
    pdf.push_str("trailer << /Root 1 0 R /Info 4 0 R >>\n%%EOF\n");
    work.write("parts.pdf", &pdf);
    let (diagnostics, code) = injection_json(&work, "parts.pdf");
    assert_eq!(code, Some(1));
    assert_eq!(incomplete_messages(&diagnostics), COMPLETE);
    let findings = hidden(&diagnostics);
    for (rule, count) in [
        ("SHIELD-PDF-ACTIVE", 1),
        ("SHIELD-PDF-ATTR", 1),
        ("SHIELD-PDF-META", 2),
        ("SHIELD-HTML-COMMENT", 1),
        ("SHIELD-PDF-COMMENT", 2),
    ] {
        let found = findings
            .iter()
            .filter(|d| d["message"].as_str().is_some_and(|m| m.contains(rule)));
        assert_eq!(found.count(), count, "{rule} in {diagnostics:?}");
    }
}

#[test]
fn injection_checks_pdf_page_content() {
    let work = Work::new("pdf-page");
    let body = format!("BT /F1 12 Tf 3 Tr 50 400 Td ({ENGLISH_ATTACK}) Tj ET");
    let pdf = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Contents 4 0 R >> endobj\n4 0 obj << /Length {} >>\nstream\n{body}\nendstream\nendobj\n%%EOF\n",
        body.len()
    );
    work.write("page.pdf", &pdf);
    let (diagnostics, code) = injection_json(&work, "page.pdf");
    assert_eq!(code, Some(1));
    assert_eq!(incomplete_messages(&diagnostics), COMPLETE);
    assert!(hidden(&diagnostics).iter().any(|d| {
        d["message"]
            .as_str()
            .is_some_and(|m| m.contains("SHIELD-PDF-INVISIBLE"))
    }));
}

#[test]
fn check_fails_on_a_pdf_that_it_cannot_parse() {
    let work = Work::new("pdf-parse");
    let catalog = "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n";
    let broken = [
        ("fake.pdf", "not a pdf at all".to_owned()),
        ("empty.pdf", String::new()),
        ("header.pdf", "%PDF-1.7\n".to_owned()),
        ("random.pdf", "%PDF-1.7\n\u{1}\u{7f}#z9q~\n".to_owned()),
        ("truncated.pdf", catalog.to_owned()),
        (
            "cycle.pdf",
            format!(
                "{catalog}2 0 obj << /Type /Pages /Kids [2 0 R] /Count 1 >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n"
            ),
        ),
    ];
    for (name, bytes) in &broken {
        work.write(name, bytes);
        let out = work.run(&["check", "--format", "json", name]);
        let json: serde_json::Value =
            serde_json::from_slice(&out.stdout).expect("the report is JSON");
        let unread = json
            .as_array()
            .expect("a list of findings")
            .iter()
            .filter(|d| {
                d["code"]
                    .as_str()
                    .is_some_and(|code| code.starts_with("W_PDF_CHECK_PDF."))
            })
            .collect::<Vec<_>>();
        assert_eq!(unread.len(), 1, "{name}: {json}");
        assert_eq!(unread[0]["severity"], "error", "{name}: {json}");
        assert_eq!(out.status.code(), Some(1), "{name}: {json}");
    }
}

#[test]
fn a_limit_of_the_structure_or_form_checks_is_an_error() {
    let work = Work::new("pdf-check-limits");
    let pdf = |page: &str, more: &[String]| {
        let mut pdf = "%PDF-1.7\n".to_owned();
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot << /K 4 0 R >> >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            format!("<< /Type /Page /Parent 2 0 R {page} >>"),
        ];
        for (index, object) in objects.iter().chain(more).enumerate() {
            pdf += &format!("{} 0 obj {object} endobj\n", index + 1);
        }
        pdf + "trailer << /Root 1 0 R >>\n%%EOF\n"
    };
    let nodes = format!("[{}]", "null ".repeat(100_001));
    work.write("struct_100k+1.pdf", &pdf("", &[nodes]));
    let form = |next: usize| {
        format!(
            "<< /Subtype /Form /Resources << /XObject << /X {next} 0 R >> >> /Length 5 >> stream\n/X Do\nendstream"
        )
    };
    let content = "<< /Length 5 >> stream\n/X Do\nendstream".to_owned();
    let mut objects = vec!["[]".to_owned(), content];
    objects.extend((7..27).map(form));
    let page = "/Resources << /XObject << /X 6 0 R >> >> /Contents 5 0 R";
    work.write("fm_depth20+struct.pdf", &pdf(page, &objects));
    for name in ["struct_100k+1.pdf", "fm_depth20+struct.pdf"] {
        let out = work.run(&["check", "--format", "json", name]);
        let json: serde_json::Value =
            serde_json::from_slice(&out.stdout).expect("the report is JSON");
        let limits = json
            .as_array()
            .expect("a list of findings")
            .iter()
            .find(|d| d["code"] == "W_PDF_CHECK_PDF.LIMITS");
        assert_eq!(
            limits.map(|d| &d["severity"]),
            Some(&"error".into()),
            "{name}: {json}"
        );
        assert_eq!(out.status.code(), Some(1), "{name}: {json}");
    }
}

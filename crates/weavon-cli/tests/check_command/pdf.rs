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

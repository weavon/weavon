mod support;
use weavon_diff_matrix::*;

fn read(format: Format, data: &[u8]) -> Result<Metadata> {
    extract(format, data, None, &mut Fuel::new(1 << 20, 1 << 20, 64))
}

const DATE: &str = "2024-06-01T08:00:00Z";
const INFO: &str = "4 0 obj <</ModDate(D:20240601080000Z)>> endobj";

#[test]
fn encrypted_linearized_pdf_is_unreadable() {
    for first in [
        "trailer <</Root 1 0 R /Encrypt 2 0 R>>",
        "3 0 obj <</Type/XRef/Root 1 0 R /Encrypt 2 0 R /Length 0>>stream\n\nendstream\nendobj",
    ] {
        let pdf = format!("%PDF-1.7\n{first}\ntrailer <</Size 5>>");
        assert_eq!(
            read(Format::Pdf, pdf.as_bytes()),
            Err(Error::InvalidMetadata)
        );
    }
}

#[test]
fn last_root_wins_even_when_it_drops_info() -> Result<()> {
    let pdf = format!(
        "%PDF-1.7\n{INFO}\ntrailer <</Root 1 0 R /Info 4 0 R>>\n5 0 obj <</Type/XRef/Root 3 0 R /Length 0>>stream\n\nendstream\nendobj\ntrailer <</Size 6/Info 4 0 R>>"
    );
    assert_eq!(read(Format::Pdf, pdf.as_bytes())?, Metadata::default());
    Ok(())
}

#[test]
fn next_object_survives_missing_endobj_after_stream_and_scalar() -> Result<()> {
    let pdf = format!(
        "%PDF-1.7\n2 0 obj <</Length 1>>stream\nx\nendstream\n3 0 obj 77\n{INFO}\ntrailer <</Info 4 0 R>>"
    );
    assert_eq!(
        read(Format::Pdf, pdf.as_bytes())?.reliable(),
        Some(Utc::parse(DATE)?)
    );
    Ok(())
}

#[test]
fn length_uses_latest_integer_and_exact_generation() -> Result<()> {
    let data = "x\nendstream\nendobj\n4 0 obj <</ModDate(D:20010101000000Z)>> endobj";
    let size = format!("9 2 obj {} endobj", data.len());
    for (before, after) in [
        (&size[..], ""),
        ("", &size[..]),
        ("9 2 obj 1 endobj", &size[..]),
        ("", &format!("9 2 obj 1 endobj\n{size}")),
    ] {
        let pdf = format!(
            "%PDF-1.7\n{INFO}\n{before}\n7 0 obj <</Length 9 2 R>>stream\n{data}\nendstream\nendobj\n{after}\ntrailer <</Info 4 0 R>>"
        );
        assert_eq!(
            read(Format::Pdf, pdf.as_bytes())?.reliable(),
            Some(Utc::parse(DATE)?)
        );
        assert_eq!(
            read(Format::Pdf, pdf.replace("9 2 R", "9 1 R").as_bytes()),
            Err(Error::InvalidMetadata)
        );
    }
    Ok(())
}

#[test]
fn unresolved_or_cyclic_length_never_exposes_payload() {
    for target in [
        "",
        "9 0 obj 9 0 R endobj",
        "9 0 obj 8 0 R endobj\n8 0 obj 9 0 R endobj",
        "9 0 obj 1 endobj\n9 0 obj null endobj",
    ] {
        let pdf = format!(
            "%PDF-1.7\n7 0 obj <</Length 9 0 R>>stream\nx\nendstream\nendobj\n{INFO}\nendstream\nendobj\n{target}\ntrailer <</Info 4 0 R>>"
        );
        assert_eq!(
            read(Format::Pdf, pdf.as_bytes()),
            Err(Error::InvalidMetadata)
        );
        let mut fuel = Fuel::new(1 << 20, 2 * pdf.len(), 0);
        assert_eq!(
            extract(Format::Pdf, pdf.as_bytes(), None, &mut fuel),
            Err(Error::Limit(BudgetError::StepsExhausted))
        );
    }
}

#[test]
fn closing_head_boundaries_and_spurious_meta_attributes() -> Result<()> {
    for end in ["head", "BODY", "html", "br"] {
        let page = format!(
            "<head></meta name=modified content=2000-01-01></{end}><meta name=modified content={DATE}>"
        );
        assert_eq!(read(Format::Html, page.as_bytes())?, Metadata::default());
    }
    Ok(())
}

#[test]
fn xml_padding_across_events_keeps_interior_whitespace() -> Result<()> {
    let pad = " \n\t".repeat(40);
    let xml = format!(
        r#"<p xmlns:d="http://purl.org/dc/terms/"><d:modified>{pad}<!--a-->2024-06-01 <![CDATA[08:00:00Z{pad}]]><!--b-->{pad}</d:modified></p>"#
    );
    let doc = support::package("docProps/core.xml", &xml, true);
    assert_eq!(
        read(Format::Ooxml, &doc)?.reliable(),
        Some(Utc::parse(DATE)?)
    );
    let xml = format!(
        r#"<x xmlns:p="http://ns.adobe.com/xap/1.0/"><p:ModifyDate>2024-06-01{pad}<!--a-->T08:00:00Z</p:ModifyDate></x>"#
    );
    assert!(read(Format::Xmp, xml.as_bytes())?.invalid);
    Ok(())
}

#[test]
fn apostrophe_is_only_for_pdf_utc() {
    for s in ["D:20240601080000Z''", "2024-06-01T08:00:00Z'"] {
        assert_eq!(Utc::parse(s), Err(Error::InvalidTimestamp));
    }
}

#[test]
fn markdown_headers_allow_lists_nested_values_and_flow_closers() -> Result<()> {
    for yaml in [
        "tags:\n- one\n- two",
        "description: |\n  plain text\n\n  more",
        "items: [\n  one, two\n]",
        "# comment\nlabels: {\n  a: b\n}",
        "author:\n  name: Example",
    ] {
        let text = format!("---\n{yaml}\n'updated': {DATE}\n...\nBody");
        assert_eq!(Document::markdown("x", &text).text, "Body");
        assert_eq!(
            read(Format::Text, text.as_bytes())?.reliable(),
            Some(Utc::parse(DATE)?)
        );
    }
    for prose in ["Pay now.", "] prose", "-prose", "https://example.org"] {
        let text = format!("---\nmodified: {DATE}\n{prose}\n---\nBody");
        assert_eq!(Document::markdown("x", &text).text, text);
        assert_eq!(read(Format::Text, text.as_bytes())?, Metadata::default());
    }
    Ok(())
}

#[test]
fn attachment_cannot_redefine_an_earlier_length() -> Result<()> {
    let nested = "%PDF-1.7\n9 0 obj 1 endobj\n6 0 obj << /Length 9 0 R >>stream\nx\nendstream\nendobj\n4 0 obj <</ModDate(D:20010101000000Z)>> endobj";
    let pdf = format!(
        "%PDF-1.7\n{INFO}\n9 0 obj {} endobj\n7 0 obj <</Length 9 0 R>>stream\n{nested}\nendstream\nendobj\ntrailer <</Info 4 0 R>>",
        nested.len()
    );
    assert_eq!(
        read(Format::Pdf, pdf.as_bytes())?.reliable(),
        Some(Utc::parse(DATE)?)
    );
    Ok(())
}

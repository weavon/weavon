mod support;
use TimestampSource::*;
use weavon_diff_matrix::*;

fn read(format: Format, raw: &[u8]) -> Result<Metadata> {
    extract(format, raw, None, &mut Fuel::new(64 << 20, 64 << 20, 64))
}

#[test]
fn office_packages() -> Result<()> {
    let core = r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:d="http://purl.org/dc/terms/"><d:created>2020-04-01T12:00:00Z</d:created><d:modified>2024-03-01T00:15:00+01:00</d:modified></cp:coreProperties>"#;
    for deflate in [false, true] {
        let m = read(
            Format::Ooxml,
            &support::package("docProps/core.xml", core, deflate),
        )?;
        assert_eq!(
            m.selected(),
            (Some(Utc::parse("2024-02-29T23:15:00Z")?), InternalModified)
        );
        assert_eq!(m.created, Some(Utc::parse("2020-04-01T12:00:00Z")?));
    }
    let odf = r#"<office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/"><office:meta><dc:date>2024-09-08T07:06:05Z</dc:date></office:meta></office:document-meta>"#;
    assert_eq!(
        read(Format::Odf, &support::package("meta.xml", odf, true))?.modified,
        Some(Utc::parse("2024-09-08T07:06:05Z")?)
    );
    assert!(read(Format::Ooxml, b"PK").is_err());
    Ok(())
}

#[test]
fn pdf_info_and_xmp() -> Result<()> {
    let bytes=b"%PDF-1.7\n1 0 obj << /ModDate(D:20241231233000-02'00') /CreationDate (D:20200101000000Z) >> endobj\ntrailer << /Info 1 0 R >>\n%%EOF";
    let m = read(Format::Pdf, bytes)?;
    assert_eq!(m.modified, Some(Utc::parse("2025-01-01T01:30:00Z")?));
    assert_eq!(m.created, Some(Utc::parse("2020-01-01T00:00:00Z")?));
    let pdf=br#"%PDF-1.7
1 0 obj << /Type /Metadata /Subtype /XML >>
stream
<x:xmpmeta xmlns:x="adobe:ns:meta/" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:CreateDate="2000-01-01T00:00:00Z"><xmp:ModifyDate>2001-01-01T00:00:00Z</xmp:ModifyDate></x:xmpmeta>
endstream
endobj
2 0 obj << >> stream
/ModDate(D:20991231)
endstream
endobj
3 0 obj << /Type /Catalog /Metadata 1 0 R >> endobj
trailer << /Root 3 0 R >>
%%EOF"#;
    let m = read(Format::Pdf, pdf)?;
    assert_eq!(m.modified, Some(Utc::parse("2001-01-01")?));
    assert_eq!(m.created, Some(Utc::parse("2000-01-01")?));
    Ok(())
}

#[test]
fn provenance() -> Result<()> {
    let date = Utc::parse("2024-02-29")?;
    for (fmt, data, source) in [
        (
            Format::Text,
            "---\r\ndate: '2024-02-29'\r\n---\r\nmodified: 2022-01-01",
            InternalCreated,
        ),
        (
            Format::Yaml,
            "updated: 2024-02-29 # calendar",
            InternalModified,
        ),
        (
            Format::Html,
            r#"<head><META content="2024-02-29" property="article:modified_time"></head>"#,
            InternalModified,
        ),
    ] {
        let m = read(fmt, data.as_bytes())?;
        assert_eq!(m.selected(), (Some(date), source));
        assert!(m.uncertain);
    }
    assert_eq!(
        read(Format::Text, b"date: 2024-02-29")?.selected(),
        (None, Absent)
    );
    let m = extract(
        Format::Text,
        b"---\nmodified: bad\n---",
        Some(ExternalTimestamp(date)),
        &mut Fuel::new(100, 100, 2),
    )?;
    assert!(m.invalid);
    assert_eq!(m.selected(), (Some(date), CallerFallback));
    Ok(())
}

#[test]
fn ignore_unrelated_objects_and_html_scripts() -> Result<()> {
    let pdf=b"%PDF-1.7\n12 0 obj << /CreationDate (D:20220101000000Z) >> endobj\n31 0 obj << /Type /Annot /CreationDate (D:20250101000000Z) >> endobj\ntrailer << /Info 12 0 R >>\n%%EOF";
    let m = read(Format::Pdf, pdf)?;
    assert_eq!(m.created, Some(Utc::parse("2022-01-01")?));
    assert!(!m.conflict);
    let html=br#"<html><head><script>let example='<meta name="date" content="2023-01-01">'</script></head></html>"#;
    assert_eq!(read(Format::Html, html)?.selected().1, Absent);
    Ok(())
}

#[test]
fn nested_xml_obeys_depth() {
    let mut f = Fuel::new(1 << 20, 1 << 20, 1);
    assert_eq!(
        extract(Format::Xmp, b"<a><b/></a>", None, &mut f),
        Err(Error::Limit(BudgetError::DepthExceeded))
    );
    assert_eq!(f.depth(), 0);
}

#[test]
fn document_without_info_is_not_dated_by_an_annotation() -> Result<()> {
    let bytes=b"%PDF-1.7\n3 0 obj << /Type /Annot /CreationDate (D:20240102000000Z) >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF";
    assert_eq!(read(Format::Pdf, bytes)?.selected().1, Absent);
    Ok(())
}

#[test]
fn conflicting_fields_are_explicit() -> Result<()> {
    let m = read(
        Format::Text,
        b"---\nmodified: 2023-02-01T00:00:00Z\nupdated: 2023-02-02T00:00:00Z\n---\n",
    )?;
    assert!(m.conflict);
    assert!(m.reliable().is_none());
    Ok(())
}

#[test]
fn compressed_info_dictionary() -> Result<()> {
    use weavon_base::deflate::{Encoding, encode_zlib};
    let data = b"7 0 9 35 << /ModDate (D:20300101000000Z) >> << /ModDate (D:20240101000000Z) >>";
    let packet = encode_zlib(data, Encoding::Fixed, &mut Fuel::new(1 << 20, 1 << 20, 64))
        .map_err(|_| Error::InvalidMetadata)?;
    let mut bytes=format!("%PDF-1.7\n2 0 obj << /Type /ObjStm /N 2 /First 9 /Length {} /Filter /FlateDecode >>\nstream\n",packet.len()).into_bytes();
    bytes.extend(packet);
    bytes.extend(b"\nendstream\nendobj\ntrailer << /Info 9 0 R >>\n%%EOF");
    let m = read(Format::Pdf, &bytes)?;
    assert_eq!(m.modified, Some(Utc::parse("2024-01-01")?));
    assert!(!m.conflict);
    Ok(())
}

#[test]
fn offset_precision_and_invalid_suffixes() -> Result<()> {
    let expected = Utc::parse("2024-06-01T08:00:00Z")?;
    for raw in [
        "D:20240601080000Z00",
        "D:20240601100000+02'00",
        "D:20240601100000+0200'",
        "D:20240601100000+02",
        "2024-06-01 10:00:00 +02",
        "2024-06-01 10:00:00 +2",
    ] {
        assert_eq!(Utc::parse(raw)?, expected);
    }
    for raw in [
        "D:2024Z01",
        "D:2024Z00'01'",
        "D:2024+02:",
        "D:2024+02''",
        "2024-06-01 10:00:00 +02'",
        "2024-06-01 10:00:00 +02:",
    ] {
        assert_eq!(Utc::parse(raw), Err(Error::InvalidTimestamp));
    }
    assert_eq!(
        Utc::parse("2008-12-14 10:30:00 +0900")?,
        Utc::parse("2008-12-14T01:30:00Z")?
    );
    Ok(())
}

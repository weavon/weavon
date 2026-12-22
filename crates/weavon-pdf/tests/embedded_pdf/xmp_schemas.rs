use super::*;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, IncrementalWriter, Indirect};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

/// A page with a title, so the packet has a date, a MIME type and a title.
fn sample() -> Vec<u8> {
    let document = doc(&[("title", meta_text("Contract"))], vec![para("Text")]);
    write_embedded_pdf(
        &document,
        &EmbeddedPdfOptions::default(),
        &mut Context::pure(),
    )
    .unwrap()
}

fn with_packet(pdf: &[u8], change: impl FnOnce(String) -> String) -> Vec<u8> {
    let source = SliceSource(pdf);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let catalog = doc.get_object(doc.root().unwrap()).unwrap();
    let metadata = catalog.dict().unwrap().get_ref(b"Metadata").unwrap();
    let Indirect::Stream(stream) = doc.get_object(metadata).unwrap() else {
        panic!("the metadata is not a stream");
    };
    let packet = String::from_utf8(doc.decode_stream(&stream).unwrap()).unwrap();
    let mut writer = IncrementalWriter::new(&doc).unwrap();
    writer.set_stream(metadata, stream.dict.clone(), change(packet).into_bytes());
    let mut out = Vec::new();
    writer.write_to(&mut out).unwrap();
    out
}

/// Each result is the result of veraPDF for the same packet.
#[test]
fn the_pdfa_check_reads_the_schema_of_each_xmp_property() {
    let pdf = sample();
    let passes = |change: &dyn Fn(String) -> String| {
        let pdf = with_packet(&pdf, change);
        let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfA2u);
        let mut checks = report.checks.iter();
        let check = checks
            .find(|check| check.id == "pdfa.xmp_metadata")
            .unwrap();
        (check.passed, check.message.clone())
    };
    let with = |property: &str| {
        let more = format!(
            "<rdf:Description rdf:about=\"\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" \
             xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:rights=\"http://ns.adobe.com/xap/1.0/rights/\" xmlns:ex=\"http://example.org/ns/\" \
             xmlns:tiff=\"http://ns.adobe.com/tiff/1.0/\">{property}</rdf:Description></rdf:RDF>"
        );
        passes(&|packet| packet.replace("</rdf:RDF>", &more))
    };
    for (property, expected) in [
        (
            "<dc:date><rdf:Seq><rdf:li>2026-05-01</rdf:li><rdf:li>2026</rdf:li></rdf:Seq></dc:date>",
            true,
        ),
        (
            "<dc:date><rdf:Seq><rdf:li>2026-05-01</rdf:li><rdf:li>May</rdf:li></rdf:Seq></dc:date>",
            false,
        ),
        ("<dc:date>2026-05-01</dc:date>", false),
        ("<dc:source>A book</dc:source>", true),
        ("<dc:rights>All</dc:rights>", false),
        ("<dc:other>x</dc:other>", false),
        ("<xmp:Label>x</xmp:Label>", true),
        ("<xmp:BaseURL rdf:resource=\"http://example.org/\"/>", true),
        ("<rights:Marked>True</rights:Marked>", true),
        ("<rights:Marked>yes</rights:Marked>", false),
        ("<tiff:Make>x</tiff:Make>", true),
        ("<ex:Title>x</ex:Title>", false),
        ("<dc:format>application/pdf</dc:format>", false),
    ] {
        let (passed, message) = with(property);
        assert_eq!(passed, expected, "{property} {message}");
    }

    for (value, expected) in [
        ("2026", true),
        ("2026-05", true),
        ("2026-05-01T10:20Z", true),
        ("2026-05-01T10:20:30.25+01:00", true),
        ("2026-05-01T10:20:30", true),
        ("2026T10:20:30Z", false),
        ("2026-05-01:30Z", false),
        ("2026-05-01T10:20:30.Z", false),
        ("today", false),
    ] {
        let (passed, message) = passes(&|packet| {
            let (before, rest) = packet.split_once("<xmp:CreateDate>").unwrap();
            let (_, after) = rest.split_once("</xmp:CreateDate>").unwrap();
            format!("{before}<xmp:CreateDate>{value}</xmp:CreateDate>{after}")
        });
        assert_eq!(passed, expected, "{value} {message}");
    }

    for (from, to) in [
        (
            "<pdfaSchema:namespaceURI>http://www.aiim.org/",
            "<pdfaSchema:namespaceURI>http://",
        ),
        ("<pdfaProperty:name>part", "<pdfaProperty:name>other"),
        ("application/pdf", "pdf"),
        (" xmlns:pdf=\"", " xmlns:other=\""),
    ] {
        let (passed, message) = passes(&|packet| {
            assert!(packet.contains(from), "{packet}");
            packet.replace(from, to)
        });
        assert!(!passed, "{from} {message}");
    }
}

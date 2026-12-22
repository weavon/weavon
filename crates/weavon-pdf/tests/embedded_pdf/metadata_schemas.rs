use super::*;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, IncrementalWriter, Indirect};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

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

fn passes(pdf: &[u8], change: impl FnOnce(String) -> String) -> (bool, String) {
    let pdf = with_packet(pdf, change);
    let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfA2u);
    let mut checks = report.checks.iter();
    let check = checks
        .find(|check| check.id == "pdfa.xmp_metadata")
        .unwrap();
    (check.passed, check.message.clone())
}

/// Each result is the result of veraPDF for the same packet.
#[test]
fn the_pdfa_check_reads_the_schema_of_each_xmp_property() {
    let pdf = sample();
    let passes = |change: &dyn Fn(String) -> String| passes(&pdf, change);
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

/// Each result is the result of veraPDF for the same packet.
#[test]
fn the_pdfa_check_reads_each_extension_schema_alone() {
    let pdf = sample();
    let elements = |namespace: &str, name: &str| {
        format!(
            "<rdf:li rdf:parseType=\"Resource\"><pdfaSchema:schema>x</pdfaSchema:schema>\
             <pdfaSchema:namespaceURI>{namespace}</pdfaSchema:namespaceURI>\
             <pdfaSchema:prefix>x</pdfaSchema:prefix><pdfaSchema:property><rdf:Seq>\
             <rdf:li rdf:parseType=\"Resource\"><pdfaProperty:name>{name}</pdfaProperty:name>\
             <pdfaProperty:valueType>Text</pdfaProperty:valueType>\
             <pdfaProperty:category>internal</pdfaProperty:category>\
             <pdfaProperty:description>x</pdfaProperty:description></rdf:li>\
             </rdf:Seq></pdfaSchema:property></rdf:li>"
        )
    };
    let attributes = |namespace: &str, name: &str| {
        format!(
            "<rdf:li><rdf:Description pdfaSchema:schema=\"x\" \
             pdfaSchema:namespaceURI=\"{namespace}\" pdfaSchema:prefix=\"x\">\
             <pdfaSchema:property><rdf:Seq><rdf:li><rdf:Description pdfaProperty:name=\"{name}\" \
             pdfaProperty:valueType=\"Text\" pdfaProperty:category=\"internal\" \
             pdfaProperty:description=\"x\"/></rdf:li></rdf:Seq></pdfaSchema:property>\
             </rdf:Description></rdf:li>"
        )
    };
    let (a, b) = ("http://a.example/", "http://b.example/");
    let both = elements(a, "Dept") + &elements(b, "Room");
    let again = elements(a, "Dept") + &elements(a, "Room");
    for (schemas, property, expected) in [
        (&both, "<a:Dept>x</a:Dept><b:Room>x</b:Room>", true),
        (&both, "<b:Dept>x</b:Dept>", false),
        (&both, "<a:part>x</a:part>", false),
        (&again, "<a:Room>x</a:Room>", true),
        (&again, "<a:Dept>x</a:Dept>", false),
        (&attributes(a, "Dept"), "<a:Dept>x</a:Dept>", true),
        (&attributes(a, "Dept"), "<a:Room>x</a:Room>", false),
    ] {
        let (passed, message) = passes(&pdf, |packet| {
            let start = "<pdfaExtension:schemas><rdf:Bag>";
            assert!(packet.contains(start), "{packet}");
            let more = format!(
                "<rdf:Description rdf:about=\"\" xmlns:a=\"{a}\" xmlns:b=\"{b}\">{property}\
                 </rdf:Description></rdf:RDF>"
            );
            packet
                .replace(start, &format!("{start}{schemas}"))
                .replace("</rdf:RDF>", &more)
        });
        assert_eq!(passed, expected, "{property} {schemas} {message}");
    }
}

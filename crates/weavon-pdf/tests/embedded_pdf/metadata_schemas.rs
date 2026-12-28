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

/// Each result is the result of veraPDF 1.30.4 for the same packet.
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
        ("2026-05-01T10Z", true),
        ("2026-05-01T10+01", true),
        ("2026-05-01T10:20:30+0100", true),
        ("2026-05-01T10.5Z", false),
        ("2026T10Z", false),
        ("2026T10:20:30Z", false),
        ("2026-05-01:30Z", false),
        ("2026-05-01T10:20:30.Z", false),
        ("2026-05-01T10:20.5Z", false),
        ("2026-05-01\n2026-05-02", false),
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

/// Each result is the result of veraPDF 1.30.4 for the same packet.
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

/// Each result is the result of veraPDF 1.30.4 for the same packet. The results are
/// for PDF/A-2u and for PDF/UA-1.
#[test]
fn the_checks_read_the_form_of_the_packet() {
    let pdf = sample();
    let both = |change: &dyn Fn(String) -> String| {
        let pdf = with_packet(&pdf, change);
        [ComplianceStandard::PdfA2u, ComplianceStandard::PdfUa1].map(|standard| {
            let report = check_pdf_compliance(&pdf, standard);
            (report.passed, report.format_human())
        })
    };
    let title =
        "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Contract</rdf:li></rdf:Alt></dc:title>";
    let part = "<pdfaid:part>2</pdfaid:part>";
    let tool = "<xmp:CreatorTool>";
    let end = "</rdf:RDF>";
    let cdata = "<pdfaid:part><![CDATA[2]]></pdfaid:part>";
    for (from, to, pdfa, pdfua) in [
        ("", "", true, true),
        ("<x:xmpmeta", "<!DOCTYPE x:xmpmeta><x:xmpmeta", false, false),
        (
            "<x:xmpmeta",
            "<!DOCTYPE x:xmpmeta [<!ENTITY a \"b\">]><x:xmpmeta",
            false,
            false,
        ),
        (part, cdata, false, false),
        (part, "<pdfaid:part>2<!--x--></pdfaid:part>", true, true),
        (part, "<pdfaid:part> 2 </pdfaid:part>", false, true),
        (
            ">U</pdfaid:conformance>",
            ">U </pdfaid:conformance>",
            false,
            true,
        ),
        (
            ">U</pdfaid:conformance>",
            ">u</pdfaid:conformance>",
            false,
            true,
        ),
        (
            part,
            "<pdfaid:part>2</pdfaid:part><pdfaid:part>2</pdfaid:part>",
            false,
            false,
        ),
        ("<pdfuaid:part>1", "<pdfuaid:part> 1", false, false),
        ("pdfaid:", "id:", false, true),
        ("pdfuaid:", "ua:", true, false),
        ("pdfaSchema", "schema", false, true),
        ("dc:", "core:", true, false),
        ("id=\"W5M", "bytes=\"9\" id=\"W5M", false, true),
        ("id=\"W5M", "encoding=\"UTF-8\" id=\"W5M", false, true),
        (title, "<dc:title>Contract</dc:title>", false, false),
        (
            title,
            "<dc:title><rdf:Alt><rdf:li>Contract</rdf:li></rdf:Alt></dc:title>",
            false,
            false,
        ),
        (
            title,
            "<dc:title><rdf:Bag><rdf:li>Contract</rdf:li></rdf:Bag></dc:title>",
            false,
            false,
        ),
        (tool, "<xmp:CreatorTool rdf:ID=\"x\">", false, false),
        (
            tool,
            "<xmp:CreatorTool rdf:parseType=\"Literal\">",
            false,
            false,
        ),
        (tool, "<xmp:CreatorTool><?x y?>", false, false),
        (tool, "<xmp:CreatorTool xml:lang=\"en\">", true, true),
        (tool, "<xmp:CreatorTool rdf:datatype=\"x\">", true, true),
        (end, "</rdf:RDF><rdf:RDF/>", false, false),
        (
            end,
            "<rdf:Description rdf:about=\"\" rdf:bagID=\"x\"/></rdf:RDF>",
            false,
            false,
        ),
        (
            end,
            "<rdf:Description rdf:about=\"\" x=\"y\"/></rdf:RDF>",
            false,
            false,
        ),
        ("</x:xmpmeta>", "<x:more/></x:xmpmeta>", true, true),
        ("</x:xmpmeta>", "", false, false),
    ] {
        let results = both(&|packet| {
            assert!(packet.contains(from), "{from} {packet}");
            let packet = packet.replace(from, to);
            match from {
                "pdfaid:" => packet.replace("xmlns:pdfaid", "xmlns:id"),
                "pdfuaid:" => packet.replace("xmlns:pdfuaid", "xmlns:ua"),
                "dc:" => packet.replace("xmlns:dc", "xmlns:core"),
                _ => packet,
            }
        });
        for ((passed, report), expected) in results.into_iter().zip([pdfa, pdfua]) {
            assert_eq!(passed, expected, "{from} {to}\n{report}");
        }
    }
}

/// Each result is the result of veraPDF 1.30.4 for the same values.
#[test]
fn the_pdfa_check_reads_the_type_of_each_predefined_property() {
    let pdf = sample();
    let namespaces = [
        ("bj", "http://ns.adobe.com/xap/1.0/bj/"),
        ("mm", "http://ns.adobe.com/xap/1.0/mm/"),
        ("t", "http://ns.adobe.com/xap/1.0/t/pg/"),
        ("dm", "http://ns.adobe.com/xmp/1.0/DynamicMedia/"),
        ("ps", "http://ns.adobe.com/photoshop/1.0/"),
        ("crs", "http://ns.adobe.com/camera-raw-settings/1.0/"),
        ("tiff", "http://ns.adobe.com/tiff/1.0/"),
        ("exif", "http://ns.adobe.com/exif/1.0/"),
        ("job", "http://ns.adobe.com/xap/1.0/sType/Job#"),
        ("dim", "http://ns.adobe.com/xap/1.0/sType/Dimensions#"),
        ("ref", "http://ns.adobe.com/xap/1.0/sType/ResourceRef#"),
    ];
    let namespaces: String = namespaces
        .iter()
        .map(|(prefix, uri)| format!(" xmlns:{prefix}=\"{uri}\""))
        .collect();
    let job = |field: &str| {
        format!(
            "<bj:JobRef><rdf:Bag><rdf:li rdf:parseType=\"Resource\">{field}</rdf:li></rdf:Bag>\
             </bj:JobRef>"
        )
    };
    let size =
        |field: &str| format!("<t:MaxPageSize rdf:parseType=\"Resource\">{field}</t:MaxPageSize>");
    for (property, expected) in [
        (job("<job:name>x</job:name>"), true),
        (job("<job:other>x</job:other>"), false),
        ("<bj:Other>x</bj:Other>".into(), false),
        ("<mm:DocumentID>x</mm:DocumentID>".into(), true),
        ("<mm:Other>x</mm:Other>".into(), false),
        ("<mm:SaveID>4</mm:SaveID>".into(), true),
        ("<mm:SaveID>x</mm:SaveID>".into(), false),
        (
            "<mm:DerivedFrom rdf:parseType=\"Resource\"><ref:documentID>x</ref:documentID>\
             </mm:DerivedFrom>"
                .into(),
            true,
        ),
        (
            "<mm:DerivedFrom rdf:parseType=\"Resource\"><ref:other>x</ref:other></mm:DerivedFrom>"
                .into(),
            false,
        ),
        ("<mm:DerivedFrom>x</mm:DerivedFrom>".into(), false),
        ("<t:NPages>2</t:NPages>".into(), true),
        ("<t:NPages>two</t:NPages>".into(), false),
        (size("<dim:w>2.5</dim:w>"), true),
        (size("<dim:w>wide</dim:w>"), false),
        ("<dm:artist>x</dm:artist>".into(), true),
        ("<dm:Other>x</dm:Other>".into(), false),
        ("<ps:City>x</ps:City>".into(), true),
        ("<ps:Urgency>x</ps:Urgency>".into(), false),
        ("<crs:Version>x</crs:Version>".into(), true),
        ("<crs:Other>x</crs:Other>".into(), false),
        ("<tiff:ImageWidth>5</tiff:ImageWidth>".into(), true),
        ("<tiff:ImageWidth>5.5</tiff:ImageWidth>".into(), false),
        ("<tiff:XResolution>72/1</tiff:XResolution>".into(), true),
        ("<exif:ExifVersion>0220</exif:ExifVersion>".into(), true),
        ("<exif:Other>x</exif:Other>".into(), false),
    ] {
        let (passed, message) = passes(&pdf, |packet| {
            let more = format!(
                "<rdf:Description rdf:about=\"\"{namespaces}>{property}</rdf:Description></rdf:RDF>"
            );
            packet.replace("</rdf:RDF>", &more)
        });
        assert_eq!(passed, expected, "{property} {message}");
    }
}

/// Each result is the result of veraPDF 1.30.4 for the same extension schema.
#[test]
fn the_pdfa_check_reads_each_field_of_an_extension_schema() {
    let pdf = sample();
    let wrapped = |prefix: &str, fields: &[(&str, &str)]| -> String {
        let field =
            |(name, value): &(&str, &str)| format!("<{prefix}:{name}>{value}</{prefix}:{name}>");
        fields.iter().map(field).collect()
    };
    let list = |name: &str, kind: &str, items: &str| {
        format!(
            "<{name}><rdf:{kind}><rdf:li rdf:parseType=\"Resource\">{items}</rdf:li></rdf:{kind}>\
             </{name}>"
        )
    };
    let schema = [
        ("schema", "x"),
        ("namespaceURI", "http://a.example/"),
        ("prefix", "a"),
    ];
    let property = [
        ("name", "Dept"),
        ("valueType", "Text"),
        ("category", "internal"),
        ("description", "x"),
    ];
    let without = |fields: &[(&'static str, &'static str)], name: &str| {
        let fields = fields.iter().filter(|field| field.0 != name);
        fields.copied().collect::<Vec<_>>()
    };
    let with = |name: &str, value: &'static str| {
        let change = |field: (&'static str, &'static str)| match field.0 == name {
            true => (field.0, value),
            false => field,
        };
        property.map(change)
    };
    let own_type = [
        ("type", "Own"),
        ("namespaceURI", "http://t.example/"),
        ("prefix", "t"),
        ("description", "x"),
    ];
    let own_field = [
        ("name", "f"),
        ("valueType", "Integer"),
        ("description", "x"),
    ];
    let text = "<a:Dept>x</a:Dept>";
    let own = "<a:Dept rdf:parseType=\"Resource\"><t:f>5</t:f></a:Dept>";
    let start = wrapped("pdfaSchema", &schema);
    let properties = |fields: &[(&str, &str)]| {
        list(
            "pdfaSchema:property",
            "Seq",
            &wrapped("pdfaProperty", fields),
        )
    };
    let types = |fields: &[(&str, &str)], field: &[(&str, &str)]| {
        let field = list("pdfaType:field", "Seq", &wrapped("pdfaField", field));
        list(
            "pdfaSchema:valueType",
            "Seq",
            &(wrapped("pdfaType", fields) + &field),
        )
    };
    let mut cases = vec![
        (start.clone() + &properties(&property), text, true),
        (
            start.clone() + &properties(&property) + "<pdfaSchema:x>x</pdfaSchema:x>",
            text,
            false,
        ),
        (
            start.clone()
                + &list(
                    "pdfaSchema:property",
                    "Bag",
                    &wrapped("pdfaProperty", &property),
                ),
            text,
            false,
        ),
        (start.clone(), "", true),
    ];
    for (name, _) in schema {
        let start = wrapped("pdfaSchema", &without(&schema, name));
        cases.push((start + &properties(&property), "", false));
    }
    for (name, _) in property {
        cases.push((
            start.clone() + &properties(&without(&property, name)),
            "",
            false,
        ));
    }
    for (name, value, used, expected) in [
        ("category", "external", text, true),
        ("category", "other", text, false),
        ("valueType", "Integer", text, false),
        ("valueType", "Integer", "<a:Dept>5</a:Dept>", true),
        ("valueType", "None", text, false),
        ("valueType", "Own", text, false),
        (
            "valueType",
            "bag Text",
            "<a:Dept><rdf:Bag><rdf:li>x</rdf:li></rdf:Bag></a:Dept>",
            true,
        ),
        ("valueType", "bag Text", text, false),
    ] {
        cases.push((
            start.clone() + &properties(&with(name, value)),
            used,
            expected,
        ));
    }
    let of_own_type = start.clone() + &properties(&with("valueType", "Own"));
    cases.push((
        of_own_type.clone() + &types(&own_type, &own_field),
        own,
        true,
    ));
    cases.push((
        of_own_type.clone() + &types(&own_type, &own_field),
        "<a:Dept rdf:parseType=\"Resource\"><t:f>x</t:f></a:Dept>",
        false,
    ));
    for (name, _) in own_type {
        let types = types(&without(&own_type, name), &own_field);
        cases.push((of_own_type.clone() + &types, "", false));
    }
    for (name, _) in own_field {
        let types = types(&own_type, &without(&own_field, name));
        cases.push((of_own_type.clone() + &types, "", false));
    }
    for (schema, used, expected) in cases {
        let (passed, message) = passes(&pdf, |packet| {
            let start = "<pdfaExtension:schemas><rdf:Bag>";
            assert!(packet.contains(start), "{packet}");
            let schema = format!(
                "{start}<rdf:li rdf:parseType=\"Resource\" \
                 xmlns:pdfaType=\"http://www.aiim.org/pdfa/ns/type#\" \
                 xmlns:pdfaField=\"http://www.aiim.org/pdfa/ns/field#\">{schema}</rdf:li>"
            );
            let more = format!(
                "<rdf:Description rdf:about=\"\" xmlns:a=\"http://a.example/\" \
                 xmlns:t=\"http://t.example/\">{used}</rdf:Description></rdf:RDF>"
            );
            packet.replace(start, &schema).replace("</rdf:RDF>", &more)
        });
        assert_eq!(passed, expected, "{schema} {used} {message}");
    }
}

#[test]
fn a_claim_after_the_end_of_rdf_is_no_claim() {
    let pdf = sample();
    let claims = [
        ("pdfaid:part", "2"),
        ("pdfaid:conformance", "U"),
        ("pdfuaid:part", "1"),
    ];
    let new = with_packet(&pdf, |mut packet| {
        let mut attributes = String::from(
            "xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" \
             xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\"",
        );
        for (name, value) in claims {
            let element = format!("<{name}>{value}</{name}>");
            assert!(packet.contains(&element), "{packet}");
            packet = packet.replace(&element, "");
            attributes += &format!(" {name}=\"{value}\"");
        }
        let after = format!("</rdf:RDF><x:outer><x:inner {attributes}/></x:outer>");
        packet.replace("</rdf:RDF>", &after)
    });
    let no_rdf = with_packet(&pdf, |_| "<foo/>".to_owned());
    for standard in [ComplianceStandard::PdfA2u, ComplianceStandard::PdfUa1] {
        for pdf in [&new, &no_rdf] {
            let report = check_pdf_compliance(pdf, standard);
            let mut checks = report.checks.iter();
            let check = checks.find(|check| check.id.ends_with("xmp_metadata"));
            assert!(!check.unwrap().passed, "{}", report.format_human());
        }
    }
}

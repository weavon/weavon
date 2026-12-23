use super::*;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, IncrementalWriter, Indirect, ObjRef, Object, parse_object};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

const IMAGE: &str =
    "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray";
const FORM: &str = "/Type /XObject /Subtype /Form /BBox [0 0 9 9]";
const TILING: &str = "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9";

fn parse(source: &str) -> Object {
    parse_object(source.as_bytes(), &CosLimits::default()).unwrap()
}

/// `@0` is the reference of the first stream.
fn with_graphics(
    pdf: &[u8],
    streams: &[(String, &str)],
    resources: &str,
    content: &str,
    annotation: &str,
) -> Vec<u8> {
    let source = SliceSource(pdf);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let page = doc.pages().unwrap().remove(0);
    let mut writer = IncrementalWriter::new(&doc).unwrap();
    let mut references = Vec::new();
    let named = |source: &str, references: &[String]| {
        let numbered = references.iter().enumerate();
        numbered.fold(source.to_owned(), |text, (index, reference)| {
            text.replace(&format!("@{index}"), reference)
        })
    };
    for (entries, data) in streams {
        let entries = named(&format!("<<{entries}>>"), &references);
        let dict = parse(&entries).as_dict().unwrap().clone();
        let r = writer.add_stream(dict, data.as_bytes().to_vec());
        references.push(format!("{} 0 R", r.num));
    }
    let mut dict = page.materialized();
    let old = doc.resolve(dict.get(b"Resources").unwrap()).unwrap();
    let mut all = old.dict().unwrap().clone();
    let added = parse(&named(&format!("<<{resources}>>"), &references));
    for (key, value) in added.as_dict().unwrap().iter() {
        all.insert(key.clone(), value.clone());
    }
    dict.insert("Resources", Object::Dict(all));
    let content = format!("/Artifact BMC q {content} Q EMC");
    let content = writer.add_stream(Default::default(), content.into_bytes());
    let old = dict.get(b"Contents").unwrap().clone();
    let mut contents = old
        .as_array()
        .map_or_else(|| vec![old.clone()], <[Object]>::to_vec);
    contents.push(Object::Ref(content));
    dict.insert("Contents", Object::Array(contents));
    if !annotation.is_empty() {
        let annotation = parse(&named(annotation, &references));
        let annotation = Object::Ref(writer.add_object(annotation));
        dict.insert("Annots", Object::Array(vec![annotation]));
    }
    writer.set_object(page.r, Object::Dict(dict));
    let mut out = Vec::new();
    writer.write_to(&mut out).unwrap();
    out
}

fn assert_verdict(pdf: &[u8], is_permitted: bool, case: &str) {
    let report = check_pdf_compliance(pdf, ComplianceStandard::PdfA2u);
    assert_eq!(
        report.passed,
        is_permitted,
        "{case}\n{}",
        report.format_human()
    );
}

fn sample() -> Vec<u8> {
    render(&doc(
        &[("title", meta_text("Contract"))],
        vec![para("Text")],
    ))
}

/// Each result is the result of veraPDF 1.30.4 for the same graphics state, except
/// for an array of blend modes. There each name must be a blend mode.
#[test]
fn the_pdfa_check_reads_each_graphics_state() {
    const SCREEN: &str = "/HalftoneType 1 /Frequency 60 /Angle 45 /SpotFunction /Round";
    let pdf = sample();
    let part = |colorant: &str, entries: &str| {
        format!("/HT <</HalftoneType 5 /{colorant} <<{SCREEN} {entries}>> /Default <<{SCREEN}>>>>")
    };
    for (state, is_permitted) in [
        ("/ca 0.5".to_owned(), true),
        ("/TR null".into(), true),
        ("/TR /Identity".into(), false),
        ("/TR /Default".into(), false),
        ("/TR2 /Default".into(), true),
        ("/TR2 /Identity".into(), false),
        ("/TR2 [/Default /Default /Default /Default]".into(), false),
        ("/BM /Normal".into(), true),
        ("/BM /Luminosity".into(), true),
        ("/BM [/Multiply /Screen]".into(), true),
        ("/BM /Bogus".into(), false),
        ("/BM [/Bogus /Multiply]".into(), false),
        ("/BM [/Multiply /Bogus]".into(), false),
        ("/HTP [0 0]".into(), false),
        ("/RI /Perceptual".into(), true),
        ("/RI /Bogus".into(), false),
        ("/HT /Default".into(), true),
        ("/HT /Other".into(), false),
        (format!("/HT <<{SCREEN}>>"), true),
        (format!("/HT <<{SCREEN} /HalftoneName (x)>>"), false),
        (
            format!("/HT <<{SCREEN} /TransferFunction /Identity>>"),
            false,
        ),
        ("/HT <</HalftoneType 6>>".into(), false),
        ("/HT <<>>".into(), false),
        (part("Cyan", ""), true),
        (part("Cyan", "/HalftoneName (x)"), false),
        (part("Cyan", "/TransferFunction /Identity"), false),
        (part("Orange", "/TransferFunction /Identity"), true),
        (part("Orange", ""), false),
    ] {
        let resources = format!("/ExtGState <</State <<{state}>>>>");
        let new = with_graphics(&pdf, &[], &resources, "/State gs", "");
        assert_verdict(&new, is_permitted, &state);
    }
}

/// Each result is the result of veraPDF 1.30.4 for the same object.
#[test]
fn the_pdfa_check_reads_each_image_and_form() {
    let pdf = sample();
    for (entries, is_permitted) in [
        (IMAGE, "", true),
        (IMAGE, "/Interpolate false /Intent /Saturation", true),
        (IMAGE, "/Interpolate true", false),
        (IMAGE, "/Intent /Bogus", false),
        (IMAGE, "/Alternates []", false),
        (IMAGE, "/OPI <<>>", false),
        (IMAGE, "/BitsPerComponent 3", false),
        (IMAGE, "/Filter /RunLengthDecode", true),
        (IMAGE, "/Filter /Crypt", true),
        (IMAGE, "/Filter /Crypt /DecodeParms <</Name /Own>>", false),
        (IMAGE, "/Filter /LZWDecode", false),
        (IMAGE, "/Filter [/ASCIIHexDecode /LZWDecode]", false),
        (IMAGE, "/F (x)", false),
        (IMAGE, "/FFilter /FlateDecode", false),
        (IMAGE, "/FDecodeParms <<>>", false),
        (FORM, "", true),
        (FORM, "/OPI <<>>", false),
        (FORM, "/PS (x)", false),
        (FORM, "/Subtype2 /PS", false),
        (FORM, "/Ref <<>>", false),
        ("/Type /XObject /Subtype /PS", "", false),
    ]
    .map(|(kind, entries, is_permitted)| (format!("{kind} {entries}"), is_permitted))
    {
        let streams = [(entries.clone(), "0")];
        let new = with_graphics(&pdf, &streams, "/XObject <</Object @0>>", "/Object Do", "");
        assert_verdict(&new, is_permitted, &entries);
    }
    for (content, is_permitted) in [
        ("/Saturation ri", true),
        ("/Bogus ri", false),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /I false ID 0\nEI", true),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /I true ID 0\nEI", false),
        (
            "BI /W 1 /H 1 /BPC 8 /CS /G /Interpolate true ID 0\nEI",
            false,
        ),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /Intent /Bogus ID 0\nEI", false),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /F /Fl ID 0\nEI", true),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /F [/AHx /RL] ID 0\nEI", true),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /Filter /A85 ID 0\nEI", true),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /F /LZW ID 0\nEI", false),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /F [/AHx /LZW] ID 0\nEI", false),
        (
            "BI /W 1 /H 1 /BPC 8 /CS /G /Filter /LZWDecode ID 0\nEI",
            false,
        ),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /F /Crypt ID 0\nEI", false),
        ("BI /W 1 /H 1 /BPC 8 /CS /G /F /JPXDecode ID 0\nEI", false),
    ] {
        let new = with_graphics(&pdf, &[], "", content, "");
        assert_verdict(&new, is_permitted, content);
    }
}

fn a_box(kind: &str, content: &[u8]) -> Vec<u8> {
    let length = u32::try_from(content.len() + 8).unwrap().to_be_bytes();
    [&length, kind.as_bytes(), content].concat()
}

/// Each result is the result of veraPDF 1.30.4 for the same header, except for the CMYK
/// color, which veraPDF permits with an output intent for CMYK.
#[test]
fn the_pdfa_check_reads_the_header_of_a_jpeg_2000_image() {
    const RGB: &[u8] = &[1, 0, 0, 0, 0, 0, 16];
    const BEST: &[u8] = &[1, 0, 1, 0, 0, 0, 16];
    const CIE_JAB: &[u8] = &[1, 0, 0, 0, 0, 0, 19];
    const CMYK: &[u8] = &[1, 0, 0, 0, 0, 0, 12];
    const PROFILE: &[u8] = &[2, 0, 0, 9];
    const VENDOR: &[u8] = &[4, 0, 0, 9];
    let pdf = sample();
    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    for (channels, depth, colors, needs_color_space) in [
        (3, 7, &[RGB][..], Some(false)),
        (1, 37, &[PROFILE], Some(false)),
        (4, 7, &[BEST, RGB], Some(false)),
        (3, 7, &[], Some(true)),
        (3, 7, &[RGB, RGB], Some(true)),
        (3, 7, &[BEST, BEST], Some(true)),
        (3, 7, &[CIE_JAB], Some(true)),
        (3, 7, &[CMYK], Some(true)),
        (3, 7, &[VENDOR], Some(true)),
        (2, 7, &[RGB], None),
        (5, 7, &[RGB], None),
        (3, 38, &[RGB], None),
        (3, 255, &[RGB], None),
    ] {
        let size = [0, 0, 0, 1, 0, 0, 0, 1, 0, channels, depth, 7, 0, 0];
        let mut header = a_box("ihdr", &size);
        for color in colors {
            header.extend(a_box("colr", color));
        }
        let data = [a_box("jP  ", b"\r\n\x87\n"), a_box("jp2h", &header)].concat();
        let hexadecimal: String = data.iter().map(|byte| format!("{byte:02X}")).collect();
        for (entries, data, is_permitted) in [
            (
                "/Filter /JPXDecode",
                &data[..],
                needs_color_space == Some(false),
            ),
            (
                "/Filter /JPXDecode /ColorSpace /DeviceRGB",
                &data,
                needs_color_space.is_some(),
            ),
            (
                "/Filter [/ASCIIHexDecode /JPXDecode]",
                hexadecimal.as_bytes(),
                false,
            ),
        ] {
            let source = format!("<</Type /XObject /Subtype /Image /Width 1 /Height 1 {entries}>>");
            let mut writer = IncrementalWriter::new(&doc).unwrap();
            let dict = parse(&source).as_dict().unwrap().clone();
            let image = writer.add_stream(dict, data.to_vec());
            let page = doc.pages().unwrap().remove(0);
            let mut dict = page.materialized();
            let resources = parse(&format!("<</XObject <</Image {} 0 R>>>>", image.num));
            dict.insert("Resources", resources);
            let content = b"/Artifact BMC /Image Do EMC".to_vec();
            let content = writer.add_stream(Default::default(), content);
            dict.insert("Contents", Object::Ref(content));
            writer.set_object(page.r, Object::Dict(dict));
            let mut out = Vec::new();
            writer.write_to(&mut out).unwrap();
            let case = format!("{channels} {depth} {colors:?} {entries}");
            assert_verdict(&out, is_permitted, &case);
        }
    }
}

/// Each result is the result of veraPDF 1.30.4 for the same entry.
#[test]
fn the_pdfa_check_reads_the_entries_of_the_catalog_and_of_a_page() {
    let pdf = sample();
    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let page = doc.pages().unwrap().remove(0);
    for (r, key, value, is_permitted) in [
        (doc.root().unwrap(), "NeedsRendering", "false", true),
        (doc.root().unwrap(), "NeedsRendering", "true", false),
        (doc.root().unwrap(), "AcroForm", "<</Fields []>>", true),
        (
            doc.root().unwrap(),
            "AcroForm",
            "<</Fields [] /XFA (x)>>",
            false,
        ),
        (doc.root().unwrap(), "Perms", "<</Other 1>>", false),
        (doc.root().unwrap(), "Requirements", "[]", false),
        (
            doc.root().unwrap(),
            "Names",
            "<</AlternatePresentations <<>>>>",
            false,
        ),
        (page.r, "PresSteps", "<<>>", false),
    ] {
        let old = doc.get_object(r).unwrap();
        let mut dict = old.dict().unwrap().clone();
        dict.insert(key, parse(value));
        let mut writer = IncrementalWriter::new(&doc).unwrap();
        writer.set_object(r, Object::Dict(dict));
        let mut out = Vec::new();
        writer.write_to(&mut out).unwrap();
        assert_verdict(&out, is_permitted, &format!("{key} {value}"));
    }
}

#[test]
fn the_pdfa_check_reads_the_graphics_of_each_nested_object() {
    let pdf = sample();
    let image = (format!("{IMAGE} /Interpolate true"), "0");
    let state = "/Resources <</ExtGState <</State <</TR /Identity>>>>>>";
    let draws_image = "/Resources <</XObject <</Image @0>>>>";
    let annotation = "<</Type /Annot /Subtype /Square /Rect [0 0 9 9] /F 4 /Contents (x) \
                      /AP <</N @1>>>>";
    let pattern = "/Pattern cs /Fill scn 0 0 9 9 re f";
    let font = "<</Type /Font /Subtype /Type3 /FontBBox [0 0 9 9] /FontMatrix [1 0 0 1 0 0] \
                /CharProcs <</a @1>> /FirstChar 97 /LastChar 97 /Widths [9] \
                /Encoding <</Differences [97 /a]>>";
    let shows_glyph = "BT /Glyphs 9 Tf (a) Tj ET";
    let glyph_state = font.replace("@1", "@0") + " " + state + ">>";
    let glyph_image = font.to_owned() + " " + draws_image + ">>";
    for (streams, resources, content, annotation) in [
        (
            vec![(format!("{FORM} {state}"), "/State gs")],
            "/XObject <</Form @0>>",
            "/Form Do",
            "",
        ),
        (
            vec![
                image.clone(),
                (format!("{FORM} {draws_image}"), "/Image Do"),
            ],
            "/XObject <</Form @1>>",
            "/Form Do",
            "",
        ),
        (
            vec![
                image.clone(),
                (format!("{FORM} {draws_image}"), "/Image Do"),
                (
                    format!("{FORM} /Resources <</XObject <</Inner @1>>>>"),
                    "/Inner Do",
                ),
            ],
            "/XObject <</Form @2>>",
            "/Form Do",
            "",
        ),
        (
            vec![(format!("{TILING} {state}"), "/State gs")],
            "/Pattern <</Fill @0>>",
            pattern,
            "",
        ),
        (
            vec![
                image.clone(),
                (format!("{TILING} {draws_image}"), "/Image Do"),
            ],
            "/Pattern <</Fill @1>>",
            pattern,
            "",
        ),
        (
            vec![image.clone(), (format!("{IMAGE} /SMask @0"), "0")],
            "/XObject <</Image @1>>",
            "/Image Do",
            "",
        ),
        (
            vec![image.clone(), (format!("{FORM} {state}"), "/State gs")],
            "",
            "",
            annotation,
        ),
        (
            vec![
                image.clone(),
                (format!("{FORM} {draws_image}"), "/Image Do"),
            ],
            "",
            "",
            annotation,
        ),
        (
            vec![(FORM.to_owned(), "/Bogus ri")],
            "/XObject <</Form @0>>",
            "/Form Do",
            "",
        ),
        (
            vec![(String::new(), "9 0 d0 /State gs")],
            &format!("/Font <</Glyphs {glyph_state}>>"),
            shows_glyph,
            "",
        ),
        (
            vec![image.clone(), (String::new(), "9 0 d0 /Image Do")],
            &format!("/Font <</Glyphs {glyph_image}>>"),
            shows_glyph,
            "",
        ),
    ] {
        let new = with_graphics(&pdf, &streams, resources, content, annotation);
        let report = check_pdf_compliance(&new, ComplianceStandard::PdfA2u);
        let failed = report
            .checks
            .iter()
            .find(|check| check.id == "pdfa.graphics");
        assert!(
            failed.is_some_and(|check| !check.passed),
            "{streams:?} {resources}\n{}",
            report.format_human()
        );
    }
}

/// Each result is the result of veraPDF 1.30.4 for the same metadata of an image.
#[test]
fn the_pdfa_check_reads_the_metadata_of_an_image() {
    let pdf = sample();
    let packet = |start: &str, property: &str| {
        format!(
            "{start}<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
             <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\
             {property}</rdf:Description></rdf:RDF>"
        )
    };
    let label = "<xmp:Label>x</xmp:Label>";
    for (packet, is_permitted) in [
        (packet("", label), true),
        (packet("", "<xmp:Bogus>x</xmp:Bogus>"), false),
        (packet("<!DOCTYPE x>", label), false),
        ("text".to_owned(), false),
    ] {
        let streams = [
            ("/Type /Metadata /Subtype /XML".to_owned(), &*packet),
            (format!("{IMAGE} /Metadata @0"), "0"),
        ];
        let new = with_graphics(&pdf, &streams, "/XObject <</Image @1>>", "/Image Do", "");
        assert_verdict(&new, is_permitted, &packet);
    }
}

/// veraPDF 1.30.4 gives the same result for the same objects.
#[test]
fn the_pdfa_check_reads_the_metadata_of_each_object() {
    let pdf = sample();
    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let rdf = "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"/>";
    let mut count = 0;
    for num in 1..doc.size() {
        let r = ObjRef::new(num, 0);
        let old = doc.get_object(r).unwrap();
        let Some(dict) = old.dict() else {
            continue;
        };
        let is_of_the_file = dict.has_name(b"Type", b"ObjStm") || dict.has_name(b"Type", b"XRef");
        if is_of_the_file || doc.root() == Some(r) {
            continue;
        }
        count += 1;
        for (packet, is_permitted) in [(rdf, true), ("<foo/>", false)] {
            let mut writer = IncrementalWriter::new(&doc).unwrap();
            let entries = parse("<</Type /Metadata /Subtype /XML>>");
            let entries = entries.as_dict().unwrap().clone();
            let metadata = writer.add_stream(entries, packet.into());
            let mut dict = dict.clone();
            dict.insert("Metadata", Object::Ref(metadata));
            match &old {
                Indirect::Stream(stream) => {
                    dict.remove(b"Filter");
                    dict.remove(b"DecodeParms");
                    writer.set_stream(r, dict, doc.decode_stream(stream).unwrap());
                }
                _ => writer.set_object(r, Object::Dict(dict)),
            }
            let mut out = Vec::new();
            writer.write_to(&mut out).unwrap();
            assert_verdict(&out, is_permitted, &format!("{num} {packet}"));
        }
    }
    assert!(count > 10, "{count}");

    let mut writer = IncrementalWriter::new(&doc).unwrap();
    let metadata = writer.add_stream(Default::default(), b"<foo/>".to_vec());
    writer.add_object(parse(&format!("[[<</Metadata {} 0 R>>]]", metadata.num)));
    let mut out = Vec::new();
    writer.write_to(&mut out).unwrap();
    assert_verdict(&out, false, "an object that no object names");
}

#[test]
fn the_pdfa_check_reports_too_many_large_objects_as_a_limit() {
    let pdf = sample();
    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let large = Object::Array(vec![Object::Null; 1 << 18]);
    for (count, is_permitted) in [(1, true), (10, false)] {
        let mut writer = IncrementalWriter::new(&doc).unwrap();
        for _ in 0..count {
            writer.add_object(large.clone());
        }
        let mut out = Vec::new();
        writer.write_to(&mut out).unwrap();
        let report = check_pdf_compliance(&out, ComplianceStandard::PdfA2u);
        let mut failed = report.checks.iter().filter(|check| !check.passed);
        assert_eq!(report.passed, is_permitted);
        assert!(failed.all(|check| check.id == "pdf.limits"));
    }
}

/// Each result is the result of veraPDF 1.30.4 for the same stream, except for a second
/// `/Crypt` filter and for a filter that is no name.
#[test]
fn the_pdfa_check_reads_each_filter_of_a_stream() {
    let pdf = sample();
    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let many = |count: usize, last: &str| {
        let filters = "/FlateDecode ".repeat(count);
        format!("/Filter [{filters}{last}]")
    };
    let crypt = |parms: &str| format!("/Filter /Crypt /DecodeParms {parms}");
    for (entries, is_permitted) in [
        (many(8, ""), true),
        (many(10, ""), true),
        (many(8, "/LZWDecode"), false),
        (many(9, "/LZWDecode"), false),
        (many(10, "/LZWDecode"), false),
        (many(300, "/LZWDecode"), false),
        (many(10, "/Own"), false),
        (many(9, "/Crypt"), false),
        (many(1, "(LZWDecode)"), false),
        ("/Filter [null null /LZWDecode]".into(), false),
        ("/Filter []".into(), true),
        ("/Filter null".into(), true),
        ("/Filter /Crypt".into(), true),
        (crypt("null"), true),
        (crypt("<</Name /Identity>>"), true),
        (crypt("[<</Name /Identity>>]"), true),
        (crypt("[null]"), true),
        (crypt("<</Name /StdCF>>"), false),
        (crypt("<</Name (Bad)>>"), false),
        (crypt("<</Name (Identity)>>"), false),
        (crypt("<</Name 1>>"), false),
        (crypt("<</Name null>>"), false),
        (crypt("<<>>"), false),
        (crypt("[<</Name (Bad)>>]"), false),
        (
            "/Filter [/Crypt /FlateDecode] /DecodeParms [<</Name /Identity>> null]".into(),
            true,
        ),
        (
            "/Filter [/FlateDecode /Crypt] /DecodeParms [null <</Name (Bad)>>]".into(),
            false,
        ),
    ] {
        let mut writer = IncrementalWriter::new(&doc).unwrap();
        let dict = parse(&format!("<<{entries}>>"));
        writer.add_stream(dict.as_dict().unwrap().clone(), b"x".to_vec());
        let mut out = Vec::new();
        writer.write_to(&mut out).unwrap();
        assert_verdict(&out, is_permitted, &entries);
    }
}

#[test]
fn the_pdfa_check_reports_too_many_filters_as_a_limit() {
    let pdf = sample();
    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut writer = IncrementalWriter::new(&doc).unwrap();
    let filters = Object::Array(vec![Object::Name("FlateDecode".into()); 60_000]);
    let filters = writer.add_object(filters);
    for _ in 0..2_000 {
        let dict = parse(&format!("<</Filter {} 0 R>>", filters.num));
        writer.add_stream(dict.as_dict().unwrap().clone(), b"x".to_vec());
    }
    let mut out = Vec::new();
    writer.write_to(&mut out).unwrap();
    let report = check_pdf_compliance(&out, ComplianceStandard::PdfA2u);
    let mut failed = report.checks.iter().filter(|check| !check.passed);
    assert!(failed.any(|check| check.id == "pdf.limits"));
}

const LONG_CHAIN: &str = "/RoleMap <</T1 /T2 /T2 /T3 /T3 /T4 /T4 /T5 /T5 /T6 /T6 /T7 /T7 /T8 \
    /T8 /T9 /T9 /T10 /T10 /P>>";
const LONG_CYCLE: &str = "/RoleMap <</T1 /T2 /T2 /T3 /T3 /T4 /T4 /T5 /T5 /T6 /T6 /T7 /T7 /T8 \
    /T8 /T9 /T9 /T10 /T10 /T3>>";

/// Each result is the result of veraPDF 1.30.4 for the same catalog and structure tree.
#[test]
fn the_pdfua_check_reads_the_language_and_the_structure_types() {
    let pdf = sample();
    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let root = doc.root().unwrap();
    let find = |key: &[u8], name: &[u8]| {
        let mut objects = (1..doc.size()).map(|num| ObjRef::new(num, 0));
        let found = objects.find(|r| {
            let object = doc.get_object(*r).unwrap();
            object.dict().is_some_and(|dict| dict.has_name(key, name))
        });
        found.unwrap()
    };
    let (tree, paragraph) = (find(b"Type", b"StructTreeRoot"), find(b"S", b"P"));
    let text = |entries| [(root, entries), (root, "")];
    let maps = |tag, entries| [(paragraph, tag), (tree, entries)];
    let mut wrong = Vec::new();
    for (changes, is_permitted) in [
        (text("/Lang (e)"), true),
        (text("/Lang (de-DE-1996)"), true),
        (text("/Lang ()"), false),
        (text("/Lang (12)"), false),
        (text("/Lang (en-)"), false),
        (text("/Lang (en_US)"), false),
        (text("/Lang ( en )"), false),
        (text("/Lang (abcdefghi)"), false),
        (text("/MarkInfo <</Marked true /Suspects true>>"), false),
        (maps("/S /BlockQuote", ""), true),
        (maps("/S /Own", ""), false),
        (maps("/S /Own", "/RoleMap <</Own /Other /Other /P>>"), true),
        (
            maps("/S /Own", "/RoleMap <</Own /Other /Other /Own>>"),
            false,
        ),
        (maps("/S /P", "/RoleMap <</Own /Other /Other /Own>>"), true),
        (maps("/S /P", "/RoleMap <</P /H1>>"), false),
        (maps("/S /P", "/RoleMap <</P /P>>"), false),
        (maps("/S /P", "/RoleMap <</P null>>"), true),
        (
            maps("/S /Own", "/RoleMap <</Own /Other /Other /P /P /Other>>"),
            false,
        ),
        (maps("/S /Own", "/RoleMap <</Own /P /P /H1>>"), false),
        (maps("/S /Own", "/RoleMap <</Own /Own>>"), false),
        (maps("/S /T1", LONG_CHAIN), true),
        (maps("/S /T1", LONG_CYCLE), false),
        (maps("/S /P /Lang (en)", ""), true),
        (maps("/S /P /Lang <FEFF0065006E>", ""), true),
        (maps("/S /P /Lang null", ""), true),
        (maps("/S /P /Lang (en_US)", ""), false),
        (maps("/S /P /Lang ()", ""), false),
        (maps("/S /P /Lang ( en)", ""), false),
        (maps("/S null", ""), false),
        (maps("/S @FIGURE", ""), false),
        (maps("/S (P)", ""), false),
    ] {
        let mut writer = IncrementalWriter::new(&doc).unwrap();
        let figure = writer.add_object(parse("/Figure"));
        let figure = format!("{} 0 R", figure.num);
        for (r, entries) in changes {
            let old = doc.get_object(r).unwrap();
            let mut dict = old.dict().unwrap().clone();
            let entries = parse(&format!("<<{}>>", entries.replace("@FIGURE", &figure)));
            for (key, value) in entries.as_dict().unwrap().iter() {
                dict.insert(key.clone(), value.clone());
            }
            if !entries.as_dict().unwrap().is_empty() {
                writer.set_object(r, Object::Dict(dict));
            }
        }
        let mut out = Vec::new();
        writer.write_to(&mut out).unwrap();
        let report = check_pdf_compliance(&out, ComplianceStandard::PdfUa1);
        if report.passed != is_permitted {
            wrong.push((changes, report.passed));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// ISO 14289-1, 7.1 forbids the entry. veraPDF 1.30.4 reads only the types that the
/// structure tree uses.
#[test]
fn the_pdfua_check_permits_no_role_map_entry_for_an_unused_standard_type() {
    let pdf = sample();
    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut writer = IncrementalWriter::new(&doc).unwrap();
    let catalog = doc.get_object(doc.root().unwrap()).unwrap();
    let tree = catalog.dict().unwrap().get_ref(b"StructTreeRoot").unwrap();
    let mut dict = doc.get_object(tree).unwrap().dict().unwrap().clone();
    let target = writer.add_object(parse("/P"));
    let entries = format!("<</Own {} 0 R /Warichu /P>>", target.num);
    dict.insert("RoleMap", parse(&entries));
    writer.set_object(tree, Object::Dict(dict));
    let mut out = Vec::new();
    writer.write_to(&mut out).unwrap();
    let text = check_pdf_compliance(&out, ComplianceStandard::PdfUa1).format_human();
    assert!(text.contains("FAIL") && text.contains("/Warichu"), "{text}");
}

/// Each result is the result of veraPDF 1.30.4 for the same content.
#[test]
fn the_pdfua_check_reads_the_language_of_marked_content() {
    const BAD: &str = "/Span <</Lang (en_US)>> BDC EMC";
    let pdf = sample();
    let form = |entries: &str| format!("{FORM} {entries}");
    let properties = "/Properties <</Own <</Lang (en_US)>> /Good <</Lang (en)>>>>";
    for (case, streams, resources, content, is_permitted) in [
        (
            "a language",
            vec![],
            "",
            "/Span <</Lang (en-US)>> BDC EMC",
            true,
        ),
        ("a wrong language", vec![], "", BAD, false),
        (
            "an empty language",
            vec![],
            "",
            "/Span <</Lang ()>> BDC EMC",
            false,
        ),
        ("a name", vec![], "", "/Span <</Lang /x_y>> BDC EMC", true),
        (
            "a dictionary in the property list",
            vec![],
            "",
            "/Span <</Own <</Lang (en_US)>>>> BDC EMC",
            true,
        ),
        ("a point", vec![], "", "/Span <</Lang (en_US)>> DP", true),
        (
            "a wrong named list",
            vec![],
            properties,
            "/Span /Own BDC EMC",
            false,
        ),
        (
            "a named list",
            vec![],
            properties,
            "/Span /Good BDC EMC",
            true,
        ),
        (
            "an artifact",
            vec![],
            "",
            "/Artifact <</Lang (en_US)>> BDC EMC",
            false,
        ),
        (
            "a form",
            vec![(form(""), BAD)],
            "/XObject <</Form @0>>",
            "/Form Do",
            false,
        ),
        (
            "a form that no page draws",
            vec![(form(""), BAD)],
            "/XObject <</Form @0>>",
            "",
            true,
        ),
        (
            "a form in a form",
            vec![
                (form(""), BAD),
                (form("/Resources <</XObject <</Inner @0>>>>"), "/Inner Do"),
            ],
            "/XObject <</Form @1>>",
            "/Form Do",
            false,
        ),
        (
            "a pattern",
            vec![(format!("{TILING} /Resources <<>>"), BAD)],
            "/Pattern <</Tiles @0>>",
            "/Pattern cs /Tiles scn 0 0 9 9 re f",
            false,
        ),
    ] {
        let new = with_graphics(&pdf, &streams, resources, content, "");
        let report = check_pdf_compliance(&new, ComplianceStandard::PdfUa1);
        assert_eq!(
            report.passed,
            is_permitted,
            "{case} {}",
            report.format_human()
        );
    }
}

/// Each result is the result of veraPDF 1.30.4 for the same appearance or glyph.
#[test]
fn the_pdfua_check_reads_the_language_in_each_appearance_and_glyph() {
    const BAD: &str = "/Span <</Lang (en_US)>> BDC EMC";
    const GOOD: &str = "/Span <</Lang (en-US)>> BDC EMC";
    const SHOWS: &str = "BT /Glyphs 9 Tf (a) Tj ET";
    let pdf = sample();
    let form = |entries: &str| format!("{FORM} {entries}");
    let annotation = |entries: &str| {
        format!("<</Type /Annot /Subtype /Popup /Rect [0 0 0 0] /F 4 /AP <<{entries}>>>>")
    };
    let font = |glyphs: &str| {
        format!(
            "<</Type /Font /Subtype /Type3 /FontBBox [0 0 9 9] /FontMatrix [1 0 0 1 0 0] \
             /FirstChar 97 /LastChar 97 /Widths [9] /Encoding <</Differences [97 /a]>> \
             /CharProcs <<{glyphs}>>>>"
        )
    };
    let glyphs = format!("/Font <</Glyphs {}>>", font("/a @0"));
    let with_glyphs = format!("/Resources <<{glyphs}>>");
    let named = "/Properties <</Own <</Lang (en_US)>>>>";
    let named_glyph =
        font("/a @0").replace("/FirstChar", &format!("/Resources <<{named}>> /FirstChar"));
    let good_list = named.replace("en_US", "en-US");
    let good_glyph = named_glyph.replace("en_US", "en-US");
    let glyph = |content| (String::new(), content);
    for (case, streams, resources, content, appearance, is_permitted) in [
        (
            "a good appearance",
            vec![(form(""), GOOD)],
            "",
            "",
            "/N @0",
            true,
        ),
        (
            "content with no tag",
            vec![(form(""), "0 0 1 1 re f")],
            "",
            "",
            "/N @0",
            true,
        ),
        (
            "a normal appearance",
            vec![(form(""), BAD)],
            "",
            "",
            "/N @0",
            false,
        ),
        (
            "a rollover appearance",
            vec![(form(""), BAD)],
            "",
            "",
            "/R @0",
            false,
        ),
        (
            "a down appearance",
            vec![(form(""), BAD)],
            "",
            "",
            "/D @0",
            false,
        ),
        ("another key", vec![(form(""), BAD)], "", "", "/X @0", true),
        (
            "a state",
            vec![(form(""), GOOD), (form(""), BAD)],
            "",
            "",
            "/N <</Off @0 /On @1>>",
            false,
        ),
        (
            "good states",
            vec![(form(""), GOOD)],
            "",
            "",
            "/N <</Off @0 /On @0>>",
            true,
        ),
        (
            "a form in an appearance",
            vec![
                (form(""), BAD),
                (form("/Resources <</XObject <</Inner @0>>>>"), "/Inner Do"),
            ],
            "",
            "",
            "/N @1",
            false,
        ),
        (
            "a named list of the page",
            vec![(form(""), "/Span /Own BDC EMC")],
            named,
            "",
            "/N @0",
            false,
        ),
        ("a glyph", vec![glyph(BAD)], &glyphs, SHOWS, "", false),
        ("a good glyph", vec![glyph(GOOD)], &glyphs, SHOWS, "", true),
        (
            "a font that shows no text",
            vec![glyph(BAD)],
            &glyphs,
            "",
            "",
            true,
        ),
        (
            "a glyph with a named list",
            vec![glyph("/Span /Own BDC EMC")],
            &format!("/Font <</Glyphs {named_glyph}>>"),
            SHOWS,
            "",
            false,
        ),
        (
            "a glyph that the text does not show",
            vec![glyph(BAD), glyph(GOOD)],
            &format!("/Font <</Glyphs {}>>", font("/a @1 /b @0")),
            SHOWS,
            "",
            false,
        ),
        (
            "a font of a graphics state",
            vec![glyph(BAD)],
            &format!("/ExtGState <</State <</Font [{} 9]>>>>", font("/a @0")),
            "/State gs BT (a) Tj ET",
            "",
            false,
        ),
        (
            "a glyph in a form",
            vec![glyph(BAD), (form(&with_glyphs), SHOWS)],
            "/XObject <</Form @1>>",
            "/Form Do",
            "",
            false,
        ),
        (
            "a glyph in a pattern",
            vec![glyph(BAD), (format!("{TILING} {with_glyphs}"), SHOWS)],
            "/Pattern <</Tiles @1>>",
            "/Pattern cs /Tiles scn 0 0 9 9 re f",
            "",
            false,
        ),
        (
            "a glyph in an appearance",
            vec![glyph(BAD), (form(&with_glyphs), SHOWS)],
            "",
            "",
            "/N @1",
            false,
        ),
        (
            "a glyph that a form with a wrong list draws first",
            vec![
                glyph("/Span /Own BDC EMC"),
                (
                    form(&format!("/Resources <</Font <</Glyphs {named_glyph}>>>>")),
                    SHOWS,
                ),
            ],
            &format!("/XObject <</Form @1>> /Font <</Glyphs {good_glyph}>>"),
            &format!("/Form Do {SHOWS}"),
            "",
            false,
        ),
        (
            "a glyph with a list of the page in a form with a good list",
            vec![
                glyph("/Span /Own BDC EMC"),
                (form(&format!("/Resources <<{good_list} {glyphs}>>")), SHOWS),
            ],
            &format!("/XObject <</Form @1>> {named}"),
            "/Form Do",
            "",
            false,
        ),
        (
            "a form with no list of the page in a form with a wrong list",
            vec![
                (form(""), "/Span /Own BDC EMC"),
                (
                    form(&format!("/Resources <</XObject <</Inner @0>> {named}>>")),
                    "/Inner Do",
                ),
            ],
            "/XObject <</Form @1>>",
            "/Form Do",
            "",
            true,
        ),
    ] {
        let annotation = match appearance {
            "" => String::new(),
            appearance => annotation(appearance),
        };
        let new = with_graphics(&pdf, &streams, resources, content, &annotation);
        let report = check_pdf_compliance(&new, ComplianceStandard::PdfUa1);
        let mut checks = report.checks.iter();
        let found = checks.find(|check| check.id == "pdfua.balanced_marked_content");
        let text = report.format_human();
        assert_eq!(found.unwrap().passed, is_permitted, "{case} {text}");
    }
}

#[test]
fn the_pdfua_check_ends_for_a_glyph_that_shows_itself() {
    let font = "<</Type /Font /Subtype /Type3 /CharProcs <</a @0>>>>";
    let resources = format!("/Font <</Glyphs {font}>>");
    let shows = "BT /Glyphs 9 Tf (a) Tj ET";
    let streams = [(String::new(), shows)];
    let new = with_graphics(&sample(), &streams, &resources, shows, "");
    let report = check_pdf_compliance(&new, ComplianceStandard::PdfUa1);
    let mut checks = report.checks.iter();
    let found = checks.find(|check| check.id == "pdfua.balanced_marked_content");
    assert!(found.unwrap().passed, "{}", report.format_human());
}

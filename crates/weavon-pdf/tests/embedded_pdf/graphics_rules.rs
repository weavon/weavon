use super::*;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, IncrementalWriter, Object, parse_object};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

const IMAGE: &str =
    "/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray";
const FORM: &str = "/Type /XObject /Subtype /Form /BBox [0 0 9 9]";
const TILING: &str = "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9";

fn parse(source: &str) -> Object {
    parse_object(source.as_bytes(), &CosLimits::default()).unwrap()
}

/// Adds `streams`, `resources` and `content` to the first page of `pdf`. `@0`
/// is the reference of the first stream.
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

/// Each result is the result of veraPDF for the same graphics state, except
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

/// Each result is the result of veraPDF for the same object.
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
    ] {
        let new = with_graphics(&pdf, &[], "", content, "");
        assert_verdict(&new, is_permitted, content);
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

/// Each result is the result of veraPDF for the same metadata of an image.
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

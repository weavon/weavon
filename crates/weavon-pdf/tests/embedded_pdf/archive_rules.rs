use super::graphics_rules::{FORM, assert_verdict, parse, sample, with_graphics};
use super::*;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, IncrementalWriter, Object, parse_object};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

fn with_objects(pdf: &[u8], add: impl FnOnce(&mut IncrementalWriter<'_, '_>)) -> Vec<u8> {
    let source = SliceSource(pdf);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut writer = IncrementalWriter::new(&doc).unwrap();
    add(&mut writer);
    let mut out = Vec::new();
    writer.write_to(&mut out).unwrap();
    out
}

fn failed_checks(pdf: &[u8]) -> Vec<String> {
    let report = check_pdf_compliance(pdf, ComplianceStandard::PdfA2u);
    let failed = report.checks.into_iter().filter(|check| !check.passed);
    failed.map(|check| check.id).collect()
}

/// Each result is the result of veraPDF 1.30.4 for the same annotation.
#[test]
fn the_pdfa_check_reads_the_appearance_of_each_annotation() {
    const LINK: &str = "/Subtype /Link /Rect [0 0 9 9]";
    const SQUARE: &str = "/Subtype /Square /Rect [0 0 9 9]";
    const POINT: &str = "/Subtype /Square /Rect [3 3 3 3]";
    const POPUP: &str = "/Subtype /Popup /Rect [0 0 9 9]";
    const TEXT: &str = "/Subtype /Widget /FT /Tx /Rect [0 0 9 9]";
    const BUTTON: &str = "/Subtype /Widget /FT /Btn /Rect [0 0 9 9]";
    let mut wrong = Vec::new();
    let mut fields = [0, 0];
    let pdf = with_objects(&sample(), |writer| {
        let button = writer.add_object(parse("<</FT /Btn>>")).num;
        let kid = writer.add_object(parse(&format!("<</Parent {button} 0 R>>")));
        fields = [button, kid.num];
    });
    let [button, kid] = fields.map(|field| format!("/Parent {field} 0 R"));
    let streams = [(FORM.to_owned(), "0 0 1 1 re f")];
    let mut check = |entries: &str, appearance: &str, is_permitted: bool| {
        let annotation = format!("<</Type /Annot /F 4 /Contents (x) {entries} {appearance}>>");
        let new = with_graphics(&pdf, &streams, "", "", &annotation);
        let failed = failed_checks(&new);
        if failed.is_empty() != is_permitted || failed.iter().any(|id| id != "pdfa.annotations") {
            wrong.push((annotation, failed));
        }
    };
    for entries in [LINK, SQUARE, POINT, POPUP, TEXT, BUTTON] {
        let is_button = entries == BUTTON;
        let needs_no_appearance = !matches!(entries, SQUARE | TEXT | BUTTON);
        for appearance in ["", "/AP null", "/AP /N", "/AP 9999 0 R", "/AP [@0]"] {
            check(entries, appearance, needs_no_appearance);
        }
        for (normal, is_stream, has_a_state) in [
            ("@0", true, false),
            ("<</On @0>>", false, true),
            ("<</On @0 /Off null>>", false, true),
            ("<</On @0 /Off /X>>", false, true),
            ("<<>>", false, false),
            ("<</On null>>", false, false),
            ("<</On /X>>", false, false),
            ("<</On <</X @0>>>>", false, false),
            ("9999 0 R", false, false),
            ("/On", false, false),
            ("[@0]", false, false),
            ("null", false, false),
        ] {
            let is_permitted = if is_button { has_a_state } else { is_stream };
            check(entries, &format!("/AP <</N {normal}>>"), is_permitted);
            check(
                entries,
                &format!("/AP <</N {normal} /D null>>"),
                is_permitted,
            );
            for other in ["/R @0", "/D @0", "/D 9999 0 R", "/D <</On @0>>", "/Own @0"] {
                check(entries, &format!("/AP <</N {normal} {other}>>"), false);
            }
        }
        for appearance in ["/AP <<>>", "/AP <</R @0>>", "/AP <</D @0>>"] {
            check(entries, appearance, false);
        }
    }
    for (field, is_button) in [
        ("", false),
        (&*button, true),
        (&kid, true),
        (&format!("/FT /Tx {button}"), false),
        (&format!("/FT null {button}"), true),
        (&format!("/FT (Btn) {button}"), false),
    ] {
        let widget = format!("/Subtype /Widget /Rect [0 0 9 9] {field}");
        check(&widget, "/AP <</N @0>>", !is_button);
        check(&widget, "/AP <</N <</On @0>>>>", is_button);
    }
    check(&format!("{LINK} /FT /Btn"), "/AP <</N @0>>", true);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Each result is the result of veraPDF 1.30.4 for the same annotation.
#[test]
fn the_pdfa_check_reads_the_type_of_each_annotation() {
    let pdf = sample();
    let streams = [(FORM.to_owned(), "0 0 1 1 re f")];
    let check = |subtype: &str, is_permitted| {
        let annotation =
            format!("<</Type /Annot /F 4 /Contents (x) /Rect [0 0 9 9] /AP <</N @0>> {subtype}>>");
        let new = with_graphics(&pdf, &streams, "", "", &annotation);
        assert_verdict(&new, is_permitted, subtype);
    };
    for subtype in "Text Link FreeText Line Square Circle Polygon PolyLine Highlight Underline \
                    Squiggly StrikeOut Stamp Caret Ink Popup FileAttachment Widget PrinterMark \
                    TrapNet Watermark Redact"
        .split_whitespace()
    {
        check(&format!("/Subtype /{subtype}"), true);
    }
    for subtype in "Sound Movie Screen 3D RichMedia Projection Own".split(' ') {
        check(&format!("/Subtype /{subtype}"), false);
    }
    for subtype in ["", "/Subtype (Link)", "/Subtype null"] {
        check(subtype, false);
    }
}

#[test]
fn the_pdfa_check_ends_for_a_field_that_is_its_own_parent() {
    let pdf = with_graphics(
        &sample(),
        &[(FORM.to_owned(), "0 0 1 1 re f")],
        "",
        "",
        "<</Type /Annot /Subtype /Widget /F 4 /Rect [0 0 9 9] /AP <</N @0>>>>",
    );
    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let page = doc.pages().unwrap().remove(0).materialized();
    let annotation = page.get(b"Annots").unwrap().as_array().unwrap()[0].clone();
    let Object::Ref(r) = annotation else {
        panic!("{annotation:?}");
    };
    let mut dict = doc.get_object(r).unwrap().dict().unwrap().clone();
    dict.insert("Parent", annotation);
    let new = with_objects(&pdf, |writer| writer.set_object(r, Object::Dict(dict)));
    assert!(!check_pdf_compliance(&new, ComplianceStandard::PdfA2u).passed);
}

/// Each result is the result of veraPDF 1.30.4 for the same objects.
#[test]
fn the_pdfa_check_reads_each_part_of_a_large_object() {
    let pdf = sample();
    let limits = CosLimits {
        max_entries: usize::MAX,
        ..CosLimits::default()
    };
    let parse = |source: &str| parse_object(source.as_bytes(), &limits).unwrap();
    let changed = |object: &str| {
        with_objects(&pdf, |writer| {
            let metadata = writer.add_stream(Default::default(), b"<foo/>".to_vec());
            writer.add_object(parse(
                &object.replace("@0", &format!("{} 0 R", metadata.num)),
            ));
        })
    };
    let none: [&str; 0] = [];
    let many = with_objects(&pdf, |writer| {
        let large = Object::Array(vec![Object::Null; 1 << 18]);
        for _ in 0..10 {
            writer.add_object(large.clone());
        }
    });
    assert_eq!(failed_checks(&many), none);

    let large = "null ".repeat((2 << 20) + 1);
    assert_eq!(failed_checks(&changed(&format!("[{large}]"))), none);
    assert_eq!(
        failed_checks(&changed(&format!("<</Own [{large}]>>"))),
        none
    );
    for object in [
        format!("[{large} <</Metadata @0>>]"),
        format!("[<</Metadata @0>> {large}]"),
        format!("<</Own [{large}] /Metadata @0>>"),
        format!("<</Own [{large} [<</Own <</Metadata @0>>>>]]>>"),
    ] {
        assert_eq!(failed_checks(&changed(&object)), ["pdfa.graphics"]);
    }

    let filtered = |filter: &str| {
        with_objects(&pdf, |writer| {
            let entries = parse(&format!("<</Own [{large}] /Filter {filter}>>"));
            writer.add_stream(entries.as_dict().unwrap().clone(), b"x".to_vec());
        })
    };
    assert_eq!(failed_checks(&filtered("/FlateDecode")), none);
    assert_eq!(failed_checks(&filtered("/LZWDecode")), ["pdfa.graphics"]);
}

#[test]
fn each_link_of_a_long_document_stays_a_link() {
    const LINKS: usize = 108_000;
    let blocks = (0..LINKS / 100).map(|paragraph| {
        let links = (0..100).flat_map(|index| {
            let number = paragraph * 100 + index;
            [
                link(&format!("https://example.com/{number}"), "x"),
                Inline::Space,
            ]
        });
        Block::Para(links.collect())
    });
    let pdf = render(&doc(&[("title", meta_text("Links"))], blocks.collect()));
    let file = inflate_streams(&pdf);
    let file = String::from_utf8_lossy(&file);
    let mut targets = file.split("/URI (https://example.com/").skip(1);
    for number in 0..LINKS {
        let target = targets.next().unwrap();
        assert!(target.starts_with(&format!("{number})")), "{number}");
    }
    assert!(targets.next().is_none());
    assert_eq!(file.matches("/Subtype /Link").count(), LINKS);
}

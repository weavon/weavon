use super::graphics_rules::{FORM, assert_verdict, parse, sample, with_graphics};
use super::*;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, IncrementalWriter, Indirect, ObjRef, Object, parse_object};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance, check_pdfa_2a};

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

/// Each result is the result of veraPDF 1.30.4 for the same annotation, except for
/// a string in the rectangle.
#[test]
fn only_an_annotation_with_an_empty_rectangle_needs_no_appearance() {
    let mut numbers = [0; 4];
    let pdf = with_objects(&sample(), |writer| {
        numbers = ["1", "5", "/a", "null"].map(|entry| writer.add_object(parse(entry)).num);
    });
    let mut wrong = Vec::new();
    let [one, five, name, null] = numbers.map(|number| format!("{number} 0 R"));
    for (rectangle, is_empty) in [
        ("[1 2 3 2]", false),
        ("[1 2 1 4]", false),
        ("[1 2 1]", false),
        ("[]", false),
        ("null", false),
        ("[/a /b /c /d]", false),
        ("[/a /a /a /a]", false),
        ("[null null null null]", false),
        ("[true true true true]", false),
        ("[null 2 null 2]", false),
        ("[1 /a 1 /a]", false),
        (&*format!("[{one} 2 {five} 2]"), false),
        (&format!("[{one} {one} {five} {five}]"), false),
        (&format!("[{name} {name} {name} {name}]"), false),
        ("[9999 0 R 9999 0 R 9999 0 R 9999 0 R]", false),
        ("[1 2 1 2 /a]", false),
        ("[1 2 1 2 null]", false),
        ("[1 2 1 2 true]", false),
        ("[1 2 1 2 []]", false),
        ("[1 2 1 2 <<>>]", false),
        ("[1 2 1 2 (3)]", false),
        ("[1 2 1 2 3 /a]", false),
        ("[1 2 1 2 /a 3]", false),
        (&format!("[1 2 1 2 {name}]"), false),
        (&format!("[1 2 1 2 {null}]"), false),
        ("[1 2 1 2 9999 0 R]", false),
        ("[1 2 1 2]", true),
        ("[1.0 2 1 2.0]", true),
        ("[1 2 1 2 3]", true),
        ("[1 2 1 2 3 4.5]", true),
        (&format!("[1 2 1 2 {five}]"), true),
        (&format!("[{one} 2 {one} 2]"), true),
        (&format!("[{one} 2 1 2]"), true),
    ] {
        for subtype in ["/Square", "/Circle", "/Widget /FT /Tx"] {
            let annotation =
                format!("<</Type /Annot /Subtype {subtype} /F 4 /Contents (x) /Rect {rectangle}>>");
            let new = with_graphics(&pdf, &[], "", "", &annotation);
            let failed = failed_checks(&new);
            if !failed.iter().eq((!is_empty).then_some("pdfa.annotations")) {
                wrong.push((annotation, failed));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_pdfa_check_limits_the_entries_that_it_reads_in_rectangles() {
    let mut rectangle = 0;
    let numbers = "3 ".repeat(1 << 16);
    let pdf = with_objects(&sample(), |writer| {
        rectangle = writer
            .add_object(parse(&format!("[1 2 1 2 {numbers}]")))
            .num;
    });
    let entries = "/Type /Annot /Subtype /Square /F 4 /Contents (x)";
    let annotation = format!("<<{entries} /Rect {rectangle} 0 R>>");
    let pdf = with_graphics(&pdf, &[], "", "", &annotation);
    assert_eq!(failed_checks(&pdf), [""; 0]);

    let source = SliceSource(pdf.as_slice());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let page = doc.pages().unwrap().remove(0);
    let mut dict = page.materialized();
    let annotation = dict.get(b"Annots").unwrap().as_array().unwrap()[0].clone();
    dict.insert("Annots", Object::Array(vec![annotation; 17]));
    let pdf = with_objects(&pdf, |writer| {
        writer.set_object(page.r, Object::Dict(dict));
    });
    assert!(failed_checks(&pdf).iter().any(|id| id == "pdf.limits"));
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
fn the_pdfa_check_reports_a_reference_after_the_last_kept_token() {
    const KEPT_TOKENS: usize = 1 << 17;
    let pdf = sample();
    let limits = CosLimits {
        max_entries: usize::MAX,
        ..CosLimits::default()
    };
    for (nulls, entry, failed) in [
        (KEPT_TOKENS - 3, "/Metadata @0", &["pdfa.graphics"][..]),
        (
            KEPT_TOKENS - 2,
            "/Metadata @0",
            &["pdfa.graphics", "pdf.limits"],
        ),
        (
            KEPT_TOKENS - 1,
            "/Metadata @0",
            &["pdfa.graphics", "pdf.limits"],
        ),
        (KEPT_TOKENS - 1, "/Filter /FlateDecode", &[]),
    ] {
        let new = with_objects(&pdf, |writer| {
            let metadata = writer.add_stream(Default::default(), b"<foo/>".to_vec());
            let entry = entry.replace("@0", &format!("{} 0 R", metadata.num));
            let parameters = "null ".repeat(nulls);
            let object = format!("<</DecodeParms [{parameters}] {entry}>>");
            writer.add_object(parse_object(object.as_bytes(), &limits).unwrap());
        });
        assert_eq!(failed_checks(&new), failed, "{nulls} {entry}");
    }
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

fn claims_level_a(pdf: &[u8]) -> Vec<u8> {
    let source = SliceSource(pdf);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let catalog = doc.get_object(doc.root().unwrap()).unwrap();
    let metadata = catalog.dict().unwrap().get_ref(b"Metadata").unwrap();
    let Indirect::Stream(stream) = doc.get_object(metadata).unwrap() else {
        panic!("no metadata");
    };
    let packet = String::from_utf8(doc.decode_stream(&stream).unwrap()).unwrap();
    let packet = packet.replace("<pdfaid:conformance>U<", "<pdfaid:conformance>A<");
    let mut dict = stream.dict.clone();
    dict.remove(b"Filter");
    with_objects(pdf, |writer| {
        writer.set_stream(metadata, dict, packet.into_bytes());
    })
}

fn failed_level_a_checks(pdf: &[u8]) -> Vec<String> {
    let failed = check_pdfa_2a(pdf).into_iter().filter(|check| !check.passed);
    failed.map(|check| check.id).collect()
}

/// Each result is the result of veraPDF 1.30.4 (`-f 2a`) for the same catalog and
/// structure tree. The tree has a second element, and its type is `/P`. In a tree
/// without a `/P` element, veraPDF also permits `/Own /P /P /Own2`.
#[test]
fn the_pdfa_2a_check_reads_the_structure_of_the_file() {
    let pdf = claims_level_a(&sample());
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
    let changed = |changes: &[(ObjRef, &str)]| {
        with_objects(&pdf, |writer| {
            let paragraph_type = writer.add_object(parse("/P")).num;
            for (r, entries) in changes {
                let mut dict = doc.get_object(*r).unwrap().dict().unwrap().clone();
                let entries = entries.replace("@P", &format!("{paragraph_type} 0 R"));
                for (key, value) in parse(&format!("<<{entries}>>")).as_dict().unwrap().iter() {
                    dict.insert(key.clone(), value.clone());
                }
                writer.set_object(*r, Object::Dict(dict));
            }
        })
    };
    let mut wrong = Vec::new();
    let mut check = |changes: &[(ObjRef, &str)], failed_check: Option<&str>| {
        let failed = failed_level_a_checks(&changed(changes));
        if !failed.iter().map(String::as_str).eq(failed_check) {
            wrong.push(format!("{changes:?} {failed:?}"));
        }
    };

    check(&[], None);
    let mark = Some("pdfa.mark_info");
    for (value, failed_check) in [
        ("null", mark),
        ("<<>>", mark),
        ("<</Marked false>>", mark),
        ("<</Marked /true>>", mark),
        ("<</Marked true /Suspects true>>", None),
    ] {
        check(&[(root, &format!("/MarkInfo {value}"))], failed_check);
    }
    for value in ["null", "9999 0 R", "[]", "3"] {
        let entries = format!("/StructTreeRoot {value}");
        check(&[(root, &entries)], Some("pdfa.struct_tree_root"));
    }
    check(&[(root, "/StructTreeRoot <</Type /StructTreeRoot>>")], None);
    check(&[(root, "/ViewerPreferences null")], None);

    let languages = [
        ("null", true),
        ("()", true),
        ("<FEFF>", true),
        ("/en_US", true),
        ("(en)", true),
        ("(en-US)", true),
        ("(x-a)", true),
        ("(e)", true),
        ("(i-klingon)", true),
        ("(de-DE-1996)", true),
        ("(en-)", false),
        ("(12)", false),
        ("(en_US)", false),
        ("(abcdefghi)", false),
        ("(EN-us-toolongxx)", false),
        ("( en )", false),
        ("( )", false),
        ("(not a lang)", false),
    ];
    for (lang, is_permitted) in languages {
        let entries = format!("/Lang {lang}");
        let failed = |id| (!is_permitted).then_some(id);
        check(&[(root, &entries)], failed("pdfa.lang"));
        check(&[(paragraph, &entries)], failed("pdfa.struct_tree_root"));
    }

    for (tag, map, is_permitted) in [
        ("/THead", "", true),
        ("/Annot", "", true),
        ("/Private", "", true),
        ("/NonStruct", "", true),
        ("/WP", "", true),
        ("@P", "", true),
        ("/H6", "", true),
        ("/Figure", "", true),
        ("/Artifact", "", false),
        ("/Title", "", false),
        ("/Strong", "", false),
        ("/Em", "", false),
        ("/Sub", "", false),
        ("/FENote", "", false),
        ("/Aside", "", false),
        ("/DocumentFragment", "", false),
        ("/H7", "", false),
        ("/Hn", "", false),
        ("null", "", false),
        ("(P)", "", false),
        ("/P", "/P /H1", true),
        ("/P", "/P /P", true),
        ("/P", "/Warichu /P", true),
        ("/P", "/X /Y /Y /X", true),
        ("/P", "/X /Y", true),
        ("/P", "/P /Own", false),
        ("/P", "/P /Own /Own /P", false),
        ("/Own", "", false),
        ("/Own", "/Own /P", true),
        ("/Own", "/Own @P", true),
        ("/Own", "/Own /B2 /B2 /P", true),
        ("/Own", "/Own /B2 /B2 /Own", false),
        ("/Own", "/Own /Own", false),
        ("/Own", "/Own (P)", false),
        ("/Own", "/Own /Em", false),
        ("/Own", "/Own /P /P /H1", true),
        ("/Own", "/Own /P /P null", true),
        ("/Own", "/Own /P /P (H1)", true),
        ("/Own", "/Own /P /P /Own", false),
        ("/Own", "/Own /P /P /Own2", false),
        ("/Own", "/Own /P /P /Own2 /Own2 /H1", true),
        ("/P", "/P /Own /Own /H1", true),
        ("/P", "/P /Own /Own /B2 /B2 /H1", true),
        ("/P", "/P /Own /Own /H1 /H1 /P", true),
        ("/P", "/P /H1 /H1 /P", true),
        ("/P", "/P /Own /Own /B2 /B2 /P", false),
        ("/P", "/P /Own /Own /B2 /B2 /Own", false),
        ("/P", "/P /Own /Own /H1 /H1 /B2", true),
    ] {
        let changes = [
            (paragraph, &*format!("/S {tag}")),
            (tree, &*format!("/RoleMap <<{map}>>")),
        ];
        let failed_check = (!is_permitted).then_some("pdfa.struct_tree_root");
        check(&changes, failed_check);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    for (map, is_permitted) in [
        ("/Own /H1", true),
        ("/P /H1", false),
        ("/P /Own /Own /H1", false),
    ] {
        let new = changed(&[(tree, &format!("/RoleMap <<{map}>>"))]);
        let report = check_pdf_compliance(&new, ComplianceStandard::PdfUa1);
        assert_eq!(report.passed, is_permitted, "{map}");
    }
}

const SHOWS: &str = "BT /Own 9 Tf (a) Tj ET";

const TYPE_3: &str = "/Type /Font /Subtype /Type3 /FontBBox [0 0 9 9] /FontMatrix [1 0 0 1 0 0] \
    /FirstChar 97 /LastChar 98 /Widths [9 9] /Resources <<>> \
    /Encoding <</Differences [97 /a /b]>> /CharProcs <</a @0 /b @0>>";

fn unicode_map(code: &str) -> String {
    format!(
        "begincmap 1 begincodespacerange <00> <FF> endcodespacerange \
         2 beginbfchar <61> <{code}> <62> <0062> endbfchar endcmap"
    )
}

fn with_text(pdf: &[u8], utf16_of_a: &str, form: &str, content: &str) -> Vec<u8> {
    let map = unicode_map(utf16_of_a);
    let fonts = format!("/Font <</Own <<{TYPE_3} /ToUnicode @1>>>>");
    let streams = [
        (String::new(), "9 0 d0 0 0 1 1 re f"),
        (String::new(), &*map),
        (format!("{FORM} /Resources <<{fonts}>>"), form),
    ];
    let resources = format!(
        "{fonts} /XObject <</Form @2>> /Properties <</Good <</ActualText (x)>> /Bad <<>>>>"
    );
    with_graphics(pdf, &streams, &resources, content, "")
}

/// Each result is the result of veraPDF 1.30.4 for the same content.
#[test]
fn an_inline_property_list_has_no_indirect_reference() {
    let mut numbers = [0; 2];
    let pdf = with_objects(&claims_level_a(&sample()), |writer| {
        numbers = ["(x)", "(en_US)"].map(|text| writer.add_object(parse(text)).num);
    });
    let [text, language] = numbers;
    let new = with_text(
        &pdf,
        "E000",
        "",
        &format!("/Span <</ActualText {text} 0 R>> BDC {SHOWS} EMC"),
    );
    assert_eq!(failed_level_a_checks(&new), ["pdfa.marked_content"]);

    let list = format!("<</Lang {language} 0 R>>");
    for (content, is_permitted) in [
        (format!("/Span {list} BDC EMC"), true),
        ("/Span /List BDC EMC".to_owned(), false),
    ] {
        let resources = format!("/Properties <</List {list}>>");
        let new = with_graphics(&pdf, &[], &resources, &content, "");
        let level_a = failed_level_a_checks(&new);
        assert_eq!(level_a.is_empty(), is_permitted, "{level_a:?}");
        let report = check_pdf_compliance(&new, ComplianceStandard::PdfUa1);
        assert_eq!(report.passed, is_permitted, "{}", report.format_human());
    }
}

#[test]
fn the_pdfa_2a_check_reads_a_form_again_only_for_text_in_an_inherited_font() {
    const FONTS: usize = 80;
    let pdf = claims_level_a(&sample());
    let [plain, private] = ["0061", "E000"].map(unicode_map);
    let long = "0 ".repeat(1 << 19);
    let check = |form: &str, content: &str, expected: &[&str]| {
        let entries = format!("{FORM} /Resources <<>>");
        let streams = [
            (String::new(), "9 0 d0 0 0 1 1 re f"),
            (String::new(), &*private),
            (String::new(), &*plain),
            (entries, form),
            (
                format!("{FORM} /Resources <</XObject <</Form @3>>>>"),
                "/Form Do",
            ),
        ];
        let fonts = (0..FONTS).map(|index| format!("/T{index} <<{TYPE_3} /ToUnicode @1>>"));
        let resources = format!(
            "/Font <</Plain <<{TYPE_3} /ToUnicode @2>> {}>> /XObject <</Form @3 /Outer @4>>",
            fonts.collect::<String>()
        );
        let new = with_graphics(&pdf, &streams, &resources, content, "");
        let failed = failed_level_a_checks(&new);
        assert_eq!(failed, expected, "{form:.40} {content:.40}");
    };
    let each_font = |form: &str| {
        let uses = (0..FONTS).map(|index| format!("BT /T{index} 9 Tf ET /{form} Do "));
        uses.collect::<String>()
    };
    check(&long, &each_font("Form"), &[]);
    check(&long, &each_font("Outer"), &[]);
    let shows_safe_text = format!("{long} BT (b) Tj ET");
    check(&shows_safe_text, &each_font("Form"), &["pdf.limits"]);
    check("BT (b) Tj ET", &each_font("Outer"), &[]);
    for form in ["Form", "Outer"] {
        let content = format!("/{form} Do BT /Plain 9 Tf ET /{form} Do BT /T0 9 Tf ET /{form} Do");
        check("BT (a) Tj ET", &content, &["pdfa.marked_content"]);
        check(
            "q BT (b) Tj ET Q BT (a) Tj ET",
            &content,
            &["pdfa.marked_content"],
        );
    }
}

/// Each result is the result of veraPDF 1.30.4 (`-f 2a`) for the same content, except
/// for a form that inherits two fonts. There veraPDF reads only the first one.
#[test]
fn the_pdfa_2a_check_reads_the_content_of_the_file() {
    const INHERITS: &str = "BT (a) Tj ET";
    let pdf = claims_level_a(&sample());
    let replaced = |text: &str| format!("/Span <</ActualText {text}>> BDC {SHOWS} EMC");
    let failed = ["pdfa.marked_content"];
    let none: [&str; 0] = [];
    let check = |code: &str, form: &str, content: &str, is_permitted: bool| {
        let new = with_text(&pdf, code, form, content);
        let expected = if is_permitted { &none[..] } else { &failed };
        assert_eq!(
            failed_level_a_checks(&new),
            expected,
            "{code} {form} {content}"
        );
    };
    for (content, is_permitted) in [
        ("0 0 1 1 re f", true),
        ("EMC", true),
        ("/Artifact BMC", true),
        ("/Span <</Lang (en)>> BDC EMC", true),
        ("/Span <</Lang ()>> BDC EMC", true),
        ("/Span <</Lang (en_US)>> BDC EMC", false),
        ("BT /Own 9 Tf (b) Tj ET", true),
        (SHOWS, false),
        ("BT /Own 9 Tf [(b) -20 (a)] TJ ET", false),
        ("BT /Own 9 Tf (a) ' ET", false),
        ("BT 3 Tr /Own 9 Tf (a) Tj ET", false),
        ("BT /Own 9 Tf ET q Q BT (a) Tj ET", false),
        (&format!("/Artifact BMC {SHOWS} EMC"), false),
        (&replaced("(x)"), true),
        (&replaced("()"), true),
        (&replaced("null"), false),
        (&replaced("/x"), false),
        (&format!("{} {SHOWS}", replaced("(x)")), false),
        (&format!("/Span <</Alt (x)>> BDC {SHOWS} EMC"), false),
        (&format!("/Span /Good BDC {SHOWS} EMC"), true),
        (&format!("/Span /Bad BDC {SHOWS} EMC"), false),
        (
            &format!("/Span /Good BDC /Span <</Lang (en)>> BDC {SHOWS} EMC EMC"),
            true,
        ),
    ] {
        check("E000", "", content, is_permitted);
    }
    for (code, is_permitted) in [
        ("0061", true),
        ("D7FF", true),
        ("F900", true),
        ("F8FF", false),
        ("DBFFDFFD", false),
        ("0061E000", false),
        ("DB80DC00", false),
        ("DBBFDFFD", false),
        ("DBBFDFFE", true),
        ("DBBFDFFF", true),
        ("DBC0DC00", false),
        ("DBFFDFFE", true),
        ("DBFFDFFF", true),
    ] {
        check(code, "", SHOWS, is_permitted);
    }
    for (form, content, is_permitted) in [
        (SHOWS, "/Form Do", false),
        (&*replaced("(x)"), "/Form Do", true),
        (SHOWS, "/Span /Good BDC /Form Do EMC", false),
        (INHERITS, "/Form Do BT /Own 9 Tf ET /Form Do", false),
    ] {
        check("E000", form, content, is_permitted);
    }
}

#[test]
fn the_pdfa_2a_check_has_each_rule_of_pdfa_2u() {
    let pdf = sample();
    assert_eq!(failed_level_a_checks(&pdf), ["pdfa.xmp_metadata"]);
    let pdf = claims_level_a(&pdf);
    let checks = check_pdfa_2a(&pdf);
    assert!(
        checks
            .iter()
            .all(|check| check.passed && check.standard == "pdfa-2a")
    );
    let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfA2u);
    for check in &report.checks {
        assert!(
            checks.iter().any(|other| other.id == check.id),
            "{}",
            check.id
        );
    }
    assert!(!check_pdfa_2a(b"no file").iter().all(|check| check.passed));
}

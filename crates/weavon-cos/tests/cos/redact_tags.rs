use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, Dict, ObjRef, Rect, RedactOptions, RedactTarget};

use crate::common::{Pdf, no_repair, zlib};
use crate::redact::{
    SECRET, lowercase_count, one_page, page_content, redacted, report, secret_target, text_target,
};

const HELVETICA: &str =
    "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding>>";

fn region(x0: f64, y0: f64, x1: f64, y1: f64) -> RedactTarget {
    RedactTarget::Region {
        page: 1,
        rect: Rect::new(x0, y0, x1, y1).unwrap(),
    }
}

fn tagged_page() -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        "<</Type /Catalog /Pages 2 0 R /StructTreeRoot 30 0 R /MarkInfo <</Marked true>>>>",
    )
    .object(
        2,
        "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
    )
    .object(
        3,
        "<</Type /Page /Parent 2 0 R /Contents 4 0 R /StructParents 0 \
         /Resources <</Font <</F1 9 0 R>> /XObject <</Im1 10 0 R>>>>>>",
    )
    .stream(
        4,
        "",
        b"/Formula <</MCID 0>> BDC BT /F1 12 Tf 72 700 Td (E = mc) Tj ET EMC\n\
          /Drawing <</MCID 1>> BDC q 1 0 0 rg 72 600 50 50 re f Q EMC\n\
          /Figure <</MCID 2>> BDC q 50 0 0 50 72 500 cm /Im1 Do Q EMC\n\
          /Figure <</MCID 3>> BDC q 50 0 0 50 72 100 cm /Im1 Do Q EMC\n\
          /P <</MCID 4>> BDC BT /F1 12 Tf 72 680 Td (Shown text) Tj ET EMC\n",
    )
    .object(9, HELVETICA)
    .stream(
        10,
        "/Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceGray \
         /BitsPerComponent 8",
        b"\x00\xFF",
    )
    .object(
        30,
        "<</Type /StructTreeRoot /K [31 0 R] /ParentTree 32 0 R /ParentTreeNextKey 1 \
         /RoleMap <</Drawing /Sketch /Sketch /Figure>>>>",
    )
    .object(
        31,
        "<</Type /StructElem /S /Document /P 30 0 R \
         /K [33 0 R 34 0 R 35 0 R 36 0 R 37 0 R]>>",
    )
    .object(32, "<</Nums [0 [33 0 R 34 0 R 35 0 R 36 0 R 37 0 R]]>>");
    let elements = [
        ("Formula", "/Alt (Formula of John Smith)"),
        ("Drawing", "/Alt (Drawing of John Smith)"),
        ("Figure", "/ActualText (Photo of John Smith)"),
        ("Figure", "/Alt (A tree)"),
        ("P", "/Alt (Text of John Smith)"),
    ];
    for (mcid, (tag, text)) in (0..).zip(elements) {
        pdf.object(
            33 + mcid,
            &format!("<</Type /StructElem /S /{tag} /P 31 0 R /Pg 3 0 R /K {mcid} {text}>>"),
        );
    }
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn elements(bytes: &[u8]) -> Vec<Dict> {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let follow = |dict: &Dict, key: &[u8]| doc.resolve(dict.get(key).unwrap()).unwrap();
    let catalog = doc.get_object(doc.root().unwrap()).unwrap();
    let tree = follow(catalog.dict().unwrap(), b"StructTreeRoot");
    let top = follow(tree.dict().unwrap(), b"K");
    let document = doc
        .resolve(&top.as_object().unwrap().as_array().unwrap()[0])
        .unwrap();
    let kids = follow(document.dict().unwrap(), b"K");
    kids.as_object()
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|kid| doc.resolve(kid).unwrap().dict().unwrap().clone())
        .collect()
}

pub(crate) fn text_of(element: &Dict, key: &[u8]) -> Option<String> {
    let text = element.get(key)?.as_string()?;
    Some(String::from_utf8_lossy(&text.bytes).into_owned())
}

pub(crate) fn untagged_paint(content: &[u8]) -> Vec<String> {
    let mut depth = 0;
    let mut found = Vec::new();
    for word in String::from_utf8_lossy(content).split_ascii_whitespace() {
        match word {
            "BDC" | "BMC" => depth += 1,
            "EMC" => depth -= 1,
            "f" | "Tj" | "TJ" | "Do" | "S" if depth == 0 => found.push(word.to_owned()),
            _ => {}
        }
    }
    found
}

#[test]
fn the_box_and_the_label_of_a_redaction_are_an_artifact() {
    let mut labelled = RedactOptions::default();
    labelled.label = Some("REDACTED".into());
    for (targets, options) in [
        (vec![region(60.0, 590.0, 200.0, 720.0)], &labelled),
        (vec![text_target("Shown")], &RedactOptions::default()),
    ] {
        let (out, _) = redacted(&tagged_page(), &targets, options);
        let source = SliceSource(out.as_slice());
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let content = page_content(&doc);
        assert!(content.windows(3).any(|part| part == b"re\n"), "no box");
        assert_eq!(untagged_paint(&content), [""; 0], "{targets:?}");
    }
}

#[test]
fn a_redacted_formula_or_figure_keeps_a_neutral_description() {
    let (out, _) = redacted(
        &tagged_page(),
        &[region(60.0, 490.0, 200.0, 720.0)],
        &RedactOptions::default(),
    );
    assert_eq!(lowercase_count(&out, "john smith"), 0);
    let found = report(&out, &[SECRET]);
    assert!(found.clean, "{found:?}");
    let elements = elements(&out);
    let alts: Vec<Option<String>> = elements.iter().map(|e| text_of(e, b"Alt")).collect();
    let redacted = Some("Redacted".to_owned());
    assert_eq!(
        alts,
        [
            redacted.clone(),
            redacted.clone(),
            redacted,
            Some("A tree".into()),
            None
        ]
    );
    assert!(elements.iter().all(|e| e.get(b"ActualText").is_none()));
}

#[test]
fn a_term_in_a_description_only_leaves_the_description() {
    let (out, _) = redacted(
        &tagged_page(),
        &[secret_target()],
        &RedactOptions::default(),
    );
    let alts: Vec<Option<String>> = elements(&out).iter().map(|e| text_of(e, b"Alt")).collect();
    assert_eq!(alts[0].as_deref(), Some("Formula of "));
    assert_eq!(alts[3].as_deref(), Some("A tree"));

    let targets = ["A tree", "Text of John Smith"].map(text_target);
    let (out, _) = redacted(&tagged_page(), &targets, &RedactOptions::default());
    let alts: Vec<Option<String>> = elements(&out).iter().map(|e| text_of(e, b"Alt")).collect();
    assert_eq!(alts[0].as_deref(), Some("Formula of John Smith"));
    assert_eq!(alts[3].as_deref(), Some("Redacted"));
    assert_eq!(alts[4], None, "a paragraph needs no description");
}

fn shown_content(bytes: &[u8]) -> String {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    String::from_utf8(page_content(&doc)).unwrap()
}

const SHOWN: &str = "BT /F1 12 Tf 72 700 Td (Shown words) Tj ET\n";

#[test]
fn a_property_list_outside_a_closed_sequence_loses_the_term() {
    for content in [
        format!("/Span <</ActualText (John Smith)>> DP {SHOWN}"),
        format!("{SHOWN}/Span <</ActualText (John Smith)>> BDC"),
        format!("/Span <</ActualText (John Smith)>> BDC {SHOWN}"),
        format!("/Artifact <</Contents (John Smith)>> BDC {SHOWN}EMC"),
        format!("/P <</MCID 0 /Notes [<</A (John Smith)>>]>> BDC {SHOWN}EMC"),
        format!("(John Smith) MP {SHOWN}"),
    ] {
        let form = format!(
            "<</Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources \
             <</Font <</F1 {HELVETICA}>>>>",
        );
        let mut pdf = Pdf::new();
        pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
            .object(2, "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>")
            .object(
                3,
                "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</XObject <</Fm1 5 0 R>>>>>>",
            )
            .stream(4, "", b"/Fm1 Do")
            .stream(5, form.trim_start_matches("<<"), content.as_bytes());
        pdf.xref_table("/Root 1 0 R");
        for base in [one_page(content.as_bytes()), pdf.bytes] {
            let (out, _) = redacted(&base, &[secret_target()], &RedactOptions::default());
            let found = report(&out, &[SECRET]);
            assert!(found.clean, "{content} {found:?}");
        }
    }
}

#[test]
fn a_region_removes_the_replacement_text_of_a_sequence_that_does_not_end() {
    let content = format!("/Span <</ActualText (Other words)>> BDC {SHOWN}");
    let target = region(60.0, 690.0, 300.0, 720.0);
    let (out, _) = redacted(
        &one_page(content.as_bytes()),
        &[target],
        &RedactOptions::default(),
    );
    let content = shown_content(&out);
    assert!(!content.contains("ActualText"), "{content}");
}

#[test]
fn a_property_list_that_loses_a_term_keeps_its_other_entries() {
    let content = format!("/P <</MCID 0 /Notes [<</A (To John Smith)>>]>> BDC {SHOWN}EMC");
    let (out, _) = redacted(
        &one_page(content.as_bytes()),
        &[secret_target()],
        &RedactOptions::default(),
    );
    let content = shown_content(&out);
    assert!(content.contains("/MCID 0"), "{content}");
    assert!(content.contains("(To )"), "{content}");
}

fn program(outline: &[u8], names: &[u8]) -> Vec<u8> {
    let head = [0u8; 54];
    let tables: [(&[u8; 4], &[u8]); 3] = [(b"glyf", outline), (b"head", &head), (b"name", names)];
    let mut out = vec![0, 1, 0, 0, 0, 3, 0, 32, 0, 1, 0, 16];
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in tables {
        out.extend(tag);
        out.extend(checksum(data).to_be_bytes());
        out.extend((at as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4)
        .map(|chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            u32::from_be_bytes(word)
        })
        .fold(0, u32::wrapping_add)
}

fn table<'d>(program: &'d [u8], tag: &[u8]) -> &'d [u8] {
    let word = |at: usize| u32::from_be_bytes(program[at..at + 4].try_into().unwrap());
    let entry = (0..usize::from(program[5]))
        .map(|index| 12 + 16 * index)
        .find(|&at| &program[at..at + 4] == tag)
        .unwrap();
    let (start, len) = (word(entry + 8) as usize, word(entry + 12) as usize);
    let data = &program[start..start + len];
    if tag != b"head" {
        assert_eq!(word(entry + 4), checksum(data), "checksum of {tag:?}");
    }
    data
}

fn name_table(platform: u8, text: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 0, 0, 1, 0, 18];
    out.extend([0, platform, 0, 1, 0, 0, 0, 13]);
    out.extend((text.len() as u16).to_be_bytes());
    out.extend([0, 0]);
    out.extend(text);
    out
}

fn with_program(program: &[u8]) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, "<</Type /Catalog /Pages 2 0 R>>")
        .object(
            2,
            "<</Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792]>>",
        )
        .object(
            3,
            "<</Type /Page /Parent 2 0 R /Contents 4 0 R /Resources <</Font <</F1 5 0 R>>>>>>",
        )
        .stream(4, "", b"BT /F1 12 Tf 72 700 Td (Shown text) Tj ET")
        .object(
            5,
            "<</Type /Font /Subtype /TrueType /BaseFont /ABCDEF+Sans /FirstChar 32 \
             /LastChar 32 /Widths [600] /Encoding /WinAnsiEncoding /FontDescriptor 6 0 R>>",
        )
        .object(
            6,
            "<</Type /FontDescriptor /FontName /ABCDEF+Sans /Flags 32 /FontBBox [0 0 1000 1000] \
             /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 700 /StemV 80 /FontFile2 7 0 R>>",
        )
        .stream(
            7,
            &format!("/Filter /FlateDecode /Length1 {}", program.len()),
            &zlib(program),
        );
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes
}

fn program_of(bytes: &[u8]) -> (Vec<u8>, i64) {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let size = doc.trailer().get_int(b"Size").unwrap() as u32;
    let r = (1..size)
        .filter_map(|num| doc.get_object(ObjRef::new(num, 0)).ok())
        .find_map(|found| found.dict()?.get_ref(b"FontFile2"))
        .unwrap();
    let found = doc.get_object(r).unwrap();
    let stream = found.as_stream().unwrap();
    let len = stream.dict.get_int(b"Length1").unwrap();
    (doc.decode_stream(stream).unwrap(), len)
}

#[test]
fn a_term_in_the_name_table_of_a_font_empties_the_table_and_keeps_the_glyphs() {
    let license = "Licensed under the Apache License";
    let wide: Vec<u8> = license.encode_utf16().flat_map(u16::to_be_bytes).collect();
    for names in [name_table(1, license.as_bytes()), name_table(3, &wide)] {
        let before = program(b"outline data", &names);
        let base = with_program(&before);
        let (out, stats) = redacted(&base, &[text_target("the")], &RedactOptions::default());
        assert_eq!((stats.streams, stats.unchecked), (1, 0), "{stats:?}");
        let found = report(&out, &["the"]);
        assert!(found.clean && found.unchecked.is_empty(), "{found:?}");
        let (after, length) = program_of(&out);
        assert_eq!(length, after.len() as i64);
        assert_eq!(table(&after, b"glyf"), b"outline data");
        let names = table(&after, b"name");
        assert_eq!(&names[..6], [0, 0, 0, 0, 0, 6], "the table has no record");
        assert!(names[6..].iter().all(|&byte| byte == 0));
        assert_eq!(checksum(&after), 0xB1B0_AFBA, "checksum of the file");

        let (out, stats) = redacted(&base, &[text_target("Shown")], &RedactOptions::default());
        assert_eq!((stats.streams, stats.unchecked), (0, 0), "{stats:?}");
        assert_eq!(program_of(&out).0, before, "the font program changed");
    }
}

#[test]
fn a_term_in_the_table_directory_of_a_font_is_no_text() {
    let before = program(&[b't'; 116], &name_table(1, b"Sans"));
    assert!(before.windows(5).any(|part| part == b"thead"));
    let base = with_program(&before);
    for term in ["the", "head", "name"] {
        let (out, stats) = redacted(&base, &[text_target(term)], &RedactOptions::default());
        assert_eq!((stats.streams, stats.unchecked), (0, 0), "{term} {stats:?}");
        assert_eq!(program_of(&out).0, before, "the font program changed");
        assert!(report(&out, &[term]).unchecked.is_empty());
    }
    let (out, _) = redacted(&base, &[text_target("the")], &RedactOptions::default());
    let found = report(&out, &["the"]);
    assert!(found.clean, "{found:?}");
}

#[test]
fn a_table_tag_that_is_not_of_the_format_is_text() {
    let mut odd = program(b"outline data", &name_table(1, b"Sans"));
    odd[12..16].copy_from_slice(b"John");
    let base = with_program(&odd);
    let (out, stats) = redacted(&base, &[text_target("John")], &RedactOptions::default());
    assert_eq!(stats.unchecked, 1, "{stats:?}");
    assert!(!report(&out, &["John"]).clean);
}

#[test]
fn a_term_in_the_outlines_of_a_font_stays_unchecked() {
    let base = with_program(&program(b"the outlines", &name_table(1, b"the name")));
    let (out, stats) = redacted(&base, &[text_target("the")], &RedactOptions::default());
    assert_eq!(stats.unchecked, 1, "{stats:?}");
    assert!(!report(&out, &["the"]).clean);
}

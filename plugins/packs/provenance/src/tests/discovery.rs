use weavon_plugin_sdk::Failure;

use super::fixtures::{DAT, DAT_1252, EDRM, OPT};
use super::{convert, fact, findings};
use crate::discovery::bates::{Bates, Break, Range, breaks};
use crate::discovery::concordance::{Delimiters, LoadFile};
use crate::discovery::edrm::Package;
use crate::discovery::opticon;
use crate::discovery::production::{Document, Production};

fn row(values: &[&str]) -> String {
    let values: Vec<String> = values.iter().map(|value| format!("þ{value}þ")).collect();
    values.join("\u{14}") + "\r\n"
}

#[test]
fn concordance_file_gives_its_documents_custodians_and_privileges() {
    let outline = convert(DAT);
    for line in [
        "td: Ada Byron | 2 | 5\ntd: Zoë Müller | 2 | 3\n",
        "th: Privilege | Documents\ntd: Attorney-client | 1\ntd: Work product | 1\n",
        "td: WVN0000001 | WVN0000003 | WVN0000001 | WVN0000005 | Ada Byron | 2026-03-02 | Loan terms<br>second line |\n",
    ] {
        assert!(outline.contains(line), "{line}\n{outline}");
    }
    assert_eq!(fact(&outline, "Pages"), Some("8"));
    assert_eq!(fact(&outline, "Field separator"), Some("U+0014"));
    assert_eq!(
        findings(&outline),
        "Warning | WVN0000008 | No document has the numbers between WVN0000006 and WVN0000008."
    );
}

#[test]
fn concordance_file_has_the_same_text_in_each_encoding() {
    let utf8 = convert(DAT);
    let other = |name: &str| utf8.replace(": plain: UTF-8", &format!(": plain: {name}"));
    assert_eq!(convert(DAT_1252), other("Windows-1252"));
    let text = std::str::from_utf8(DAT).expect("UTF-8");
    let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(convert(&utf16), other("UTF-16LE"));
    let with_mark = std::iter::once('\u{FEFF}').chain(text.trim_start_matches('\u{FEFF}').chars());
    let utf32: Vec<u8> = with_mark.flat_map(|c| u32::from(c).to_le_bytes()).collect();
    assert_eq!(convert(&utf32), other("UTF-32LE"));
}

#[test]
fn concordance_file_can_have_other_delimiters() {
    let outline = convert("^BEGDOC^|^NOTE^\n^A-1^|^x ^y^ | z^\n^A-2^|plain\n".as_bytes());
    assert_eq!(fact(&outline, "Field separator"), Some("`|`"));
    assert!(
        outline.ends_with("td: A-1 | x ^y^ | z\ntd: A-2 | plain"),
        "{outline}"
    );
}

#[test]
fn concordance_checks_name_each_wrong_document() {
    let head = row(&[
        "Beg Bates",
        "End Bates",
        "BegAttach",
        "EndAttach",
        "PgCount",
    ]);
    let cases = [
        (["A1", "A2", "", "", "2"], ""),
        (
            ["A1", "A2", "", "", "3"],
            "Warning | A1 | The page count is 3, and the Bates range has 2.",
        ),
        (
            ["A2", "A1", "", "", ""],
            "Error | A2 | The last Bates number A1 does not follow the first.",
        ),
        (
            ["A5", "A6", "A1", "A4", ""],
            "Error | A5 | The document is not in its family, A1 to A4.",
        ),
        (
            ["", "A1", "", "", ""],
            "Error | Document 1 | The document has no first Bates number.",
        ),
        (
            ["note", "", "", "", ""],
            "Warning | note | A Bates number does not end with a number.",
        ),
    ];
    for (values, expected) in cases {
        let outline = convert((head.clone() + &row(&values)).as_bytes());
        assert_eq!(findings(&outline), expected, "{values:?}");
    }
    let short = convert((head.clone() + "þA1þ\r\n").as_bytes());
    assert_eq!(
        findings(&short),
        "Error | A1 | The line has 1 value, and the first line has 5."
    );
    let twice = convert((head + &row(&["A1"; 5]) + &row(&["A1"; 5])).as_bytes());
    assert!(findings(&twice).contains("Error | A1 | Document 1 has the same first Bates number."));
}

#[test]
fn concordance_file_with_many_fields_gives_a_list_for_each_document() {
    let names: Vec<String> = (0..12).map(|number| format!("F{number}")).collect();
    let names: Vec<&str> = std::iter::once("BEGBATES")
        .chain(names.iter().map(String::as_str))
        .collect();
    let mut values = vec!["A1"; 13];
    values[12] = "";
    let outline = convert((row(&names) + &row(&values)).as_bytes());
    assert!(
        outline.contains("h2: A1\nterm: BEGBATES\n: plain: A1\n"),
        "{outline}"
    );
    assert!(!outline.contains("term: F11"), "{outline}");
}

#[test]
fn concordance_writer_gives_the_file_that_the_reader_reads() {
    let text = std::str::from_utf8(DAT).expect("UTF-8");
    let text = text.trim_start_matches('\u{FEFF}');
    let mut file = LoadFile::parse(text).expect("the file reads");
    assert_eq!(file.to_bytes(), Err(Failure::Malformed), "® is a delimiter");
    file.documents[0][6] = "Loan terms\nsecond line";
    assert_eq!(file.to_bytes().expect("the file writes"), DAT);
    let broken = LoadFile {
        delimiters: Delimiters::default(),
        fields: vec!["A"],
        documents: vec![vec!["a\u{14}b"]],
    };
    assert_eq!(broken.to_bytes(), Err(Failure::Malformed));
}

#[test]
fn opticon_file_gives_its_documents_and_images() {
    let outline = convert(OPT);
    let documents = "\
th: First image | Last image | Pages | Volume
td: `WVN0000001` | `WVN0000003` | 3 | VOL001
td: `WVN0000004` | `WVN0000005` | 2 | VOL001
td: `WVN0000006` | `WVN0000006` | 2 | VOL001
";
    assert!(outline.contains(documents), "{outline}");
    let folder = "td: `WVN0000004` | `IMAGES\\001\\WVN0000004.tif` | folder, document\n";
    assert!(outline.contains(folder), "{outline}");
    assert_eq!(findings(&outline), "");
}

#[test]
fn opticon_checks_name_each_wrong_image() {
    let cases = [
        (
            "A1,V,a.tif,,,,\n",
            "Error | A1 | The first image does not start a document.",
        ),
        (
            "A1,V,a.tif,Y,,,3\nA2,V,b.tif,,,,\n",
            "Error | A1 | The page count is 3, and the document has 2 images.",
        ),
        (
            "A1,V,a.tif,Y,,,2\nA3,V,b.tif,,,,\n",
            "Warning | A3 | The image does not follow A1.",
        ),
        (
            "A1,V,a.tif,Y,,,\nA1,V,b.tif,Y,,,\n",
            "Error | A1 | Two images have the same key.",
        ),
    ];
    for (file, expected) in cases {
        assert_eq!(findings(&convert(file.as_bytes())), expected, "{file}");
    }
}

#[test]
fn opticon_writer_gives_the_file_that_the_reader_reads() {
    let text = std::str::from_utf8(OPT).expect("UTF-8");
    let mut images = opticon::parse(text).expect("the file reads");
    assert_eq!(opticon::to_bytes(&images).expect("the file writes"), OPT);
    images[0].path = "a,b.tif";
    assert_eq!(opticon::to_bytes(&images), Err(Failure::Malformed));
}

#[test]
fn edrm_file_gives_its_documents_tags_and_folders() {
    let outline = convert(EDRM);
    for text in [
        "h1: Privilege log\nth: Document | Custodian | Privilege\ntd: `WVN0000001` | Ada Byron | Attorney-client\n",
        "term: Location\n: plain: mail/ada/inbox\n",
        "td: `NATIVES\\001\\WVN0000001.eml` | Native | 2048 | MD5 | `900150983cd24fb0d6963f7d28e17f72`\n",
        "term: Parent\n: plain: WVN0000001 (Attachment)\n",
        "td: Mail / Attachments | WVN0000004",
    ] {
        assert!(outline.contains(text), "{text}\n{outline}");
    }
    assert_eq!(
        findings(&outline),
        "Error | WVN0000004.pdf | The digest of the file is not valid.\n\
         Error | WVN0000099 | A relationship names a document that is not in the file."
    );
}

#[test]
fn edrm_writer_keeps_each_field() {
    let document = weavon_plugin_kit::xml::parse(EDRM, false).expect("the file reads");
    let package = Package::parse(document.root()).expect("the host has fuel");
    let written = package.to_xml();
    let copy = weavon_plugin_kit::xml::parse(written.as_bytes(), false).expect("the copy reads");
    assert_eq!(Package::parse(copy.root()), Ok(package));
}

#[test]
fn other_xml_with_the_same_root_name_is_not_a_load_file() {
    let run = weavon_plugin_sdk::run_on_bytes(crate::run, b"<Root><a/></Root>");
    assert_eq!(run.status, Failure::UnknownFormat.status());
}

#[test]
fn bates_ranges_show_each_gap_and_overlap() {
    let range = |first: &str, last: &str| {
        let last = Bates::parse(last).expect("a Bates number");
        Range::new(Bates::parse(first).expect("a Bates number"), &last).expect("a range")
    };
    let (a, b, c) = (
        range("A-08", "A-10"),
        range("A-10", "A-12"),
        range("A-14", "A-14"),
    );
    let other = range("B-1", "B-1");
    assert_eq!(
        breaks([c.clone(), other, a.clone(), b.clone()]),
        [Break::Overlap(a, b.clone()), Break::Gap(b, c)]
    );
}

#[test]
fn range_in_a_wide_range_does_not_hide_the_end_of_the_wide_range() {
    let range = |first: &str, last: &str| {
        let [first, last] = [first, last].map(|text| Bates::parse(text).expect("a Bates number"));
        Range::new(first, &last).expect("a range")
    };
    let wide = range("A1", "A9");
    let inner = range("A2", "A3");
    let after = range("A10", "A10");
    assert_eq!(
        breaks([wide.clone(), inner.clone(), after]),
        [Break::Overlap(wide, inner)]
    );
}

#[test]
fn bates_numbers_keep_their_width_and_stop_at_eighteen_digits() {
    let next = |text: &str| Bates::parse(text)?.after(1).map(|next| next.to_string());
    assert_eq!(next("AB 0099").as_deref(), Some("AB 0100"));
    assert_eq!(next("X99").as_deref(), Some("X100"));
    assert_eq!(next("X999999999999999999"), None);
    assert_eq!(next("X1234567890123456789"), None);
    assert_eq!(next("none"), None);
}

#[test]
fn production_gives_load_files_with_no_finding() {
    let document = |is_attachment, images: &[&'static str], custodian| Document {
        images: images.to_vec(),
        is_attachment,
        values: vec![custodian],
    };
    let mut production = Production {
        first: Bates::new("WVN", 9, 4).expect("a Bates number"),
        volume: "VOL001",
        fields: vec!["CUSTODIAN"],
        documents: vec![
            document(false, &["1.tif", "2.tif"], "Ada"),
            document(true, &["3.tif"], "Ada"),
            document(false, &["4.tif"], "Zoë"),
        ],
    };
    let files = production.build().expect("the files build");
    let dat = convert(&files.dat);
    let rows = "\
td: WVN0009 | WVN0010 | WVN0009 | WVN0011 | 2 | Ada
td: WVN0011 | WVN0011 | WVN0009 | WVN0011 | 1 | Ada
td: WVN0012 | WVN0012 | WVN0012 | WVN0012 | 1 | Zoë";
    assert!(dat.ends_with(rows), "{dat}");
    let opt = convert(&files.opt);
    assert!(opt.contains("td: `WVN0010` | `2.tif` |\n"), "{opt}");
    assert_eq!(
        (findings(&dat), findings(&opt)),
        (String::new(), String::new())
    );
    assert_eq!(files.ranges[1].first().to_string(), "WVN0011");

    production.documents.remove(0);
    assert_eq!(production.build(), Err(Failure::Malformed));
}

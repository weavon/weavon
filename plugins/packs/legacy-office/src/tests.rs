#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

use weavon_plugin_kit::testing::canonical_outline;
use weavon_plugin_sdk::{Failure, run_on_bytes};

use fixtures::doc::{self, Doc, para, sprm};
use fixtures::ppt::{self, Presentation, Slide, Text};
use fixtures::xls::{self, CHART, WORKSHEET, record};
use fixtures::{Property, cfb, damage, le16, le32, property_set, utf16};

const UNKNOWN: i32 = Failure::UnknownFormat.status();
const ENCRYPTED: i32 = Failure::Encrypted.status();

fn status(input: &[u8]) -> i32 {
    run_on_bytes(crate::run, input).status
}

fn convert(input: &[u8]) -> String {
    let run = run_on_bytes(crate::run, input);
    assert_eq!(run.status, 0, "the plugin fails");
    canonical_outline(&run.output)
}

fn blocks(input: &[u8]) -> String {
    let outline = convert(input);
    let blocks = outline.lines().filter(|line| !line.starts_with("meta "));
    blocks.collect::<Vec<_>>().join("\n")
}

fn sheet(globals: &[Vec<u8>], records: Vec<Vec<u8>>) -> Vec<u8> {
    xls::xls(xls::stream(globals, &[("S", WORKSHEET, records)]))
}

#[test]
fn workbook_gives_a_table_for_each_worksheet() {
    assert_eq!(convert(&xls::workbook()), xls::WORKBOOK_OUTLINE);
}

#[test]
fn workbook_can_be_in_the_stream_book() {
    let stream = xls::stream(&[], &[("S", WORKSHEET, vec![xls::label(0, 0, "a")])]);
    assert_eq!(blocks(&cfb(&[("Book", stream)])), "h2#sheet-1: S\nth: a");
}

#[test]
fn dates_follow_the_date_system_of_the_workbook() {
    let cells = |serials: [f64; 3]| {
        let cells = serials.into_iter().zip(0..);
        cells
            .map(|(serial, column)| xls::number(0, column, 0, serial))
            .collect()
    };
    let from_1900 = sheet(&[xls::xf(14)], cells([1.0, 60.0, 61.0]));
    assert_eq!(
        blocks(&from_1900),
        "h2#sheet-1: S\nth: 1900-01-01 | 1900-02-29 | 1900-03-01"
    );
    let is_1904 = record(xls::DATE_1904, &le16(&[1]));
    let from_1904 = sheet(&[is_1904, xls::xf(14)], cells([0.0, 1.0, 43_894.0]));
    assert_eq!(
        blocks(&from_1904),
        "h2#sheet-1: S\nth: 1904-01-01 | 1904-01-02 | 2024-03-05"
    );
}

#[test]
fn numbers_follow_the_formats_of_their_cells() {
    let globals = [
        xls::format(200, "0.0%"),
        xls::format(201, "[mm]:ss"),
        xls::format(202, "0.00\" days\""),
        xls::xf(0),
        xls::xf(200),
        xls::xf(201),
        xls::xf(202),
        xls::xf(20),
    ];
    let numbers = [
        (0, 1e15, "1E+15"),
        (0, -0.1, "-0.1"),
        (0, 1.0 / 3.0, "0.3333333333333333"),
        (1, 0.0005, "0.1%"),
        (1, -0.25, "-25.0%"),
        (2, 0.0625, "90:00"),
        (3, 1.5, "1.5"),
        (4, 0.75, "18:00"),
        (4, -1.0, "-1"),
    ];
    let records = numbers.iter().zip(0..);
    let records = records.map(|(&(xf, number, _), row)| xls::number(row, 0, xf, number));
    let outline = blocks(&sheet(&globals, records.collect()));
    let shown: Vec<&str> = outline.lines().skip(1).map(|line| &line[4..]).collect();
    let expected: Vec<&str> = numbers.iter().map(|(.., text)| *text).collect();
    assert_eq!(shown, expected);
}

#[test]
fn format_code_adds_a_limited_number_of_digits() {
    let text = |code: &str| {
        let globals = [xls::format(200, code), xls::xf(200)];
        let outline = blocks(&sheet(&globals, vec![xls::number(0, 0, 0, 5.0)]));
        outline.replace("h2#sheet-1: S\nth: ", "")
    };
    assert_eq!(text(&"0".repeat(255)), format!("{:0>255}", 5));
    assert_eq!(text(&"0".repeat(256)), "5");
    let percent = |decimals| format!("0.{}%", "0".repeat(decimals));
    assert_eq!(text(&percent(30)), format!("500.{}%", "0".repeat(30)));
    assert_eq!(text(&percent(31)), "5");
}

#[test]
fn last_record_of_a_cell_gives_its_value() {
    let records = vec![xls::label(0, 0, "old"), xls::label(0, 0, "new")];
    assert_eq!(blocks(&sheet(&[], records)), "h2#sheet-1: S\nth: new");
}

#[test]
fn table_leaves_out_empty_rows_and_columns_when_most_places_are_empty() {
    let records = vec![
        xls::label(0, 0, "first"),
        xls::label(65_535, 255, "last"),
        xls::label(65_535, 7, "middle"),
        xls::merges(&[[65_535, 65_535, 7, 200]]),
    ];
    assert_eq!(
        blocks(&sheet(&[], records)),
        "h2#sheet-1: S\nth: first |  |\ntd:  | middle | last"
    );
}

#[test]
fn chart_sheet_has_no_heading() {
    let sheets = [("C", CHART, Vec::new()), ("S", WORKSHEET, Vec::new())];
    let input = xls::xls(xls::stream(&[], &sheets));
    assert_eq!(blocks(&input), "h2#sheet-1: S");
}

#[test]
fn slides_show_the_newest_edit_and_the_bullets_of_their_text() {
    assert_eq!(
        convert(&ppt::presentation().ppt()),
        ppt::PRESENTATION_OUTLINE
    );
}

#[test]
fn slide_with_no_text_has_a_heading() {
    let presentation = Presentation {
        slides: vec![Slide::default()],
        ..Presentation::default()
    };
    assert_eq!(blocks(&presentation.ppt()), "h2#slide-1: Slide 1");
}

#[test]
fn document_gives_its_blocks_in_the_order_of_the_text() {
    assert_eq!(convert(&doc::document().doc()), doc::DOCUMENT_OUTLINE);
}

#[test]
fn order_of_the_pieces_in_the_file_does_not_change_the_text() {
    let document = Doc {
        is_reversed: true,
        ..doc::document()
    };
    assert_eq!(convert(&document.doc()), doc::DOCUMENT_OUTLINE);
}

#[test]
fn links_from_notes_and_text_boxes_have_their_targets() {
    let main = vec![
        para("One, two, three, four")
            .special('\u{2}')
            .special('\u{2}'),
    ];
    let link = |start: &str, target: &str| {
        para(start).field(&format!("HYPERLINK \\l \"{target}\""), target)
    };
    let document = Doc {
        footnotes: vec![link("\u{2}", "one")],
        endnotes: vec![link("\u{2}", "two")],
        boxes: vec![link("Box ", "three")],
        bookmarks: vec![
            ("one", "One"),
            ("two", "two"),
            ("three", "three"),
            ("four", "four"),
        ],
        ..Doc::new(main)
    };
    assert_eq!(
        blocks(&document.doc()),
        "para: [span.anchor#one:]One, [span.anchor#two:]two, [span.anchor#three:]three, four\
         [note:para: [one](#one)][note:para: [two](#two)]\n\
         para: Box [three](#three)"
    );
}

#[test]
fn metadata_follows_the_code_page_of_the_property_set() {
    let title = |codepage, title: &[u8]| {
        let properties = [
            (1, Property::Codepage(codepage)),
            (2, Property::Bytes(title)),
        ];
        let stream = xls::stream(&[], &[("S", WORKSHEET, Vec::new())]);
        let summary = property_set(&properties);
        convert(&cfb(&[("Workbook", stream), (fixtures::SUMMARY, summary)]))
    };
    let sheet = "h2#sheet-1: S";
    assert_eq!(
        title(1251, b"\xCE\xF2\xF7\xB8\xF2"),
        format!("meta title: Отчёт\n{sheet}")
    );
    assert_eq!(
        title(1252, b"\x93a\x94"),
        format!("meta title: “a”\n{sheet}")
    );
    assert_eq!(title(932, b"Plain"), format!("meta title: Plain\n{sheet}"));
    assert_eq!(title(932, b"\x95\xF1"), sheet);
}

#[test]
fn piece_can_add_formatting() {
    /// The short form of the property modifier `sprmCFBold` with the value 1.
    const BOLD: u16 = 0x55 << 1 | 1 << 8;
    let mut streams = Doc::new(vec![para("plain bold")]).streams();
    let place = |at: usize| 1 << 30 | ((fixtures::MIN_STREAM + at) * 2) as u32;
    let pieces = [(place(0), 0), (place(6), BOLD), (place(10), 0)];
    streams.set_clx(&doc::clx(&[0, 6, 10, 11], &pieces));
    assert_eq!(blocks(&streams.doc()), "para: plain [b:bold]");

    let mut streams = Doc::new(vec![para("plain bold")]).streams();
    let sprms = [sprm(doc::BOLD, &[1]), sprm(doc::ITALIC, &[1])].concat();
    let formats = [vec![1], le16(&[sprms.len() as u16]), sprms].concat();
    let pieces = [(place(0), 0), (place(6), 1), (place(10), 0)];
    let clx = [formats, doc::clx(&[0, 6, 10, 11], &pieces)].concat();
    streams.set_clx(&clx);
    assert_eq!(blocks(&streams.doc()), "para: plain [b:[i:bold]]");
}

#[test]
fn first_row_of_a_table_is_a_header_only_when_the_table_has_one() {
    let main = vec![
        para("a").cell(),
        doc::row_end(&[0, 100], &[0]),
        para("b").cell(),
        doc::row_end(&[0, 100], &[0]),
    ];
    assert_eq!(blocks(&Doc::new(main).doc()), "td: a\ntd: b");
}

#[test]
fn surrogate_with_no_pair_is_the_replacement_character() {
    let units = le16(&[0xD800, 0x61, 0xDC00, 0x0D]);
    let mut streams = Doc::new(vec![para("жжж")]).streams();
    streams.word.splice(
        fixtures::MIN_STREAM..fixtures::MIN_STREAM + 8,
        units.clone(),
    );
    assert_eq!(blocks(&streams.doc()), "para: \u{FFFD}a\u{FFFD}");

    let string = [xls::sst_head(1), le16(&[3]), vec![1], units[..6].to_vec()].concat();
    let globals = [record(xls::SST, &string)];
    assert_eq!(
        blocks(&sheet(&globals, vec![xls::shared(0, 0, 0)])),
        "h2#sheet-1: S\nth: \u{FFFD}a\u{FFFD}"
    );

    let presentation = Presentation {
        slides: vec![Slide {
            shapes: vec![ppt::shape(&Text::new(ppt::OTHER, "жaж"))],
            ..Slide::default()
        }],
        ..Presentation::default()
    };
    let (mut stream, edit) = presentation.stream();
    let text = utf16("жaж");
    let found = stream.windows(6).position(|bytes| bytes == text);
    let at = found.expect("the stream has the text");
    stream.splice(at..at + 6, units[..6].to_vec());
    let input = ppt::ppt(stream, &ppt::current_user(edit, 0xE391_C05F));
    assert_eq!(
        blocks(&input),
        "h2#slide-1: Slide 1\npara: \u{FFFD}a\u{FFFD}"
    );
}

#[test]
fn encrypted_documents_are_named_as_encrypted() {
    let file_pass = record(xls::FILE_PASS, &[1, 0]);
    assert_eq!(status(&sheet(&[file_pass], Vec::new())), ENCRYPTED);

    let mut streams = doc::document().streams();
    streams.word[0x0B] |= 1;
    assert_eq!(status(&streams.doc()), ENCRYPTED);

    let (stream, edit) = ppt::presentation().stream();
    let input = ppt::ppt(stream, &ppt::current_user(edit, 0xF3D1_C4DF));
    assert_eq!(status(&input), ENCRYPTED);
}

#[test]
fn older_and_other_formats_are_unknown() {
    let excel_95 = [xls::bof(0x0500, 5), record(xls::EOF, &[])].concat();
    let mut word_95 = doc::document().streams();
    word_95.word.splice(2..4, le16(&[0x0065]));
    let inputs = [
        cfb(&[("Book", excel_95)]),
        word_95.doc(),
        cfb(&[("Contents", le32(&[1]))]),
        b"PK\x03\x04".to_vec(),
        Vec::new(),
    ];
    for input in inputs {
        assert_eq!(status(&input), UNKNOWN);
    }
}

fn check(name: &str, input: &[u8]) -> i32 {
    let run = run_on_bytes(crate::run, input);
    assert!((0..=ENCRYPTED).contains(&run.status), "{name}");
    if run.status == 0 {
        canonical_outline(&run.output);
    }
    run.status
}

#[test]
fn damaged_files_end_with_their_status() {
    for (name, input, expected) in damage::cases() {
        assert_eq!(check(name, &input), expected, "{name}");
    }
}

#[test]
fn cut_files_end_with_a_status() {
    const STEP: usize = 7;
    for (name, stream, file) in damage::streams() {
        for len in (0..stream.len()).rev().step_by(STEP) {
            check(name, &file(stream[..len].to_vec()));
        }
    }
    for file in damage::complete_files() {
        for len in (0..file.len()).step_by(61) {
            check("container", &file[..len]);
        }
    }
}

#[test]
fn changed_files_end_with_a_status() {
    for (name, input) in damage::changed_files(1_500) {
        check(&name, &input);
    }
}

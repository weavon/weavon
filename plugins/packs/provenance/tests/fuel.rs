//! Long and damaged records of origin in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{
    check_each_fuel, check_each_memory, check_no_host_error, module, repeat_part,
};

use fixtures::archive::tar;
use fixtures::damage;
use fixtures::headers::with_path;

const PACK: &str = "weavon-plugin-provenance";

/// The start of a file, the part that the file has many times, and its end. Each part has
/// the same long name in the place of `@`.
const LONG: [(&str, [&str; 3]); 10] = [
    ("values of an event", [r#"[{"action":["#, "1,", r#"1]}]"#]),
    (
        "events in a list",
        ["[", r#"{"action":1},"#, r#"{"action":1}]"#],
    ),
    ("events on lines", ["", "{\"action\":1}\n", ""]),
    (
        "events with an actor",
        ["[", r#"{"action":"a","actor":"@"},"#, r#"{"action":"a"}]"#],
    ),
    (
        "events with an object",
        [
            "[",
            r#"{"action":"a","object":"@","before":"1","after":"2"},"#,
            r#"{"action":"a"}]"#,
        ],
    ),
    (
        "entries of a privilege log",
        [
            "[",
            r#"{"basis":"@","control_number":"@"},"#,
            r#"{"basis":"a"}]"#,
        ],
    ),
    (
        "documents with a custodian",
        ["þBEGBATESþ\u{14}þCUSTODIANþ\n", "þA#þ\u{14}þ@þ\n", ""],
    ),
    (
        "images with a volume",
        ["A,VOL,A.tif,Y,,,1\n", "A#,@,B.tif,Y,,,1\n", ""],
    ),
    (
        "marks at the end of a folder name",
        [
            concat!(
                r#"<Root MajorVersion="1"><Batch><Documents><Document DocID="1">"#,
                r#"<Files><File FileType="Text"><ExternalFile FileName="a" FilePath="b"#,
            ),
            r"\",
            r#""/></File></Files></Document></Documents></Batch></Root>"#,
        ],
    ),
    (
        "words of an action",
        [r#"[{"action":""#, "Zo\u{EB} M\u{FC}ller", r#""}]"#],
    ),
];

/// A text file of a bag, with its start, the part that the file has many times, and its end.
/// Each part has the same long name in the place of `@`.
const LINES: [(&str, [&str; 3]); 6] = [
    ("manifest-sha256.txt", ["", "$  data/@#\n", ""]),
    ("manifest-sha256.txt", ["", "$  data/#\n", ""]),
    ("fetch.txt", ["", "http://a/# - data/@\n", ""]),
    ("fetch.txt", ["http://a ", "0", " data/b\n"]),
    ("bag-info.txt", ["", "Note: @\n", ""]),
    ("bag-info.txt", ["", "a: b\r", ""]),
];

#[test]
fn files_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let name = "a".repeat(1_000);
    let files = LONG.into_iter().flat_map(|(title, parts)| {
        let [start, part, end] = parts;
        let part = part.replace('@', &name);
        [60_000, 200_000].map(|len| {
            let file = repeat_part([start, &part, end], len);
            (format!("{title}, {len} bytes"), file)
        })
    });
    check_no_host_error(module(PACK), &files.collect::<Vec<_>>());
}

#[test]
fn bags_with_one_part_many_times_end_with_a_status_in_each_limit() {
    const DIGEST: &str = "ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb";
    let name = "a".repeat(1_000);
    let files = LINES.into_iter().flat_map(|(file, [start, part, end])| {
        let text = part.replace('$', DIGEST).replace('@', &name);
        [60_000, 200_000].map(|len| {
            let content = repeat_part([start, &text, end], len);
            let title = format!("{file} with {part:?}, {len} bytes");
            (title, damage::bag_with(file, &content))
        })
    });
    check_no_host_error(module(PACK), &files.collect::<Vec<_>>());
}

/// Each part of the stream is different from the start of a store in one byte.
#[test]
fn pdf_files_with_almost_a_store_end_with_a_status_at_each_fuel() {
    const START: &[u8] = b"%PDF-1.7\n1 0 obj\n<</Length 9>>\nstream\n";
    const ALMOST: &[u8] = b"jumdc2pa\0\x11\0\x10\x80\0\0\xAA\0\x38\x9F\x71";
    let files = [60_000, 1_000_000].map(|len| {
        let stream = ALMOST.repeat(len / ALMOST.len());
        (format!("{len} bytes"), [START, &stream].concat())
    });
    check_each_fuel(module(PACK), &files);
}

/// The entries are in no order, and their names have the same long start.
fn bag_of(count: usize) -> Vec<u8> {
    const STEP: usize = 7_919;
    let start = "data/a/long/folder/name".repeat(5);
    let names = (0..count).map(|at| format!("{start}/{:05}", at * STEP % count));
    let entries: Vec<_> = names.map(|name| with_path(&name, &name[..99])).collect();
    let texts = damage::bag_texts();
    let texts: Vec<(&str, &[u8])> = texts.iter().map(|(n, t)| (*n, t.as_slice())).collect();
    tar(&texts, &entries)
}

#[test]
fn bags_with_many_names_end_with_a_status_in_each_limit() {
    let files = [180, 360, 6_000].map(|count| (format!("{count} names"), bag_of(count)));
    check_no_host_error(module(PACK), &files);
}

#[test]
fn a_bag_with_a_long_tag_ends_with_a_status_at_each_memory() {
    let line = format!(" {}\n", "a".repeat(100));
    let lines = repeat_part(["Note: a\n", &line, ""], 1_900_000);
    let bag = damage::bag_with("bag-info.txt", &lines);
    check_each_memory(module(PACK), &[("a long tag".to_owned(), bag)]);
}

#[test]
fn damaged_files_end_with_a_status_at_each_fuel() {
    let cases = damage::cases().into_iter();
    let cases = cases.map(|(name, file, _)| (name.to_owned(), file));
    let files: Vec<_> = cases.chain(damage::changed_files(2)).collect();
    check_each_fuel(module(PACK), &files);
}

/// Each byte of the long value is a euro sign in Windows-1252.
#[test]
fn a_load_file_in_an_old_encoding_ends_with_a_status_at_each_fuel() {
    let start = b"\xFEDOCID\xFE\x14\xFEBEGATTACH\xFE\n\xFEa\xFE\x14\xFE";
    let file = [start, [0x80; 135_000].as_slice()].concat();
    check_each_fuel(module(PACK), &[("euro signs".to_owned(), file)]);
}

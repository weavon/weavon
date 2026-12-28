//! Long and damaged translation files in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{
    check_each_fuel, check_each_memory, check_no_host_error, damaged_files, module, repeat_part,
};

const PACK: &str = "weavon-plugin-xliff";

/// The start of a file, the part that the file has many times, and its end.
const LONG: [(&str, [&str; 3]); 13] = [
    (
        "empty units",
        [
            r#"<xliff version="1.2"><file><body>"#,
            "<trans-unit/>",
            "</body></file></xliff>",
        ],
    ),
    (
        "elements in a source",
        [
            r#"<xliff version="1.2"><file><body><trans-unit id="1"><source>"#,
            "<x#/>",
            "</source></trans-unit></body></file></xliff>",
        ],
    ),
    (
        "attributes in a body",
        [
            r#"<xliff version="1.2"><file><body>"#,
            r#"<x a="1" b="2" c="3"/>"#,
            "</body></file></xliff>",
        ],
    ),
    (
        "entities in a source",
        [
            r#"<xliff version="1.2"><file><body><trans-unit id="1"><source>"#,
            "&amp;",
            "</source></trans-unit></body></file></xliff>",
        ],
    ),
    (
        "units",
        [
            r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:2.0" version="2.0" srcLang="en"><file id="f">"#,
            r#"<unit id="u#"><segment><source>a b</source></segment></unit>"#,
            "</file></xliff>",
        ],
    ),
    (
        "words in a segment",
        [
            r#"<tmx version="1.4"><header srclang="en"/><body><tu><tuv xml:lang="en"><seg>"#,
            "a ",
            "</seg></tuv></tu></body></tmx>",
        ],
    ),
    (
        "lines of a message",
        ["msgid \"a\"\nmsgstr \"\"\n", "\"b c\"\n", ""],
    ),
    (
        "fields of a header",
        ["msgid \"\"\nmsgstr \"\"\n", "\"A#: b\\n\"\n", ""],
    ),
    (
        "characters that are not ASCII",
        ["msgid \"a\"\nmsgstr \"", "aaaaaaa\u{E9}", "\"\n"],
    ),
    (
        "escapes with a number",
        ["msgid \"a\"\nmsgstr \"", r"\0:", "\"\n"],
    ),
    (
        "the name of an encoding",
        [
            r#"<?xml version="1.0" encoding=""#,
            "UTF-8",
            r#""?><tmx version="1.4"><header/><body/></tmx>"#,
        ],
    ),
    (
        "words in the note of a unit",
        [
            r#"<xliff version="2.0"><file id="f"><unit id="u"><notes><note>"#,
            "a b ",
            "</note></notes><segment><source>a</source></segment></unit></file></xliff>",
        ],
    ),
    (
        "words in the note of a memory",
        [
            r#"<tmx version="1.4"><header srclang="en"><note>"#,
            "a b ",
            "</note></header><body/></tmx>",
        ],
    ),
];

/// A short file whose source has 10,000 elements.
fn elements_of_an_entity() -> (String, Vec<u8>) {
    let elements = "<x id='1'/>".repeat(500);
    let source = "&e;".repeat(20);
    let file = format!(
        "<!DOCTYPE xliff [<!ENTITY e \"{elements}\">]>\
         <xliff version=\"2.0\" srcLang=\"en\"><file id=\"f\"><unit id=\"u\"><segment>\
         <source>{source}</source></segment></unit></file></xliff>"
    );
    ("elements of an entity".to_owned(), file.into_bytes())
}

#[test]
fn files_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let files = LONG.into_iter().flat_map(|(name, parts)| {
        [60_000, 600_000].map(|len| (format!("{name}, {len} bytes"), repeat_part(parts, len)))
    });
    let comments = [60_000, 600_000].map(|len| {
        let file = "# a\n".repeat(len / 4) + "msgid \"a\"\nmsgstr \"\"\n";
        let name = format!("comments of a message, {len} bytes");
        (name, file.into_bytes())
    });
    let files: Vec<_> = files
        .chain(comments)
        .chain([elements_of_an_entity()])
        .collect();
    check_no_host_error(module(PACK), &files);
}

#[test]
fn a_message_with_many_escapes_ends_with_a_status_at_each_memory() {
    let message = ["msgid \"a\"\nmsgstr \"", "\\0", "\"\n"];
    let file = repeat_part(message, 2_060_000);
    check_each_memory(module(PACK), &[("escapes".to_owned(), file)]);
}

#[test]
fn damaged_files_end_with_a_status_at_each_fuel() {
    let files = fixtures::FIXTURES.map(|fixture| (fixture.name, fixture.input));
    let files = files.into_iter();
    let files = files.flat_map(|(name, file)| damaged_files(name, file.as_bytes()));
    check_each_fuel(module(PACK), &files.collect::<Vec<_>>());
}

/// Each byte is a euro sign in Windows-1252.
#[test]
fn a_catalogue_in_an_old_encoding_ends_with_a_status_at_each_fuel() {
    let header = b"msgid \"\"\nmsgstr \"Content-Type: text/plain; charset=windows-1252\\n\"\n\n";
    let message = b"msgid \"a\"\nmsgstr \"";
    let file = [header.as_slice(), message, &[0x80; 240_000]].concat();
    check_each_fuel(module(PACK), &[("euro signs".to_owned(), file)]);
}

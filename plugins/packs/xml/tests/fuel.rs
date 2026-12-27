//! Long and damaged XML files in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{
    check_each_fuel, check_no_host_error, damaged_files, module, repeat_part,
};

const PACK: &str = "weavon-plugin-xml";

/// The start of a file, the part that the file has many times, and its end.
const LONG: [(&str, [&str; 3]); 6] = [
    (
        "elements",
        [
            r#"<xbrli:xbrl xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:ex="http://example.com/ex">"#,
            "<ex:x/>",
            "</xbrli:xbrl>",
        ],
    ),
    (
        "units",
        [
            r#"<xbrli:xbrl xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:ex="http://example.com/ex">"#,
            r#"<xbrli:unit id="u#"><xbrli:measure>a</xbrli:measure></xbrli:unit>"#,
            "</xbrli:xbrl>",
        ],
    ),
    (
        "quotes in a fact",
        [
            r#"<xbrli:xbrl xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:ex="http://example.com/ex"><ex:F contextRef="c">"#,
            r#"""#,
            "</ex:F></xbrli:xbrl>",
        ],
    ),
    (
        "comments in a fact",
        [
            r#"<xbrli:xbrl xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:ex="http://example.com/ex"><ex:F contextRef="c">"#,
            "<!---->",
            "</ex:F></xbrli:xbrl>",
        ],
    ),
    (
        "paragraphs",
        [
            r#"<topic id="t"><title>T</title><body>"#,
            "<p>a b</p>",
            "</body></topic>",
        ],
    ),
    (
        "words in a paragraph",
        [
            r#"<topic id="t"><title>T</title><body><p>"#,
            "a ",
            "</p></body></topic>",
        ],
    ),
];

#[test]
fn files_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let files = LONG.into_iter().flat_map(|(name, parts)| {
        [60_000, 600_000].map(|len| (format!("{name}, {len} bytes"), repeat_part(parts, len)))
    });
    check_no_host_error(module(PACK), &files.collect::<Vec<_>>());
}

#[test]
fn damaged_files_end_with_a_status_at_each_fuel() {
    let files = [
        ("DITA", fixtures::DITA_TASK),
        ("S1000D", fixtures::S1000D),
        ("Akoma Ntoso", fixtures::AKOMA_NTOSO),
        ("XBRL", fixtures::XBRL_INSTANCE),
        ("inline XBRL", fixtures::IXBRL),
    ];
    let files = files.into_iter();
    let files = files.flat_map(|(name, file)| damaged_files(name, file.as_bytes()));
    let references = [
        ("a reference with no name", "<topic>&=;</topic>"),
        (
            "a reference with no name after a declaration",
            "<!DOCTYPE topic [<!ELEMENT topic ANY>]><topic>&=;</topic>",
        ),
    ];
    let references = references.map(|(name, file)| (name.to_owned(), file.into()));
    check_each_fuel(module(PACK), &files.chain(references).collect::<Vec<_>>());
}

#![allow(clippy::expect_used, reason = "a test stops at a failed step")]

#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

use weavon_plugin_kit::testing::canonical_outline;
use weavon_plugin_kit::xml::MAX_DEPTH;
use weavon_plugin_sdk::{Failure, run_on_bytes};

use crate::{MAX_INPUT_BYTES, MAX_ROWS};
use fixtures::{FIXTURES, deep_groups, deep_segment};

const UNKNOWN: i32 = Failure::UnknownFormat.status();
const MALFORMED: i32 = Failure::Malformed.status();
const LIMIT: i32 = Failure::Limit.status();

fn status(input: impl AsRef<[u8]>) -> i32 {
    run_on_bytes(crate::run, input.as_ref()).status
}

fn convert(input: impl AsRef<[u8]>) -> String {
    let run = run_on_bytes(crate::run, input.as_ref());
    assert_eq!(run.status, 0, "the plugin fails");
    canonical_outline(&run.output)
}

fn rows(input: impl AsRef<[u8]>) -> Vec<String> {
    let outline = convert(input);
    let rows = outline.lines().filter(|line| line.starts_with("td: "));
    rows.map(str::to_owned).collect()
}

fn source(content: &str) -> String {
    let rows = rows(format!(
        "<xliff version=\"1.2\"><file><body><trans-unit id=\"1\"><source>{content}</source></trans-unit></body></file></xliff>"
    ));
    let row = rows.first().map(String::as_str).unwrap_or_default();
    row.strip_prefix("td: `1` | ")
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn each_fixture_gives_its_outline() {
    for fixture in FIXTURES {
        assert_eq!(
            convert(fixture.input) + "\n",
            fixture.outline,
            "{}",
            fixture.name
        );
    }
}

#[test]
fn encoding_and_line_ends_do_not_change_the_output() {
    for fixture in FIXTURES {
        let input = fixture.input.replace('\n', "\r\n");
        assert_eq!(convert(&input) + "\n", fixture.outline, "{}", fixture.name);
        let utf16: Vec<u8> = ("\u{FEFF}".to_owned() + &input)
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(convert(utf16) + "\n", fixture.outline, "{}", fixture.name);
    }
}

#[test]
fn changed_inputs_give_a_status_and_a_valid_document() {
    for fixture in FIXTURES {
        let input = fixture.input.as_bytes();
        for at in (0..input.len()).step_by(3) {
            let (start, rest) = input.split_at(at);
            let changes: [&[u8]; 5] = [b"", b"\"", b"<", b"\\", b"\n"];
            for change in changes {
                let rest = rest.get(1..).unwrap_or_default();
                let run = run_on_bytes(crate::run, &[start, change, rest].concat());
                if run.status == 0 {
                    canonical_outline(&run.output);
                }
            }
            let _ = status(start);
        }
    }
}

#[test]
fn text_in_a_declared_latin_encoding_is_read() {
    let po = |charset: &str| {
        let mut input = format!(
            "msgid \"\"\nmsgstr \"Content-Type: text/plain; charset={charset}\\n\"\nmsgid \"a\"\nmsgstr \""
        )
        .into_bytes();
        input.extend(b"\xFC\"\n");
        input
    };
    assert_eq!(rows(po("ISO-8859-1")), ["td: a | \u{FC}"]);
    assert_eq!(status(po("KOI8-R")), MALFORMED);
    let xliff = |declaration: &str| {
        let mut input = declaration.as_bytes().to_vec();
        input.extend(b"<xliff version=\"1.2\"><file original=\"\xFC\"/></xliff>");
        input
    };
    let latin = xliff("<?xml version=\"1.0\" encoding='windows-1252'?>");
    assert!(convert(latin).starts_with("h1: `\u{FC}`"));
    assert_eq!(
        status(xliff("<?xml version=\"1.0\" encoding=\"Shift_JIS\"?>")),
        MALFORMED
    );
    assert_eq!(status(xliff("")), MALFORMED);
}

#[test]
fn space_at_the_ends_of_a_format_stays_outside() {
    assert_eq!(
        source("a<g id=\"1\" ctype=\"italic\"> b </g>c"),
        "a [i:b] c"
    );
    assert_eq!(source("a <g id=\"1\" ctype=\"underlined\"/>b"), "a b");
}

#[test]
fn placeholder_shows_its_code_or_its_number() {
    assert_eq!(source("a<x id=\"7\"/>b"), "a`{7}`b");
    assert_eq!(source("<x id=\"7\" equiv-text=\"%s\"/>"), "`%s`");
    assert_eq!(
        source("<ph id=\"1\">&lt;img alt=\"<sub>Logo</sub>\"&gt;</ph>"),
        "`<img alt=\"Logo\">`"
    );
}

#[test]
fn po_strings_have_the_escapes_of_c() {
    let message = |text: &str| format!("msgid \"a\"\nmsgstr {text}\n");
    assert_eq!(
        rows(message(r#""\\n \"x\" \x2A\052\0529""#)),
        [r#"td: a | \n "x" ***9"#]
    );
    assert_eq!(
        rows(message(r#""caf\303\251 \xE2\x82\xAC \351t\351""#)),
        ["td: a | café € été"]
    );
    for text in ["\"open", "\"a\" b", "", "\"\\", "\"\\x\""] {
        assert_eq!(status(message(text)), MALFORMED, "{text}");
    }
}

#[test]
fn po_message_with_missing_or_repeated_parts_is_malformed() {
    for input in [
        "msgid \"a\"\n",
        "msgid \"a\"\nmsgid \"b\"\nmsgstr \"c\"\n",
        "msgid \"a\"\nmsgstr \"b\"\nmsgstr \"c\"\n",
        "msgid \"a\"\nmsgid_plural \"b\"\nmsgstr[1] \"c\"\n",
        "msgctxt \"a\"\nmsgstr \"b\"\n",
        "msgid \"a\"\nmsgstr \"b\"\nother \"c\"\n",
        "msgctxt \"a\"\n",
    ] {
        assert_eq!(status(input), MALFORMED, "{input}");
    }
}

#[test]
fn input_in_no_format_is_unknown() {
    for input in [
        "",
        "# only a comment\n",
        "Dear reader,",
        "<svg/>",
        "< not XML",
        "<xliff version=\"3.0\"/>",
        "<xliff/>",
        "\u{D0}\u{CF}\u{11}\u{E0}",
    ] {
        assert_eq!(status(input), UNKNOWN, "{input}");
    }
}

#[test]
fn broken_xml_is_malformed() {
    for input in [
        "<xliff version=\"1.2\"><file>",
        "<tmx version=\"1.4\"><body></tmx>",
        "<tmx version=\"1.4\"/>",
    ] {
        assert_eq!(status(input), MALFORMED, "{input}");
    }
}

#[test]
fn input_that_passes_a_cap_gives_a_limit() {
    let bytes = usize::try_from(MAX_INPUT_BYTES).expect("the cap fits in usize");
    assert_eq!(status("#\n".repeat(bytes / 2 + 1)), LIMIT);
    let message = "msgid \"a\"\nmsgstr \"\"\n";
    assert_eq!(status(message.repeat(MAX_ROWS + 1)), LIMIT);
    assert_eq!(status(deep_segment(MAX_DEPTH)), LIMIT);
    assert_eq!(status(deep_groups(MAX_DEPTH)), LIMIT);
}

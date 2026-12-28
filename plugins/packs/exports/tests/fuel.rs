//! Long and damaged exports in hosts with little fuel.

#![allow(clippy::expect_used, reason = "a test stops at a failed step")]

mod fixtures;

use weavon_plugin_kit::testing::{
    check_each_fuel, check_no_host_error, damaged_files, module, repeat_part,
};

use fixtures::{discord_messages, slack_day};

const PACK: &str = "weavon-plugin-exports";

/// The start of a file, the part that the file has many times, and its end.
const LONG: [(&str, [&str; 3]); 3] = [
    (
        "tags of a note",
        [
            "<en-export><note><title>T</title>",
            "<tag>a</tag>",
            "</note></en-export>",
        ],
    ),
    (
        "divisions of a note",
        [
            "<en-export><note><title>T</title><content><![CDATA[<en-note>",
            "<div>a b</div>",
            "</en-note>]]></content></note></en-export>",
        ],
    ),
    (
        "words of a note",
        [
            "<en-export><note><title>T</title><content><![CDATA[<en-note>",
            "a ",
            "</en-note>]]></content></note></en-export>",
        ],
    ),
];

/// A collection of notes with a long entity in its document type.
const LONG_ENTITY: [&str; 3] = [
    "<!DOCTYPE en-export [<!ENTITY a '",
    "abcdefghijklmnopqrstuvwxyz [] ",
    "'>]><en-export><note><title>T</title></note></en-export>",
];

/// The messages of a chat export.
const MESSAGES: [(&str, [&str; 3]); 11] = [
    ("objects", ["[", "{},", "{}]"]),
    (
        "Slack messages",
        [
            "[{}",
            r#",{"type":"message","user":"U9","ts":"1793524500.0","text":"a &#65; b"}"#,
            "]",
        ],
    ),
    (
        "Discord messages",
        [
            "[{}",
            r#",{"Timestamp":"2026-11-01 09:15:00","Contents":"a **b** c"}"#,
            "]",
        ],
    ),
    (
        "short texts with an escape",
        ["[{", r#""text":"let x = 1 + 2 + 3 + 4;\n","#, r#""a":1}]"#],
    ),
    (
        "the time of a message",
        [
            r#"[{"type":"message","user":"U9","text":"a","ts":""#,
            "1",
            r#""}]"#,
        ],
    ),
    (
        "digits of a time in a text",
        [
            r#"[{"Timestamp":"2026-11-01 09:15:00","Contents":"<t:"#,
            "0",
            r#">"}]"#,
        ],
    ),
    (
        "spaces of a Discord text",
        [
            r#"[{"Timestamp":"2026-11-01 09:15:00","Contents":"a"#,
            " ",
            r#""}]"#,
        ],
    ),
    (
        "spaces of a Slack text",
        [
            r#"[{"type":"message","user":"U9","ts":"1793524500.0","text":"a"#,
            " ",
            r#""}]"#,
        ],
    ),
    (
        "line ends of a block of code",
        [
            r#"[{"Timestamp":"2026-11-01 09:15:00","Contents":"```a"#,
            r"\n",
            r#"```"}]"#,
        ],
    ),
    (
        "files of a message",
        [
            r#"[{"Timestamp":"2026-11-01 09:15:00","Contents":"a","Attachments":""#,
            "a ",
            r#""}]"#,
        ],
    ),
    (
        "the address of a file",
        [
            r#"[{"Timestamp":"2026-11-01 09:15:00","Contents":"a","Attachments":""#,
            "a",
            r#""}]"#,
        ],
    ),
];

#[test]
fn exports_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let sizes = [60_000, 600_000];
    let notes = LONG.into_iter().flat_map(|(name, parts)| {
        sizes.map(|len| (format!("{name}, {len} bytes"), repeat_part(parts, len)))
    });
    let chats = MESSAGES.into_iter().flat_map(|(name, parts)| {
        sizes.map(|len| {
            let messages = String::from_utf8(repeat_part(parts, len)).expect("the parts are text");
            [
                (format!("Slack, {name}, {len} bytes"), slack_day(&messages)),
                (
                    format!("Discord, {name}, {len} bytes"),
                    discord_messages(&messages),
                ),
            ]
        })
    });
    let files: Vec<_> = notes.chain(chats.flatten()).collect();
    check_no_host_error(module(PACK), &files);
}

#[test]
fn damaged_exports_end_with_a_status_at_each_fuel() {
    let files = [
        ("ENEX", fixtures::ENEX.as_bytes().to_vec()),
        ("Slack", fixtures::slack()),
        ("Discord", fixtures::discord()),
    ];
    let files = files.into_iter();
    let files = files.flat_map(|(name, file)| damaged_files(name, &file));
    let entities = [60_000, 200_000].map(|len| {
        let name = format!("an entity of {len} bytes");
        (name, repeat_part(LONG_ENTITY, len))
    });
    check_each_fuel(module(PACK), &files.chain(entities).collect::<Vec<_>>());
}

//! Long and damaged messages in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{
    check_each_fuel, check_no_host_error, damaged_files, module, repeat_part,
};

const PACK: &str = "weavon-plugin-mail";

/// The start of a file, the part that the file has many times, and its end.
const LONG: [(&str, [&str; 3]); 13] = [
    ("words", ["Subject: T\n\n", "word ", ""]),
    (
        "empty lines in an mbox file",
        [
            "From a@b Tue Mar  5 14:30:00 2024\nSubject: a\n\n",
            "\n",
            "",
        ],
    ),
    (
        "quoted lines in an mbox file",
        [
            "From a@b Tue Mar  5 14:30:00 2024\nSubject: a\n\n",
            ">From b\n",
            "",
        ],
    ),
    (
        "HTML paragraphs",
        ["Content-Type: text/html\n\n", "<p>a b</p>", ""],
    ),
    (
        "base64 lines",
        [
            "Content-Type: text/plain\nContent-Transfer-Encoding: base64\n\n",
            "YWJjIGRlZiBnaGkgamtsCg==\n",
            "",
        ],
    ),
    (
        "quoted-printable lines",
        [
            "Content-Type: text/plain\nContent-Transfer-Encoding: quoted-printable\n\n",
            "=41=42 =\n",
            "",
        ],
    ),
    ("header fields", ["From: a@b\n", "X-A#: b\n", "\nbody\n"]),
    (
        "encoded words",
        ["From: a@b\nSubject:", " =?UTF-8?Q?a=20b?=", "\n\nbody\n"],
    ),
    (
        "letters of an encoded word",
        ["From: a@b\nSubject: =?UTF-8?Q?", "=20", "?=\n\nbody\n"],
    ),
    (
        "spaces of a date",
        ["From: a@b\nDate: Tue, 5 Mar", " ", "\n\nbody\n"],
    ),
    (
        "letters of a file name",
        [
            "Content-Disposition: attachment; filename=\"",
            "a",
            "\"\n\nbody\n",
        ],
    ),
    (
        "parts",
        [
            "Content-Type: multipart/mixed; boundary=\"b\"\n\n",
            "--b\nContent-Disposition: attachment; filename=\"f#\"\n\na\n",
            "--b--\n",
        ],
    ),
    (
        "attached messages",
        [
            "Subject: M\n",
            "Content-Type: message/rfc822\n\n",
            "Subject: x\n\ny",
        ],
    ),
];

#[test]
fn messages_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let files = LONG.into_iter().flat_map(|(name, parts)| {
        [60_000, 600_000].map(|len| (format!("{name}, {len} bytes"), repeat_part(parts, len)))
    });
    let subject = fixtures::cfb(vec![
        fixtures::properties(32, &[]),
        fixtures::unicode(0x0037, &"a b ".repeat(190_000)),
    ]);
    let subject = [("a long subject in Outlook".to_owned(), subject)];
    check_no_host_error(module(PACK), &files.chain(subject).collect::<Vec<_>>());
}

#[test]
fn damaged_messages_end_with_a_status_at_each_fuel() {
    let files = [
        ("an Outlook message", fixtures::msg()),
        ("a TNEF file", fixtures::tnef()),
        ("a message", fixtures::eml()),
    ];
    let files = files.into_iter();
    let files = files.flat_map(|(name, file)| damaged_files(name, &file));
    check_each_fuel(module(PACK), &files.collect::<Vec<_>>());
}

#[test]
fn long_outlook_messages_end_with_a_status_at_each_fuel() {
    const CODEPAGE_UTF8: (u32, u64) = (0x3FDE_0003, 65_001);
    let text = "\u{436}\u{20AC}\u{65E5}".repeat(25_000);
    let message = |body| {
        fixtures::cfb(vec![
            fixtures::properties(32, &[CODEPAGE_UTF8]),
            fixtures::unicode(0x0037, "Subject"),
            body,
        ])
    };
    let files = [
        ("many attachments", fixtures::msg_with(400)),
        (
            "a text in UTF-8",
            message(fixtures::stream("__substg1.0_10130102", text.as_str())),
        ),
        (
            "a text in UTF-16",
            message(fixtures::unicode(0x1000, &text)),
        ),
    ];
    let files = files.map(|(name, file)| (name.to_owned(), file));
    check_each_fuel(module(PACK), &files);
}

#[test]
fn a_mail_folder_with_a_long_path_ends_with_a_status_at_each_fuel() {
    let path = format!("cur{}1", "/".repeat(60_000));
    let message = fixtures::short_message("S", "a");
    let folder = fixtures::tar_with_long_path(&path, message.as_bytes());
    check_each_fuel(module(PACK), &[("a long path".to_owned(), folder)]);
}

/// The text has the first bytes of long characters and not their other bytes.
#[test]
fn a_message_with_wrong_characters_ends_with_a_status_at_each_fuel() {
    let header = b"Subject: S\nContent-Type: text/plain; charset=utf-8\n\n";
    let file = [header, [0xE1; 182_000].as_slice()].concat();
    check_each_fuel(module(PACK), &[("wrong characters".to_owned(), file)]);
}

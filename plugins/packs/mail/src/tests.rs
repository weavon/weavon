//! Tests of the whole plugin on the host. Each test gives the plugin an
//! input and reads the outline of its Pandoc JSON output.

#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

use weavon_plugin_sdk::{Failure, run_on_bytes};

use fixtures::*;

fn convert(input: &[u8]) -> String {
    let run = run_on_bytes(crate::run, input);
    assert_eq!(
        run.status,
        0,
        "the plugin fails on {:?}",
        String::from_utf8_lossy(&input[..input.len().min(64)])
    );
    canonical_outline(&run.output)
}

fn status(input: &[u8]) -> i32 {
    run_on_bytes(crate::run, input).status
}

#[test]
fn msg_gives_the_fields_body_and_attachment() {
    assert_eq!(convert(&msg()), MSG_OUTLINE);
}

#[test]
fn tnef_gives_the_fields_body_and_attachment() {
    assert_eq!(convert(&tnef()), TNEF_OUTLINE);
}

#[test]
fn eml_decodes_the_header_body_and_attachment() {
    assert_eq!(convert(&eml()), EML_OUTLINE);
}

#[test]
fn mbox_gives_each_message_under_a_heading() {
    let messages = [
        short_message(
            "First",
            "One line.\nFrom the start, quoted.\n\nFrom here too.",
        ),
        short_message("Second", "> quoted line\n> > deeper\nreply"),
    ];
    assert_eq!(
        convert(&mbox(&messages)),
        "\
h1: First
From: alice@example.com
para: One line.\\nFrom the start, quoted.
para: From here too.
h1: Second
From: alice@example.com
> para: quoted line
> > para: deeper
para: reply"
    );
}

#[test]
fn maildir_tar_gives_the_messages_of_cur_and_new_in_name_order() {
    let second = short_message("Second", "Body two.");
    let first = short_message("First", "Body one.");
    let skipped = short_message("Skipped", "Not a message file.");
    let archive = tar(&[
        ("Maildir/", b""),
        ("Maildir/new/1700000002.M2P1.host", second.as_bytes()),
        ("Maildir/cur/1700000001.M1P1.host:2,S", first.as_bytes()),
        ("Maildir/tmp/1700000003.M3P1.host", skipped.as_bytes()),
        ("Maildir/cur/.hidden", skipped.as_bytes()),
    ]);
    assert_eq!(
        convert(&archive),
        "\
h1: First
From: alice@example.com
para: Body one.
h1: Second
From: alice@example.com
para: Body two."
    );
}

#[test]
fn html_body_becomes_paragraphs_of_text() {
    let message = "Subject: Hi\nContent-Type: text/html\n\n<html><head><style>p{}</style></head>\
        <body><p>One &amp; two</p><script>x()</script><p>Three&nbsp;four</p></body></html>";
    assert_eq!(
        convert(message.as_bytes()),
        "meta title: Hi\npara: One & two\npara: Three\u{a0}four"
    );
}

#[test]
fn unknown_input_is_refused() {
    assert_eq!(status(b"%PDF-1.7\n"), Failure::UnknownFormat.status());
    assert_eq!(status(b""), Failure::UnknownFormat.status());
}

#[test]
fn compound_file_without_message_properties_is_unknown() {
    let document = cfb(vec![stream("WordDocument", vec![0; 64])]);
    assert_eq!(status(&document), Failure::UnknownFormat.status());
}

#[test]
fn truncated_msg_is_malformed() {
    let file = msg();
    for len in [8, 512, 1024, file.len() / 2, file.len() - 512] {
        assert_eq!(
            status(&file[..len]),
            Failure::Malformed.status(),
            "length {len}"
        );
    }
}

#[test]
fn msg_with_too_many_directory_entries_passes_the_cap() {
    let file = msg_with(crate::MAX_ATTACHMENTS as u32 + 1);
    assert_eq!(status(&file), Failure::Limit.status());
}

#[test]
fn tnef_with_a_bad_checksum_is_malformed() {
    let mut file = tnef();
    let subject = file
        .windows(7)
        .position(|window| window == b"Quarter")
        .expect("the subject is in the file");
    file[subject] = b'q';
    assert_eq!(status(&file), Failure::Malformed.status());
}

#[test]
fn tnef_with_a_length_past_the_end_is_malformed() {
    let mut file = tnef();
    file.extend(tnef_record(1, 0x0001_8004, b"x"));
    let len = file.len();
    file[len - 7..len - 3].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(status(&file), Failure::Malformed.status());
}

#[test]
fn tnef_with_too_many_attachments_passes_the_cap() {
    let mut file = tnef();
    for _ in 0..=crate::MAX_ATTACHMENTS {
        file.extend(tnef_record(2, 0x0006_9002, &[0; 14]));
    }
    assert_eq!(status(&file), Failure::Limit.status());
}

#[test]
fn truncated_tar_is_malformed() {
    let message = short_message("First", "Body one.");
    let archive = tar(&[("Maildir/cur/1", message.as_bytes())]);
    assert_eq!(status(&archive[..600]), Failure::Malformed.status());
}

#[test]
fn each_prefix_of_each_fixture_ends_without_a_panic() {
    let message = short_message("First", "Body.");
    let inputs = [
        msg(),
        tnef(),
        eml(),
        mbox(&[message.clone(), message.clone()]),
        tar(&[("cur/1", message.as_bytes())]),
    ];
    for input in inputs {
        for len in (0..input.len()).step_by(7) {
            let run = run_on_bytes(crate::run, &input[..len]);
            if run.status == 0 {
                canonical_outline(&run.output);
            }
        }
    }
}

#[test]
fn output_is_the_same_for_each_run() {
    let first = run_on_bytes(crate::run, &msg()).output;
    let second = run_on_bytes(crate::run, &msg()).output;
    assert_eq!(first, second);
}

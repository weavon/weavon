use super::{crlf, parse};
use crate::message::{Disposition, MessageWarning, TransferEncoding};

#[test]
fn a_plain_utf8_message_gives_its_headers_and_text() {
    let message = parse(&crlf(
        "From: Ana <ana@example.org>\nSubject: Grüße\nContent-Type: text/plain; charset=utf-8\n\nHallo Köln.\n",
    ));
    assert_eq!(message.from(), Some("Ana <ana@example.org>"));
    assert_eq!(message.subject(), Some("Grüße"));
    assert_eq!(message.text_body().unwrap().text(), "Hallo Köln.\r\n");
    assert_eq!(message.parts().len(), 1);
    assert_eq!(message.root().path, "1");
    assert!(message.warnings().is_empty());
}

#[test]
fn lf_and_crlf_line_breaks_give_the_same_headers() {
    let text = "Subject: One\nX-Two: 2\n\nBody\n";
    let lf = parse(text);
    let crlf = parse(&crlf(text));
    assert_eq!(lf.headers(), crlf.headers());
    assert_eq!(lf.root().body, b"Body\n");
    assert_eq!(crlf.root().body, b"Body\r\n");
}

#[test]
fn a_folded_field_unfolds_and_its_folds_become_one_space() {
    let message = parse(&crlf("Subject: one\n  two\n\tthree\n\nx"));
    let subject = message.header("subject").unwrap();
    assert_eq!(subject.raw_value, "one  two\tthree");
    assert_eq!(subject.decoded_value, "one two three");
}

#[test]
fn field_names_match_without_case_and_allow_space_before_the_colon() {
    let message = parse("SUBJECT : Hi\nmessage-id: <a@b>\n\n");
    assert_eq!(message.header("Subject").unwrap().name, "SUBJECT");
    assert_eq!(message.subject(), Some("Hi"));
    assert_eq!(message.message_id(), Some("<a@b>"));
}

#[test]
fn the_message_accessors_read_their_fields() {
    let message = parse(&crlf(
        "To: a@example.org\nCc: b@example.org\nDate: Tue, 1 Dec 2026 10:00:00 +0000\nIn-Reply-To: <x@y>\nContent-Type: Text/HTML; Charset=\"UTF-8\"\n\n<p>x</p>",
    ));
    assert_eq!(message.to(), Some("a@example.org"));
    assert_eq!(message.cc(), Some("b@example.org"));
    assert_eq!(message.date(), Some("Tue, 1 Dec 2026 10:00:00 +0000"));
    assert_eq!(message.in_reply_to(), Some("<x@y>"));
    assert!(message.content_type().is("text", "html"));
    assert_eq!(message.content_type().param("charset"), Some("UTF-8"));
    assert_eq!(message.html_body().unwrap().text(), "<p>x</p>");
    assert!(message.text_body().is_none());
}

#[test]
fn a_base64_encoded_word_decodes() {
    let message = parse("Subject: =?UTF-8?B?5pel5pys6Kqe44Gu44OG44K544OI?=\n\n");
    assert_eq!(message.subject(), Some("日本語のテスト"));
}

#[test]
fn a_q_encoded_word_decodes_underscores_and_octets() {
    let message = parse("Subject: =?utf-8?q?caf=C3=A9_au_lait?=\n\n");
    assert_eq!(message.subject(), Some("café au lait"));
}

#[test]
fn white_space_between_adjacent_encoded_words_goes_away() {
    let message = parse("Subject: =?UTF-8?Q?Gr=C3=BC?=\n =?UTF-8?Q?=C3=9Fe?=   =?UTF-8?Q?_x?=\n\n");
    assert_eq!(message.subject(), Some("Grüße x"));
}

#[test]
fn white_space_between_an_encoded_word_and_text_stays() {
    let message = parse("Subject: Re:  =?UTF-8?Q?caf=C3=A9?=  ok\n\n");
    assert_eq!(message.subject(), Some("Re:  café  ok"));
}

#[test]
fn a_character_split_over_two_encoded_words_decodes() {
    let message = parse("Subject: =?UTF-8?Q?=E6=97?= =?UTF-8?Q?=A5?=\n\n");
    assert_eq!(message.subject(), Some("日"));
}

#[test]
fn adjacent_encoded_words_in_two_character_sets_both_decode() {
    let message = parse("Subject: =?ISO-8859-1?Q?=E9?= =?UTF-8?B?4oKsIHByaWNl?=\n\n");
    assert_eq!(message.subject(), Some("é€ price"));
}

#[test]
fn windows_1252_octets_in_an_encoded_word_decode() {
    let message = parse("Subject: =?windows-1252?Q?=80_=93hi=94_=81?=\n\n");
    assert_eq!(message.subject(), Some("€ \u{201C}hi\u{201D} \u{FFFD}"));
}

#[test]
fn an_encoded_word_with_a_language_and_lowercase_letters_decodes() {
    let message = parse("Subject: =?utf-8*en?b?SGVsbG8sIHdvcmxkIQ==?=\n\n");
    assert_eq!(message.subject(), Some("Hello, world!"));
}

#[test]
fn an_unknown_character_set_decodes_as_utf8_with_a_warning() {
    let message = parse("Subject: =?x-unknown?Q?a=C3=A9=FF?=\n\n");
    assert_eq!(message.subject(), Some("aé\u{FFFD}"));
    assert_eq!(
        message.warnings(),
        [MessageWarning::UnknownCharset {
            path: "1".into(),
            charset: "x-unknown".into()
        }]
    );
}

#[test]
fn malformed_encoded_words_stay_as_text() {
    for text in [
        "=?utf-8?x?abc?=",
        "=?utf-8?q?a b?=",
        "=??q?abc?=",
        "=?utf-8?q?abc",
    ] {
        let message = parse(&format!("Subject: {text}\n\n"));
        assert_eq!(message.subject(), Some(text));
    }
}

#[test]
fn content_type_parameters_take_quoted_strings_and_skip_comments() {
    let message = parse(
        "Content-Type: TEXT/Plain; charset=us-ascii (Plain text); format=\"flo\\\"wed\"; delsp=yes\n\nx",
    );
    let content_type = message.content_type();
    assert_eq!(
        (
            content_type.media_type.as_str(),
            content_type.subtype.as_str()
        ),
        ("text", "plain")
    );
    assert_eq!(content_type.param("CHARSET"), Some("us-ascii"));
    assert_eq!(content_type.param("format"), Some("flo\"wed"));
    assert_eq!(content_type.param("delsp"), Some("yes"));
}

#[test]
fn rfc_2231_continuations_join_in_index_order() {
    let message = parse(
        "Content-Type: application/pdf\nContent-Disposition: attachment;\n filename*1=\"port 2026.pdf\";\n filename*0=\"Annual re\"\n\nx",
    );
    assert_eq!(
        message.root().filename.as_deref(),
        Some("Annual report 2026.pdf")
    );
}

#[test]
fn an_rfc_2231_extended_value_decodes_its_percent_octets() {
    let message = parse(
        "Content-Type: text/plain\nContent-Disposition: attachment; filename*=UTF-8''%E2%82%AC%20rates.txt\n\nx",
    );
    assert_eq!(message.root().filename.as_deref(), Some("€ rates.txt"));
}

#[test]
fn rfc_2231_extended_and_plain_pieces_mix_and_win_over_the_plain_name() {
    let message = parse(
        "Content-Disposition: attachment; filename=\"fallback.txt\";\n filename*0*=iso-8859-1'de'Gr%FC%DFe; filename*1=\"_und_\"; filename*2*=%E9.txt\n\nx",
    );
    assert_eq!(message.root().filename.as_deref(), Some("Grüße_und_é.txt"));
}

#[test]
fn encoded_words_in_a_quoted_file_name_decode() {
    let message = parse(
        "Content-Type: application/pdf; name=\"=?UTF-8?B?V2Vla2x5IHJlcG9ydCDigqwucGRm?=\"\n\nx",
    );
    assert_eq!(
        message.root().filename.as_deref(),
        Some("Weekly report €.pdf")
    );
}

#[test]
fn a_content_type_without_a_subtype_falls_back_to_text_plain() {
    for value in ["text", "/plain", "text/", "te xt/plain", ""] {
        let message = parse(&format!("Content-Type: {value}\n\nx"));
        assert!(message.content_type().is("text", "plain"), "{value}");
    }
}

#[test]
fn a_message_with_only_headers_has_an_empty_body() {
    let message = parse("Subject: only\r\nX-A: b\r\n");
    assert_eq!(message.subject(), Some("only"));
    assert_eq!(message.headers().len(), 2);
    assert!(message.root().body.is_empty());
}

#[test]
fn a_message_with_an_empty_body_has_no_bytes() {
    let message = parse("Subject: empty\r\n\r\n");
    assert!(message.root().body.is_empty());
    assert_eq!(message.text_body().unwrap().text(), "");
}

#[test]
fn zero_bytes_give_one_empty_text_part() {
    let message = parse("");
    assert!(message.headers().is_empty());
    assert!(message.content_type().is("text", "plain"));
    assert!(message.root().body.is_empty());
    assert!(message.subject().is_none());
}

#[test]
fn a_line_that_is_not_a_field_starts_the_body_with_a_warning() {
    let message = parse("Subject: x\nthis is text\nmore: text\n");
    assert_eq!(message.headers().len(), 1);
    assert_eq!(message.root().body, b"this is text\nmore: text\n");
    assert_eq!(
        message.warnings(),
        [MessageWarning::MalformedHeader { path: "1".into() }]
    );
}

#[test]
fn nul_bytes_and_bytes_that_are_not_utf8_in_headers_do_not_fail() {
    let message = super::parse_bytes(b"Subject: a\0b\xFF\xFEc\nX\0Bad: y\n\nbody");
    assert_eq!(message.subject(), Some("a\0b\u{FFFD}\u{FFFD}c"));
    assert_eq!(message.root().body, b"X\0Bad: y\n\nbody");
}

#[test]
fn dispositions_decide_which_parts_are_attachments() {
    let message = parse(&crlf(
        "Content-Type: multipart/mixed; boundary=b\n\n--b\nContent-Type: image/png\nContent-Disposition: inline; filename=a.png\n\nA\n--b\nContent-Disposition: attachment\n\nB\n--b\nContent-Type: text/plain; name=c.txt\n\nC\n--b\nContent-Disposition: form-data\n\nD\n--b--\n",
    ));
    let parts = message.parts();
    assert_eq!(parts[1].disposition, Some(Disposition::Inline));
    assert_eq!(parts[2].disposition, Some(Disposition::Attachment));
    assert_eq!(
        parts[4].disposition,
        Some(Disposition::Other("form-data".into()))
    );
    let attachments: Vec<&str> = message
        .attachments()
        .map(|part| part.path.as_str())
        .collect();
    assert_eq!(attachments, ["1.2", "1.3"]);
    assert_eq!(message.text_body().unwrap().path, "1.4");
}

#[test]
fn a_boundary_that_looks_like_an_encoded_word_keeps_its_characters() {
    let message = parse(&crlf(
        "Content-Type: multipart/mixed; boundary=\"=?a?q?b?=\"\n\n--=?a?q?b?=\nContent-Disposition: attachment; filename=\"=?utf-8?Q?hello_world.txt?=\"\n\nA\n--=?a?q?b?=--\n",
    ));
    assert_eq!(message.content_type().param("boundary"), Some("=?a?q?b?="));
    let parts = message.parts();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].body, b"A");
    assert_eq!(parts[1].filename.as_deref(), Some("hello world.txt"));
    assert_eq!(message.warnings(), []);
}

#[test]
fn parameters_other_than_file_names_keep_their_encoded_words() {
    let message = parse(
        "Content-Type: text/plain; charset=\"=?utf-8?Q?us-ascii?=\"; x-tag=\"=?utf-8?Q?t?=\"\n\nx",
    );
    assert_eq!(
        message.root().charset.as_deref(),
        Some("=?utf-8?Q?us-ascii?=")
    );
    assert_eq!(message.content_type().param("x-tag"), Some("=?utf-8?Q?t?="));
}

#[test]
fn comments_in_mime_fields_are_not_part_of_the_values() {
    let message = parse(&crlf(
        "Content-Type: multipart/mixed (comment); boundary=b\n\n--b\nContent-Type: text/plain (Plain text); charset=utf-8\nContent-Disposition: attachment (PDF); filename=a.pdf\nContent-Transfer-Encoding: base64 (RFC 2045)\n\naGk=\n--b\nContent-Type: text/plain; charset=utf-8 (note; foo=bar)\n\nx\n--b\nContent-Type: text/plain; (comment) charset=utf-8\n\ny\n--b--\n",
    ));
    assert!(message.content_type().is("multipart", "mixed"));
    let parts = message.parts();
    assert_eq!(parts.len(), 4);
    assert!(parts[1].content_type.is("text", "plain"));
    assert_eq!(parts[1].charset.as_deref(), Some("utf-8"));
    assert_eq!(parts[1].disposition, Some(Disposition::Attachment));
    assert_eq!(parts[1].filename.as_deref(), Some("a.pdf"));
    assert_eq!(parts[1].transfer_encoding, TransferEncoding::Base64);
    assert_eq!(parts[1].body, b"hi");
    let charset = [("charset".to_owned(), "utf-8".to_owned())];
    assert_eq!(parts[2].content_type.params, charset);
    assert_eq!(parts[3].content_type.params, charset);
    assert_eq!(message.warnings(), []);
}

#[test]
fn comments_nest_and_quoted_strings_keep_their_parentheses() {
    let message = parse(
        "Content-Type: text/plain; name=\"a (1).txt\" (outer (inner \\) x=y) z=w); format=flowed\n\nx",
    );
    assert_eq!(
        message.content_type().params,
        [
            ("name".to_owned(), "a (1).txt".to_owned()),
            ("format".to_owned(), "flowed".to_owned())
        ]
    );
}

#[test]
fn a_token_keeps_each_token_character_and_a_quoted_string_each_tspecial() {
    const TSPECIALS: &str = "()<>@,;:\\\"/[]?=";
    let token: String = (0x21u8..0x7f)
        .map(char::from)
        .filter(|c| !TSPECIALS.contains(*c))
        .collect();
    let quoted = format!("a {TSPECIALS} b");
    let escaped = quoted.replace('\\', "\\\\").replace('"', "\\\"");
    for layout in [
        "x={T};y=\"{Q}\";z={T}",
        " x = {T} ;\ty = \"{Q}\"\n ; z\t=\t{T} ",
        "x={T}(c; w=v);y=\"{Q}\" (c) ;z={T}(c)",
    ] {
        let params = layout.replace("{T}", &token).replace("{Q}", &escaped);
        let message = parse(&format!("Content-Type: text/plain;{params}\n\nx"));
        let expected = [("x", &token), ("y", &quoted), ("z", &token)]
            .map(|(name, value)| (name.to_owned(), value.clone()));
        assert_eq!(message.content_type().params, expected, "{params}");
    }
}

#[test]
fn an_unquoted_boundary_with_tspecials_keeps_them_and_splits_the_parts() {
    let message = parse(
        "Content-Type: multipart/mixed; boundary=----=_Part_0_1\n\n------=_Part_0_1\n\nA\n------=_Part_0_1\n\nB\n------=_Part_0_1--\n",
    );
    let bodies: Vec<_> = message.parts().iter().map(|part| &part.body[..]).collect();
    assert_eq!(bodies, [&b""[..], b"A", b"B"]);
}

#[test]
fn rfc_2231_names_without_a_base_or_with_a_bad_section_number_are_skipped() {
    let message = parse(
        "Content-Type: text/plain; *=a; *0=b; charset=utf-8\nContent-Disposition: attachment; filename=plain.txt; filename*00=x; filename*+1=y; filename**=z\n\nx",
    );
    assert_eq!(
        message.content_type().params,
        [("charset".to_owned(), "utf-8".to_owned())]
    );
    assert_eq!(message.root().filename.as_deref(), Some("plain.txt"));
}

#[test]
fn a_standalone_extended_value_does_not_join_the_sections() {
    let message = parse("Content-Disposition: attachment; filename*=utf-8''a; filename*1=b\n\nx");
    assert_eq!(message.root().filename.as_deref(), Some("a"));
}

#[test]
fn only_section_0_names_the_character_set() {
    let message = parse("Content-Disposition: attachment; filename*1*=it's%20a'test.txt\n\nx");
    assert_eq!(message.root().filename.as_deref(), Some("it's a'test.txt"));
    assert_eq!(message.warnings(), []);
}

#[test]
fn an_encoded_word_with_space_in_its_character_set_or_bad_base64_stays_as_text() {
    for text in ["=?utf-8*en bad?Q?hi?=", "=?utf-8?B?!!!?=", "=?utf-8?B?Z?="] {
        let message = parse(&format!("Subject: {text}\n\n"));
        assert_eq!(message.subject(), Some(text));
    }
}

#[test]
fn only_spaces_and_tabs_can_come_before_the_colon() {
    for name in ["Subject\x0c", "Subject\r"] {
        let message = parse(&format!("{name}: x\n\nbody"));
        assert_eq!(message.subject(), None, "{name:?}");
        assert_eq!(
            message.warnings(),
            [MessageWarning::MalformedHeader { path: "1".into() }]
        );
    }
    assert_eq!(parse("Subject \t: x\n\n").subject(), Some("x"));
}

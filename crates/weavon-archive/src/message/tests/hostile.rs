use weavon_core::byte_source::SliceSource;
use weavon_core::{Limits, Severity};

use super::crlf;
use crate::message::{Message, MessageError, MessageLimits, MessageWarning};

fn limits() -> MessageLimits {
    MessageLimits::default()
}

fn error(input: &str, limits: MessageLimits) -> MessageError {
    Message::parse(input.as_bytes(), limits).unwrap_err()
}

fn nested_multiparts(levels: usize) -> String {
    let mut text = String::new();
    for level in 0..levels {
        text.push_str(&format!(
            "Content-Type: multipart/mixed; boundary=b{level}\r\n\r\n--b{level}\r\n"
        ));
    }
    text.push_str("\r\nleaf");
    for level in (0..levels).rev() {
        text.push_str(&format!("\r\n--b{level}--"));
    }
    text
}

fn nested_messages(levels: usize) -> String {
    "Content-Type: message/rfc822\r\n\r\n".repeat(levels) + "\r\nleaf"
}

fn path(depth: usize) -> String {
    vec!["1"; depth + 1].join(".")
}

#[test]
fn deep_multipart_nesting_fails_with_too_deep() {
    let error = error(&nested_multiparts(10_000), limits());
    assert_eq!(
        error,
        MessageError::TooDeep {
            path: path(16),
            limit: 16
        }
    );
}

#[test]
fn deep_message_nesting_fails_with_too_deep() {
    let error = error(&nested_messages(10_000), limits());
    assert_eq!(
        error,
        MessageError::TooDeep {
            path: path(16),
            limit: 16
        }
    );
}

#[test]
fn nesting_at_the_depth_limit_parses_and_one_more_level_fails() {
    let limits = MessageLimits {
        max_depth: 3,
        ..limits()
    };
    let message = Message::parse(nested_multiparts(3).as_bytes(), limits).unwrap();
    let leaf = message.parts().last().unwrap();
    assert_eq!(leaf.path, path(3));
    assert_eq!(leaf.body, b"leaf");
    assert_eq!(
        error(&nested_multiparts(4), limits),
        MessageError::TooDeep {
            path: path(3),
            limit: 3
        }
    );

    let message = Message::parse(nested_messages(3).as_bytes(), limits).unwrap();
    let mut inner = &message;
    for _ in 0..3 {
        inner = inner.root().nested_message.as_deref().unwrap();
    }
    assert_eq!(inner.root().path, path(3));
    assert_eq!(inner.root().body, b"leaf");
    assert!(matches!(
        error(&nested_messages(4), limits),
        MessageError::TooDeep { limit: 3, .. }
    ));
}

#[test]
fn a_raised_depth_limit_parses_deep_nesting_without_recursion() {
    let limits = MessageLimits {
        max_depth: usize::MAX,
        ..limits()
    };
    let message = Message::parse(nested_multiparts(2_000).as_bytes(), limits).unwrap();
    assert_eq!(message.parts().len(), 2_001);
    assert_eq!(message.parts().last().unwrap().body, b"leaf");
}

#[test]
fn more_parts_than_the_limit_fail() {
    let input = crlf("Content-Type: multipart/mixed; boundary=b\n\n--b\n\nA\n--b\n\nB\n--b--\n");
    let at_limit = MessageLimits {
        max_parts: 3,
        ..limits()
    };
    assert_eq!(
        Message::parse(input.as_bytes(), at_limit)
            .unwrap()
            .parts()
            .len(),
        3
    );
    let below = MessageLimits {
        max_parts: 2,
        ..limits()
    };
    assert_eq!(
        error(&input, below),
        MessageError::TooManyParts { limit: 2 }
    );
}

#[test]
fn a_flood_of_delimiter_lines_stops_at_the_part_limit() {
    let input = format!(
        "Content-Type: multipart/mixed; boundary=b\n\n{}",
        "--b\n".repeat(50_000)
    );
    let limits = MessageLimits {
        max_parts: 1_000,
        ..limits()
    };
    assert_eq!(
        error(&input, limits),
        MessageError::TooManyParts { limit: 1_000 }
    );
}

#[test]
fn a_body_larger_than_the_part_limit_fails() {
    let limits = MessageLimits {
        max_part_bytes: 10,
        ..limits()
    };
    let fits = Message::parse(b"\n0123456789", limits).unwrap();
    assert_eq!(fits.root().body, b"0123456789");
    for input in [
        "\n0123456789A",
        "Content-Transfer-Encoding: base64\n\nMDEyMzQ1Njc4OUE=",
        "Content-Transfer-Encoding: quoted-printable\n\n0123456789=41",
    ] {
        assert_eq!(
            error(input, limits),
            MessageError::PartTooLarge {
                path: "1".into(),
                limit: 10
            },
            "{input}"
        );
    }
}

#[test]
fn bodies_larger_together_than_the_decoded_limit_fail() {
    let limits = MessageLimits {
        max_part_bytes: 8,
        max_decoded_bytes: 10,
        ..limits()
    };
    let input =
        crlf("Content-Type: multipart/mixed; boundary=b\n\n--b\n\n123456\n--b\n\n123456\n--b--\n");
    assert_eq!(
        error(&input, limits),
        MessageError::TotalTooLarge { limit: 10 }
    );
}

#[test]
fn a_header_section_larger_than_the_limit_fails() {
    let limits = MessageLimits {
        max_header_bytes: 64,
        ..limits()
    };
    let input = format!("Subject: {}\n\nbody", "x".repeat(100));
    assert_eq!(
        error(&input, limits),
        MessageError::HeaderTooLarge {
            path: "1".into(),
            limit: 64
        }
    );
    let folded = format!("Subject: x\n{}\n\nbody", " y\n".repeat(30));
    assert!(matches!(
        error(&folded, limits),
        MessageError::HeaderTooLarge { .. }
    ));
}

#[test]
fn a_long_body_line_after_a_header_without_a_blank_line_is_the_body() {
    let limits = MessageLimits {
        max_header_bytes: 64,
        ..limits()
    };
    let line = "y".repeat(200);
    let message = Message::parse(format!("Subject: x\n{line}\n").as_bytes(), limits).unwrap();
    assert_eq!(message.subject(), Some("x"));
    assert_eq!(message.root().body, format!("{line}\n").as_bytes());
    assert_eq!(
        message.warnings(),
        [MessageWarning::MalformedHeader { path: "1".into() }]
    );
}

#[test]
fn the_header_fields_of_all_parts_count_toward_one_limit() {
    let limits = MessageLimits {
        max_headers: 3,
        ..limits()
    };
    assert!(Message::parse(b"A: 1\nB: 2\nC: 3\n\n", limits).is_ok());
    assert_eq!(
        error("A: 1\nB: 2\nC: 3\nD: 4\n\n", limits),
        MessageError::TooManyHeaders {
            path: "1".into(),
            limit: 3
        }
    );
    let multipart = |child: &str| {
        format!("Content-Type: multipart/mixed; boundary=b\n\n--b\n{child}\nx\n--b--\n")
    };
    assert!(Message::parse(multipart("A: 1\nB: 2\n").as_bytes(), limits).is_ok());
    assert_eq!(
        error(&multipart("A: 1\nB: 2\nC: 3\n"), limits),
        MessageError::TooManyHeaders {
            path: "1.1".into(),
            limit: 3
        }
    );
}

#[test]
fn a_field_full_of_unclosed_encoded_word_starts_stays_as_text() {
    let value = "=?a?b?x ".repeat(200_000);
    let limits = MessageLimits {
        max_header_bytes: usize::MAX,
        ..limits()
    };
    let message = Message::parse(format!("Subject: {value}\n\n").as_bytes(), limits).unwrap();
    assert_eq!(message.subject(), Some(value.trim_end()));
}

#[test]
fn a_content_type_with_many_parameters_keeps_each_one() {
    let params: String = (0..20_000).map(|index| format!("; p{index}=v")).collect();
    let message = Message::parse(
        format!("Content-Type: text/plain{params}\n\n").as_bytes(),
        limits(),
    )
    .unwrap();
    assert_eq!(message.content_type().params.len(), 20_000);
    assert_eq!(message.content_type().param("P19999"), Some("v"));
}

#[test]
fn input_larger_than_the_limit_fails_before_the_parse() {
    let limits = MessageLimits {
        max_input_bytes: 4,
        ..limits()
    };
    let expected = MessageError::InputTooLarge { size: 5, limit: 4 };
    assert_eq!(error("12345", limits), expected);
    let source = SliceSource(b"12345");
    assert_eq!(
        Message::parse_source(&source, limits).unwrap_err(),
        expected
    );
    assert!(Message::parse(b"1234", limits).is_ok());
}

#[test]
fn nul_bytes_stay_in_bodies_and_parameters() {
    let message = Message::parse(
        b"Content-Type: text/plain; name=\"a\0b\"\n\n\0\0text\0",
        limits(),
    )
    .unwrap();
    assert_eq!(message.root().body, b"\0\0text\0");
    assert_eq!(message.root().filename.as_deref(), Some("a\0b"));
}

#[test]
fn every_prefix_of_a_complex_message_parses() {
    let input = crlf(
        "Subject: =?UTF-8?B?5pel5pys6Kqe?= =?ISO-8859-1?Q?=E9?=\nContent-Type: multipart/mixed; boundary=\"o\"\n\npre\n--o\nContent-Type: text/plain; name*=utf-8''%E2%82%AC.txt\nContent-Transfer-Encoding: quoted-printable\n\na=3Db=\n c\n--o\nContent-Type: message/rfc822\nContent-Transfer-Encoding: base64\n\nU3ViamVjdDogSW5uZXINCg0KaGVsbG8gaW5uZXINCg==\n--o\nContent-Type: multipart/digest; boundary=d\n\n--d\n\nSubject: D\n\nd\n--d--\n--o--\n",
    );
    let bytes = input.as_bytes();
    for end in 0..=bytes.len() {
        let message = Message::parse(&bytes[..end], limits()).unwrap();
        assert!(!message.parts().is_empty());
    }
    let full = Message::parse(bytes, limits()).unwrap();
    assert_eq!(full.subject(), Some("日本語é"));
    assert_eq!(full.parts().len(), 5);
    assert_eq!(full.warnings(), []);
    assert_eq!(full.parts()[1].filename.as_deref(), Some("€.txt"));
}

#[test]
fn each_error_has_a_stable_diagnostic_code_and_a_plain_message() {
    let cases = [
        MessageError::InputTooLarge { size: 2, limit: 1 },
        MessageError::TooManyHeaders {
            path: "1".into(),
            limit: 1,
        },
        MessageError::HeaderTooLarge {
            path: "1".into(),
            limit: 1,
        },
        MessageError::TooManyParts { limit: 1 },
        MessageError::TooDeep {
            path: "1".into(),
            limit: 1,
        },
        MessageError::PartTooLarge {
            path: "1".into(),
            limit: 1,
        },
        MessageError::TotalTooLarge { limit: 1 },
    ];
    for error in cases {
        let entry = error.to_diagnostic_entry();
        assert_eq!(entry.diagnostic().code, "E_MESSAGE_LIMIT");
        assert_eq!(entry.diagnostic().message, error.to_string());
        assert!(!error.to_string().contains(':'));
    }
    let io = MessageError::Io {
        detail: "gone".into(),
    };
    assert_eq!(io.to_diagnostic_entry().diagnostic().code, "E_IO");
}

#[test]
fn limits_from_the_restricted_limits_follow_them() {
    let restricted = Limits::restricted();
    let limits = MessageLimits::from_limits(&restricted);
    assert_eq!(limits.max_input_bytes as u64, restricted.max_input_size);
    assert_eq!(limits.max_parts, restricted.max_archive_entries);
    assert_eq!(limits.max_depth, 16);
    assert_eq!(limits.max_decoded_bytes as u64, restricted.max_archive_size);
    assert_eq!(limits.max_part_bytes as u64, restricted.max_resource_size);
    let shallow = Limits {
        max_nesting_depth: 4,
        ..Limits::default()
    };
    assert_eq!(MessageLimits::from_limits(&shallow).max_depth, 4);
    assert_eq!(
        MessageLimits::default(),
        MessageLimits::from_limits(&Limits::default())
    );
}

fn wide_nesting(levels: usize, siblings: usize) -> String {
    let mut text = "\r\nleaf".to_owned();
    for level in (0..levels).rev() {
        let leaves = format!("--b{level}\r\n\r\nx\r\n").repeat(siblings);
        text = format!(
            "Content-Type: multipart/mixed; boundary=b{level}\r\n\r\n--b{level}\r\n{text}\r\n{leaves}--b{level}--"
        );
    }
    text
}

#[test]
fn queued_sibling_parts_count_toward_the_part_limit() {
    let limits = MessageLimits {
        max_parts: 32,
        max_depth: 16,
        ..limits()
    };
    assert_eq!(
        error(&wide_nesting(17, 14), limits),
        MessageError::TooManyParts { limit: 32 }
    );
    let deep = MessageLimits {
        max_depth: usize::MAX,
        ..limits
    };
    assert_eq!(
        error(&wide_nesting(200, 14), deep),
        MessageError::TooManyParts { limit: 32 }
    );
    let fits = MessageLimits {
        max_parts: 31,
        ..limits
    };
    assert_eq!(
        Message::parse(wide_nesting(2, 14).as_bytes(), fits)
            .unwrap()
            .parts()
            .len(),
        31
    );
}

#[test]
fn an_encapsulated_message_past_the_depth_limit_fails_before_its_body_decodes() {
    let limits = MessageLimits {
        max_depth: 0,
        max_part_bytes: 4,
        ..limits()
    };
    assert_eq!(
        error(
            "Content-Type: message/rfc822\r\n\r\nSubject: x\r\n\r\nbody",
            limits
        ),
        MessageError::TooDeep {
            path: "1".into(),
            limit: 0
        }
    );
}

#[test]
fn each_warning_has_a_stable_diagnostic_code_and_a_plain_message() {
    let path = || "1.2".to_owned();
    let cases = [
        (
            MessageWarning::MalformedHeader { path: path() },
            "W_MESSAGE_MALFORMED_HEADER",
        ),
        (
            MessageWarning::MissingBoundary { path: path() },
            "W_MESSAGE_MISSING_BOUNDARY",
        ),
        (
            MessageWarning::MissingCloseDelimiter { path: path() },
            "W_MESSAGE_MISSING_CLOSE_DELIMITER",
        ),
        (
            MessageWarning::MalformedBase64 { path: path() },
            "W_MESSAGE_MALFORMED_BASE64",
        ),
        (
            MessageWarning::MalformedQuotedPrintable { path: path() },
            "W_MESSAGE_MALFORMED_QUOTED_PRINTABLE",
        ),
        (
            MessageWarning::UnknownCharset {
                path: path(),
                charset: "x-mac".into(),
            },
            "W_MESSAGE_UNKNOWN_CHARSET",
        ),
    ];
    for (warning, code) in cases {
        assert_eq!(warning.code(), code);
        let entry = warning.to_diagnostic_entry();
        let diagnostic = entry.diagnostic();
        assert_eq!(diagnostic.code, code);
        assert_eq!(diagnostic.severity, Severity::Warning);
        assert_eq!(diagnostic.message, warning.to_string());
        assert!(!diagnostic.message.contains(':'));
    }
}

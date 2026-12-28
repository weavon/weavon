//! Redaction reads each Unicode spelling of a space, a hyphen and a quotation
//! mark as the ASCII character, in the search and in the check of the output.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::time::{Duration, Instant};

use weavon::MediaBag;
use weavon::ast::{Attr, Block, Pandoc};
use weavon::redact::{
    RedactOptions, RedactProfile, RedactionVerifier, redact_document_with_tokens,
};

fn term(value: &str) -> RedactOptions {
    RedactOptions {
        profile: RedactProfile::Metadata,
        terms: vec![value.to_owned()],
        ..RedactOptions::default()
    }
}

fn glob(value: &str) -> RedactOptions {
    RedactOptions {
        profile: RedactProfile::Metadata,
        patterns: vec![value.to_owned()],
        ..RedactOptions::default()
    }
}

fn detectors() -> RedactOptions {
    RedactOptions {
        typed_placeholders: true,
        ..RedactOptions::default()
    }
}

fn redacted(input: &str, options: &RedactOptions) -> String {
    let mut doc = Pandoc {
        blocks: vec![Block::code_block(Attr::default(), input.into())],
        ..Pandoc::default()
    };
    redact_document_with_tokens(&mut doc, &mut MediaBag::default(), options).unwrap();
    let [Block::CodeBlock(block)] = doc.blocks.as_slice() else {
        unreachable!("the redaction keeps the code block");
    };
    block.1.to_string()
}

fn leaks(output: &str, options: &RedactOptions, tokens: &[&str]) -> Vec<String> {
    let tokens: Vec<String> = tokens.iter().map(|&token| token.to_owned()).collect();
    let mut verifier = RedactionVerifier::new(options, &tokens, &[]).unwrap();
    let mut leaks = Vec::new();
    verifier.scan_text("doc", output, &mut leaks);
    leaks.into_iter().map(|leak| leak.category).collect()
}

/// Checks the search and the output check with the same text, so that the two
/// cannot disagree about a spelling.
fn assert_removed(input: &str, options: &RedactOptions, want: &str, category: &str) {
    assert_eq!(leaks(input, options, &[]), [category], "{input:?}");
    let output = redacted(input, options);
    assert_eq!(output, want, "{input:?}");
    assert!(leaks(&output, options, &[]).is_empty(), "{output:?}");
}

#[test]
fn a_term_matches_each_unicode_space() {
    for space in [
        '\u{A0}', '\u{1680}', '\u{2000}', '\u{2002}', '\u{2003}', '\u{2007}', '\u{2009}',
        '\u{200A}', '\u{202F}', '\u{205F}', '\u{3000}', '\u{2028}',
    ] {
        let text = format!("Dear Mr.{space}Smith, hello.");
        assert_removed(&text, &term("Mr. Smith"), "Dear [REDACTED], hello.", "TERM");
        assert_removed(
            "Dear Mr. Smith, hello.",
            &term(&format!("Mr.{space}Smith")),
            "Dear [REDACTED], hello.",
            "TERM",
        );
    }
    for text in ["A John\u{A0} Smith.", "A John \u{A0}\u{2009}Smith."] {
        assert_removed(text, &term("John Smith"), "A [REDACTED].", "TERM");
    }
    let folded = RedactOptions {
        case_insensitive: true,
        ..term("dr. jones")
    };
    assert_removed("See DR.\u{A0}Jones.", &folded, "See [REDACTED].", "TERM");
    assert_removed(
        "See Mr.\u{A0}Smith.",
        &glob("Mr. S*th"),
        "See [REDACTED].",
        "PATTERN",
    );
    assert_removed(
        "See Mr. Smith.",
        &glob("Mr.\u{A0}Sm\u{AD}?th"),
        "See [REDACTED].",
        "PATTERN",
    );
}

#[test]
fn a_term_matches_each_unicode_hyphen_and_an_invisible_character() {
    for hyphen in ['\u{2010}', '\u{2011}', '\u{2012}', '\u{2013}', '\u{2212}'] {
        let text = format!("Project AX{hyphen}12 end.");
        assert_removed(&text, &term("AX-12"), "Project [REDACTED] end.", "TERM");
        assert_removed(
            "Project AX-12 end.",
            &term(&format!("AX{hyphen}12")),
            "Project [REDACTED] end.",
            "TERM",
        );
    }
    for hidden in ['\u{AD}', '\u{200B}', '\u{200E}', '\u{2060}', '\u{FEFF}'] {
        let text = format!("Code Secret{hidden}code end.");
        assert_removed(&text, &term("Secretcode"), "Code [REDACTED] end.", "TERM");
        assert_removed(
            "Code Secretcode end.",
            &term(&format!("Secret{hidden}code")),
            "Code [REDACTED] end.",
            "TERM",
        );
    }
}

#[test]
fn a_term_matches_the_characters_of_smart_typography() {
    for (text, value) in [
        ("Ask O\u{2019}Brien now", "O'Brien"),
        ("Ask O'Brien now", "O\u{2019}Brien"),
        ("Ask \u{201C}Blue\u{201D} now", "\"Blue\""),
        ("Ask \u{2013}api-key now", "--api-key"),
        ("Ask J\u{2014}K now", "J---K"),
        ("Ask X\u{2026} now", "X..."),
    ] {
        assert_removed(text, &term(value), "Ask [REDACTED] now", "TERM");
    }
    assert_removed(
        "Ask O\u{2019}Brien now",
        &glob("O'B?ien"),
        "Ask [REDACTED] now",
        "PATTERN",
    );
}

#[test]
fn each_detector_reads_unicode_hyphens_and_spaces() {
    for (text, want, category) in [
        ("123\u{2011}45\u{2011}6789", "[REDACTED:SSN]", "SSN"),
        ("123\u{2010}45\u{2013}6789", "[REDACTED:SSN]", "SSN"),
        ("123-45-\u{AD}6789", "[REDACTED:SSN]", "SSN"),
        (
            "4111\u{A0}1111\u{A0}1111\u{A0}1111",
            "[REDACTED:CARD]",
            "CARD",
        ),
        (
            "4111\u{2011}1111\u{2011}1111\u{2011}1111",
            "[REDACTED:CARD]",
            "CARD",
        ),
        ("555\u{2011}867\u{2011}5309", "[REDACTED:PHONE]", "PHONE"),
        (
            "+1\u{202F}555\u{202F}867\u{202F}5309",
            "[REDACTED:PHONE]",
            "PHONE",
        ),
        (
            "sk\u{2011}live\u{2011}4eC39HqLyjWZjp3T2Xyabcd",
            "[REDACTED:SECRET]",
            "SECRET",
        ),
        ("jane@ex\u{AD}ample.org", "[REDACTED:EMAIL]", "EMAIL"),
    ] {
        assert_removed(
            &format!("Value {text} end"),
            &detectors(),
            &format!("Value {want} end"),
            category,
        );
    }
}

#[test]
fn a_token_and_a_metadata_value_are_found_in_another_spelling() {
    let options = RedactOptions::default();
    assert_eq!(
        leaks("by Ann\u{A0}Lee", &options, &["Ann Lee"]),
        ["REDACTED_TOKEN"]
    );
    assert_eq!(
        leaks("by Ann Lee", &options, &["Ann\u{A0}Lee"]),
        ["REDACTED_TOKEN"]
    );
    assert!(leaks("by Ann\u{A0}Low", &options, &["Ann Lee"]).is_empty());

    let mut verifier = RedactionVerifier::new(&options, &[], &["Ann Lee".to_owned()]).unwrap();
    let mut found = Vec::new();
    verifier.scan_metadata_text("meta", "Ann\u{A0}Low", &mut found);
    assert!(found.is_empty(), "{found:?}");
    verifier.scan_metadata_text("meta", "Ann\u{A0}Lee", &mut found);
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn text_near_a_unicode_space_or_dash_stays() {
    for text in [
        "Mail us\u{2014}soon, 10\u{A0}kg, 1990\u{2013}2000, 5\u{202F}%.",
        "Mr.\u{A0}Smithers \u{2018}quoted\u{2019} well\u{2011}known",
        "Alpha\u{AD}bet 12\u{2011}34\u{2011}5678",
    ] {
        for options in [detectors(), term("Mr. Smith,"), term("beta"), glob("a-b?c")] {
            assert_eq!(redacted(text, &options), text);
            assert!(leaks(text, &options, &[]).is_empty(), "{text:?}");
        }
    }
    assert_eq!(
        redacted("\u{2018}jane@example.org\u{2019}", &detectors()),
        "\u{2018}[REDACTED:EMAIL]\u{2019}"
    );
    assert_eq!(
        redacted("a\u{A0}\u{AD}Bob\u{AD}\u{A0}b", &term("Bob")),
        "a\u{A0}\u{AD}[REDACTED]\u{AD}\u{A0}b"
    );
}

#[test]
fn a_value_between_other_lines_is_removed_at_its_place() {
    let text = "one\ntwo\n\nSSN 123\u{2011}45\u{2011}6789 a%40b.org\nthree\nfour 555-\n\n867-5309 five\nsix\n";
    assert_eq!(
        redacted(text, &detectors()),
        "one\ntwo\n\nSSN [REDACTED:SSN] [REDACTED:EMAIL]\nthree\nfour [REDACTED:PHONE] five\nsix\n"
    );
    assert_eq!(
        leaks(text, &detectors(), &[]),
        ["SSN", "EMAIL", "PHONE"],
        "{text:?}"
    );
}

#[test]
fn a_text_of_many_divided_words_takes_linear_time() {
    let text = "A- ".repeat(40_000);
    let start = Instant::now();
    assert_eq!(redacted(&text, &term("B")), text);
    assert!(leaks(&text, &term("B"), &[]).is_empty());
    let elapsed = start.elapsed();
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            elapsed < Duration::from_secs(4),
            "40,000 divided words took {elapsed:?}"
        );
    }
}

#[test]
fn only_harvested_values_need_three_visible_characters() {
    let options = RedactOptions::default();
    let values = [
        "\u{200b}a",
        "猫犬",
        "\u{feff} x \u{ad}",
        "\u{ad}",
        "\u{200b}XYZ",
    ]
    .map(String::from);
    let mut verifier = RedactionVerifier::new(&options, &values, &values).unwrap();
    let mut found = Vec::new();
    verifier.scan_metadata_text("meta", "a 猫犬 x ", &mut found);
    assert!(found.is_empty(), "{found:?}");
    verifier.scan_metadata_text("meta", "XYZ", &mut found);
    assert_eq!(
        found
            .iter()
            .map(|l| l.category.as_str())
            .collect::<Vec<_>>(),
        ["REDACTED_TOKEN", "METADATA"]
    );
    assert_removed("cat", &term("a"), "c[REDACTED]t", "TERM");
    for value in ["", "\u{ad}", "\u{200b} \u{feff}"] {
        assert!(matches!(
            RedactionVerifier::new(&term(value), &[], &[]),
            Err(weavon::Error::Option(_))
        ));
    }
}

#[test]
fn invisible_characters_around_a_line_break_do_not_split_a_value() {
    for gap in [
        "-\n\u{200b}",
        "-\n\u{feff}",
        "-\n\u{ad}",
        "-%0A%E2%80%8B",
        "\u{200b}\u{feff}-\u{200b}\u{ad}\n\u{ad}\u{feff}\u{200b}",
        "-\u{200b} \u{200b}\n\u{200b} \u{200b}",
        "%252D%250A%25E2%2580%258B",
    ] {
        assert_removed(
            &format!("value 123{gap}45-6789 end"),
            &detectors(),
            "value [REDACTED:SSN] end",
            "SSN",
        );
        assert_removed(
            &format!("key sk-live{gap}4eC39HqLyjWZjp3T2XyabcdEFGH1234 end"),
            &detectors(),
            "key [REDACTED:SECRET] end",
            "SECRET",
        );
        assert_removed(
            &format!("code SECRET{gap}CODE end"),
            &term("SECRETCODE"),
            "code [REDACTED] end",
            "TERM",
        );
    }
    assert_removed(
        "Secret\u{ad}\ncode",
        &term("Secretcode"),
        "[REDACTED]",
        "TERM",
    );
    assert_eq!(
        redacted("Smith-\n\u{200b}Jones", &term("SmithJones")),
        "Smith-\n\u{200b}Jones"
    );
}

#[test]
fn decoded_spans_keep_the_bytes_on_both_sides_of_a_match() {
    let padding = "é".repeat(32_767);
    let input = format!("{padding}%E2%80%8B%25EF%25BC%25A1X%2D%0A%EF%BB%BF12%E2%80%8B{padding}");
    let expected = format!("{padding}%E2%80%8B[REDACTED]%E2%80%8B{padding}");
    assert!(redacted(&input, &term("AX-12")) == expected);
    assert_removed(
        "%FF 123-%0A%E2%80%8B45-6789 %ED",
        &detectors(),
        "%FF [REDACTED:SSN] %ED",
        "SSN",
    );
}

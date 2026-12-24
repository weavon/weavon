use weavon_cos::RedactOptions;

use crate::redact::{redacted, report, text_target};
use crate::redact_channels::{finish, packet, page, remaining, shown_texts, with_stream};

const MAIL: &str = "alice@secret.example";
const PACKET: &str = "/Type /Metadata /Subtype /XML";

fn count(file: &[u8], text: &str) -> usize {
    let texts = shown_texts(file);
    texts.iter().map(|one| one.matches(text).count()).sum()
}

pub(crate) fn has_word(file: &[u8], word: &str) -> bool {
    let is_end = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let has_word = |text: &str| {
        text.match_indices(word).any(|(at, _)| {
            let after = &text[at + word.len()..];
            is_end(text[..at].chars().next_back()) && is_end(after.chars().next())
        })
    };
    let texts = remaining(file, &[]).texts;
    let mut texts = texts.iter();
    texts.any(|text| has_word(text) || has_word(&text.replace('\u{200B}', "")))
}

fn with_data(data: &[u8]) -> Vec<u8> {
    with_stream("/Own 9 0 R", "", data)
}

fn with_string(text: &str) -> [Vec<u8>; 2] {
    let wide: String = text
        .encode_utf16()
        .map(|unit| format!("{unit:04X}"))
        .collect();
    [format!("({text})"), format!("<FEFF{wide}>")]
        .map(|string| finish(page(&format!("/PieceInfo <</RV {string}>>"), b"", "")))
}

fn with_source(text: &str) -> Vec<u8> {
    let body = format!("<dc:source>{text}</dc:source>");
    with_stream("/Metadata 9 0 R", PACKET, packet(&body).as_bytes())
}

#[test]
fn a_match_next_to_a_byte_above_ascii_is_in_one_text() {
    for data in [
        &b"caf\xE9alice@secret.example"[..],
        b"\xFFalice@secret.example",
        b"\xFFalice<!--x-->@secret.example",
        b"\xE9alice<!--x-->@secret.example",
        b"alice@secret.example\xE9",
        b"see \xE9alice@secret.example\xE9 now",
        b"\xE9alice@secret.example<b>\xE9</b>",
    ] {
        let file = with_data(data);
        assert_eq!(count(&file, MAIL), 1, "{:?}", shown_texts(&file));
        assert!(has_word(&file, MAIL), "{:?}", shown_texts(&file));
    }
    for text in [
        "\u{65E5}\u{672C}alice@secret.example",
        "\u{1EA5}alice@secret.example",
    ] {
        let wide = text.encode_utf16().flat_map(u16::to_be_bytes);
        let file = with_data(&[b"\xFE\xFF".to_vec(), wide.collect()].concat());
        assert_eq!(count(&file, MAIL), 1, "{:?}", shown_texts(&file));
        assert!(has_word(&file, MAIL), "{:?}", shown_texts(&file));
    }
    let file = with_data(b"\xC9lodie Durand and Zo\xEBlle M\xFCllerstein");
    for name in ["\u{C9}lodie Durand", "Zo\u{EB}lle M\u{FC}llerstein"] {
        assert_eq!(count(&file, name), 1, "{:?}", shown_texts(&file));
    }
}

#[test]
fn a_markup_after_a_byte_above_ascii_hides_no_word() {
    for data in [
        &b"caf\xE9s<b>123-45-6789</b>"[..],
        b"caf\xE9<b>123-45-6789</b>",
        b"\xE9123-45<b>-6789</b>",
        b"\xE912<b>3-45-6789</b> x",
    ] {
        let file = with_data(data);
        let texts = remaining(&file, &[]).texts;
        let joined = texts.iter().any(|text| {
            let is_word = |text: &str| {
                let mut words = text.split(|c: char| !c.is_alphanumeric() && c != '-');
                words.any(|word| word == "123-45-6789")
            };
            is_word(text) || is_word(&text.replace('\u{200B}', ""))
        });
        assert!(joined, "{texts:?}");
    }
}

#[test]
fn a_character_reference_of_a_string_gives_no_second_match() {
    for text in [
        "&#65; alice@secret.example",
        "&#65;<!--x-->alice@secret.example",
        "alice@secret.example, &#65;&#66;",
        "&#160;alice@secret.example&#33;",
    ] {
        for file in with_string(text) {
            assert_eq!(count(&file, MAIL), 1, "{text}: {:?}", shown_texts(&file));
        }
    }
}

#[test]
fn a_string_shows_a_character_reference_as_it_is() {
    for text in [
        "alice&#33;",
        "alice&#x21;",
        "R&amp;D",
        "&#65;",
        "6789&#49;",
        "alice&#64;secret",
    ] {
        for file in with_string(&format!("see {text} now")) {
            assert_eq!(count(&file, text), 1, "{text}: {:?}", shown_texts(&file));
            assert!(remaining(&file, &[text]).holds_target, "{text}");
        }
    }
}

#[test]
fn a_character_reference_of_a_string_hides_no_number_before_or_after_it() {
    for (text, number) in [
        ("see 123-45-6789&#49;", "123-45-6789"),
        ("card 4111 1111 1111 1111&#49;", "4111 1111 1111 1111"),
        ("&#49;4111 1111 1111 1111", "4111 1111 1111 1111"),
        ("(415) 555-2671&#x31; now", "(415) 555-2671"),
        (
            "<p>IBAN DE89 3704 0044 0532 0130 00&#65;</p>",
            "DE89 3704 0044 0532 0130 00",
        ),
        ("<b>1</b>4111 1111 1111 1111&#49;", "4111 1111 1111 1111"),
        (
            "<b>1</b>4111 1111 1111&#32;1111 x&#49;",
            "4111 1111 1111 1111",
        ),
        ("123-45&#45;6789<b>1</b>", "123-45-6789"),
    ] {
        for file in with_string(text) {
            assert!(has_word(&file, number), "{text}: {:?}", shown_texts(&file));
        }
    }
    for file in with_string("alice@secret.example&#65;") {
        assert_eq!(count(&file, MAIL), 1, "{:?}", shown_texts(&file));
        assert!(has_word(&file, MAIL), "{:?}", shown_texts(&file));
    }
}

#[test]
fn a_zero_width_space_of_the_file_gives_no_second_text() {
    let text = "\u{FEFF}alice\u{200B}@secret.example";
    for unit in [u16::to_be_bytes, u16::to_le_bytes] {
        let file = with_data(&text.encode_utf16().flat_map(unit).collect::<Vec<u8>>());
        assert_eq!(
            count(&file, "@secret.example"),
            1,
            "{:?}",
            shown_texts(&file)
        );
    }
}

#[test]
fn a_zero_width_space_of_the_file_hides_no_word_that_a_markup_divides() {
    for text in [
        "12<b>3-45-6789</b>\u{200B}x",
        "x\u{200B}123-45<!--x-->-6789",
        "\u{1EA5}\u{200B}123-4<b>5-6789</b>\u{200B}\u{1EA5}",
    ] {
        for unit in [u16::to_be_bytes, u16::to_le_bytes] {
            let text = format!("\u{FEFF}{text}");
            let file = with_data(&text.encode_utf16().flat_map(unit).collect::<Vec<u8>>());
            let texts = remaining(&file, &[]).texts;
            assert!(has_word(&file, "123-45-6789"), "{texts:?}");
        }
    }
}

#[test]
fn a_style_tag_hides_no_match_of_the_metadata() {
    let html = "xmlns:h=\"http://www.w3.org/1999/xhtml\"";
    let list = |text: &str| format!("<rdf:Bag><rdf:li>{text}</rdf:li></rdf:Bag>");
    for text in [
        "alice<br/>@secret.example".to_owned(),
        "alice<br></br>@secret.example".to_owned(),
        "alice<span>@secret</span>.example".to_owned(),
        "<b>alice</b><i title=\"x\">@secret.example</i>".to_owned(),
        "<b>al<i>ice</i></b>@secret.example".to_owned(),
        format!("alice<h:b {html}>@secret.example</h:b>"),
        "alice<x:b xmlns:x=\"u:x\">@secret.example</x:b>".to_owned(),
        "alice<b>@secret&#46;example</b>".to_owned(),
        "alice<!--x--><b><!--y-->@secret.example</b>".to_owned(),
        list("alice<br/>@secret.example"),
    ] {
        let file = with_source(&text);
        assert_eq!(count(&file, MAIL), 1, "{text}: {:?}", shown_texts(&file));
        assert!(remaining(&file, &[MAIL]).holds_target, "{text}");
        let (out, stats) = redacted(&file, &[text_target(MAIL)], &RedactOptions::default());
        assert_eq!((stats.streams, stats.unchecked), (1, 0), "{text}");
        assert!(report(&out, &[MAIL]).clean, "{text}");
        let rest = remaining(&out, &[MAIL]);
        assert!(!rest.holds_target, "{text}: {:?}", rest.texts);
        let texts = shown_texts(&out);
        assert!(
            !texts.iter().any(|text| text.contains("alice")),
            "{texts:?}"
        );
    }
    let file = with_source("one <b title=\"alice@secret.example\">two</b> three");
    assert_eq!(count(&file, MAIL), 1);
    assert_eq!(count(&file, "one two three"), 1);
}

#[test]
fn a_style_tag_ends_a_word_of_the_metadata_that_a_comment_divides() {
    for text in [
        "42<br/>123-45<!--x-->-6789",
        "<b>123-<!--x-->45-6789</b>01",
        "42<b>123-45<![CDATA[-]]>6789</b>",
    ] {
        let file = with_source(text);
        assert!(
            has_word(&file, "123-45-6789"),
            "{text}: {:?}",
            remaining(&file, &[]).texts
        );
    }
}

#[test]
fn the_fields_of_a_structure_of_the_metadata_are_separate_texts() {
    let body = "<x:swatch xmlns:x=\"u:x\" rdf:parseType=\"Resource\">\
                <x:A>alice</x:A><x:B>@secret.example</x:B></x:swatch><dc:source>KEEP me</dc:source>";
    let file = with_stream("/Metadata 9 0 R", PACKET, packet(body).as_bytes());
    assert_eq!(count(&file, MAIL), 0);
    assert_eq!(count(&file, "alice"), 1);
    let (out, _) = redacted(&file, &[text_target("KEEP")], &RedactOptions::default());
    let texts = shown_texts(&out);
    for text in ["A", "B", "alice", "@secret.example"] {
        assert!(texts.iter().any(|one| one == text), "{text}: {texts:?}");
    }
}

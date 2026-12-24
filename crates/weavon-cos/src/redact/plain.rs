//! The text of data that has no format of its own in PDF.

use std::borrow::Cow;

use super::markup::shown;
use super::pattern::Encoding;
use crate::text;

/// A shorter run of characters in binary data is usually no text.
const MIN_RUN: usize = 6;
const NO_TEXT: char = '\0';
/// Random units are often ideographs, so a run has only the Latin, Greek and
/// Cyrillic scripts.
const AFTER_CYRILLIC: char = '\u{530}';

pub(super) struct Plain {
    pub(super) texts: Vec<String>,
    pub(super) is_whole: bool,
}

pub(super) fn read(data: &[u8]) -> Plain {
    let whole = whole(data);
    let mut texts = whole.as_deref().map(with_markup).unwrap_or_default();
    let is_utf8 = matches!(whole, Some(Cow::Borrowed(_)));
    if !is_utf8 {
        texts.extend(runs(data));
    }
    Plain {
        texts,
        is_whole: whole.is_some(),
    }
}

pub(super) fn with_markup(text: &str) -> Vec<String> {
    let found = shown(text);
    let mut texts = found.spaced;
    texts.push(found.text.into_owned());
    texts.extend(found.markup.into_iter().map(str::to_owned));
    texts
}

fn whole(data: &[u8]) -> Option<Cow<'_, str>> {
    let text = match Encoding::of_xml(data) {
        Encoding::Utf8 => match std::str::from_utf8(data) {
            Ok(text) => Cow::Borrowed(text),
            Err(_)
                if data
                    .iter()
                    .any(|&byte| byte < 0x80 && is_control(byte.into())) =>
            {
                return None;
            }
            Err(_) => Cow::Owned(text::decode(data)),
        },
        wide => Cow::Owned(wide.decode(data)),
    };
    let is_text = |c: char| !is_control(c) && c != char::REPLACEMENT_CHARACTER;
    text.chars().all(is_text).then_some(text)
}

fn is_control(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0C')
}

fn runs(data: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    let mut add = |view: &str| {
        for text in with_markup(view) {
            let runs = text.split(is_control);
            let runs = runs.filter(|run| run.chars().nth(MIN_RUN - 1).is_some());
            found.extend(runs.map(str::to_owned));
        }
    };
    let mut view = String::with_capacity(data.len());
    for chunk in data.utf8_chunks() {
        view.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            view.push(NO_TEXT);
        }
    }
    add(&view);
    let units: [fn([u8; 2]) -> u16; 2] = [u16::from_be_bytes, u16::from_le_bytes];
    for start in 0..2 {
        let pairs = data.get(start..).unwrap_or_default().as_chunks().0;
        for unit in units {
            view.clear();
            let character =
                |&pair| char::from_u32(unit(pair).into()).filter(|&c| c < AFTER_CYRILLIC);
            view.extend(pairs.iter().map(|pair| character(pair).unwrap_or(NO_TEXT)));
            add(&view);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_each_encoding_comes_back_whole() {
        let wide: Vec<u8> = "Jo Møller"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for data in ["Jo Møller".as_bytes(), b"Jo M\xF8ller", &wide] {
            let found = read(data);
            assert!(found.is_whole);
            assert_eq!(found.texts[0], "Jo Møller");
        }
        assert!(read(b"").is_whole);
    }

    #[test]
    fn binary_data_gives_its_runs_of_characters() {
        let wide: Vec<u8> = "second".encode_utf16().flat_map(u16::to_be_bytes).collect();
        let data = [&b"\x01\x02first one\0abc\0"[..], &wide, b"\xFF\0"].concat();
        let found = read(&data);
        assert!(!found.is_whole);
        assert_eq!(found.texts, ["first one", "second"]);
    }

    #[test]
    fn a_byte_that_is_no_text_divides_no_word_from_the_text_after_it() {
        for data in [
            &b"\xFFalice@secret.example"[..],
            b"\xC3alice<!--x-->@secret.example",
            b"\xFF\xFEalice@secret.example",
            b"<\0alice@secret.example",
        ] {
            let found = read(data);
            assert!(found.is_whole);
            let texts = &found.texts;
            assert!(
                texts.iter().any(|text| text == "alice@secret.example"),
                "{texts:?}"
            );
        }
        let text = "\u{FF}alice@secret.example";
        assert_eq!(read(text.as_bytes()).texts, [text]);
    }
}

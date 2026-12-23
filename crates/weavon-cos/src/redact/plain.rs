//! The text of data that has no format of its own in PDF.

use std::borrow::Cow;
use std::collections::HashSet;

use super::icc;
use super::markup::{DIVIDER, shown};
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
    if whole.is_none()
        && let Some((names, rest)) = icc::split_names(data)
    {
        texts.extend(names.iter().flat_map(|name| with_markup(name)));
        texts.extend(runs(&rest, None));
    } else if !is_utf8 {
        let encoding = Encoding::of_xml(data);
        let first_divider = match encoding {
            Encoding::Utf8 => '\u{80}',
            _ => AFTER_CYRILLIC,
        };
        let known = texts.iter().flat_map(|text| own_runs(text, first_divider));
        let known: HashSet<&str> = known.collect();
        let mut runs = runs(data, whole.is_some().then_some(encoding));
        runs.retain(|run| {
            let mut parts = run.split(|c| is_divider(c, first_divider));
            !parts.all(|part| part.is_empty() || known.contains(part))
        });
        drop(known);
        texts.extend(runs);
    }
    Plain {
        texts,
        is_whole: whole.is_some(),
    }
}

fn is_divider(c: char, first_divider: char) -> bool {
    c >= first_divider && c != DIVIDER
}

/// Divides `text` at each character from `first_divider`, as [`runs`] does. The result has
/// only the runs that no letter or digit touches, because such a character can hide a match.
fn own_runs(text: &str, first_divider: char) -> impl Iterator<Item = &str> {
    let is_open = |edge: Option<char>, divider: Option<char>| {
        edge.is_none_or(|c| c.is_whitespace() || c == DIVIDER)
            || divider.is_none_or(|c| !c.is_alphanumeric())
    };
    let mut before = None;
    text.split_inclusive(move |c| is_divider(c, first_divider))
        .filter_map(move |part| {
            let last = part.chars().next_back();
            let after = last.filter(|&c| is_divider(c, first_divider));
            let run = after.and_then(|c| part.strip_suffix(c)).unwrap_or(part);
            let start = std::mem::replace(&mut before, after);
            let is_own =
                is_open(run.chars().next(), start) && is_open(run.chars().next_back(), after);
            is_own.then_some(run)
        })
}

pub(super) fn with_markup(text: &str) -> Vec<String> {
    let found = shown(text);
    let mut texts = vec![found.text.into_owned()];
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

pub(super) fn is_text_of_run(c: char) -> bool {
    !is_control(c) && c < AFTER_CYRILLIC
}

fn is_control(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0C')
}

fn runs(data: &[u8], known: Option<Encoding>) -> Vec<String> {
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
    for start in 0..2 {
        let pairs = data.get(start..).unwrap_or_default().as_chunks().0;
        for encoding in [Encoding::Utf16Be, Encoding::Utf16Le] {
            // With the other byte order and one byte later, the same text comes again.
            let is_same = known.is_some_and(|known| known.is_utf16() && known != encoding);
            if start == 1 && is_same {
                continue;
            }
            let unit = match encoding {
                Encoding::Utf16Le => u16::from_le_bytes,
                _ => u16::from_be_bytes,
            };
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
            let mut texts_shown = texts.iter().map(|text| text.replace(DIVIDER, ""));
            assert!(
                texts_shown.any(|text| text == "alice@secret.example"),
                "{texts:?}"
            );
        }
        let text = "\u{FF}alice@secret.example";
        assert_eq!(read(text.as_bytes()).texts, [text]);
    }
}

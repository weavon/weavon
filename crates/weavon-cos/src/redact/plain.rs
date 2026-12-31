//! The text of data that has no format of its own in PDF.

use crate::gather::{Gather as _, Put as _, one};
use std::borrow::Cow;

use crate::map::CosSet;
use std::ops::Range;

use super::icc::{self, Names};
use super::markup::{MARKUP_DIVIDER, shown};
use super::pattern::Encoding;
use crate::pdfx::IccHeader;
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

/// Returns `None` when the names of a color profile have too many bytes.
pub(super) fn read(data: &[u8]) -> Option<Plain> {
    let whole = whole(data);
    let names = match whole {
        None if IccHeader::parse(data).is_some() => icc::names(data)?,
        _ => Names::default(),
    };
    let shown: Vec<String> = match &whole {
        Some(Cow::Borrowed(text)) => {
            return Some(Plain {
                texts: with_markup(text),
                is_whole: true,
            });
        }
        Some(text) => readings(text),
        None => {
            let names = names.texts.iter();
            names.flat_map(|name| readings(name)).gather()
        }
    };
    let encoding = whole.is_some().then(|| Encoding::of_xml(data));
    let first_end = match encoding {
        Some(Encoding::Utf8) => '\u{80}',
        _ => AFTER_CYRILLIC,
    };
    let mut texts = Vec::new();
    let mut known = CosSet::new();
    for text in &shown {
        texts.extend(with_open_edges(text, first_end));
        if whole.is_some() {
            known.extend(text.split(|c| ends_run(c, first_end)));
        }
    }
    let mut runs = runs(data, encoding, &names.known_places);
    runs.retain(|run| {
        let mut parts = run.split(|c| ends_run(c, first_end));
        !parts.all(|part| part.is_empty() || known.contains(part))
    });
    texts.extend(runs);
    Some(Plain {
        texts,
        is_whole: whole.is_some(),
    })
}

fn ends_run(c: char, first_end: char) -> bool {
    c >= first_end && c != MARKUP_DIVIDER
}

/// A character next to a run can be a byte that is no text, so a divider shows the edge of the
/// run. A reader can remove all dividers to join a run that a markup divides, so such a run
/// also comes alone.
fn with_open_edges(text: &str, first_end: char) -> Vec<String> {
    let joins = |edge: Option<char>, next: Option<char>| {
        edge.is_some_and(|c| !c.is_whitespace() && c != MARKUP_DIVIDER)
            && next.is_some_and(char::is_alphanumeric)
    };
    let mut out = String::with_capacity(text.len());
    let mut divided = Vec::new();
    let mut before = None;
    for part in text.split_inclusive(|c| ends_run(c, first_end)) {
        let last = part.chars().next_back();
        let after = last.filter(|&c| ends_run(c, first_end));
        let run = after.and_then(|c| part.strip_suffix(c)).unwrap_or(part);
        let joins_before = is_run(run) && joins(run.chars().next(), before);
        let joins_after = is_run(run) && joins(run.chars().next_back(), after);
        out.extend(joins_before.then_some(MARKUP_DIVIDER));
        out.push_str(run);
        out.extend(joins_after.then_some(MARKUP_DIVIDER));
        out.extend(after);
        let is_divided = run.trim_matches(MARKUP_DIVIDER).contains(MARKUP_DIVIDER);
        if (joins_before || joins_after) && is_divided {
            divided.push(run.to_owned());
        }
        before = after;
    }
    divided.insert(0, out);
    divided
}

fn is_run(text: &str) -> bool {
    text.chars().nth(MIN_RUN - 1).is_some()
}

pub(super) fn with_markup(text: &str) -> Vec<String> {
    let found = shown(text);
    let mut texts = one(found.text.into_owned());
    texts.extend(found.markup.into_iter().map(str::to_owned));
    texts
}

/// A zero width space of the file is the same character as a divider. A match can end at that
/// space and go across a divider. A text with both thus also comes in parts that end at the
/// space.
fn readings(text: &str) -> Vec<String> {
    let mut texts = with_markup(text);
    let dividers = |text: &str| text.matches(MARKUP_DIVIDER).count();
    let own = dividers(text);
    if own == 0 || texts.first().is_none_or(|shown| dividers(shown) == own) {
        return texts;
    }
    let ended = shown(&text.replace(MARKUP_DIVIDER, "\0")).text.into_owned();
    let known: CosSet<&str> = texts
        .iter()
        .flat_map(|text| text.split(is_control))
        .collect();
    let parts = ended.split(is_control).filter(|part| !known.contains(part));
    let parts: Vec<String> = parts.map(str::to_owned).collect();
    texts.extend(parts);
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

pub(super) fn is_control(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0C')
}

fn runs(data: &[u8], known: Option<Encoding>, known_places: &[Range<usize>]) -> Vec<String> {
    let mut found = Vec::new();
    let mut add = |view: &str| {
        for text in readings(view) {
            let runs = text.split(is_control).filter(|run| is_run(run));
            found.put_all(runs.map(str::to_owned));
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
        for encoding in [Encoding::Utf16Be, Encoding::Utf16Le] {
            let has_other_order = known.is_some_and(|known| known.is_utf16() && known != encoding);
            let is_shifted_copy = start == 1 && has_other_order;
            if is_shifted_copy {
                continue;
            }
            let unit = match encoding {
                Encoding::Utf16Le => u16::from_le_bytes,
                _ => u16::from_be_bytes,
            };
            // One byte later, a UTF-16BE text of Latin characters is also a UTF-16LE text.
            let shift = usize::from(encoding == Encoding::Utf16Le);
            let mut data = Cow::Borrowed(data);
            for name in known_places
                .iter()
                .filter(|name| (name.start + shift) % 2 == start)
            {
                let end = (name.end + shift).min(data.len());
                if let Some(copy) = data.to_mut().get_mut(name.start + shift..end) {
                    copy.fill(0);
                }
            }
            let pairs = data.get(start..).unwrap_or_default().as_chunks().0;
            view.clear();
            let character =
                |&pair| char::from_u32(unit(pair).into()).filter(|&c| !ends_run(c, AFTER_CYRILLIC));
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
            let found = read(data).unwrap();
            assert!(found.is_whole);
            assert_eq!(found.texts[0], "Jo Møller");
        }
        assert!(read(b"").unwrap().is_whole);
    }

    #[test]
    fn binary_data_gives_its_runs_of_characters() {
        let wide: Vec<u8> = "second".encode_utf16().flat_map(u16::to_be_bytes).collect();
        let data = [&b"\x01\x02first one\0abc\0"[..], &wide, b"\xFF\0"].concat();
        let found = read(&data).unwrap();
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
            let found = read(data).unwrap();
            assert!(found.is_whole);
            let texts = &found.texts;
            let mut words = texts.iter().flat_map(|text| text.split(MARKUP_DIVIDER));
            assert!(
                words.any(|word| word == "alice@secret.example"),
                "{texts:?}"
            );
        }
        let text = "\u{FF}alice@secret.example";
        assert_eq!(read(text.as_bytes()).unwrap().texts, [text]);
    }
}

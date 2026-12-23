//! The text of data that has no format of its own in PDF.

use super::markup::shown;
use super::pattern::Encoding;
use crate::text;

/// A shorter run of characters in binary data is usually no text.
const MIN_RUN: usize = 6;

pub(super) struct Plain {
    pub(super) texts: Vec<String>,
    /// `true` when all the data is text.
    pub(super) is_whole: bool,
}

pub(super) fn read(data: &[u8]) -> Plain {
    match whole(data) {
        Some(text) => Plain {
            texts: with_markup(&text),
            is_whole: true,
        },
        None => Plain {
            texts: runs(data),
            is_whole: false,
        },
    }
}

/// Returns the shown text of XML and each comment and instruction of it.
pub(super) fn with_markup(text: &str) -> Vec<String> {
    let (text, markup) = shown(text);
    let markup = markup.into_iter().map(str::to_owned);
    std::iter::once(text.into_owned()).chain(markup).collect()
}

fn whole(data: &[u8]) -> Option<String> {
    let text = match Encoding::of_xml(data) {
        Encoding::Utf8 => match std::str::from_utf8(data) {
            Ok(text) => text.to_owned(),
            Err(_)
                if data
                    .iter()
                    .any(|&byte| byte < 0x80 && is_control(byte.into())) =>
            {
                return None;
            }
            Err(_) => text::decode(data),
        },
        wide => wide.decode(data),
    };
    let is_text = |c: char| !is_control(c) && c != char::REPLACEMENT_CHARACTER;
    text.chars().all(is_text).then_some(text)
}

fn is_control(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0C')
}

/// The runs of characters in binary data, as UTF-8 and as UTF-16.
fn runs(data: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for chunk in data.utf8_chunks() {
        for run in chunk.valid().split(is_control) {
            if run.chars().nth(MIN_RUN - 1).is_some() {
                found.push(run.to_owned());
            }
        }
    }
    let units: [fn([u8; 2]) -> u16; 2] = [u16::from_be_bytes, u16::from_le_bytes];
    for start in 0..2 {
        let pairs = data.get(start..).unwrap_or_default().as_chunks().0;
        for unit in units {
            let mut run = String::new();
            // The last unit ends the last run.
            for unit in pairs.iter().map(|&pair| unit(pair)).chain([0]) {
                // Each two bytes are a character, so only the Latin, Greek
                // and Cyrillic scripts show that the data is text.
                match char::from_u32(unit.into()).filter(|&c| c < '\u{530}' && !is_control(c)) {
                    Some(c) => run.push(c),
                    None if run.chars().nth(MIN_RUN - 1).is_some() => {
                        found.push(std::mem::take(&mut run));
                    }
                    None => run.clear(),
                }
            }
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
            assert_eq!(found.texts, ["Jo Møller"]);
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
}

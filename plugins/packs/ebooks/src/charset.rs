use std::borrow::Cow;

use weavon_plugin_kit::work::can_hold;
use weavon_plugin_sdk::{fueled, has_room, proceed};

/// The largest number of bytes in UTF-8 that a byte of the text gives.
const MAX_CHAR_BYTES: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    Utf8,
    Cp1252,
}

impl Encoding {
    /// Decodes `bytes`, or gives an empty text and ends the run as [`proceed`] does when
    /// the host does not have the fuel or the memory.
    pub(crate) fn decode(self, bytes: &[u8]) -> Cow<'_, str> {
        const UNITS_PER_BYTE: u64 = 35;
        const UNITS_PER_WRONG_BYTE: u64 = 150;
        /// The new text doubles its memory when it is full.
        const MEMORY_PER_BYTE: usize = 2 * MAX_CHAR_BYTES + 1;
        let len = bytes.len();
        if !proceed(len as u64 * UNITS_PER_BYTE) {
            return Cow::Borrowed("");
        }
        match (self, std::str::from_utf8(bytes)) {
            (Encoding::Utf8, Ok(text)) => Cow::Borrowed(text),
            (Encoding::Cp1252, Ok(text)) if text.is_ascii() => Cow::Borrowed(text),
            (Encoding::Cp1252, _) => Cow::Owned(cp1252(bytes)),
            (Encoding::Utf8, Err(_)) => {
                let has_fuel = proceed(len as u64 * UNITS_PER_WRONG_BYTE);
                if has_fuel && can_hold(len * MEMORY_PER_BYTE) {
                    String::from_utf8_lossy(bytes)
                } else {
                    Cow::Borrowed("")
                }
            }
        }
    }
}

const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}', '\u{8F}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}', '\u{178}',
];

/// Decodes `bytes` while the host has the fuel and the memory.
pub(crate) fn cp1252(bytes: &[u8]) -> String {
    const PART_BYTES: usize = 2 << 10;
    let mut text = String::new();
    if !has_room(text.try_reserve_exact(bytes.len())) {
        return text;
    }
    for part in fueled(bytes.chunks(PART_BYTES)) {
        if !has_room(text.try_reserve(part.len() * MAX_CHAR_BYTES)) {
            break;
        }
        text.extend(part.iter().map(|&byte| match byte {
            0x80..=0x9F => CP1252_HIGH[usize::from(byte - 0x80)],
            _ => char::from(byte),
        }));
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_1252_maps_the_c1_range_to_punctuation() {
        assert_eq!(
            super::cp1252(b"\x93Caf\xE9\x94 \x85"),
            "\u{201C}Café\u{201D} …"
        );
    }
}

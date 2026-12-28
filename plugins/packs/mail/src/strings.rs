//! The two string encodings of MAPI properties, UTF-16LE for
//! `PtypString` and a code page for `PtypString8`.

use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::text::{can_check_utf8, find_byte};
use weavon_plugin_sdk::{fueled, has_room, proceed};

const CODEPAGE_UTF8: u32 = 65_001;

/// The characters of Windows-1252 at 0x80 to 0x9F. The bytes that
/// Windows-1252 leaves undefined keep their Latin-1 control character.
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}', '\u{8F}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}', '\u{178}',
];

/// The text of `chars`, which are at most `len` characters, when the run has the memory
/// for it, and `units` of fuel for each character.
fn collect(len: usize, units: u64, chars: impl Iterator<Item = char>) -> String {
    /// The largest character of these texts, in bytes. A pair of UTF-16 units has less for
    /// each unit.
    const MAX_CHAR: usize = 3;
    let mut text = String::new();
    if proceed(len as u64 * units) && has_room(text.try_reserve(len * MAX_CHAR)) {
        text.extend(chars);
    }
    text
}

pub(crate) fn utf16(bytes: &[u8]) -> String {
    const PART_UNITS: usize = 512;
    let pairs = bytes.as_chunks::<2>().0;
    let units = fueled(pairs.chunks(PART_UNITS)).flatten();
    let units = units.map(|&pair| u16::from_le_bytes(pair));
    let chars = char::decode_utf16(units.take_while(|&unit| unit != 0));
    let chars = chars.map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER));
    collect(pairs.len(), 0, chars)
}

pub(crate) fn ansi(bytes: &[u8], codepage: Option<u32>) -> String {
    /// The measured fuel to decode one byte.
    const UNITS_PER_BYTE: u64 = 120;
    let len = find_byte(bytes, 0).unwrap_or(bytes.len());
    let bytes = bytes.get(..len).unwrap_or_default();
    if codepage == Some(CODEPAGE_UTF8) {
        if !can_check_utf8(bytes) {
            return String::new();
        }
        if let Ok(text) = std::str::from_utf8(bytes) {
            return copy(text);
        }
        let chars = bytes.utf8_chunks().flat_map(|chunk| {
            let is_wrong = !chunk.invalid().is_empty();
            let wrong = is_wrong.then_some(char::REPLACEMENT_CHARACTER);
            chunk.valid().chars().chain(wrong)
        });
        return collect(len, UNITS_PER_BYTE, chars);
    }
    let chars = bytes.iter().map(|&byte| match byte {
        0x80..=0x9F => CP1252_HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    });
    collect(len, UNITS_PER_BYTE, chars)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_stops_at_nul_and_replaces_lone_surrogates() {
        let bytes = [0x48, 0, 0x69, 0, 0x00, 0xD8, 0x21, 0, 0, 0, 0x7A, 0];
        assert_eq!(utf16(&bytes), "Hi\u{FFFD}!");
    }

    #[test]
    fn ansi_reads_windows_1252_or_utf8() {
        assert_eq!(ansi(b"caf\xE9 \x80\x93\x96\0rest", Some(1252)), "café €“–");
        assert_eq!(ansi("café".as_bytes(), Some(CODEPAGE_UTF8)), "café");
    }
}

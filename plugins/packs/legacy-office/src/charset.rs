mod windows;

use weavon_plugin_kit::work::can_hold;
use weavon_plugin_sdk::{has_room, proceed};

use crate::bytes::units;

const CODEPAGE_UTF16: u16 = 1200;
const CODEPAGE_UTF8: u16 = 65_001;

/// Windows-1252 at 0x80 to 0x9F, from the `windows-1252` index of the WHATWG
/// Encoding Standard. It holds each character that MS-DOC section 2.9.73
/// gives for the 8-bit text of a Word document.
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}', '\u{8F}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}', '\u{178}',
];

pub(crate) fn cp1252(byte: u8) -> char {
    byte.checked_sub(0x80)
        .and_then(|high| CP1252_HIGH.get(usize::from(high)))
        .copied()
        .unwrap_or(char::from(byte))
}

/// Decodes `units` while the run has fuel and memory.
pub(crate) fn utf16(units: impl Iterator<Item = u16>) -> String {
    const PART: usize = 1 << 10;
    const BYTES_PER_CHAR: usize = 4;
    let mut chars = char::decode_utf16(units);
    let mut text = String::new();
    loop {
        let len = text.len();
        let part = chars.by_ref().take(PART);
        text.extend(part.map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER)));
        let is_at_end = text.len() < len + PART;
        if is_at_end || !proceed(0) || !has_room(text.try_reserve(PART * BYTES_PER_CHAR)) {
            return text;
        }
    }
}

/// Decodes the bytes before the first NUL. Returns `None` for a character
/// in a code page that the plugin does not know, such as a page for Chinese.
pub(crate) fn codepage_text(bytes: &[u8], codepage: u16) -> Option<String> {
    const UNITS_PER_BYTE: u64 = 160;
    /// A byte can become the longest character of the code pages, and a text doubles its
    /// memory when it is full.
    const MEMORY_PER_BYTE: usize = 6;
    let has_fuel = proceed(bytes.len() as u64 * UNITS_PER_BYTE);
    if !has_fuel || !can_hold(bytes.len().saturating_mul(MEMORY_PER_BYTE)) {
        return None;
    }
    if codepage == CODEPAGE_UTF16 {
        return Some(utf16(units(bytes).take_while(|&unit| unit != 0)));
    }
    let bytes = bytes.split(|&byte| byte == 0).next().unwrap_or_default();
    let high = match codepage {
        CODEPAGE_UTF8 => return Some(String::from_utf8_lossy(bytes).into_owned()),
        1252 => return Some(bytes.iter().copied().map(cp1252).collect()),
        1250 => &windows::CP1250,
        1251 => &windows::CP1251,
        1253 => &windows::CP1253,
        1254 => &windows::CP1254,
        1255 => &windows::CP1255,
        1256 => &windows::CP1256,
        1257 => &windows::CP1257,
        1258 => &windows::CP1258,
        _ => {
            return bytes
                .is_ascii()
                .then(|| bytes.iter().copied().map(char::from).collect());
        }
    };
    let units = bytes.iter().map(|&byte| {
        let place = byte.checked_sub(0x80).map(usize::from);
        let unit = place.and_then(|place| high.get(place)).copied();
        unit.unwrap_or(byte.into())
    });
    Some(utf16(units))
}

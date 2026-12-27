use weavon_plugin_sdk::{has_room, proceed};

pub(crate) fn slice(bytes: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    bytes.get(at..at.checked_add(len)?)
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    slice(bytes, at, N)?.try_into().ok()
}

pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    array(bytes, at).map(u16::from_le_bytes)
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(u32::from_le_bytes)
}

pub(crate) fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    array(bytes, at).map(u64::from_le_bytes)
}

pub(crate) fn index(at: u32) -> usize {
    usize::try_from(at).unwrap_or(usize::MAX)
}

pub(crate) fn units(bytes: &[u8]) -> impl Iterator<Item = u16> + '_ {
    bytes
        .as_chunks()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
}

/// Adds the text of `units` to `text`. Without the memory for it, this adds nothing and ends
/// the run as [`proceed`] does.
pub(crate) fn push_utf16(text: &mut String, units: impl IntoIterator<Item = u16>) {
    /// The longest text in UTF-8 of one unit.
    const MAX_CHAR: usize = 3;
    let units = units.into_iter();
    let most = units.size_hint().1.unwrap_or_default();
    if has_room(text.try_reserve(most * MAX_CHAR)) {
        let chars = char::decode_utf16(units);
        text.extend(chars.map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER)));
    }
}

pub(crate) fn utf16(units: impl IntoIterator<Item = u16>) -> String {
    let mut text = String::new();
    push_utf16(&mut text, units);
    text
}

/// The text at `at` that starts with the number of its UTF-16 units, and the
/// offset of its end. Without the fuel to read the text, this ends the run as [`proceed`]
/// does.
pub(crate) fn counted_text(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    /// The measured fuel to read one byte, and to look for a character in the text.
    const UNITS_PER_BYTE: u64 = 150;
    let len = usize::from(u16_at(bytes, at)?) * 2;
    let text = slice(bytes, at + 2, len)?;
    if !proceed(len as u64 * UNITS_PER_BYTE) {
        return None;
    }
    let text = utf16(units(text));
    Some((text, at + 2 + len))
}

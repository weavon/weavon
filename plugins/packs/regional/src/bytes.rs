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

pub(crate) fn push_utf16(text: &mut String, units: impl IntoIterator<Item = u16>) {
    text.extend(char::decode_utf16(units).map(|ch| ch.unwrap_or(char::REPLACEMENT_CHARACTER)));
}

pub(crate) fn utf16(units: impl IntoIterator<Item = u16>) -> String {
    let mut text = String::new();
    push_utf16(&mut text, units);
    text
}

/// The text at `at` that starts with the number of its UTF-16 units, and the
/// offset of its end.
pub(crate) fn counted_text(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let len = usize::from(u16_at(bytes, at)?) * 2;
    let text = utf16(units(slice(bytes, at + 2, len)?));
    Some((text, at + 2 + len))
}

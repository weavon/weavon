//! XML character class checks.

use weavon_ast::slicing::SliceExt as _;

pub(super) fn is_xml_whitespace(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

/// Returns the first character that XML 1.0 forbids, and its byte index.
pub fn first_invalid_xml_char(text: &str) -> Option<(usize, char)> {
    let bytes = text.as_bytes();
    let (blocks, tail) = bytes.as_chunks::<32>();
    for (index, block) in blocks.iter().enumerate() {
        if is_suspect(block)
            && let Some(found) = check_range(bytes, index * 32, (index + 1) * 32)
        {
            return Some(found);
        }
    }
    check_range(bytes, bytes.len() - tail.len(), bytes.len())
}

/// Returns `true` when `block` has a forbidden control character, or a byte
/// that can start U+FFFE or U+FFFF.
fn is_suspect(block: &[u8; 32]) -> bool {
    const LOW: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x80 * LOW;
    let (words, _) = block.as_chunks::<8>();
    let marks = words.iter().fold(0, |marks, word| {
        let word = u64::from_le_bytes(*word);
        marks | word | word.wrapping_sub(0x20 * LOW)
    });
    if marks & HIGH == 0 {
        return false;
    }
    // The high bit of each byte that is not zero. No carry leaves a byte.
    let nonzero = |word: u64| ((word & !HIGH) + (0x7F * LOW)) | word;
    words.iter().any(|word| {
        let word = u64::from_le_bytes(*word);
        let not = |byte: u64| nonzero(word ^ (byte * LOW));
        let allowed = nonzero(word & (0xE0 * LOW)) | !(not(0x09) & not(0x0A) & not(0x0D));
        allowed & not(0xEF) & HIGH != HIGH
    })
}

#[inline(never)]
fn check_range(bytes: &[u8], start: usize, end: usize) -> Option<(usize, char)> {
    bytes
        .at(start..end)
        .iter()
        .enumerate()
        .find_map(|(index, &byte)| {
            let at = start + index;
            let found = match byte {
                0x09 | 0x0A | 0x0D => return None,
                0..0x20 => char::from(byte),
                0xEF => match bytes.get(at + 1..at + 3)? {
                    [0xBF, 0xBE] => '\u{FFFE}',
                    [0xBF, 0xBF] => '\u{FFFF}',
                    _ => return None,
                },
                _ => return None,
            };
            Some((at, found))
        })
}

//! Text in code page 932, the Shift-JIS of Windows.

use weavon_plugin_sdk::has_room;

/// The characters of the two-byte codes. `tools/cp932_table.py` writes them
/// from the Unicode mapping table `CP932.TXT`.
static TABLE: &[u8] = include_bytes!("cp932.bin");
const TRAILS: usize = 188;

pub(crate) fn decode(bytes: &[u8]) -> String {
    /// The length in UTF-8 of a half-width letter, which is one byte here.
    const MAX_CHAR: usize = 3;
    let mut text = String::new();
    // A failure stops the run, so its caller does not have to know it.
    if !has_room(text.try_reserve(bytes.len() * MAX_CHAR)) {
        return text;
    }
    let mut bytes = bytes.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        text.push(match byte {
            0..=0x7F => char::from(byte),
            0xA1..=0xDF => char::from_u32(0xFF61 - 0xA1 + u32::from(byte))
                .unwrap_or(char::REPLACEMENT_CHARACTER),
            _ => match bytes.peek().and_then(|&trail| pair(byte, trail)) {
                Some(ch) => {
                    bytes.next();
                    ch
                }
                None => char::REPLACEMENT_CHARACTER,
            },
        });
    }
    text
}

fn pair(lead: u8, trail: u8) -> Option<char> {
    let row = match lead {
        0x81..=0x9F => lead - 0x81,
        0xE0..=0xFC => lead - 0xE0 + 31,
        _ => return None,
    };
    let column = match trail {
        0x40..=0x7E => trail - 0x40,
        0x80..=0xFC => trail - 0x41,
        _ => return None,
    };
    let at = usize::from(row) * TRAILS + usize::from(column);
    let unit = crate::bytes::u16_at(TABLE, at * 2)?;
    char::from_u32(unit.into()).filter(|&ch| ch != '\0')
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn code_page_932_has_one_byte_and_two_byte_characters() {
        assert_eq!(
            decode(b"A\xB1\x83\x5C\x88\xEA\x91\xBE\x98\x59\xFB\xFC"),
            "Aｱソ一太郎髙"
        );
        assert_eq!(decode(b"\x81\x00\xFF\x81"), "\u{FFFD}\0\u{FFFD}\u{FFFD}");
    }
}

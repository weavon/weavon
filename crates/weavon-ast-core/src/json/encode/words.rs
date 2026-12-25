//! The fast loop for words, spaces and line breaks, which are most of a document.

use crate::Inline;

pub(super) const OPEN: &[u8; 16] = b"{\"t\":\"Str\",\"c\":\"";
pub(super) const CLOSE: &[u8; 3] = b"\"},";
pub(super) const SPACE: &[u8; 14] = b"{\"t\":\"Space\"},";
pub(super) const SOFT_BREAK: &[u8; 18] = b"{\"t\":\"SoftBreak\"},";
const CLOSE_AND_SPACE: &[u8; 17] = b"\"},{\"t\":\"Space\"},";
const LONGEST_WORD: usize = 3 * 8;
const ROOM: usize = 64;
const _: () = assert!(OPEN.len() + LONGEST_WORD + CLOSE_AND_SPACE.len() <= ROOM);

/// Writes words and spaces and removes them from `items`. Returns the number
/// of bytes.
#[inline(always)]
pub(super) fn write_words(items: &mut &[Inline], mut room: &mut [u8]) -> usize {
    let size = room.len();
    while let (Some(start), [item, after @ ..]) = (room.first_chunk_mut::<ROOM>(), *items) {
        let mut after = after;
        let length = match item {
            Inline::Str(text) => {
                let Some(length) = write_word(start, text.as_bytes()) else {
                    break;
                };
                if let [Inline::Space, rest @ ..] = after {
                    after = rest;
                    put(start, length, CLOSE_AND_SPACE)
                } else {
                    put(start, length, CLOSE)
                }
            }
            Inline::Space => put(start, 0, SPACE),
            Inline::SoftBreak => put(start, 0, SOFT_BREAK),
            _ => break,
        };
        room = &mut room[length..];
        *items = after;
    }
    size - room.len()
}

#[inline(always)]
fn put<const N: usize>(room: &mut [u8; ROOM], at: usize, bytes: &[u8; N]) -> usize {
    room[at..at + N].copy_from_slice(bytes);
    at + N
}

/// Returns 0 when no byte needs an escape. The space and `!` also give a value
/// above 0, because one test finds each byte below `#`.
#[inline(always)]
fn special(bytes: &[u8; 8]) -> u64 {
    const ONES: u64 = u64::MAX / 0xff;
    let word = u64::from_ne_bytes(*bytes);
    let below = word.wrapping_sub(ONES * u64::from(b'#'));
    let backslash = (word ^ (ONES * u64::from(b'\\'))).wrapping_sub(ONES);
    (below | backslash) & !word & (ONES << 7)
}

#[inline(always)]
fn write_word(room: &mut [u8; ROOM], text: &[u8]) -> Option<usize> {
    let length = text.len();
    if length > LONGEST_WORD || length == 0 {
        return None;
    }
    let start = put(room, 0, OPEN);
    let end = start + length;
    let found = if let (Some(first), Some(last)) = (text.first_chunk::<8>(), text.last_chunk::<8>())
    {
        put(room, start, first);
        let mut found = special(first) | special(last);
        if let Some(middle) = text[8..].first_chunk::<8>() {
            put(room, start + 8, middle);
            found |= special(middle);
        }
        put(room, end - 8, last);
        found
    } else if let (Some(first), Some(last)) = (text.first_chunk::<4>(), text.last_chunk::<4>()) {
        put(room, start, first);
        put(room, end - 4, last);
        let ([a, b, c, d], [e, f, g, h]) = (*first, *last);
        special(&[a, b, c, d, e, f, g, h])
    } else {
        let (first, middle, last) = (text[0], text[length / 2], text[length - 1]);
        room[start] = first;
        room[start + length / 2] = middle;
        room[end - 1] = last;
        special(&[first, middle, last, b'x', b'x', b'x', b'x', b'x'])
    };
    (found == 0).then_some(end)
}

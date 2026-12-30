use crate::{BrotliError::Distance, Result};
use weavon_base::Fuel;

static WORDS: &[u8; 122_784] = include_bytes!("dictionary.bin");

const WIDTH: [u8; 25] = [
    0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5,
];

const START: [usize; 25] = {
    let mut offset = [0; 25];
    let mut n = 4;
    while n < 24 {
        offset[n + 1] = offset[n] + (n << WIDTH[n]);
        n += 1;
    }
    offset
};

#[derive(Clone, Copy)]
enum Transform {
    Identity,
    OmitFirst(usize),
    OmitLast(usize),
    UpperFirst,
    UpperAll,
}

use Transform::*;

static TRANSFORMS: [(&[u8], Transform, &[u8]); 121] = [
    (b"", Identity, b""),
    (b"", Identity, b" "),
    (b" ", Identity, b" "),
    (b"", OmitFirst(1), b""),
    (b"", UpperFirst, b" "),
    (b"", Identity, b" the "),
    (b" ", Identity, b""),
    (b"s ", Identity, b" "),
    (b"", Identity, b" of "),
    (b"", UpperFirst, b""),
    (b"", Identity, b" and "),
    (b"", OmitFirst(2), b""),
    (b"", OmitLast(1), b""),
    (b", ", Identity, b" "),
    (b"", Identity, b", "),
    (b" ", UpperFirst, b" "),
    (b"", Identity, b" in "),
    (b"", Identity, b" to "),
    (b"e ", Identity, b" "),
    (b"", Identity, b"\""),
    (b"", Identity, b"."),
    (b"", Identity, b"\">"),
    (b"", Identity, b"\n"),
    (b"", OmitLast(3), b""),
    (b"", Identity, b"]"),
    (b"", Identity, b" for "),
    (b"", OmitFirst(3), b""),
    (b"", OmitLast(2), b""),
    (b"", Identity, b" a "),
    (b"", Identity, b" that "),
    (b" ", UpperFirst, b""),
    (b"", Identity, b". "),
    (b".", Identity, b""),
    (b" ", Identity, b", "),
    (b"", OmitFirst(4), b""),
    (b"", Identity, b" with "),
    (b"", Identity, b"'"),
    (b"", Identity, b" from "),
    (b"", Identity, b" by "),
    (b"", OmitFirst(5), b""),
    (b"", OmitFirst(6), b""),
    (b" the ", Identity, b""),
    (b"", OmitLast(4), b""),
    (b"", Identity, b". The "),
    (b"", UpperAll, b""),
    (b"", Identity, b" on "),
    (b"", Identity, b" as "),
    (b"", Identity, b" is "),
    (b"", OmitLast(7), b""),
    (b"", OmitLast(1), b"ing "),
    (b"", Identity, b"\n\t"),
    (b"", Identity, b":"),
    (b" ", Identity, b". "),
    (b"", Identity, b"ed "),
    (b"", OmitFirst(9), b""),
    (b"", OmitFirst(7), b""),
    (b"", OmitLast(6), b""),
    (b"", Identity, b"("),
    (b"", UpperFirst, b", "),
    (b"", OmitLast(8), b""),
    (b"", Identity, b" at "),
    (b"", Identity, b"ly "),
    (b" the ", Identity, b" of "),
    (b"", OmitLast(5), b""),
    (b"", OmitLast(9), b""),
    (b" ", UpperFirst, b", "),
    (b"", UpperFirst, b"\""),
    (b".", Identity, b"("),
    (b"", UpperAll, b" "),
    (b"", UpperFirst, b"\">"),
    (b"", Identity, b"=\""),
    (b" ", Identity, b"."),
    (b".com/", Identity, b""),
    (b" the ", Identity, b" of the "),
    (b"", UpperFirst, b"'"),
    (b"", Identity, b". This "),
    (b"", Identity, b","),
    (b".", Identity, b" "),
    (b"", UpperFirst, b"("),
    (b"", UpperFirst, b"."),
    (b"", Identity, b" not "),
    (b" ", Identity, b"=\""),
    (b"", Identity, b"er "),
    (b" ", UpperAll, b" "),
    (b"", Identity, b"al "),
    (b" ", UpperAll, b""),
    (b"", Identity, b"='"),
    (b"", UpperAll, b"\""),
    (b"", UpperFirst, b". "),
    (b" ", Identity, b"("),
    (b"", Identity, b"ful "),
    (b" ", UpperFirst, b". "),
    (b"", Identity, b"ive "),
    (b"", Identity, b"less "),
    (b"", UpperAll, b"'"),
    (b"", Identity, b"est "),
    (b" ", UpperFirst, b"."),
    (b"", UpperAll, b"\">"),
    (b" ", Identity, b"='"),
    (b"", UpperFirst, b","),
    (b"", Identity, b"ize "),
    (b"", UpperAll, b"."),
    (b"\xc2\xa0", Identity, b""),
    (b" ", Identity, b","),
    (b"", UpperFirst, b"=\""),
    (b"", UpperAll, b"=\""),
    (b"", Identity, b"ous "),
    (b"", UpperAll, b", "),
    (b"", UpperFirst, b"='"),
    (b" ", UpperFirst, b","),
    (b" ", UpperAll, b"=\""),
    (b" ", UpperAll, b", "),
    (b"", UpperAll, b","),
    (b"", UpperAll, b"("),
    (b"", UpperAll, b". "),
    (b" ", UpperAll, b"."),
    (b"", UpperAll, b"='"),
    (b" ", UpperAll, b". "),
    (b" ", UpperFirst, b"=\""),
    (b" ", UpperAll, b"='"),
    (b" ", UpperFirst, b"='"),
];

fn uppercase(bytes: &mut [u8], all: bool) {
    let mut pos = 0;
    while pos < bytes.len() {
        let (width, mask) = match bytes[pos] {
            b'a'..=b'z' => (1, 32),
            0..=191 => (1, 0),
            192..=223 => (2, 32),
            _ => (3, 5),
        };
        pos += width;
        if pos <= bytes.len() {
            bytes[pos - 1] ^= mask;
        }
        if !all {
            break;
        }
    }
}

pub(super) fn word<'a>(
    len: usize,
    id: usize,
    scratch: &'a mut [u8; 37],
    fuel: &mut Fuel,
) -> Result<&'a [u8]> {
    if !(4..=24).contains(&len) {
        return Err(Distance);
    }
    let bits = WIDTH[len];
    let &(prefix, transform, suffix) = TRANSFORMS.get(id >> bits).ok_or(Distance)?;
    let offset = START[len] + len * (id & ((1 << bits) - 1));
    let word = &WORDS[offset..offset + len];
    let body = match transform {
        OmitFirst(n) => &word[n.min(len)..],
        OmitLast(n) => &word[..len.saturating_sub(n)],
        _ => word,
    };
    let end = prefix.len() + body.len();
    let size = end + suffix.len();
    fuel.step(size)?;
    scratch[..prefix.len()].copy_from_slice(prefix);
    let bytes = &mut scratch[prefix.len()..end];
    bytes.copy_from_slice(body);
    match transform {
        UpperFirst => uppercase(bytes, false),
        UpperAll => uppercase(bytes, true),
        _ => {}
    }
    scratch[end..size].copy_from_slice(suffix);
    Ok(&scratch[..size])
}

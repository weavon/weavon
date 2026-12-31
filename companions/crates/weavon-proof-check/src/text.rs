//! Pinned NFC, full case folding and visible characters.

mod tables;

use crate::{R, V};
use tables::{CLASS, FOLD, FOLD_LONG, MARKS, PAIRS, PARTS, VISIBLE};
use weavon_base::Fuel;

/// The cost of the table lookups for one character.
const LOOKUP: usize = 16;

fn find<T>(rows: &[T], c: u32, range: impl Fn(&T) -> (u32, u32)) -> Option<&T> {
    let at = rows.partition_point(|row| range(row).1 < c);
    rows.get(at).filter(|row| range(row).0 <= c)
}

fn class(c: u32) -> u8 {
    find(CLASS, c, |row| (row.0, row.1)).map_or(0, |row| row.2)
}

fn compose(a: u32, b: u32) -> Option<u32> {
    match (a, b) {
        (0x1100..=0x1112, 0x1161..=0x1175) => {
            Some(0xac00 + ((a - 0x1100) * 21 + (b - 0x1161)) * 28)
        }
        (0xac00..=0xd7a3, 0x11a8..=0x11c2) if (a - 0xac00).is_multiple_of(28) => {
            Some(a + b - 0x11a7)
        }
        _ => {
            let parts = |&row: &u16| PARTS[usize::from(row)];
            let key = |row: &u16| (parts(row).1, parts(row).2);
            let at = PAIRS.binary_search_by_key(&(a, b), key).ok()?;
            Some(parts(&PAIRS[at]).0)
        }
    }
}

/// Append one character and keep each run of marks in class order.
fn push_mark(out: &mut V<(u32, u8)>, c: u32, f: &mut Fuel) -> R<()> {
    f.step(LOOKUP)?;
    let class = class(c);
    out.push((c, class), f)?;
    let mut at = out.len() - 1;
    while class != 0 && at > 0 && out[at - 1].1 > class {
        f.step(1)?;
        out.swap(at - 1, at);
        at -= 1;
    }
    Ok(())
}

fn decompose(mut c: u32, out: &mut V<(u32, u8)>, f: &mut Fuel) -> R<()> {
    if (0xac00..=0xd7a3).contains(&c) {
        let at = c - 0xac00;
        push_mark(out, 0x1100 + at / 588, f)?;
        push_mark(out, 0x1161 + at % 588 / 28, f)?;
        if !at.is_multiple_of(28) {
            push_mark(out, 0x11a7 + at % 28, f)?;
        }
        return Ok(());
    }
    let mut tail = V::new();
    while let Some(&(_, first, second)) = find(PARTS, c, |row| (row.0, row.0)) {
        f.step(LOOKUP)?;
        if second != 0 {
            tail.push(second, f)?;
        }
        c = first;
    }
    push_mark(out, c, f)?;
    while let Some(c) = tail.pop() {
        push_mark(out, c, f)?;
    }
    Ok(())
}

fn nfc(text: &str, f: &mut Fuel) -> R<V<u32>> {
    let mut parts = V::new();
    for c in text.chars() {
        decompose(c.into(), &mut parts, f)?;
    }
    let mut out: V<u32> = V::new();
    let mut starter = None;
    let mut last = 0;
    for &(c, class) in parts.iter() {
        f.step(LOOKUP)?;
        if let Some(at) = starter
            && (last == 0 && at + 1 == out.len() || last != 0 && last < class)
            && let Some(joined) = compose(out[at], c)
        {
            out[at] = joined;
            continue;
        }
        if class == 0 {
            starter = Some(out.len());
        }
        last = class;
        out.push(c, f)?;
    }
    Ok(out)
}

fn fold(chars: impl Iterator<Item = u32>, f: &mut Fuel) -> R<V<u32>> {
    let mut out = V::new();
    for c in chars {
        f.step(LOOKUP)?;
        if let Some((_, long)) = find(FOLD_LONG, c, |row| (row.0, row.0)) {
            for &c in long.iter().filter(|&&c| c != 0) {
                out.push(c, f)?;
            }
            continue;
        }
        let run = find(FOLD, c, |row| (row.0, row.1)).filter(|row| (c - row.0) % row.2 == 0);
        out.push(run.map_or(c, |row| c.wrapping_add_signed(row.3)), f)?;
    }
    Ok(out)
}

/// Full case folding without normalization.
pub(crate) fn casefold(text: &str, f: &mut Fuel) -> R<V<u32>> {
    fold(text.chars().map(u32::from), f)
}

/// The key that RFC 10 compares for defined terms.
pub(crate) fn term_key(text: &str, f: &mut Fuel) -> R<V<u32>> {
    let chars = nfc(text, f)?;
    let blank = |c: &u32| char::from_u32(*c).is_some_and(char::is_whitespace);
    let start = chars.iter().take_while(|c| blank(c)).count();
    let end = chars.len() - chars[start..].iter().rev().take_while(|c| blank(c)).count();
    fold(chars[start..end].iter().copied(), f)
}

fn any(text: &str, tables: &[&[(u32, u32)]], f: &mut Fuel) -> R<bool> {
    for c in text.chars() {
        f.step(LOOKUP)?;
        if tables
            .iter()
            .any(|rows| find(rows, c.into(), |row| *row).is_some())
        {
            return Ok(true);
        }
    }
    Ok(false)
}
/// Whether the text has a letter, number, punctuation character or symbol.
pub(crate) fn visible(text: &str, f: &mut Fuel) -> R<bool> {
    any(text, &[VISIBLE], f)
}
/// As [`visible`], and a combining mark also counts.
pub(crate) fn printable(text: &str, f: &mut Fuel) -> R<bool> {
    any(text, &[VISIBLE, MARKS], f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, string::String};
    use weavon_base::hash::{Digest32, Sha256};

    #[test]
    fn each_character_has_the_key_that_python_computes() {
        let mut total = Sha256::new();
        for c in '\0'..=char::MAX {
            let mut f = Fuel::new(1 << 16, 1 << 16, 1);
            let text = if c.is_control() {
                String::new()
            } else {
                format!("{c}a\u{323}\u{301}{c}")
            };
            let key = term_key(&text, &mut f).unwrap();
            let mut utf8 = [0; 4];
            for &c in key.iter() {
                let c = char::from_u32(c).unwrap();
                total.update(c.encode_utf8(&mut utf8).as_bytes());
            }
            let text = c.encode_utf8(&mut utf8);
            for seen in [visible(text, &mut f), printable(text, &mut f)] {
                total.update(if seen.unwrap() { b"1" } else { b"0" });
            }
            total.update(b"\n");
        }
        assert_eq!(Digest32::from_hex(tables::SAMPLES), Ok(total.finalize()));
    }
}

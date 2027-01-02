use super::*;
mod data;
pub(crate) use data::*;

fn lookup(bytes: &[u8], c: char) -> usize {
    let page = |i: usize| u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]) as usize;
    let block = (c as usize) >> 8;
    let ranges = &bytes[514..];
    let (mut lo, mut hi) = if block < 256 {
        (page(block), page(block + 1) + 1)
    } else {
        (page(256), ranges.len() / 4)
    };
    let record = |i: usize| {
        let p = i * 4;
        u32::from_le_bytes([ranges[p], ranges[p + 1], ranges[p + 2], ranges[p + 3]])
    };

    while lo + 1 < hi {
        let m = (lo + hi) / 2;
        if record(m) >> 11 <= c as u32 {
            lo = m
        } else {
            hi = m
        }
    }
    (record(lo) & 2047) as usize
}
pub fn script_tag(c: char) -> Tag {
    script(c)
}
pub fn mirrored(c: char) -> char {
    match mirror(c) {
        0 => c,
        x => char::from_u32(x as u32).unwrap_or(c),
    }
}
pub(crate) fn mark(c: char) -> bool {
    matches!(category(c), Category::Mn | Category::Me | Category::Mc)
}

fn canonical(bytes: &[u8], key: (u32, u32), reverse: bool) -> Option<(u32, u32)> {
    let (mut lo, mut hi) = (0, bytes.len() / 12);
    while lo < hi {
        let m = (lo + hi) / 2;
        let row = &bytes[12 * m..12 * m + 12];
        let read = |i: usize| u32::from_le_bytes([row[i], row[i + 1], row[i + 2], row[i + 3]]);
        let a = read(0);
        let b = read(4);
        match (a, if reverse { 0 } else { b }).cmp(&key) {
            core::cmp::Ordering::Less => lo = m + 1,
            core::cmp::Ordering::Greater => hi = m,
            core::cmp::Ordering::Equal => return Some((b, read(8))),
        }
    }
    None
}
pub(crate) fn compose(a: char, b: char) -> Option<char> {
    let (_, c) = canonical(
        include_bytes!("unicode/compose.bin"),
        (a as u32, b as u32),
        false,
    )?;
    char::from_u32(c)
}
pub(crate) fn decompose(c: char) -> Option<(char, Option<char>)> {
    let (a, b) = canonical(include_bytes!("unicode/decompose.bin"), (c as u32, 0), true)?;
    Some((
        char::from_u32(a)?,
        if b == 0 { None } else { char::from_u32(b) },
    ))
}

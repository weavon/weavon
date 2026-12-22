//! Bounds-checked big-endian reads from untrusted bytes.

/// Returns `len` bytes of `data` that start at `offset`.
pub(crate) fn slice(data: &[u8], offset: usize, len: usize) -> Option<&[u8]> {
    data.get(offset..offset.checked_add(len)?)
}

/// Reads the byte at `offset`.
pub(crate) fn u8_at(data: &[u8], offset: usize) -> Option<u8> {
    data.get(offset).copied()
}

pub(crate) fn i8_at(data: &[u8], offset: usize) -> Option<i8> {
    u8_at(data, offset).map(u8::cast_signed)
}

/// Reads a big-endian `u16` at `offset`.
pub(crate) fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    let b = slice(data, offset, 2)?;
    Some(u16::from_be_bytes([*b.first()?, *b.get(1)?]))
}

/// Reads a big-endian `i16` at `offset`.
pub(crate) fn i16_at(data: &[u8], offset: usize) -> Option<i16> {
    u16_at(data, offset).map(|v| i16::from_be_bytes(v.to_be_bytes()))
}

pub(crate) fn u24_at(data: &[u8], offset: usize) -> Option<usize> {
    let high = usize::from(u8_at(data, offset)?);
    let low = usize::from(u16_at(data, offset.checked_add(1)?)?);
    Some(high << 16 | low)
}

/// Reads a big-endian `u32` at `offset`.
pub(crate) fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    let b = slice(data, offset, 4)?;
    Some(u32::from_be_bytes([
        *b.first()?,
        *b.get(1)?,
        *b.get(2)?,
        *b.get(3)?,
    ]))
}

pub(crate) fn offset32_at(data: &[u8], offset: usize) -> Option<usize> {
    usize::try_from(u32_at(data, offset)?).ok()
}

/// Reads a 4-byte tag at `offset`.
pub(crate) fn tag_at(data: &[u8], offset: usize) -> Option<[u8; 4]> {
    let b = slice(data, offset, 4)?;
    Some([*b.first()?, *b.get(1)?, *b.get(2)?, *b.get(3)?])
}

/// Returns the bytes of `data` from `offset` to the end.
pub(crate) fn tail(data: &[u8], offset: usize) -> Option<&[u8]> {
    data.get(offset..)
}

/// Finds a record in a sorted array of fixed-size records with a binary
/// search. `key` reads the key of the record at the given byte offset, and
/// `cmp` compares that key with the searched value.
pub(crate) fn binary_search(
    data: &[u8],
    start: usize,
    count: usize,
    size: usize,
    mut cmp: impl FnMut(usize) -> Option<std::cmp::Ordering>,
) -> Option<usize> {
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let offset = start.checked_add(mid.checked_mul(size)?)?;
        slice(data, offset, size)?;
        match cmp(offset)? {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return Some(offset),
        }
    }
    None
}

pub(crate) fn find_range(
    data: &[u8],
    start: usize,
    count: usize,
    size: usize,
    value: u16,
) -> Option<usize> {
    binary_search(data, start, count, size, |at| {
        let (first, last) = (u16_at(data, at)?, u16_at(data, at + 2)?);
        Some(if last < value {
            std::cmp::Ordering::Less
        } else if first > value {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        })
    })
}

//! Bounds-checked big-endian reads from untrusted bytes.

use std::cmp::Ordering;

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

/// Reads a signed number with 14 fraction bits.
pub(crate) fn f2dot14_at(data: &[u8], offset: usize) -> Option<f32> {
    i16_at(data, offset).map(|v| f32::from(v) / 16384.0)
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
    mut cmp: impl FnMut(usize) -> Option<Ordering>,
) -> Option<usize> {
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let offset = start.checked_add(mid.checked_mul(size)?)?;
        slice(data, offset, size)?;
        match cmp(offset)? {
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
            Ordering::Equal => return Some(offset),
        }
    }
    None
}

/// The place of the first and the last value of a record. The record is for
/// all values between these two values.
pub(crate) type Ends = [usize; 2];

/// A record starts with its only value.
pub(crate) const KEY: Ends = [0, 0];
/// A record starts with its first value and its last value.
pub(crate) const RANGE: Ends = [0, 2];

/// Finds the record of `value` in a sorted array of fixed-size records.
pub(crate) fn find_record(
    data: &[u8],
    start: usize,
    count: usize,
    size: usize,
    [first, last]: Ends,
    value: u16,
) -> Option<usize> {
    binary_search(data, start, count, size, |at| {
        Some(if u16_at(data, at + last)? < value {
            Ordering::Less
        } else if u16_at(data, at + first)? > value {
            Ordering::Greater
        } else {
            Ordering::Equal
        })
    })
}

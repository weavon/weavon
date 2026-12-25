//! A scan of 8 bytes at a time for the bytes that end the plain part of a
//! JSON string: `"`, `\` and the control characters below 0x20.
//!
//! The scan reads each group of 8 bytes as one `u64` (SWAR: SIMD within a
//! register). The code is safe Rust and gives the same index as a scan of
//! one byte at a time.

/// The byte 0x01 in each of the 8 bytes.
const ONES: u64 = u64::from_ne_bytes([0x01; 8]);
/// The byte 0x80 in each of the 8 bytes.
pub const HIGHS: u64 = u64::from_ne_bytes([0x80; 8]);

/// Returns `true` for `"`, `\` and a control character below 0x20.
#[inline]
pub fn is_special(byte: u8) -> bool {
    byte < 0x20 || byte == b'"' || byte == b'\\'
}

/// Returns a word with the high bit set in each byte of `word` that is
/// below 0x20 or equal to `"` or `\`. A byte from 0x80 never matches. The
/// lowest set bit is always a match. A bit above it can be set without a
/// match.
#[inline(always)]
pub fn special_bits(word: u64) -> u64 {
    // The change of bit 1 puts `"` (0x22) next to the control characters.
    let quote_or_below = (word ^ (ONES * 0x02)).wrapping_sub(ONES * 0x21);
    let backslash = (word ^ (ONES * u64::from(b'\\'))).wrapping_sub(ONES);
    (quote_or_below | backslash) & !word & HIGHS
}

/// Loads a native-endian `u64` from `bytes[offset..offset + 8]`.
#[inline(always)]
fn load_u64<const N: usize>(bytes: &[u8; N], offset: usize) -> u64 {
    bytes[offset..]
        .first_chunk::<8>()
        .map_or(0, |chunk| u64::from_ne_bytes(*chunk))
}

/// Loads a native-endian `u128` from `bytes[offset..offset + 16]`.
#[inline(always)]
fn load_u128<const N: usize>(bytes: &[u8; N], offset: usize) -> u128 {
    bytes[offset..]
        .first_chunk::<16>()
        .map_or(0, |chunk| u128::from_ne_bytes(*chunk))
}

/// Compares the first 16 bytes of `bytes` against a 16-byte literal using a
/// single native-endian `u128` load.
#[inline(always)]
pub fn starts_with_16(bytes: &[u8], expected: &[u8; 16]) -> bool {
    let Some((chunk, _)) = bytes.split_first_chunk::<16>() else {
        return false;
    };
    u128::from_ne_bytes(*chunk) == u128::from_ne_bytes(*expected)
}

/// Compares the first 13 bytes of `bytes` against a 13-byte literal using two
/// overlapping `u64` loads.
#[inline(always)]
pub fn starts_with_13(bytes: &[u8], expected: &[u8; 13]) -> bool {
    let Some((chunk, _)) = bytes.split_first_chunk::<13>() else {
        return false;
    };
    load_u64(chunk, 0) == load_u64(expected, 0) && load_u64(chunk, 5) == load_u64(expected, 5)
}

/// Compares the first 17 bytes of `bytes` against a 17-byte literal using a
/// `u128` load plus the final byte.
#[inline(always)]
pub fn starts_with_17(bytes: &[u8], expected: &[u8; 17]) -> bool {
    let Some((chunk, _)) = bytes.split_first_chunk::<17>() else {
        return false;
    };
    load_u128(chunk, 0) == load_u128(expected, 0) && chunk[16] == expected[16]
}

/// Compares the first 37 bytes of `bytes` against a 37-byte literal using two
/// `u128` loads and one overlapping `u64` load.
#[inline(always)]
pub fn starts_with_37(bytes: &[u8], expected: &[u8; 37]) -> bool {
    let Some((chunk, _)) = bytes.split_first_chunk::<37>() else {
        return false;
    };
    load_u128(chunk, 0) == load_u128(expected, 0)
        && load_u128(chunk, 16) == load_u128(expected, 16)
        && load_u64(chunk, 29) == load_u64(expected, 29)
}

/// Compares the first 12 bytes of `bytes` against a 12-byte literal using two
/// overlapping `u64` loads.
#[inline(always)]
pub fn starts_with_12(bytes: &[u8], expected: &[u8; 12]) -> bool {
    let Some((chunk, _)) = bytes.split_first_chunk::<12>() else {
        return false;
    };
    load_u64(chunk, 0) == load_u64(expected, 0) && load_u64(chunk, 4) == load_u64(expected, 4)
}

/// Compares the first 10 bytes of `bytes` against a 10-byte literal using two
/// overlapping `u64` loads.
#[inline(always)]
pub fn starts_with_10(bytes: &[u8], expected: &[u8; 10]) -> bool {
    let Some((chunk, _)) = bytes.split_first_chunk::<10>() else {
        return false;
    };
    load_u64(chunk, 0) == load_u64(expected, 0) && load_u64(chunk, 2) == load_u64(expected, 2)
}

/// Compares the first 6 bytes of `bytes` against a 6-byte literal.
#[inline(always)]
pub fn starts_with_6(bytes: &[u8], expected: &[u8; 6]) -> bool {
    let Some((chunk, _)) = bytes.split_first_chunk::<6>() else {
        return false;
    };
    u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        == u32::from_ne_bytes([expected[0], expected[1], expected[2], expected[3]])
        && u16::from_ne_bytes([chunk[4], chunk[5]])
            == u16::from_ne_bytes([expected[4], expected[5]])
}

/// Compares the first 5 bytes of `bytes` against a 5-byte literal.
#[inline(always)]
pub fn starts_with_5(bytes: &[u8], expected: &[u8; 5]) -> bool {
    let Some((chunk, _)) = bytes.split_first_chunk::<5>() else {
        return false;
    };
    u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        == u32::from_ne_bytes([expected[0], expected[1], expected[2], expected[3]])
        && chunk[4] == expected[4]
}

/// Returns `true` if any byte in `bytes` is `"`, `\` or `< 0x20`.
///
/// Uses branchless packed SWAR loads for short slices (`<= 16` bytes, which make
/// up over 99% of Pandoc `Str` nodes) and 8-byte SWAR chunks with an
/// overlapping tail load for longer slices.
#[inline(always)]
pub fn has_special(bytes: &[u8]) -> bool {
    let len = bytes.len();
    if len >= 8 {
        if len <= 16 {
            let first = u64::from_ne_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ]);
            let last = u64::from_ne_bytes([
                bytes[len - 8],
                bytes[len - 7],
                bytes[len - 6],
                bytes[len - 5],
                bytes[len - 4],
                bytes[len - 3],
                bytes[len - 2],
                bytes[len - 1],
            ]);
            return (special_bits(first) | special_bits(last)) != 0;
        }
        return has_special_long(bytes);
    }
    if len >= 4 {
        let word = u64::from_ne_bytes([
            bytes[0],
            bytes[1],
            bytes[2],
            bytes[3],
            bytes[len - 4],
            bytes[len - 3],
            bytes[len - 2],
            bytes[len - 1],
        ]);
        return special_bits(word) != 0;
    }
    if len == 0 {
        return false;
    }
    let word = u64::from_ne_bytes([
        bytes[0],
        bytes[len >> 1],
        bytes[len - 1],
        b' ',
        b' ',
        b' ',
        b' ',
        b' ',
    ]);
    special_bits(word) != 0
}

#[cold]
#[inline(never)]
fn has_special_long(bytes: &[u8]) -> bool {
    let (chunks, remainder) = bytes.as_chunks::<8>();
    let mut acc = 0u64;
    for chunk in chunks {
        acc |= special_bits(u64::from_ne_bytes(*chunk));
    }
    if !remainder.is_empty() {
        let tail = &bytes[bytes.len() - 8..];
        let word = u64::from_ne_bytes([
            tail[0], tail[1], tail[2], tail[3], tail[4], tail[5], tail[6], tail[7],
        ]);
        acc |= special_bits(word);
    }
    acc != 0
}

/// Returns the index of the first special byte of `bytes` at or after
/// `from`.
#[inline(always)]
pub fn find_special(bytes: &[u8], from: usize) -> Option<usize> {
    let rest = bytes.get(from..)?;
    if let Some((first, tail)) = rest.split_first_chunk::<8>() {
        let mask = special_bits(u64::from_ne_bytes(*first));
        if mask != 0 {
            #[cfg(target_endian = "little")]
            {
                return Some(from + ((mask.trailing_zeros() as usize) >> 3));
            }
            #[cfg(not(target_endian = "little"))]
            if let Some(index) = first.iter().position(|&byte| is_special(byte)) {
                return Some(from + index);
            }
        }
        return find_special_rest(tail, from + 8);
    }
    for (i, &byte) in rest.iter().enumerate() {
        if is_special(byte) {
            return Some(from + i);
        }
    }
    None
}

#[inline(never)]
fn find_special_rest(rest: &[u8], mut offset: usize) -> Option<usize> {
    let (chunks, remainder) = rest.as_chunks::<8>();
    for chunk in chunks {
        let mask = special_bits(u64::from_ne_bytes(*chunk));
        if mask != 0 {
            #[cfg(target_endian = "little")]
            {
                return Some(offset + ((mask.trailing_zeros() as usize) >> 3));
            }
            #[cfg(not(target_endian = "little"))]
            if let Some(index) = chunk.iter().position(|&byte| is_special(byte)) {
                return Some(offset + index);
            }
        }
        offset += 8;
    }
    for (i, &byte) in remainder.iter().enumerate() {
        if is_special(byte) {
            return Some(offset + i);
        }
    }
    None
}

/// Returns the index of the first special byte of `bytes` from `pos`, or the
/// length of `bytes`. Adds the bits of each word that it reads to `high`, so
/// `*high & HIGHS == 0` proves that the text before the index is ASCII.
#[inline(always)]
pub fn plain_end(bytes: &[u8], mut pos: usize, high: &mut u64) -> usize {
    while let Some(chunk) = bytes.get(pos..).and_then(<[u8]>::first_chunk::<8>) {
        let word = u64::from_le_bytes(*chunk);
        *high |= word;
        let special = special_bits(word);
        if special != 0 {
            return pos + (special.trailing_zeros() as usize >> 3);
        }
        pos += 8;
    }
    while let Some(&byte) = bytes.get(pos)
        && !is_special(byte)
    {
        *high |= u64::from(byte);
        pos += 1;
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slow(bytes: &[u8], from: usize) -> Option<usize> {
        bytes
            .get(from..)?
            .iter()
            .position(|&byte| is_special(byte))
            .map(|index| from + index)
    }

    #[test]
    fn the_scan_agrees_with_a_scan_of_one_byte_at_a_time() {
        // Each byte value at each position of a 19-byte text, on a
        // background of plain ASCII and of UTF-8 lead and continuation bytes.
        for background in [b'a', 0x80, 0xC3, 0xFF, 0x21, 0x1F + 1, 0x5B, 0x5D] {
            for position in 0..19 {
                for value in 0..=255u8 {
                    let mut bytes = vec![background; 19];
                    bytes[position] = value;
                    for from in [0, 1, 7, 8, 9, 18, 19, 20] {
                        assert_eq!(
                            find_special(&bytes, from),
                            slow(&bytes, from),
                            "{background} {position} {value} {from}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_special_byte_matches_and_no_other_byte_does() {
        for value in 0..=255u8 {
            let word = u64::from_ne_bytes([value; 8]);
            assert_eq!(special_bits(word) != 0, is_special(value), "{value}");
        }
    }

    #[test]
    fn has_special_agrees_with_byte_scan_across_all_lengths() {
        assert!(!has_special(b""));
        for len in 1..=25 {
            for background in [b'a', 0x20, 0x7F, 0x80, 0xC3, 0xFF] {
                let clean = vec![background; len];
                assert!(!has_special(&clean), "{len} {background}");
                for pos in 0..len {
                    for value in [
                        0x00, 0x09, 0x0A, 0x0D, 0x1F, 0x20, b'"', b'\\', b'/', 0x7F, 0x80,
                    ] {
                        let mut bytes = vec![background; len];
                        bytes[pos] = value;
                        assert_eq!(
                            has_special(&bytes),
                            is_special(value),
                            "{len} {background} {pos} {value}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn plain_end_agrees_with_a_scan_and_sees_each_byte_that_is_not_ascii() {
        for background in [b'a', 0x80, 0xC3, 0x7F, b' '] {
            for position in 0..19 {
                for value in [0x00, 0x1F, 0x20, b'"', b'\\', b'x', 0x80, 0xFF] {
                    let mut bytes = vec![background; 19];
                    bytes[position] = value;
                    for from in [0, 1, 7, 8, 9, 17, 18, 19] {
                        let mut high = 0;
                        let end = plain_end(&bytes, from, &mut high);
                        let label = format!("{background} {position} {value} {from}");
                        assert_eq!(end, slow(&bytes, from).unwrap_or(19), "{label}");
                        assert!(high & HIGHS != 0 || bytes[from..end].is_ascii(), "{label}");
                    }
                }
            }
        }
    }
}

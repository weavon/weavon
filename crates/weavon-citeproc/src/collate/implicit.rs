/// The lowest first weight of an ideograph.
pub(crate) const FIRST_IDEOGRAPH: u32 = 0xFB40;

/// The number of parts of the root table. A later part holds rarer scripts.
pub(crate) const PARTS: usize = 4;

/// The part of the root table that holds the entry of a code point. A longer
/// sequence is in the last of the parts of its code points. Most ideographs
/// have no entry.
pub(crate) fn part(cp: u32) -> usize {
    match cp {
        0x20..0x180 | 0x300..0x329 | 0x2010..0x201A => 0,
        0..0x600 | 0x1E00..0x2190 | 0x3400..0x4DC0 | 0x4E00..0xA000 => 1,
        0x600..0x1200 | 0x3000..0x3100 | 0xFF00..0xFFF0 => 2,
        _ => 3,
    }
}

/// The two primary weights of `calculateImplicitWeight`.
pub(crate) fn implicit_primaries(cp: u32) -> [u16; 2] {
    let unified = matches!(cp,
        0x3400..=0x4DBF | 0x4E00..=0x9FFC | 0xFA0E..=0xFA0F | 0xFA11 | 0xFA13..=0xFA14
        | 0xFA1F | 0xFA21 | 0xFA23..=0xFA24 | 0xFA27..=0xFA29 | 0x20000..=0x2A6DD
        | 0x2A700..=0x2B734 | 0x2B740..=0x2B81D | 0x2B820..=0x2CEA1 | 0x2CEB0..=0x2EBE0
        | 0x30000..=0x3134A);
    let core = matches!(cp, 0x4E00..=0x9FFF | 0xF900..=0xFAFF);
    let (aaaa, bbbb) = match cp {
        0x17000..=0x18AFF | 0x18D00..=0x18D8F => (0xFB00, (cp - 0x17000) | 0x8000),
        0x1B170..=0x1B2FF => (0xFB01, (cp - 0x1B170) | 0x8000),
        0x18B00..=0x18CFF => (0xFB02, (cp - 0x18B00) | 0x8000),
        _ if unified && core => (FIRST_IDEOGRAPH + (cp >> 15), (cp & 0x7FFF) | 0x8000),
        _ if unified => (0xFB80 + (cp >> 15), (cp & 0x7FFF) | 0x8000),
        _ => (0xFBC0 + (cp >> 15), (cp & 0x7FFF) | 0x8000),
    };
    [aaaa, bbbb].map(|weight| u16::try_from(weight).unwrap_or(u16::MAX))
}

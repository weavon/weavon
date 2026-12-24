use std::borrow::Cow;
use std::slice;
use std::sync::LazyLock;

use weavon_core::lzma_decompress_prefix;
use weavon_core::shared::{canonical_decomposition, nfc, nfc_with_spans};

use crate::fold_table;

static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let packed = lzma_decompress_prefix(&fold_table::TABLES, usize::MAX).unwrap_or_default();
    let bytes = &mut packed.iter();
    Tables {
        mapping: RangeTable::unpack(bytes),
        composing: RangeTable::unpack(bytes),
    }
});

struct Tables {
    mapping: RangeTable,
    composing: RangeTable,
}

/// Returns `toNFKC_Casefold(text)` of Unicode 18.0.0. The result is in NFKC,
/// has full case folding, and has no default ignorable code points.
///
/// The index folds each text and each query with this function, so
/// `ＳＴＲＡßＥ`, `strasse` and `Straße` find each other.
///
/// ```
/// assert_eq!(weavon_index::fold("ＳＴＲＡßＥ ﬁle\u{AD}name"), "strasse filename");
/// ```
pub fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut mapped = String::with_capacity(text.len());
    for c in text.chars() {
        push_folded(c, &mut mapped);
    }
    if !mapped.chars().any(composes) {
        return mapped;
    }
    match nfc(&mapped) {
        Cow::Borrowed(_) => mapped,
        Cow::Owned(composed) => composed,
    }
}

fn push_folded(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    let code = u32::from(c);
    if is_unmapped(code) {
        out.push(c);
    } else if let Some(target) = TABLES.mapping.target(code) {
        out.push_str(target);
    } else if matches!(code, 0xF900..=0xFAFF | 0x2F800..=0x2FA1F)
        && let Some(parts) = canonical_decomposition(c)
    {
        // The table has no CJK compatibility ideographs.
        out.extend(parts);
    } else {
        out.push(c);
    }
}

/// Hiragana, Katakana, CJK unified ideographs and Hangul syllables have no
/// `NFKC_Casefold` mapping and no composing character.
const UNMAPPED: [(u32, u32); 4] = [
    (0x3041, 0x3096),
    (0x30A1, 0x30FA),
    (0x4E00, 0x9FFF),
    (0xAC00, 0xD7A3),
];

fn is_unmapped(code: u32) -> bool {
    UNMAPPED
        .iter()
        .any(|&(first, last)| (first..=last).contains(&code))
}

/// Returns `true` for a character that NFC can reorder or join with the
/// character before it. A text of mapped characters without one is in NFC,
/// as `tools/nfkc_casefold.py` checks.
fn composes(c: char) -> bool {
    let code = u32::from(c);
    code >= 0x300 && !is_unmapped(code) && TABLES.composing.range(code).is_some()
}

/// The bit of a length that puts the characters of a target in plane 1.
const SUPPLEMENTARY: u32 = 0x40;

struct FoldRange {
    first: u32,
    last: u32,
    target_start: u16,
    target_end: u16,
}

struct RangeTable {
    ranges: Vec<FoldRange>,
    /// For each block of 256 code points, the index of the first range that
    /// starts in the block or after it.
    blocks: Vec<u16>,
    targets: String,
}

impl RangeTable {
    /// Unpacks the columns that `pack` in `tools/nfkc_casefold.py` writes.
    fn unpack(packed: &mut slice::Iter<'_, u8>) -> Self {
        let mut table = RangeTable {
            ranges: Vec::new(),
            blocks: Vec::new(),
            targets: String::new(),
        };
        let (ranges, chars) = (varint(packed), varint(packed) as usize);
        let mut column = || -> Vec<u32> { (0..ranges).map(|_| varint(packed)).collect() };
        let (gaps, spans, lengths) = (column(), column(), column());
        let (high, rest) = packed.as_slice().split_at(chars);
        let (low, rest) = rest.split_at(chars);
        *packed = rest.iter();
        let mut codes = high.iter().zip(low);
        let (mut last, mut lead) = (0, 0u8);
        for ((gap, span), length) in gaps.into_iter().zip(spans).zip(lengths) {
            let first = last + gap + 1;
            last = first + span;
            let target_start = table.targets.len() as u16;
            let plane = (length / SUPPLEMENTARY) << 16;
            let target = codes.by_ref().take((length % SUPPLEMENTARY) as usize);
            for (at, (&high, &low)) in target.enumerate() {
                let low = if at == 0 {
                    lead = lead.wrapping_add(low);
                    lead
                } else {
                    low
                };
                let code = plane | u32::from(u16::from_be_bytes([high, low]));
                table.targets.extend(char::from_u32(code));
            }
            table.start_blocks(first >> 8);
            table.ranges.push(FoldRange {
                first,
                last,
                target_start,
                target_end: table.targets.len() as u16,
            });
        }
        table.start_blocks((last >> 8) + 1);
        table
    }

    fn start_blocks(&mut self, through: u32) {
        self.blocks
            .resize(through as usize + 1, self.ranges.len() as u16);
    }

    fn range(&self, code: u32) -> Option<&FoldRange> {
        let block = (code >> 8) as usize;
        let start = usize::from(*self.blocks.get(block)?);
        let end = usize::from(*self.blocks.get(block + 1)?);
        let in_block = self.ranges.get(start..end)?;
        let after = start + in_block.partition_point(|range| range.first <= code);
        self.ranges
            .get(after.checked_sub(1)?)
            .filter(|range| code <= range.last)
    }

    fn target(&self, code: u32) -> Option<&str> {
        let range = self.range(code)?;
        self.targets
            .get(usize::from(range.target_start)..usize::from(range.target_end))
    }
}

fn varint(bytes: &mut slice::Iter<'_, u8>) -> u32 {
    let mut value = 0;
    for (byte, shift) in bytes.zip((0..u32::BITS).step_by(7)) {
        value |= u32::from(byte & 0x7F) << shift;
        if *byte < 0x80 {
            break;
        }
    }
    value
}

pub(crate) struct FoldedText {
    pub(crate) text: String,
    raw_at: Vec<u32>,
}

impl FoldedText {
    pub(crate) fn new(raw: &str) -> Self {
        let mut mapped = String::with_capacity(raw.len());
        let mut mapped_raw = Vec::with_capacity(raw.len() + 1);
        for (offset, c) in raw.char_indices() {
            push_folded(c, &mut mapped);
            mapped_raw.resize(mapped.len(), offset as u32);
        }
        mapped_raw.push(raw.len() as u32);
        match nfc_with_spans(&mapped) {
            None => FoldedText {
                text: mapped,
                raw_at: mapped_raw,
            },
            Some((text, spans)) => {
                let mut raw_at = Vec::with_capacity(text.len() + 1);
                for (offset, c) in text.char_indices() {
                    let source = spans.source_start(offset).min(mapped.len());
                    let at = mapped_raw.get(source).copied().unwrap_or(raw.len() as u32);
                    raw_at.resize(offset + c.len_utf8(), at);
                }
                raw_at.push(raw.len() as u32);
                FoldedText { text, raw_at }
            }
        }
    }

    pub(crate) fn raw_offset(&self, offset: usize) -> usize {
        self.raw_at
            .get(offset)
            .or(self.raw_at.last())
            .map_or(0, |&at| at as usize)
    }
}

#[cfg(test)]
mod tests {
    use weavon_core::shared::sha256_hex;

    use super::{FoldedText, TABLES, UNMAPPED, composes, fold};

    #[test]
    fn the_unmapped_blocks_have_no_mapping_and_no_composing_character() {
        for (first, last) in UNMAPPED {
            for code in first..=last {
                assert_eq!(TABLES.mapping.target(code), None, "U+{code:04X}");
                assert!(TABLES.composing.range(code).is_none(), "U+{code:04X}");
            }
        }
    }

    #[test]
    fn every_scalar_value_keeps_its_unicode_18_fold() {
        let (mut folds, mut scalars, mut changed, mut composing) = (String::new(), 0, 0, 0);
        for c in '\0'..=char::MAX {
            let text = c.to_string();
            let folded = fold(&text);
            scalars += 1;
            changed += usize::from(folded != text);
            composing += usize::from(composes(c));
            folds.push_str(&folded);
            folds.push(if composes(c) { '\x01' } else { '\0' });
        }
        assert_eq!((scalars, changed, composing), (1_112_064, 10_671, 1_095));
        assert_eq!(
            sha256_hex(folds.as_bytes()),
            "9dee299ce60045b5f617b18990ae0c35875552b122f2a4c4d026c54c1ca9dc9e"
        );
    }

    #[test]
    fn skipping_nfc_gives_the_same_text_as_nfc() {
        let slow = |text: &str| {
            let mut mapped = String::new();
            for c in text.chars() {
                super::push_folded(c, &mut mapped);
            }
            super::nfc(&mapped).into_owned()
        };
        for code in (0x80..0x3_0000).step_by(3) {
            let Some(c) = char::from_u32(code) else {
                continue;
            };
            for next in ["", "a", "\u{301}", "\u{3099}", "\u{1161}", "\u{0334}"] {
                let text = format!("{c}{next}");
                assert_eq!(fold(&text), slow(&text), "{text:?}");
            }
        }
    }

    #[test]
    fn composing_characters_are_the_ones_that_nfc_joins() {
        for c in [
            '\u{301}',
            '\u{3099}',
            '\u{1161}',
            '\u{11A8}',
            '\u{16D67}',
            '\u{0F71}',
        ] {
            assert!(composes(c), "{c:?}");
        }
        for c in [
            'a', '\u{E9}', '\u{30C7}', '\u{4E00}', '\u{AC00}', '\u{1100}',
        ] {
            assert!(!composes(c), "{c:?}");
        }
        assert_eq!(fold("\u{30C6}\u{3099}"), "\u{30C7}");
        assert_eq!(fold("\u{1100}\u{1161}\u{11A8}"), "\u{AC01}");
        assert_eq!(fold("E\u{301}\u{323}"), "\u{1EB9}\u{301}");
    }

    #[test]
    fn fold_applies_nfkc_case_folding_and_drops_ignorables() {
        assert_eq!(fold("Straße"), "strasse");
        assert_eq!(fold("ＡＢＣ１２３"), "abc123");
        assert_eq!(fold("ﬁnance"), "finance");
        assert_eq!(fold("Ⅻ ㎏ ①"), "xii kg 1");
        assert_eq!(
            fold("soft\u{AD}hyphen zero\u{200B}width"),
            "softhyphen zerowidth"
        );
        assert_eq!(fold("ｶﾀｶﾅ"), "カタカナ");
        assert_eq!(fold("ΣΊΣΥΦΟΣ"), "σίσυφοσ");
        assert_eq!(fold("A\u{30A}"), "\u{E5}");
        assert_eq!(fold("\u{1E9B}"), "\u{1E61}");
        assert_eq!(fold("北京大学"), "北京大学");
    }

    #[test]
    fn folded_offsets_point_into_the_raw_text() {
        let raw = "Ａx ﬁne e\u{301}t";
        let folded = FoldedText::new(raw);
        assert_eq!(folded.text, "ax fine \u{E9}t");
        let fine = folded.text.find("fine").unwrap();
        assert_eq!(&raw[folded.raw_offset(fine)..], "ﬁne e\u{301}t");
        let accent = folded.text.find('\u{E9}').unwrap();
        assert_eq!(&raw[folded.raw_offset(accent)..], "e\u{301}t");
        assert_eq!(folded.raw_offset(folded.text.len()), raw.len());
    }
}

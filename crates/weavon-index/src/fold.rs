use std::borrow::Cow;
use std::ops::Range;
use std::str::Chars;
use std::sync::LazyLock;

use weavon_core::shared::{canonical_decomposition, nfc, nfc_with_spans};

/// The mapping that `tools/nfkc_casefold.py` writes to `fold.bin`.
static MAPPING: LazyLock<RangeTable> = LazyLock::new(|| {
    let text = weavon_data::lzma_decompress_prefix(include_bytes!("fold.bin"), usize::MAX)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default();
    RangeTable::unpack(&text)
});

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
    if mapped.chars().all(|c| never_composes(u32::from(c))) {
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
    } else {
        push_mapped(c, out);
    }
}

// The search for a mapping stays out of the loop over the characters of a text,
// so that the loop keeps its state in registers.
#[inline(never)]
fn push_mapped(c: char, out: &mut String) {
    let code = u32::from(c);
    if is_unmapped(code) {
        out.push(c);
    } else if let Some(target) = MAPPING.target(code) {
        out.push_str(target);
    } else if matches!(code, 0xF900..=0xFAFF | 0x2F800..=0x2FA1F)
        && let Some(parts) = canonical_decomposition(c)
    {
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

/// Returns `true` for a character of a common script that NFC does not reorder
/// or join with the character before it. A mapped text of such characters is in
/// NFC, and [`nfc`] would search its tables for each of them.
fn never_composes(code: u32) -> bool {
    if code < 0x300 {
        return true;
    }
    matches!(
        code,
        0x370..=0x482
            | 0x48A..=0x590
            | 0x620..=0x64A
            | 0x1E00..=0x20CF
            | 0x2100..=0x2CEE
            | 0x3001..=0x3029
            | 0x3041..=0x3096
            | 0x309B..=0xA66E
            | 0xAC00..=0xD7A3
            | 0x1F000..=0x2FFFF
    )
}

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
    fn unpack(packed: &str) -> Self {
        let mut head = packed.chars();
        let sizes = [(); 6].map(|()| number(&mut head) as usize);
        let mut columns = head.as_str();
        let [
            mut repeats,
            mut gaps,
            mut spans,
            mut lengths,
            mut steps,
            mut others,
        ] = sizes.map(|size| {
            let (column, rest) = columns.split_at_checked(size).unwrap_or_default();
            columns = rest;
            column.chars()
        });
        let mut table = RangeTable {
            ranges: Vec::with_capacity(sizes[4]),
            blocks: Vec::new(),
            targets: String::new(),
        };
        let (mut end, mut distance) = (0, 0u32);
        while !gaps.as_str().is_empty() {
            let (gap, span) = (number(&mut gaps), number(&mut spans));
            let length = number(&mut lengths);
            for _ in 0..=number(&mut repeats) {
                let first = end + gap;
                end = first + span + 1;
                let step = number(&mut steps);
                distance = distance.wrapping_add(step >> 1 ^ (step & 1).wrapping_neg());
                let target_start = table.targets.len() as u16;
                if length > 0 {
                    let lead = char::from_u32(first.wrapping_add(distance));
                    table.targets.push(lead.unwrap_or_default());
                }
                for _ in 1..length {
                    table.targets.push(others.next().unwrap_or_default());
                }
                table.start_blocks(first >> 8);
                table.ranges.push(FoldRange {
                    first,
                    last: end - 1,
                    target_start,
                    target_end: table.targets.len() as u16,
                });
            }
        }
        table.start_blocks((end >> 8) + 1);
        table
    }

    fn start_blocks(&mut self, through: u32) {
        while self.blocks.len() <= through as usize {
            self.blocks.push(self.ranges.len() as u16);
        }
    }

    fn target(&self, code: u32) -> Option<&str> {
        let block = (code >> 8) as usize;
        let start = usize::from(*self.blocks.get(block)?);
        let end = usize::from(*self.blocks.get(block + 1)?);
        let in_block = self.ranges.get(start..end)?;
        let after = start + in_block.partition_point(|range| range.first <= code);
        let range = self
            .ranges
            .get(after.checked_sub(1)?)
            .filter(|range| code <= range.last)?;
        self.targets
            .get(usize::from(range.target_start)..usize::from(range.target_end))
    }
}

const SURROGATES: Range<u32> = 0xD800..0xE000;

fn number(chars: &mut Chars<'_>) -> u32 {
    let code = chars.next().map_or(0, u32::from);
    if code < SURROGATES.start {
        code
    } else {
        code - SURROGATES.len() as u32
    }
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
    use weavon_core::shared::{canonical_decomposition, combining_class, sha256_hex};

    use super::{FoldedText, MAPPING, UNMAPPED, fold, never_composes};

    #[test]
    fn the_unmapped_blocks_have_no_mapping() {
        for (first, last) in UNMAPPED {
            for code in first..=last {
                assert_eq!(MAPPING.target(code), None, "U+{code:04X}");
            }
        }
    }

    #[test]
    fn the_blocks_that_skip_nfc_have_no_character_that_composes() {
        for c in '\0'..=char::MAX {
            let skipped = never_composes(u32::from(c));
            assert!(!skipped || combining_class(c) == 0, "{c:?}");
            for &mark in canonical_decomposition(c)
                .unwrap_or_default()
                .iter()
                .skip(1)
            {
                assert!(!never_composes(u32::from(mark)), "{mark:?}");
            }
        }
        assert!(!('\u{1100}'..='\u{11FF}').any(|jamo| never_composes(u32::from(jamo))));
    }

    #[test]
    fn every_scalar_value_keeps_its_unicode_18_fold() {
        let (mut folds, mut scalars, mut changed) = (String::new(), 0, 0);
        for c in '\0'..=char::MAX {
            let text = c.to_string();
            let folded = fold(&text);
            scalars += 1;
            changed += usize::from(folded != text);
            folds.push_str(&folded);
            folds.push('\0');
        }
        assert_eq!((scalars, changed), (1_112_064, 10_671));
        assert_eq!(
            sha256_hex(folds.as_bytes()),
            "943e1c581bba5633b73379236315e9de3547a81b62a5a17b3d6695f7af32b9a2"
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
    fn fold_joins_and_orders_combining_characters() {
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

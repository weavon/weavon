//! The Unicode Collation Algorithm with the root table (DUCET 13.0.0): a
//! port of the code of the Haskell library `unicode-collation` 0.1.3.7
//! (BSD-2-Clause) that `citeproc` uses to sort. `ducet.bin` holds the data
//! of `allkeys.txt` and `UnicodeData.txt` 13.0.0 (Unicode License), written
//! by `tools/collation_tables.py`. The build compresses the weights with the
//! common scripts first. A sort decompresses only the parts for its text.
//!
//! `tailor` changes the table for the languages with their own order.

mod implicit;
#[cfg(test)]
mod legacy;
mod packed;
mod tailor;

pub use tailor::Tailoring;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::CompatMode;
use weavon_core::shared::{canonical_decomposition, combining_class};

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::sync::OnceLock;

use crate::lang::Lang;

// The language tags of each tailoring, and the ends of the packed blocks.
include!(concat!(env!("OUT_DIR"), "/collation.rs"));

/// One collation element (`CollationElement`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Element {
    variable: bool,
    l1: u16,
    l2: u16,
    l3: u16,
    l4: u16,
}

impl Element {
    fn from_weights(l1: u16, l2: u16, encoded_l3: u8) -> Self {
        let variable = encoded_l3 & 0x80 != 0;
        let l3 = u16::from(encoded_l3 & 0x7F);
        let ignorable = l1 == 0 && l2 == 0 && l3 == 0;
        Self {
            variable,
            l1,
            l2,
            l3,
            l4: if variable || ignorable { 0 } else { 0xFFFF },
        }
    }
}

/// A node of the trie of code point sequences. `value` is a range of
/// `Table::elements`.
#[derive(Debug, Default, Clone, Copy)]
struct Node {
    value: Option<(u32, u32)>,
}

/// The parsed weights of `ducet.bin`.
#[derive(Debug, Default, Clone)]
struct Table {
    nodes: Vec<Node>,
    /// Sorted by `child_key(node, cp) = ((node as u64) << 32) | cp as u64`.
    children: Vec<(u64, u32)>,
    elements: Vec<Element>,
}

#[inline]
fn child_key(node: u32, cp: u32) -> u64 {
    (u64::from(node) << 32) | u64::from(cp)
}

const LATER_NFC_RANGES: &[(u32, u32)] = &[
    (0x05C8, 0x05C9),
    (0x0897, 0x08D2),
    (0x0C3C, 0x0C3C),
    (0x1715, 0x1715),
    (0x1AC1, 0x1AF0),
    (0x1DFA, 0x1DFA),
    (0x105C9, 0x105E4),
    (0x10D69, 0x10D6D),
    (0x10ECB, 0x10EFF),
    (0x10F82, 0x10F85),
    (0x11070, 0x11070),
    (0x11383, 0x113D0),
    (0x11F41, 0x1612F),
    (0x16D68, 0x16D6A),
    (0x1D127, 0x1D128),
    (0x1D250, 0x1D281),
    (0x1E08F, 0x1E08F),
    (0x1E2AE, 0x1E2AE),
    (0x1E4EC, 0x1E6F5),
];

fn is_in_later_nfc_range(cp: u32) -> bool {
    LATER_NFC_RANGES
        .iter()
        .any(|&(low, high)| (low..=high).contains(&cp))
}

fn decomposition(cp: u32) -> Option<&'static [char]> {
    canonical_decomposition(char::from_u32(cp)?).filter(|_| !is_in_later_nfc_range(cp))
}

fn mark_class(cp: u32) -> u8 {
    if cp < 0x300 {
        return 0;
    }
    match char::from_u32(cp).map_or(0, combining_class) {
        class if class != 0 && !is_in_later_nfc_range(cp) => class,
        _ => 0,
    }
}

impl Table {
    #[inline]
    fn get_child(&self, node: u32, cp: u32) -> Option<u32> {
        let key = child_key(node, cp);
        self.children
            .binary_search_by_key(&key, |&(k, _)| k)
            .ok()
            .map(|i| self.children.at(i).1)
    }

    fn value(&self, node: u32) -> Option<&[Element]> {
        let (start, count) = self.nodes.get(node as usize)?.value?;
        self.elements
            .get(start as usize..start as usize + count as usize)
    }

    /// `matchLongestPrefix`: the elements of the longest prefix with a
    /// value, the number of code points of that prefix and its node.
    fn longest_prefix<'a>(
        &self,
        cps: impl Iterator<Item = &'a u32>,
    ) -> Option<(&[Element], usize, u32)> {
        let mut best = None;
        let mut node = 0;
        for (consumed, &cp) in (1..).zip(cps) {
            let Some(child) = self.get_child(node, cp) else {
                break;
            };
            node = child;
            if let Some(elements) = self.value(child) {
                best = Some((elements, consumed, child));
            }
        }
        best
    }

    fn push_decomposed_part(&self, cp: u32, out: &mut Vec<Element>) {
        match self.longest_prefix([&cp].into_iter()) {
            Some((elements, _, _)) => out.extend_from_slice(elements),
            None => out.extend(implicit_weight(cp)),
        }
    }

    /// `getCollationElements`, with the discontiguous matches of
    /// unblocked non-starters.
    fn collation_elements(&self, cps: Vec<u32>) -> Vec<Element> {
        let mut out = Vec::with_capacity(cps.len());
        let mut queue: VecDeque<u32> = cps.into();
        while let Some(&c) = queue.front() {
            let Some((elements, consumed, mut node)) = self.longest_prefix(queue.iter()) else {
                queue.pop_front();
                match decomposition(c) {
                    Some(parts) => {
                        for &part in parts {
                            self.push_decomposed_part(u32::from(part), &mut out);
                        }
                    }
                    None => out.extend(implicit_weight(c)),
                }
                continue;
            };
            let mut elements = elements;
            queue.drain(..consumed);
            let mut unblocked = Vec::new();
            let mut last = 0;
            while let Some(&x) = queue.front() {
                let class = mark_class(x);
                if class <= last {
                    break;
                }
                last = class;
                unblocked.push(x);
                queue.pop_front();
            }
            while let Some((index, child, found)) =
                unblocked.iter().enumerate().find_map(|(index, &x)| {
                    let child = self.get_child(node, x)?;
                    Some((index, child, self.value(child)?))
                })
            {
                elements = found;
                node = child;
                let mut cur = 0;
                unblocked.retain(|_| {
                    let keep = cur != index;
                    cur += 1;
                    keep
                });
            }
            for &x in unblocked.iter().rev() {
                queue.push_front(x);
            }
            out.extend_from_slice(elements);
        }
        out
    }
}

/// `toNFD`: the canonical decomposition, with the marks of each run of
/// non-starters in a stable order of their classes.
fn nfd(text: &str) -> Vec<u32> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        decompose(u32::from(c), &mut out);
    }
    let mut start = 0;
    while let Some(&cp) = out.get(start) {
        if mark_class(cp) == 0 {
            start += 1;
            continue;
        }
        let end = out
            .get(start..)
            .and_then(|s| s.iter().position(|&c| mark_class(c) == 0))
            .map_or(out.len(), |n| start + n);
        if let Some(run) = out.get_mut(start..end) {
            run.sort_cold_by_key(|&c| mark_class(c));
        }
        start = end;
    }
    out
}

fn decompose(cp: u32, out: &mut Vec<u32>) {
    const S_BASE: u32 = 0xAC00;
    if cp < 0xC0 {
        out.push(cp);
    } else if (S_BASE..=0xD7A3).contains(&cp) {
        let index = cp - S_BASE;
        out.push(0x1100 + index / 588);
        out.push(0x1161 + (index % 588) / 28);
        if !index.is_multiple_of(28) {
            out.push(0x11A7 + index % 28);
        }
    } else if let Some(parts) = decomposition(cp) {
        out.extend(parts.iter().map(|&part| u32::from(part)));
    } else {
        out.push(cp);
    }
}

/// The tables of an order. The slot of a part has the parts up to it.
fn slots(tailoring: Option<Tailoring>) -> &'static [OnceLock<Table>] {
    static TABLES: OnceLock<Vec<OnceLock<Table>>> = OnceLock::new();
    let tables = TABLES.get_or_init(|| {
        let orders = 1 + TAGS.lines().count();
        vec![OnceLock::new(); orders * implicit::PARTS]
    });
    let first = tailoring.map_or(0, |Tailoring(line)| line + 1) * implicit::PARTS;
    tables
        .get(first..first + implicit::PARTS)
        .unwrap_or_default()
}

/// A table with at least the entries of the parts of the root table up to
/// `part`.
#[inline(never)]
fn table(tailoring: Option<Tailoring>, part: usize) -> &'static Table {
    let slots = slots(tailoring);
    if let Some(table) = slots.iter().skip(part).rev().find_map(OnceLock::get) {
        return table;
    }
    // A Han order costs more than all parts, so only one table has it.
    #[cfg(feature = "cjk-collations")]
    let part = match tailoring.and_then(tailor::han::packed) {
        Some(_) if part > 0 => implicit::PARTS - 1,
        _ => part,
    };
    slots
        .at(part)
        .get_or_init(|| packed::table(tailoring, part).unwrap_or_default())
}

/// The tertiary weights of a usual and of a full width character.
const COMMON: u16 = 2;
const WIDE: u16 = 3;

/// Removes what the `ja` order of Pandoc skips from decomposed text: the kana
/// except U+31F0 to U+31FF, and one length mark after a kana. The voice marks
/// stay, and so does a length mark after `ん` or an iteration mark. The two
/// widths of the length mark sort as equal.
fn remove_kana(cps: &mut Vec<u32>) {
    let mut lengthened = None;
    cps.retain(|&cp| match cp {
        0x3099 | 0x309A => true,
        0x30FC if lengthened.take().is_some() => false,
        0xFF70 if lengthened.take() == Some(true) => false,
        _ => {
            lengthened = match cp {
                0x3041..=0x3092 | 0x3094..=0x3096 | 0x30A1..=0x30F2 => Some(false),
                0x30F4..=0x30FA | 0x31F0..=0x31FF => Some(false),
                0xFF66..=0xFF6F | 0xFF71..=0xFF9C => Some(true),
                _ => None,
            };
            let skipped = matches!(cp, 0x3093 | 0x309D | 0x30F3 | 0x30FD | 0xFF9D);
            !skipped && (lengthened.is_none() || matches!(cp, 0x31F0..=0x31FF))
        }
    });
    for cp in cps {
        if *cp == 0xFF70 {
            *cp = 0x30FC;
        }
    }
}

/// `calculateImplicitWeight`.
fn implicit_weight(cp: u32) -> [Element; 2] {
    let [first, second] = implicit::implicit_primaries(cp);
    [
        Element::from_weights(first, 0x20, 2),
        Element::from_weights(second, 0, 0),
    ]
}

/// `VariableWeighting`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableWeighting {
    /// Variable elements count like the others.
    NonIgnorable,
    /// Variable elements count only at the fourth level.
    Shifted,
}

/// The options of a collator (`CollatorOptions`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Collator {
    /// The treatment of variable elements (punctuation and spaces).
    pub variable: VariableWeighting,
    /// The secondary weights compare from the end.
    pub french_accents: bool,
    /// Upper case sorts before lower case.
    pub upper_first: bool,
    /// The text is normalized to NFD first.
    pub normalize: bool,
    /// The order of the language, if it differs from the root order.
    pub tailoring: Option<Tailoring>,
    /// The `ja` order of Pandoc: kana have no weight, and a full width
    /// character is equal to the usual one.
    pub ignores_kana: bool,
}

impl Collator {
    /// The collator of a text without a language.
    pub fn root() -> Collator {
        Collator::for_lang(None, CompatMode::Native)
    }

    /// The collator of citeproc for a language (`Citeproc.Unicode.comp`):
    /// the options of `collatorFor`, and `Shifted` unless the tag has the
    /// keyword `ka`.
    #[inline(never)]
    pub fn for_lang(lang: Option<&Lang>, mode: CompatMode) -> Collator {
        let keyword = |key: &str| {
            lang?
                .extensions
                .iter()
                .find(|(singleton, _)| singleton == "u")?
                .1
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        let language = lang.map_or("", |lang| lang.language.as_str());
        let region = lang.and_then(|lang| lang.region.as_deref());
        Collator {
            variable: match keyword("ka") {
                None | Some("shifted") => VariableWeighting::Shifted,
                Some(_) => VariableWeighting::NonIgnorable,
            },
            french_accents: match keyword("kb") {
                Some(value) => value.is_empty() || value == "true",
                None => language == "cu" || (language == "fr" && region == Some("CA")),
            },
            upper_first: match keyword("kf") {
                Some(value) => value.is_empty() || value == "upper",
                None => weavon_ast::is_name!(language, "mt" | "da" | "cu"),
            },
            normalize: keyword("kk") != Some("false"),
            tailoring: Tailoring::find(language, region, keyword("co")),
            ignores_kana: language == "ja" && !mode.is_native(),
        }
    }

    /// The code points that give the weights of a text.
    pub(crate) fn code_points(&self, text: &str) -> Vec<u32> {
        let mut cps = if self.normalize {
            nfd(text)
        } else {
            text.chars().map(u32::from).collect()
        };
        if self.ignores_kana {
            remove_kana(&mut cps);
        }
        cps
    }

    /// The last part of the root table that a text needs.
    pub(crate) fn part(&self, cps: &[u32]) -> usize {
        // The parts of a text that is not normalized can be in a later part.
        if self.normalize {
            cps.iter().map(|&cp| implicit::part(cp)).max().unwrap_or(0)
        } else {
            implicit::PARTS - 1
        }
    }

    /// `sortKey`: the weights of the four levels, with a zero between levels.
    pub fn sort_key(&self, text: &str) -> Vec<u16> {
        let cps = self.code_points(text);
        self.key(self.part(&cps), cps)
    }

    /// The sort key of a text that needs the parts up to `part` or fewer.
    pub(crate) fn key(&self, part: usize, cps: Vec<u32>) -> Vec<u16> {
        let mut elements = table(self.tailoring, part).collation_elements(cps);
        if self.ignores_kana {
            for element in elements.iter_mut().filter(|e| e.l3 == WIDE) {
                element.l3 = COMMON;
            }
        }
        let shifted = self.variable == VariableWeighting::Shifted;
        if shifted {
            shift_variables(&mut elements);
        }
        if self.upper_first {
            for element in &mut elements {
                element.l3 = match element.l3 {
                    0x0002 => 0x0008,
                    0x0008 => 0x0002,
                    w => w,
                };
            }
        }
        let levels: [fn(&Element) -> u16; 4] = [|e| e.l1, |e| e.l2, |e| e.l3, |e| e.l4];
        let mut key = Vec::with_capacity(4 * elements.len() + 3);
        for (level, weight) in (1..).zip(levels) {
            if level == 4 && !shifted {
                break;
            }
            if level > 1 {
                key.push(0);
            }
            let start = key.len();
            key.extend(elements.iter().map(weight).filter(|w| *w != 0));
            if level == 2 && self.french_accents {
                key.get_mut(start..).unwrap_or_default().reverse();
            }
            if level == 4 && key.len() == start {
                key.pop();
            }
        }
        key
    }

    /// `collate`: equal texts are equal at once.
    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        self.sort_key(a).cmp(&self.sort_key(b))
    }
}

/// `doVariable True`: the shifted weighting of UCA table 11.
fn shift_variables(elements: &mut [Element]) {
    let mut after_variable = false;
    for e in elements {
        if e.variable {
            // UCA table 11: a primary weight moves to level 4; a
            // non-primary weight keeps 0xFFFF only at the start.
            e.l4 = if e.l1 != 0 {
                e.l1
            } else if e.l3 != 0 && !after_variable {
                0xFFFF
            } else {
                0
            };
            e.l1 = 0;
            e.l2 = 0;
            e.l3 = 0;
            after_variable = true;
        } else if e.l1 == 0 && after_variable {
            *e = Element {
                variable: false,
                l1: 0,
                l2: 0,
                l3: 0,
                l4: 0,
            };
        } else {
            if e.l1 != 0 {
                e.l4 = 0xFFFF;
            }
            after_variable = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn collator(tag: &str) -> Collator {
        let lang = crate::lang::parse_lang(tag).unwrap();
        Collator::for_lang(Some(&lang), CompatMode::Pandoc)
    }

    fn order(collator: &Collator, words: &[&str]) -> Vec<String> {
        let mut words: Vec<String> = words.iter().map(|w| (*w).to_owned()).collect();
        words.sort_cold_by(|a, b| collator.compare(a, b));
        words
    }

    #[test]
    fn the_table_gives_the_weights_of_each_source_entry() {
        let source = legacy::read(include_bytes!("ducet.bin")).unwrap();
        assert_eq!(source.entries.len(), 33_068);
        for entry in &source.entries {
            let weights: Vec<_> = entry
                .weights
                .iter()
                .map(|&(l1, l2, l3)| Element::from_weights(l1, l2, l3))
                .collect();
            let elements =
                table(None, implicit::PARTS - 1).collation_elements(entry.code_points.clone());
            assert_eq!(elements, weights, "{:?}", entry.code_points);
        }
    }

    #[test]
    fn marks_and_decompositions_are_those_of_unicode_13() {
        let source = legacy::read(include_bytes!("ducet.bin")).unwrap();
        assert_eq!(source.decompositions.len(), 2061);
        assert_eq!(source.classes.len(), 872);
        let classes: HashMap<u32, u8> = source.classes.iter().copied().collect();
        let decomposed: HashMap<u32, Vec<u32>> = source
            .decompositions
            .iter()
            .map(|&(cp, _)| (cp, source.full_decomposition(cp)))
            .collect();
        for cp in 0..=0x10_FFFF {
            let class = classes.get(&cp).copied().unwrap_or(0);
            assert_eq!(mark_class(cp), class, "{cp:X}");
            let parts: Option<Vec<u32>> =
                decomposition(cp).map(|parts| parts.iter().map(|&c| u32::from(c)).collect());
            assert_eq!(parts.as_ref(), decomposed.get(&cp), "{cp:X}");
        }
    }

    fn key_hash(collator: &Collator, texts: impl Iterator<Item = String>) -> u64 {
        texts.fold(0xCBF2_9CE4_8422_2325, |hash, text| {
            let key = collator.sort_key(&text);
            [key.len() as u16]
                .iter()
                .chain(&key)
                .fold(hash, |hash, &unit| {
                    (hash ^ u64::from(unit)).wrapping_mul(0x100_0000_01B3)
                })
        })
    }

    fn character_texts() -> impl Iterator<Item = String> {
        (0..0x32000u32)
            .chain(0xE0000..0xE0200)
            .filter_map(char::from_u32)
            .flat_map(|c| {
                [
                    c.to_string(),
                    format!("{c}\u{301}"),
                    format!("a\u{323}{c}\u{301}\u{316}"),
                ]
            })
    }

    #[test]
    fn sort_keys_of_characters_and_marks_stay() {
        let expected = [
            ("en", 0x7531_8F33_9973_8561),
            ("en-u-kk-false", 0x27F5_C7D2_E9B3_86E8),
        ];
        let actual = std::thread::scope(|scope| {
            expected
                .map(|(tag, _)| {
                    let hash = scope.spawn(move || key_hash(&collator(tag), character_texts()));
                    (tag, hash)
                })
                .map(|(tag, hash)| (tag, hash.join().unwrap()))
        });
        assert_eq!(actual, expected);
    }

    #[test]
    fn sort_keys_of_each_table_sequence_stay() {
        let source = legacy::read(include_bytes!("ducet.bin")).unwrap();
        let texts = source.entries.iter().flat_map(|entry| {
            let text: String = entry
                .code_points
                .iter()
                .filter_map(|&cp| char::from_u32(cp))
                .collect();
            let marked = format!("{text}\u{334}\u{301}");
            [text, marked]
        });
        let raw = Collator {
            normalize: false,
            ..Collator::root()
        };
        assert_eq!(key_hash(&raw, texts), 0x6C79_5333_451A_3CD5);
    }

    #[test]
    fn sort_keys_of_each_tailoring_stay() {
        let texts = || {
            (0x20..0x600u32)
                .chain(0x600..0x3100)
                .chain([0x4E00, 0xAC01, 0xFF21, 0xFF76, 0x1D400])
                .filter_map(char::from_u32)
                .flat_map(|c| [format!("{c}h"), format!("a{c}\u{308}"), format!("c{c}")])
        };
        let tags = include_str!("tailorings.tsv").lines().flat_map(|line| {
            let tags = line.split('\t').next().unwrap_or_default();
            tags.split(' ').filter(|tag| !tag.starts_with("zh-u-co-"))
        });
        let hashes = std::thread::scope(|scope| {
            let threads: Vec<_> = tags
                .map(|tag| scope.spawn(move || key_hash(&collator(tag), texts())))
                .collect();
            threads.into_iter().fold(0, |sum: u64, hash| {
                sum.rotate_left(1) ^ hash.join().unwrap()
            })
        });
        assert_eq!(hashes, 0x39CD_839B_C594_BC69);
    }

    const HAN_ORDERS: [(&str, &str); 5] = [
        ("big5han", include_str!("han/big5han.txt")),
        ("gb2312", include_str!("han/gb2312.txt")),
        ("pinyin", include_str!("han/pinyin.txt")),
        ("stroke", include_str!("han/stroke.txt")),
        ("zhuyin", include_str!("han/zhuyin.txt")),
    ];

    #[test]
    fn no_character_of_a_han_order_is_in_the_first_part() {
        for (name, characters) in HAN_ORDERS {
            let mut characters = characters.chars().filter(|&c| c != '\n').peekable();
            assert!(characters.peek().is_some(), "{name}");
            let first_part: String = characters
                .filter(|&c| implicit::part(u32::from(c)) == 0)
                .collect();
            assert_eq!(first_part, "", "{name}");
        }
    }

    #[test]
    fn a_table_of_more_parts_replaces_the_smaller_tables() {
        for tailoring in [None, collator("es").tailoring] {
            let full = table(tailoring, implicit::PARTS - 1);
            for part in 0..implicit::PARTS {
                assert!(std::ptr::eq(table(tailoring, part), full), "{part}");
            }
        }
    }

    #[test]
    fn a_smaller_table_gives_the_same_weights() {
        // No code point after U+FFFF is in a smaller table.
        let texts: Vec<Vec<u32>> = (0..0x1_0000)
            .filter_map(char::from_u32)
            .flat_map(|c| [nfd(&format!("{c}")), nfd(&format!("a{c}\u{301}"))])
            .collect();
        for tag in ["en", "es", "ru", "zh-u-co-pinyin"] {
            let tailoring = collator(tag).tailoring;
            let full = packed::table(tailoring, implicit::PARTS - 1).unwrap();
            for part in 0..implicit::PARTS - 1 {
                let smaller = packed::table(tailoring, part).unwrap();
                let in_part = |cps: &&Vec<u32>| cps.iter().all(|&cp| implicit::part(cp) <= part);
                for cps in texts.iter().filter(in_part) {
                    assert_eq!(
                        smaller.collation_elements(cps.clone()),
                        full.collation_elements(cps.clone()),
                        "{tag} {part} {cps:X?}"
                    );
                }
            }
        }
    }

    #[cfg(feature = "cjk-collations")]
    #[test]
    fn a_chinese_bibliography_builds_one_han_table() {
        let collator = collator("zh-u-co-pinyin");
        let sorted = [
            "2020 Annual Report",
            "Zhang, Wei",
            "巴金，《家》",
            "老舍",
            "鲁迅，《呐喊》",
            "张爱玲。倾城之恋",
        ];
        let mut input = sorted;
        input.reverse();
        assert_eq!(order(&collator, &input), sorted);
        let ba = u32::from('巴');
        let han_tables = slots(collator.tailoring)
            .iter()
            .filter(|slot| slot.get().is_some_and(|t| t.get_child(0, ba).is_some()))
            .count();
        assert_eq!(han_tables, 1);
    }

    #[test]
    fn root_order_ignores_case_marks_and_punctuation_first() {
        let root = Collator::root();
        assert_eq!(
            order(&root, &["Zeller", "Ödegaard", "Ahl", "ode", "o'Brien"]),
            ["Ahl", "o'Brien", "ode", "Ödegaard", "Zeller"]
        );
        assert_eq!(order(&root, &["b", "B", "a"]), ["a", "b", "B"]);
        assert_eq!(order(&root, &["\u{e9}", "e\u{301}"]).len(), 2);
        assert_eq!(root.compare("\u{e9}", "e\u{301}"), Ordering::Equal);
    }

    #[test]
    fn english_has_the_root_order() {
        for tag in ["en", "en-GB", "en-u-co-phonebk"] {
            assert_eq!(collator(tag).tailoring, None, "{tag}");
        }
        assert_eq!(Collator::root().tailoring, None);
    }

    #[test]
    fn keywords_change_the_options() {
        let collator = collator("en-u-ka-noignore-kf-upper");
        assert_eq!(collator.variable, VariableWeighting::NonIgnorable);
        assert_eq!(order(&collator, &["b", "B"]), ["B", "b"]);
    }

    /// `tools/collation_orders.py` writes the fixture.
    #[test]
    fn collation_all_languages_sort_as_the_oracle() {
        let fixture = include_str!("../../tests/fixtures/collation-orders.tsv");
        let mut wrong = Vec::new();
        for (tags, line) in fixture.lines().filter_map(|line| line.split_once('\t')) {
            let expected: Vec<Vec<&str>> = line
                .split(' ')
                .map(|group| {
                    let mut group: Vec<_> = group.split('=').collect();
                    group.sort_unstable();
                    group
                })
                .collect();
            for tag in tags.split(' ') {
                let han = ["big5han", "gb2312", "pinyin", "stroke", "zhuyin"];
                if !cfg!(feature = "cjk-collations") && han.iter().any(|name| tag.ends_with(name)) {
                    continue; // LIM-646: no workflow runs the tests of this feature.
                }
                let collator = collator(tag);
                let mut keys: Vec<_> = expected
                    .iter()
                    .flatten()
                    .map(|title| {
                        let words = crate::sort::normalize_sort_key(title);
                        let key: Vec<_> =
                            words.iter().map(|word| collator.sort_key(word)).collect();
                        (key, *title)
                    })
                    .collect();
                keys.sort_unstable();
                let actual: Vec<Vec<&str>> = keys
                    .chunk_by(|a, b| a.0 == b.0)
                    .map(|group| group.iter().map(|(_, title)| *title).collect())
                    .collect();
                if actual != expected {
                    let at = expected.iter().zip(&actual).position(|(a, b)| a != b);
                    wrong.push((tag, at.map(|at| (expected[at].clone(), actual[at].clone()))));
                }
            }
        }
        assert!(wrong.is_empty(), "{} tags: {wrong:?}", wrong.len());
    }

    #[test]
    fn upper_case_and_composed_forms_use_the_tailoring() {
        for (tag, sorted) in [
            ("es", ["Olmos", "Onush", "Oñate"]),
            ("sv-SE", ["Zed", "Ähl", "Øhl"]),
            ("da", ["Ähl", "Øhl", "Aahl"]),
            ("cs", ["Cyril", "Hus", "Chelčický"]),
        ] {
            let collator = collator(tag);
            let mut input = sorted;
            input.reverse();
            assert_eq!(order(&collator, &input), sorted, "{tag}");
        }
        assert_eq!(
            collator("es").compare("Oñate", "On\u{303}ate"),
            Ordering::Equal
        );
        assert_eq!(collator("nb").compare("o\u{338}", "ø"), Ordering::Equal);
    }

    /// The `ja` order of Pandoc ignores most kana and the full width.
    #[test]
    fn native_japanese_sorts_kana() {
        let lang = crate::lang::parse_lang("ja").unwrap();
        let native = Collator::for_lang(Some(&lang), CompatMode::Native);
        assert_eq!(
            order(&native, &["さくら", "あき", "カワ"]),
            ["あき", "カワ", "さくら"]
        );
        assert_eq!(collator("ja").compare("さくら", "あき"), Ordering::Equal);
        assert_eq!(collator("ja").compare("ｋ1", "k１"), Ordering::Equal);
        assert_eq!(collator("ko").compare("ｋ", "k"), Ordering::Greater);
    }

    #[test]
    fn hangul_and_implicit_weights_sort() {
        let root = Collator::root();
        assert_eq!(
            order(&root, &["\u{AC01}", "\u{AC00}"]),
            ["\u{AC00}", "\u{AC01}"]
        );
        assert_eq!(
            order(&root, &["\u{4E01}", "\u{4E00}"]),
            ["\u{4E00}", "\u{4E01}"]
        );
    }
}

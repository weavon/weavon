//! The Unicode Collation Algorithm with the root table (DUCET 13.0.0): a
//! port of the code of the Haskell library `unicode-collation` 0.1.3.7
//! (BSD-2-Clause) that `citeproc` uses to sort. `ducet.bin` holds the data
//! of `allkeys.txt` and `UnicodeData.txt` 13.0.0 (Unicode License), written
//! by `tools/collation_tables.py`. The build compresses the weights; the first
//! sort decompresses and parses them.
//!
//! Spanish, Swedish, Danish, and Norwegian use language-specific rules.

mod implicit;
#[cfg(test)]
mod legacy;
mod nordic;
mod packed;

pub use nordic::Nordic;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{canonical_decomposition, combining_class};

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::sync::OnceLock;

use crate::lang::Lang;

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
#[derive(Debug, Default)]
struct Node {
    value: Option<(u32, u32)>,
}

/// The parsed weights of `ducet.bin`.
#[derive(Debug, Default)]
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

/// The packed collation columns compressed by the build script.
static DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ducet.zlib"));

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
    fn collation_elements(&self, cps: Vec<u32>, collator: &Collator) -> Vec<Element> {
        let mut out = Vec::with_capacity(cps.len());
        let mut queue: VecDeque<u32> = cps.into();
        while let Some(&c) = queue.front() {
            if let Some(nordic) = collator.nordic
                && nordic.take(&mut queue, &mut out).is_some()
            {
                continue;
            }
            let decomposed_enye = matches!(c, 0x4E | 0x6E) && queue.get(1) == Some(&0x303);
            if collator.spanish && (decomposed_enye || matches!(c, 0xD1 | 0xF1)) {
                let base = if matches!(c, 0x4E | 0xD1) { 0x4E } else { 0x6E };
                if let Some(([element], _, _)) = self.longest_prefix([&base].into_iter()) {
                    // The root table leaves a slot after the primary weight of n.
                    out.push(Element {
                        l1: element.l1 + 1,
                        ..*element
                    });
                    queue.drain(..1 + usize::from(decomposed_enye));
                    continue;
                }
            }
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

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        weavon_data::inflate_zlib(DATA)
            .ok()
            .and_then(|data| packed::parse(&data))
            .unwrap_or_default()
    })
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
    /// The Spanish alphabet puts ñ between n and o.
    pub spanish: bool,
    /// The Nordic alphabet for this language, if any.
    pub nordic: Option<Nordic>,
}

impl Collator {
    /// The collator of citeproc for a language (`Citeproc.Unicode.comp`):
    /// the options of `collatorFor`, and `Shifted` unless the tag has the
    /// keyword `ka`.
    pub fn for_lang(lang: Option<&Lang>) -> Collator {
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
            spanish: language == "es",
            nordic: weavon_ast::match_name! { language,
                "sv" => Some(Nordic::Swedish),
                "da" => Some(Nordic::Danish),
                "nb" | "nn" => Some(Nordic::Norwegian),
                _ => None,
            },
        }
    }

    /// `sortKey`: the weights of the four levels, with a zero between levels.
    pub fn sort_key(&self, text: &str) -> Vec<u16> {
        let table = table();
        let cps = if self.normalize {
            nfd(text)
        } else {
            text.chars().map(u32::from).collect()
        };
        let mut elements = table.collation_elements(cps, self);
        let shifted = self.variable == VariableWeighting::Shifted;
        if shifted {
            shift_variables(&mut elements);
        }
        let mut key: Vec<u16> = elements.iter().map(|e| e.l1).filter(|w| *w != 0).collect();
        key.push(0);
        let secondary = elements.iter().map(|e| e.l2).filter(|w| *w != 0);
        if self.french_accents {
            let mut secondary: Vec<u16> = secondary.collect();
            secondary.reverse();
            key.extend(secondary);
        } else {
            key.extend(secondary);
        }
        key.push(0);
        key.extend(
            elements
                .iter()
                .map(|e| match e.l3 {
                    0x0002 if self.upper_first => 0x0008,
                    0x0008 if self.upper_first => 0x0002,
                    w => w,
                })
                .filter(|w| *w != 0),
        );
        if shifted {
            let quaternary: Vec<u16> = elements.iter().map(|e| e.l4).filter(|w| *w != 0).collect();
            if !quaternary.is_empty() {
                key.push(0);
                key.extend(quaternary);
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

    fn order(collator: &Collator, words: &[&str]) -> Vec<String> {
        let mut words: Vec<String> = words.iter().map(|w| (*w).to_owned()).collect();
        words.sort_cold_by(|a, b| collator.compare(a, b));
        words
    }

    #[test]
    fn the_table_gives_the_weights_of_each_source_entry() {
        let source = legacy::read(include_bytes!("ducet.bin")).unwrap();
        assert_eq!(source.entries.len(), 33_068);
        let root = Collator::for_lang(None);
        for entry in &source.entries {
            let weights: Vec<_> = entry
                .weights
                .iter()
                .map(|&(l1, l2, l3)| Element::from_weights(l1, l2, l3))
                .collect();
            let elements = table().collation_elements(entry.code_points.clone(), &root);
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
            ("es-u-kk-false-ka-noignore", 0x5C22_966C_CB08_94C4),
            ("sv-u-kk-false", 0x277C_8AAB_A6F2_F8AD),
            ("da", 0x6DAB_C0C1_5CC7_7029),
        ];
        let actual = std::thread::scope(|scope| {
            expected
                .map(|(tag, _)| {
                    let hash = scope.spawn(move || {
                        let lang = crate::lang::parse_lang(tag).ok();
                        key_hash(&Collator::for_lang(lang.as_ref()), character_texts())
                    });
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
            ..Collator::for_lang(None)
        };
        assert_eq!(key_hash(&raw, texts), 0x6C79_5333_451A_3CD5);
    }

    #[test]
    fn root_order_ignores_case_marks_and_punctuation_first() {
        let root = Collator::for_lang(None);
        assert_eq!(
            order(&root, &["Zeller", "Ödegaard", "Ahl", "ode", "o'Brien"]),
            ["Ahl", "o'Brien", "ode", "Ödegaard", "Zeller"]
        );
        assert_eq!(order(&root, &["b", "B", "a"]), ["a", "b", "B"]);
        assert_eq!(order(&root, &["\u{e9}", "e\u{301}"]).len(), 2);
        assert_eq!(root.compare("\u{e9}", "e\u{301}"), Ordering::Equal);
    }

    #[test]
    fn keywords_change_the_options() {
        let lang = crate::lang::parse_lang("en-u-ka-noignore-kf-upper").ok();
        let collator = Collator::for_lang(lang.as_ref());
        assert_eq!(collator.variable, VariableWeighting::NonIgnorable);
        assert!(collator.upper_first);
        assert_eq!(order(&collator, &["b", "B"]), ["B", "b"]);
        let fr_ca = crate::lang::parse_lang("fr-CA").ok();
        assert!(Collator::for_lang(fr_ca.as_ref()).french_accents);
    }

    #[test]
    fn spanish_sorts_enye_after_n() {
        let lang = crate::lang::parse_lang("es").ok();
        let collator = Collator::for_lang(lang.as_ref());
        assert_eq!(
            order(&collator, &["Oñate", "Olmos", "Onush"]),
            ["Olmos", "Onush", "Oñate"]
        );
        assert_eq!(collator.compare("Oñate", "On\u{303}ate"), Ordering::Equal);
        assert_eq!(
            order(&collator, &["o", "Ñ", "ñ", "n"]),
            ["n", "ñ", "Ñ", "o"]
        );
    }

    #[test]
    fn nordic_sorts_match_pandoc_bibliographies() {
        let names = [
            "Öhl", "Øhl", "Zed", "Ähl", "Æhl", "Ohl", "Åhl", "Aahl", "Abe", "Wag", "Vaz", "Yell",
            "Übel",
        ];
        for (tag, expected) in [
            (
                "sv-SE",
                [
                    "Aahl", "Abe", "Ohl", "Wag", "Vaz", "Übel", "Yell", "Zed", "Åhl", "Ähl", "Æhl",
                    "Öhl", "Øhl",
                ],
            ),
            (
                "da",
                [
                    "Abe", "Ohl", "Vaz", "Wag", "Übel", "Yell", "Zed", "Æhl", "Ähl", "Øhl", "Öhl",
                    "Åhl", "Aahl",
                ],
            ),
            (
                "nb",
                [
                    "Abe", "Ohl", "Vaz", "Wag", "Übel", "Yell", "Zed", "Æhl", "Ähl", "Øhl", "Öhl",
                    "Åhl", "Aahl",
                ],
            ),
            (
                "nn",
                [
                    "Abe", "Ohl", "Vaz", "Wag", "Übel", "Yell", "Zed", "Æhl", "Ähl", "Øhl", "Öhl",
                    "Åhl", "Aahl",
                ],
            ),
        ] {
            let lang = crate::lang::parse_lang(tag).unwrap();
            let collator = Collator::for_lang(Some(&lang));
            assert_eq!(order(&collator, &names), expected, "{tag}");
            assert_eq!(collator.compare("Öhl", "O\u{308}hl"), Ordering::Equal);
            assert_eq!(collator.compare("ǻ", "a\u{30A}\u{301}"), Ordering::Equal);
            assert_eq!(collator.compare("o\u{338}", "ø"), Ordering::Equal);
        }
        for tag in ["da", "nb", "nn"] {
            let lang = crate::lang::parse_lang(tag).unwrap();
            let collator = Collator::for_lang(Some(&lang));
            let expected = if tag == "da" {
                ["å", "aa", "ǻ"]
            } else {
                ["å", "ǻ", "aa"]
            };
            assert_eq!(order(&collator, &["ǻ", "aa", "å"]), expected, "{tag}");
        }
    }

    #[test]
    fn hangul_and_implicit_weights_sort() {
        let root = Collator::for_lang(None);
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

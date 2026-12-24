//! The sort orders of single languages: changes to the root table.
//!
//! `tools/collation_rules.txt` holds the rules, and
//! `tools/collation_tailorings.py` compiles them to `tailorings.tsv`.

use std::sync::OnceLock;

use super::{Element, Node, Table, child_key, root_table, tables};
use weavon_ast::slicing::SliceExt as _;

/// The number of the tailoring in the packed data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tailoring(usize);

impl Tailoring {
    /// The tailoring of a language, for example `es`. `collation` is the
    /// keyword `co` of the tag: `trad` in `es-u-co-trad`. An unknown value of
    /// the keyword gives the tailoring of the language alone.
    pub(super) fn find(
        language: &str,
        region: Option<&str>,
        collation: Option<&str>,
    ) -> Option<Self> {
        if collation.is_none() && matches!(language, "" | "en") {
            return None;
        }
        let tags = tables()?.tags;
        let find = |wanted: &str| {
            tags.lines()
                .position(|line| line.split(' ').any(|tag| tag == wanted))
                .map(Self)
        };
        collation
            .and_then(|value| {
                region
                    .and_then(|region| find(&format!("{language}-{region}-u-co-{value}")))
                    .or_else(|| find(&format!("{language}-u-co-{value}")))
            })
            .or_else(|| find(language))
    }

    pub(super) fn table(self) -> &'static Table {
        static TABLES: OnceLock<Vec<OnceLock<Table>>> = OnceLock::new();
        let cache = TABLES.get_or_init(|| {
            let count = tables().map_or(0, |data| data.tags.lines().count());
            vec![OnceLock::new(); count]
        });
        let Some(cached) = cache.get(self.0) else {
            return root_table();
        };
        cached.get_or_init(|| {
            let mut table = root_table().clone();
            if let Some(data) = tables() {
                #[cfg(feature = "cjk-collations")]
                if let Some(order) = data.tags.lines().nth(self.0).and_then(han::order) {
                    table.push_han_order(&order);
                }
                let _ = data.apply(self.0, &mut table);
            }
            table
        })
    }
}

impl Table {
    /// Sets the weights of a lower case sequence and of its upper case forms.
    pub(super) fn tailor(&mut self, sequence: &[u32], elements: &[Element]) {
        let upper = |cps: &[u32]| -> Vec<u32> {
            cps.iter()
                .filter_map(|&cp| char::from_u32(cp))
                .flat_map(char::to_uppercase)
                .map(u32::from)
                .collect()
        };
        let mut first = upper(sequence.get(..1).unwrap_or_default());
        first.extend(sequence.get(1..).unwrap_or_default());
        for cased in [sequence, &upper(sequence), &first] {
            let start = self.elements.len() as u32;
            self.elements.extend(elements.iter().map(|e| Element {
                l3: if e.l3 == 2 && cased != sequence {
                    8
                } else {
                    e.l3
                },
                ..*e
            }));
            let node = self.node_of(cased);
            if let Some(node) = self.nodes.get_mut(node) {
                node.value = Some((start, elements.len() as u32));
            }
        }
    }

    /// The node of a sequence. `children` must have its order.
    pub(super) fn node_of(&mut self, sequence: &[u32]) -> usize {
        let mut node = 0;
        for &cp in sequence {
            let key = child_key(node, cp);
            node = match self.children.binary_search_by_key(&key, |&(k, _)| k) {
                Ok(index) => self.children.at(index).1,
                Err(index) => {
                    let child = self.nodes.len() as u32;
                    self.nodes.push(Node::default());
                    self.children.insert(index, (key, child));
                    child
                }
            };
        }
        node as usize
    }
}

#[cfg(feature = "cjk-collations")]
mod han {
    use weavon_ast::SortCold as _;

    use super::super::{Element, Node, Table, child_key};

    /// The first primary weight of the listed characters.
    const FIRST: u16 = 0xFB20;
    const _: () = assert!((FIRST as u32) + 1 < super::super::implicit::FIRST_IDEOGRAPH);

    /// The characters of the order that a line of tags names.
    pub(super) fn order(tags: &str) -> Option<String> {
        let packed: &[u8] = match tags.strip_prefix("zh-u-co-")? {
            "big5han" => include_bytes!(concat!(env!("OUT_DIR"), "/big5han.lzma")),
            "gb2312" => include_bytes!(concat!(env!("OUT_DIR"), "/gb2312.lzma")),
            "pinyin" => include_bytes!(concat!(env!("OUT_DIR"), "/pinyin.lzma")),
            "stroke" => include_bytes!(concat!(env!("OUT_DIR"), "/stroke.lzma")),
            "zhuyin" => include_bytes!(concat!(env!("OUT_DIR"), "/zhuyin.lzma")),
            _ => return None,
        };
        String::from_utf8(weavon_data::lzma_decompress_prefix(packed, usize::MAX)?).ok()
    }

    impl Table {
        /// Sorts the characters in their given order, before all other ideographs.
        pub(super) fn push_han_order(&mut self, characters: &str) {
            let mut added = Vec::new();
            for (rank, c) in (0u16..).zip(characters.chars()) {
                let value = Some((self.elements.len() as u32, 2));
                self.elements.extend([
                    Element::from_weights(FIRST + (rank >> 15), 0x20, 2),
                    Element::from_weights(rank | 0x8000, 0, 0),
                ]);
                if let Some(node) = self.get_child(0, u32::from(c)) {
                    if let Some(node) = self.nodes.get_mut(node as usize) {
                        node.value = value;
                    }
                } else {
                    let child = self.nodes.len() as u32;
                    self.nodes.push(Node { value });
                    added.push((child_key(0, u32::from(c)), child));
                }
            }
            self.children.extend(added);
            self.children.sort_cold_by_key(|&(key, _)| key);
        }
    }
}

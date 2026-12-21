//! Nordic collation rules checked against the <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> bibliography order.

use std::collections::VecDeque;

use super::{Element, decomposition, mark_class};

/// The Nordic alphabet to use for sorting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nordic {
    /// Swedish puts å, ä, and ö after z.
    Swedish,
    /// Danish puts æ, ø, and å after z.
    Danish,
    /// Norwegian also puts æ, ø, and å after z, with a different weight for aa.
    Norwegian,
}

// These primary weights use three free slots after the last Latin letter
// in DUCET 13.0.0 and before the click letters.
const FIRST: u16 = 8947;
const SECOND: u16 = 8948;
const THIRD: u16 = 8949;
const V: u16 = 8775;
const Y: u16 = 8816;
const TH: [u16; 2] = [8695, 8309];
const BASE: u16 = 0x20;
const AFTER_ACCENTS: u16 = 0x116;

impl Nordic {
    pub(super) fn take(self, queue: &mut VecDeque<u32>, out: &mut Vec<Element>) -> Option<()> {
        let c = char::from_u32(*queue.front()?)?;
        let case = if c.is_uppercase() { 8 } else { 2 };
        if matches!(c, 'þ' | 'Þ') {
            let h = if self == Self::Danish {
                BASE - 1
            } else {
                BASE + 1
            };
            out.extend([
                Element::from_weights(TH[0], BASE, case),
                Element::from_weights(TH[1], h, case),
            ]);
            queue.pop_front();
            return Some(());
        }
        if self != Self::Swedish
            && matches!(c, 'a' | 'A')
            && matches!(queue.get(1).copied(), Some(0x41 | 0x61))
        {
            let secondary = if self == Self::Danish {
                BASE + 1
            } else {
                AFTER_ACCENTS
            };
            let second_case = if queue.get(1) == Some(&0x41) { 8 } else { 2 };
            out.extend([
                Element::from_weights(THIRD, BASE, case),
                Element::from_weights(0, secondary, second_case),
            ]);
            queue.drain(..2);
            return Some(());
        }

        let mut mark_index = None;
        let mut remaining_marks = Vec::new();
        let (primary, secondary) = if let Some(weights) = self.letter(c) {
            weights
        } else if matches!(c, 'a' | 'A' | 'o' | 'O' | 'u' | 'U') {
            let mut last_class = 0;
            let mut weights = None;
            for (index, &cp) in queue.iter().enumerate().skip(1) {
                let class = mark_class(cp);
                if class <= last_class {
                    break;
                }
                last_class = class;
                if let Some(pair) = self.mark(c, cp) {
                    mark_index = Some(index);
                    weights = Some(pair);
                    break;
                }
            }
            weights?
        } else {
            // An unnormalized key can start with a precomposed letter.
            let (&base, marks) = decomposition(u32::from(c))?.split_first()?;
            if let Some(weights) = self.letter(base) {
                remaining_marks.extend_from_slice(marks);
                weights
            } else {
                let (&mark, tail) = marks.split_first()?;
                let weights = self.mark(base, u32::from(mark))?;
                remaining_marks.extend_from_slice(tail);
                weights
            }
        };
        out.push(Element::from_weights(primary, secondary, case));
        if let Some(index) = mark_index {
            queue.remove(index);
        }
        queue.pop_front();
        for cp in remaining_marks.into_iter().rev() {
            queue.push_front(u32::from(cp));
        }
        Some(())
    }

    fn letter(self, c: char) -> Option<(u16, u16)> {
        let swedish = self == Self::Swedish;
        Some(match c {
            'æ' | 'Æ' => {
                if swedish {
                    (SECOND, BASE + 1)
                } else {
                    (FIRST, BASE)
                }
            }
            'ø' | 'Ø' => {
                if swedish {
                    (THIRD, BASE + 1)
                } else {
                    (SECOND, BASE)
                }
            }
            'œ' | 'Œ' => {
                if swedish {
                    (THIRD, BASE + 2)
                } else {
                    (SECOND, BASE + 2)
                }
            }
            'w' | 'W' if swedish => (V, AFTER_ACCENTS),
            _ => return None,
        })
    }

    fn mark(self, base: char, mark: u32) -> Option<(u16, u16)> {
        let swedish = self == Self::Swedish;
        Some(match (base.to_ascii_lowercase(), mark) {
            ('a', 0x30A) => (if swedish { FIRST } else { THIRD }, BASE),
            ('a', 0x308) => {
                if swedish {
                    (SECOND, BASE)
                } else {
                    (FIRST, BASE + 1)
                }
            }
            ('o', 0x308) => {
                if swedish {
                    (THIRD, BASE)
                } else {
                    (SECOND, BASE + 1)
                }
            }
            ('o', 0x338) => self.letter('ø')?,
            ('o', 0x302) if swedish => (THIRD, BASE + 3),
            ('u', 0x308) => (Y, AFTER_ACCENTS),
            _ => return None,
        })
    }
}

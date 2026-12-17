use std::collections::HashMap;

use weavon_scene::{LabelSuffix, NumberFormat};

use super::props::{ParaProps, RunProps, ThemeFonts, on};
use crate::ns::DocxNs;
use crate::symbol::decode_symbol;
use crate::xml::{CompactDoc, ElemRef};

/// The number of levels of a list definition.
pub(super) const LEVELS: usize = 9;

/// One level of a list definition (`w:lvl`).
#[derive(Debug, Clone, Default)]
pub(super) struct Level {
    pub(super) start: u32,
    pub(super) format: NumberFormat,
    pub(super) pattern: String,
    pub(super) suffix: LabelSuffix,
    pub(super) legal: bool,
    pub(super) para: ParaProps,
    pub(super) run: RunProps,
}

impl Level {
    fn read(ns: &DocxNs, lvl: ElemRef<'_>) -> Self {
        let mut level = Self::default();
        for child in lvl.elements().filter(|c| ns.in_w(*c)) {
            let val = ns.w_attr_val(child).unwrap_or_default().trim();
            match child.local() {
                "start" => level.start = val.parse().unwrap_or(0),
                "numFmt" => level.format = number_format(val),
                "lvlText" => level.pattern = val.to_owned(),
                "suff" => {
                    level.suffix = match val {
                        "space" => LabelSuffix::Space,
                        "nothing" => LabelSuffix::Nothing,
                        _ => LabelSuffix::Tab,
                    };
                }
                "isLgl" => level.legal = on(ns, child),
                "pPr" => level.para = ParaProps::read(ns, child),
                "rPr" => level.run = RunProps::read(ns, child),
                _ => {}
            }
        }
        level
    }
}

/// A list instance (`w:num`): its definition and its start overrides.
#[derive(Debug)]
struct Num {
    def: String,
    starts: [Option<u32>; LEVELS],
}

/// The lists of `numbering.xml` and the count of each list level.
#[derive(Debug, Default)]
pub(super) struct Lists {
    defs: HashMap<String, Vec<Level>>,
    nums: HashMap<String, Num>,
    counts: HashMap<String, [Option<u32>; LEVELS]>,
}

impl Lists {
    pub(super) fn read(doc: Option<&CompactDoc>) -> Self {
        let mut lists = Self::default();
        let Some(doc) = doc else {
            return lists;
        };
        let ns = DocxNs::from_doc(doc);
        let root = doc.root();
        let ilvl = |el: ElemRef<'_>| ns.w_attr(el, "ilvl")?.trim().parse::<usize>().ok();
        for def in ns.w_children(root, "abstractNum") {
            let Some(id) = ns.w_attr(def, "abstractNumId") else {
                continue;
            };
            let mut levels = vec![Level::default(); LEVELS];
            for lvl in ns.w_children(def, "lvl") {
                if let Some(slot) = ilvl(lvl).and_then(|at| levels.get_mut(at)) {
                    *slot = Level::read(&ns, lvl);
                }
            }
            lists.defs.entry(id.to_owned()).or_insert(levels);
        }
        for num in ns.w_children(root, "num") {
            let def = ns
                .w_child(num, "abstractNumId")
                .and_then(|el| ns.w_attr_val(el));
            let (Some(id), Some(def)) = (ns.w_attr(num, "numId"), def) else {
                continue;
            };
            let mut starts = [None; LEVELS];
            for over in ns.w_children(num, "lvlOverride") {
                let start = ns
                    .w_child(over, "startOverride")
                    .and_then(|el| ns.w_attr_val(el)?.trim().parse().ok());
                if let Some(slot) = ilvl(over).and_then(|at| starts.get_mut(at)) {
                    *slot = start;
                }
            }
            let def = def.to_owned();
            lists
                .nums
                .entry(id.to_owned())
                .or_insert(Num { def, starts });
        }
        lists
    }

    /// The levels and the start overrides of the list `num`.
    pub(super) fn levels(&self, num: &str) -> Option<(&[Level], [Option<u32>; LEVELS])> {
        let num = self.nums.get(num)?;
        Some((self.defs.get(&num.def)?, num.starts))
    }

    /// Counts the next paragraph of the list `num` at the level `ilvl`, and
    /// returns its label. A list with a start override counts on its own.
    /// Lists of one definition with no override share their count.
    pub(super) fn label(&mut self, num: &str, ilvl: usize, theme: &ThemeFonts) -> Option<String> {
        let Num { def, starts } = self.nums.get(num)?;
        let levels = self.defs.get(def)?;
        let level = levels.get(ilvl)?;
        let key = if starts.iter().any(Option::is_some) {
            format!("n{num}")
        } else {
            format!("a{def}")
        };
        let counts = self.counts.entry(key).or_default();
        let start = |at: usize| starts[at].unwrap_or(levels[at].start);
        counts[ilvl] = Some(counts[ilvl].map_or(start(ilvl), |n| n.saturating_add(1)));
        counts[ilvl + 1..].fill(None);
        let font = level.run.latin_font(theme);
        let mut text = String::new();
        let mut chars = level.pattern.chars().peekable();
        while let Some(c) = chars.next() {
            let place = chars
                .peek()
                .and_then(|digit| digit.to_digit(10))
                .filter(|digit| c == '%' && (1..=9).contains(digit));
            if let Some(place) = place {
                chars.next();
                let at = place as usize - 1;
                let format = if level.legal {
                    &NumberFormat::Decimal
                } else {
                    &levels[at].format
                };
                push_number(&mut text, format, counts[at].unwrap_or(start(at)));
            } else {
                let symbol = decode_symbol(font, &format!("{:X}", u32::from(c)));
                text.push_str(symbol.as_deref().unwrap_or(c.encode_utf8(&mut [0; 4])));
            }
        }
        Some(text)
    }
}

fn number_format(name: &str) -> NumberFormat {
    match name {
        "decimal" => NumberFormat::Decimal,
        "lowerRoman" => NumberFormat::LowerRoman,
        "upperRoman" => NumberFormat::UpperRoman,
        "lowerLetter" => NumberFormat::LowerLetter,
        "upperLetter" => NumberFormat::UpperLetter,
        "bullet" => NumberFormat::Bullet,
        "none" => NumberFormat::None,
        _ => NumberFormat::Other { name: name.into() },
    }
}

/// Writes `n` in the format `format`. A letter repeats after `z`, as `aa`
/// and `bb` in Word. A number from 4,000 is decimal in each format.
fn push_number(out: &mut String, format: &NumberFormat, n: u32) {
    const ROMAN: [(u32, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let upper = matches!(format, NumberFormat::UpperRoman | NumberFormat::UpperLetter);
    let mut text = String::new();
    match format {
        NumberFormat::None => return,
        NumberFormat::LowerRoman | NumberFormat::UpperRoman if (1..4000).contains(&n) => {
            let mut rest = n;
            for (value, digits) in ROMAN {
                while rest >= value {
                    text.push_str(digits);
                    rest -= value;
                }
            }
        }
        NumberFormat::LowerLetter | NumberFormat::UpperLetter if (1..4000).contains(&n) => {
            let letter = char::from(b'a' + ((n - 1) % 26) as u8);
            text.extend(std::iter::repeat_n(letter, ((n - 1) / 26 + 1) as usize));
        }
        _ => text = n.to_string(),
    }
    if upper {
        text.make_ascii_uppercase();
    }
    out.push_str(&text);
}

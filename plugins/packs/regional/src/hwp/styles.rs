//! The styles of the stream `DocInfo`. A style that breaks its rules gives
//! the text without that style.

use weavon_ast::{ListNumberDelim, ListNumberStyle};
use weavon_plugin_kit::text::parse_number;
use weavon_plugin_kit::work::{Kept, Work, push};
use weavon_plugin_sdk::{Failure, fueled};

use super::record::{CHAR_SHAPE, NUMBERING, PARA_SHAPE, Record, STYLE};
use crate::bytes::{counted_text, slice, u16_at, u32_at};
use crate::flow::{Item, Marker, Role};
use crate::inline::{Script, Style};

const LEVELS: usize = 7;
/// This value is above the measured fuel.
const UNITS_PER_NUMBERING: u64 = 4_000;
/// This number limits the memory of all numberings together.
const MAX_NUMBERINGS: usize = 1 << 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Head {
    None,
    Outline(u8),
    Number { list: u16, level: u8 },
    Bullet { list: u16, level: u8 },
}

#[derive(Debug, Clone, Copy)]
struct NumberLevel {
    marker: Marker,
    start: i64,
}

#[derive(Debug, Default)]
struct Numbering {
    levels: Vec<NumberLevel>,
    shown: [Option<i64>; LEVELS],
}

#[derive(Debug, Default)]
pub(crate) struct Styles {
    characters: Vec<Style>,
    paragraphs: Vec<Head>,
    outlines: Vec<Option<u8>>,
    numberings: Vec<Numbering>,
}

impl Styles {
    pub(crate) fn read(records: &[Record<'_>], work: &Work) -> Result<Kept<Self>, Failure> {
        let mut styles = Kept::new(Styles::default());
        for record in fueled(records) {
            let data = record.data;
            match record.tag {
                CHAR_SHAPE => push(&mut styles.characters, character(data).unwrap_or_default())?,
                NUMBERING => {
                    work.spend(1, UNITS_PER_NUMBERING)?;
                    if styles.numberings.len() == MAX_NUMBERINGS {
                        return Err(Failure::Limit);
                    }
                    styles.numberings.push(numbering(data));
                }
                PARA_SHAPE => push(&mut styles.paragraphs, head(data).unwrap_or(Head::None))?,
                STYLE => push(&mut styles.outlines, outline(data))?,
                _ => {}
            }
        }
        Ok(styles)
    }

    pub(crate) fn character(&self, id: u32) -> Style {
        let style = usize::try_from(id).ok();
        style
            .and_then(|id| self.characters.get(id))
            .copied()
            .unwrap_or_default()
    }

    pub(crate) fn role(&mut self, shape: u16, style: u8) -> Role {
        let head = self.paragraphs.get(usize::from(shape)).copied();
        let head = head.unwrap_or(Head::None);
        let outline = self.outlines.get(usize::from(style)).copied().flatten();
        match (head, outline) {
            (Head::Outline(level), _) | (Head::None, Some(level)) => Role::Heading(level),
            (Head::None, None) => Role::Body,
            (Head::Bullet { list, level }, _) => Role::Item(Item {
                list,
                level,
                marker: Marker::Bullet,
                number: 1,
            }),
            (Head::Number { list, level }, _) => self.number(list, level),
        }
    }

    fn number(&mut self, list: u16, level: u8) -> Role {
        let numbering = usize::from(list)
            .checked_sub(1)
            .and_then(|at| self.numberings.get_mut(at));
        let Some(numbering) = numbering else {
            return Role::Body;
        };
        let at = usize::from(level);
        let number_level = numbering.levels.get(at).copied().unwrap_or(NumberLevel {
            marker: Marker::Number(ListNumberStyle::Decimal, ListNumberDelim::Period),
            start: 1,
        });
        let mut number = number_level.start;
        for (shown, level) in numbering.shown.iter_mut().zip(0..) {
            if level == at {
                number = shown.map_or(number, |last| last.saturating_add(1));
                *shown = Some(number);
            } else if level > at {
                *shown = None;
            }
        }
        Role::Item(Item {
            list,
            level,
            marker: number_level.marker,
            number,
        })
    }
}

fn character(data: &[u8]) -> Option<Style> {
    const ATTRIBUTES: usize = 46;
    let bits = u32_at(data, ATTRIBUTES)?;
    Some(Style {
        italic: bits & 1 != 0,
        bold: bits & 1 << 1 != 0,
        underline: bits >> 2 & 3 == 1,
        strike: matches!(bits >> 18 & 7, 1..=6),
        script: match (bits & 1 << 15 != 0, bits & 1 << 16 != 0) {
            (true, false) => Script::Superscript,
            (false, true) => Script::Subscript,
            _ => Script::Baseline,
        },
    })
}

fn head(data: &[u8]) -> Option<Head> {
    const LIST: usize = 30;
    let bits = u32_at(data, 0)?;
    let level = (bits >> 25 & 7).min(LEVELS as u32 - 1) as u8;
    let list = u16_at(data, LIST).unwrap_or_default();
    Some(match bits >> 23 & 3 {
        1 => Head::Outline((level + 1).min(6)),
        2 => Head::Number { list, level },
        3 => Head::Bullet { list, level },
        _ => Head::None,
    })
}

fn outline(data: &[u8]) -> Option<u8> {
    let (name, end) = counted_text(data, 0)?;
    let english = counted_text(data, end).map(|(name, _)| name);
    let level = |name: &str, prefix: &str| -> Option<u8> {
        let level: u8 = parse_number(name.strip_prefix(prefix)?.trim())?;
        (1..=10).contains(&level).then_some(level.min(6))
    };
    level(&name, "개요").or_else(|| level(&english?, "Outline"))
}

fn numbering(data: &[u8]) -> Numbering {
    const HEAD: usize = 12;
    let mut levels = Vec::with_capacity(LEVELS);
    let mut at = 0;
    for _ in 0..LEVELS {
        let Some(attributes) = u32_at(data, at) else {
            break;
        };
        let Some((format, end)) = counted_text(data, at + HEAD) else {
            break;
        };
        levels.push(NumberLevel {
            marker: marker(attributes, &format),
            start: 1,
        });
        at = end;
    }
    let first_start = u16_at(data, at).map(i64::from);
    let starts = slice(data, at + 2, LEVELS * 4).unwrap_or_default();
    for (index, level) in levels.iter_mut().enumerate() {
        let start = u32_at(starts, index * 4).map(i64::from);
        let start = start.or(first_start.filter(|_| index == 0));
        level.start = start.filter(|start| *start > 0).unwrap_or(1);
    }
    Numbering {
        levels,
        ..Numbering::default()
    }
}

fn marker(attributes: u32, format: &str) -> Marker {
    let style = match attributes >> 5 & 0xF {
        2 => ListNumberStyle::UpperRoman,
        3 => ListNumberStyle::LowerRoman,
        4 | 6 => ListNumberStyle::UpperAlpha,
        5 | 7 => ListNumberStyle::LowerAlpha,
        _ => ListNumberStyle::Decimal,
    };
    let delim = match (format.contains('('), format.contains(')')) {
        (true, true) => ListNumberDelim::TwoParens,
        (false, true) => ListNumberDelim::OneParen,
        _ => ListNumberDelim::Period,
    };
    Marker::Number(style, delim)
}

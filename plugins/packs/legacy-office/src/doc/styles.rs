use weavon_plugin_kit::work::push;
use weavon_plugin_sdk::{has_room, proceed};

use crate::bytes::{Cursor, u16_at};
use crate::inline::{Script, Style};

use super::sprm::{Sprm, Sprms, code};

const MAX_CHAIN: usize = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct CharacterFormat {
    pub(super) style: Style,
    pub(super) is_hidden: bool,
    pub(super) is_deleted: bool,
    /// The character has a function, for example a mark of a field.
    pub(super) is_special: bool,
    pub(super) symbol: Option<Symbol>,
    pub(super) font: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Symbol {
    pub(super) font: u16,
    pub(super) unit: u16,
}

impl CharacterFormat {
    /// Applies one modifier. Some modifiers name the value of the style, so
    /// `base` is the format that the styles give.
    fn apply(&mut self, base: &Self, sprm: Sprm<'_>) {
        let toggle = |value: bool, base: bool| match sprm.u8() {
            0 => false,
            1 => true,
            0x80 => base,
            0x81 => !base,
            _ => value,
        };
        let style = &mut self.style;
        match sprm.code {
            code::BOLD => style.bold = toggle(style.bold, base.style.bold),
            code::ITALIC => style.italic = toggle(style.italic, base.style.italic),
            code::STRIKE | code::DOUBLE_STRIKE => {
                style.strike = toggle(style.strike, base.style.strike);
            }
            code::HIDDEN => self.is_hidden = toggle(self.is_hidden, base.is_hidden),
            code::UNDERLINE => style.underline = sprm.u8() != 0,
            code::SCRIPT => {
                style.script = match sprm.u8() {
                    1 => Script::Superscript,
                    2 => Script::Subscript,
                    _ => Script::Baseline,
                }
            }
            code::DELETED => self.is_deleted = sprm.u8() != 0,
            code::SPECIAL => self.is_special = sprm.u8() != 0,
            code::FONT => self.font = Some(sprm.u16()),
            code::SYMBOL => {
                self.symbol = u16_at(sprm.operand, 2).map(|unit| Symbol {
                    font: sprm.u16(),
                    unit,
                });
            }
            code::PLAIN => *self = *base,
            _ => {}
        }
    }

    pub(super) fn emphasis(&self, paragraph: &Self) -> Style {
        let (run, paragraph) = (self.style, paragraph.style);
        Style {
            bold: run.bold && !paragraph.bold,
            italic: run.italic && !paragraph.italic,
            underline: run.underline && !paragraph.underline,
            strike: run.strike && !paragraph.strike,
            script: run.script,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum StyleRole {
    #[default]
    Body,
    Heading(u8),
    Title,
    Subtitle,
    Quote,
}

impl StyleRole {
    /// The role of the built-in style `sti` of MS-DOC section 2.9.260.
    fn built_in(sti: u16) -> Option<Self> {
        Some(match sti {
            1..=9 => StyleRole::Heading(sti as u8),
            62 => StyleRole::Title,
            74 => StyleRole::Subtitle,
            84 | 180 | 181 => StyleRole::Quote,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ListPlace {
    /// The number of the list override from 1, or 0 for no list.
    pub(super) list: u16,
    pub(super) level: u8,
}

impl ListPlace {
    pub(super) fn apply(&mut self, sprm: Sprm<'_>) {
        const NO_LIST: u16 = 0xF801;
        const LEVEL_SKIPPED: u8 = 0xC;
        match sprm.code {
            code::LIST => {
                self.list = match sprm.u16() {
                    NO_LIST => 0,
                    // A paragraph that keeps its own indentation has the
                    // negated number of the list.
                    list @ NO_LIST.. => list.wrapping_neg(),
                    list => list,
                }
            }
            code::LIST_LEVEL if sprm.u8() != LEVEL_SKIPPED => self.level = sprm.u8(),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ParagraphStyle {
    pub(super) role: StyleRole,
    pub(super) list: ListPlace,
    pub(super) characters: CharacterFormat,
}

#[derive(Debug, Clone, Copy, Default)]
struct RawStyle<'a> {
    built_in: u16,
    base: u16,
    paragraph: &'a [u8],
    characters: &'a [u8],
}

pub(super) struct Styles<'a> {
    raw: Vec<RawStyle<'a>>,
    resolved: Vec<Option<ParagraphStyle>>,
}

impl<'a> Styles<'a> {
    /// Reads the `STSH` structure.
    pub(super) fn read(sheet: &'a [u8]) -> Self {
        let mut raw = Vec::new();
        let _: Option<()> = read_styles(sheet, &mut raw);
        let mut resolved = Vec::new();
        if has_room(resolved.try_reserve_exact(raw.len())) {
            resolved.resize(raw.len(), None);
        }
        Styles { raw, resolved }
    }

    fn chain(&self, number: u16) -> impl Iterator<Item = RawStyle<'a>> + use<'a> {
        let mut chain = Vec::new();
        let mut next = self.raw.get(usize::from(number)).filter(|_| proceed(0));
        while let Some(style) = next
            && chain.len() < MAX_CHAIN
        {
            chain.push(*style);
            next = self.raw.get(usize::from(style.base));
        }
        chain.into_iter().rev()
    }

    pub(super) fn paragraph(&mut self, number: u16) -> ParagraphStyle {
        if let Some(&Some(style)) = self.resolved.get(usize::from(number)) {
            return style;
        }
        let mut resolved = ParagraphStyle::default();
        for style in self.chain(number) {
            resolved.role = StyleRole::built_in(style.built_in).unwrap_or(resolved.role);
            for sprm in Sprms::new(style.paragraph) {
                resolved.list.apply(sprm);
            }
            apply_style(&mut resolved.characters, &style);
        }
        if let Some(slot) = self.resolved.get_mut(usize::from(number)) {
            *slot = Some(resolved);
        }
        resolved
    }

    pub(super) fn characters(
        &self,
        paragraph: &CharacterFormat,
        modifiers: [&[u8]; 2],
    ) -> CharacterFormat {
        let mut base = *paragraph;
        let mut format = base;
        for sprm in modifiers.into_iter().flat_map(Sprms::new) {
            if sprm.code == code::CHARACTER_STYLE {
                base = *paragraph;
                for style in self.chain(sprm.u16()) {
                    apply_style(&mut base, &style);
                }
                let (is_deleted, is_special) = (format.is_deleted, format.is_special);
                format = CharacterFormat {
                    is_deleted,
                    is_special,
                    ..base
                };
            } else {
                format.apply(&base, sprm);
            }
        }
        format
    }
}

fn apply_style(format: &mut CharacterFormat, style: &RawStyle<'_>) {
    let base = *format;
    for sprm in Sprms::new(style.characters) {
        format.apply(&base, sprm);
    }
}

fn read_styles<'a>(sheet: &'a [u8], styles: &mut Vec<RawStyle<'a>>) -> Option<()> {
    let mut cursor = Cursor(sheet);
    let len = cursor.u16()?;
    let info = cursor.take(len.into())?;
    let count = u16_at(info, 0)?;
    let base_size = usize::from(u16_at(info, 2)?);
    for _ in 0..count {
        proceed(0).then_some(())?;
        let len = usize::from(cursor.u16()?);
        let style = cursor.take(len)?;
        cursor.take(len % 2)?;
        push(styles, read_style(style, base_size).unwrap_or_default()).ok()?;
    }
    Some(())
}

/// Reads an `STD` structure. An empty structure is a style that the document
/// does not use.
fn read_style(style: &[u8], base_size: usize) -> Option<RawStyle<'_>> {
    const PARAGRAPH: u16 = 1;
    const CHARACTER: u16 = 2;
    let kind_and_base = u16_at(style, 2)?;
    let mut raw = RawStyle {
        built_in: u16_at(style, 0)? & 0x0FFF,
        base: kind_and_base >> 4,
        ..RawStyle::default()
    };
    let mut cursor = Cursor(style);
    cursor.take(base_size)?;
    let name_len = usize::from(cursor.u16()?);
    cursor.take((name_len + 1) * 2)?;
    let mut properties = || {
        let len = usize::from(cursor.u16()?);
        let properties = cursor.take(len)?;
        // The last structure can end with no padding.
        cursor.take(len % 2);
        Some(properties)
    };
    match kind_and_base & 0xF {
        PARAGRAPH => {
            // The number of the style comes before its modifiers.
            raw.paragraph = properties()?.get(2..).unwrap_or_default();
            raw.characters = properties().unwrap_or_default();
        }
        CHARACTER => raw.characters = properties()?,
        _ => {}
    }
    Some(raw)
}

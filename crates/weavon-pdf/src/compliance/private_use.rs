//! The private use characters of the shown text (ISO 19005-2, 6.2.11.7.3).

use std::collections::HashMap;

use super::*;
use crate::reader::cmap::Font;

fn is_private_use(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}')
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct FontId(usize);

#[derive(Default)]
pub(super) struct PrivateUseFonts {
    fonts: Vec<Font>,
    known: HashMap<u32, Option<FontId>>,
}

impl PrivateUseFonts {
    pub(super) fn select(&mut self, doc: &mut Document<'_>, font: &Object) -> Option<FontId> {
        let number = font.ref_id();
        if let Some(known) = number.and_then(|number| self.known.get(&number)) {
            return *known;
        }
        let id = self.load(doc, font);
        if let Some(number) = number {
            self.known.insert(number, id);
        }
        id
    }

    fn load(&mut self, doc: &mut Document<'_>, font: &Object) -> Option<FontId> {
        let font = doc.resolve(font).ok()?;
        let text_left = doc.cmap_text;
        let Ok(font) = Font::load(doc, font.as_dict()?) else {
            doc.limited = true;
            return None;
        };
        doc.limited |= doc.cmap_truncated;
        if !font.can_give(is_private_use) {
            doc.cmap_text = text_left;
            return None;
        }
        self.fonts.push(font);
        Some(FontId(self.fonts.len() - 1))
    }
}

#[derive(Default)]
pub(super) struct TextState {
    inherited: Option<FontId>,
    pub(super) selected: Option<Option<FontId>>,
    saved: Vec<Option<Option<FontId>>>,
    has_actual_text: Vec<bool>,
    shows_private_use: bool,
    pub(super) has_unreplaced_private_use: bool,
    pub(super) uses_inherited_font: bool,
}

impl TextState {
    pub(super) fn new(inherited: Option<FontId>) -> Self {
        Self {
            inherited,
            ..Self::default()
        }
    }

    pub(super) fn font(&self) -> Option<FontId> {
        self.selected.unwrap_or(self.inherited)
    }

    pub(super) fn begin(&mut self, has_actual_text: bool) {
        let is_inside = self.has_actual_text.last() == Some(&true);
        self.has_actual_text.push(has_actual_text || is_inside);
    }

    pub(super) fn end(&mut self) {
        self.has_actual_text.pop();
    }

    pub(super) fn string(&mut self, fonts: &PrivateUseFonts, bytes: &[u8]) {
        self.uses_inherited_font |= self.selected.is_none();
        let font = self.font().and_then(|id| fonts.fonts.get(id.0));
        if let Some(font) = font.filter(|_| !self.shows_private_use) {
            font.glyphs(bytes, |glyph| {
                self.shows_private_use = is_private_use(glyph.text);
                !self.shows_private_use
            });
        }
    }

    pub(super) fn operator(&mut self, word: &[u8]) {
        let shows_private_use = std::mem::take(&mut self.shows_private_use);
        match word {
            b"q" => self.saved.push(self.selected),
            b"Q" => self.selected = self.saved.pop().unwrap_or(self.selected),
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                let is_replaced = self.has_actual_text.last() == Some(&true);
                self.has_unreplaced_private_use |= shows_private_use && !is_replaced;
            }
            _ => {}
        }
    }
}

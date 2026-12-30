//! Adds the styles that a document needs, and that its reference does not have.

use std::collections::{BTreeMap, BTreeSet};

use super::apply::is_content_font;
use super::facts;
use crate::model::{
    List, ListDef, ListRef, Outline, ParaProps, Role, RunProps, Style, StyleId, StyleKind,
    StyleSheet, role_names,
};
use crate::units::{HalfPoints, HeadingLevel, ListLevel};

/// The character styles that the writer finds by their names.
const MARKS: [&str; 4] = [
    "hyperlink",
    "footnote reference",
    "endnote reference",
    "annotation reference",
];

/// The styles of the reference, with those of the document that it lacks.
pub(super) struct Import<'a> {
    old: &'a StyleSheet,
    pub(super) sheet: StyleSheet,
    /// The style in `sheet` for each style of the document so far.
    known: BTreeMap<StyleId, Option<StyleId>>,
    /// The styles that come from the document. Their lists are its lists.
    pub(super) copied: BTreeSet<StyleId>,
    /// The fonts of the old look.
    fonts: BTreeSet<String>,
    /// The font size of the text in the new look and in the old one.
    sizes: [HalfPoints; 2],
}

impl<'a> Import<'a> {
    pub(super) fn new(old: &'a StyleSheet, new: &StyleSheet) -> Self {
        let mut sheet = new.clone();
        facts::copy_languages(&old.defaults.run, &mut sheet.defaults.run);
        let looks = [Role::Body, Role::Title, Role::Heading(HeadingLevel::MIN)];
        let looks = looks.map(|role| old.look(role).1);
        let fonts = looks.iter().flat_map(RunProps::fonts).map(str::to_owned);
        let size = |sheet: &StyleSheet| {
            let size = sheet.look(Role::Body).1.size;
            size.unwrap_or(HalfPoints::new(20))
        };
        Self {
            old,
            sizes: [size(&sheet), size(old)],
            sheet,
            known: BTreeMap::new(),
            copied: BTreeSet::new(),
            fonts: fonts.collect(),
        }
    }

    /// Gives each role a style, and the writer the character styles that it needs.
    pub(super) fn complete(&mut self, lists: &[List], defs: &[ListDef]) {
        for level in HeadingLevel::all() {
            if !self.sheet.roles.contains_key(&Role::Heading(level)) {
                self.heading(level, lists, defs);
            }
        }
        for (role, id) in &self.old.roles {
            if !self.sheet.roles.contains_key(role)
                && let Some(id) = self.style(id)
            {
                self.sheet.roles.insert(*role, id);
            }
        }
        for style in &self.old.styles {
            let is_mark = MARKS
                .iter()
                .any(|name| style.name.eq_ignore_ascii_case(name));
            if is_mark && style.kind == StyleKind::Character {
                self.style(&style.id);
            }
        }
        if self.sheet.table.is_none() {
            let grid = |style: &&Style| {
                matches!(style.kind, StyleKind::Table(_))
                    && style.name.eq_ignore_ascii_case("Table Grid")
            };
            let own = self
                .sheet
                .styles
                .iter()
                .find(grid)
                .map(|style| style.id.clone());
            self.sheet.table = own.or_else(|| self.style(self.old.table.as_ref()?));
        }
    }

    /// Makes a heading that the reference does not have from the nearest one that
    /// it has.
    fn heading(&mut self, level: HeadingLevel, lists: &[List], defs: &[ListDef]) {
        let known = |level: &HeadingLevel| self.sheet.role(Role::Heading(*level));
        let above = HeadingLevel::all().filter(|other| *other < level);
        let below = HeadingLevel::all().filter(|other| *other > level);
        let near = above.filter_map(|level| known(&level)).last();
        let Some(near) = near.or_else(|| below.filter_map(|level| known(&level)).next()) else {
            return;
        };
        let role = Role::Heading(level);
        let name = role_names(role).first().copied().unwrap_or_default();
        let mut style = super::roles::named_style(&self.sheet, name);
        style.based_on = Some(near.id.clone());
        style.next.clone_from(&near.next);
        style.para.outline = Some(Outline::Heading(level));
        // Without its own level, a heading counts as one of the level above.
        let at = ListLevel::new(level.get() - 1);
        let list = self.sheet.list_of(near).filter(|item| {
            let list = lists.get(item.list.0 as usize);
            let def = list.and_then(|list| defs.get(list.def as usize));
            def.is_some_and(|def| def.levels.len() > usize::from(at.get()))
        });
        style.kind = StyleKind::Paragraph {
            list: list.map(|item| ListRef { level: at, ..item }),
        };
        self.sheet.roles.insert(role, style.id.clone());
        self.sheet.styles.push(style);
    }

    /// The style of the new look for a style of the document. `None` when text
    /// needs no style.
    pub(super) fn style(&mut self, id: &StyleId) -> Option<StyleId> {
        if let Some(known) = self.known.get(id) {
            return known.clone();
        }
        let new = self.old.get(id).and_then(|style| self.find(style));
        self.known.insert(id.clone(), new.clone());
        new
    }

    fn find(&mut self, style: &Style) -> Option<StyleId> {
        let same = |other: &&Style| {
            other.kind.same(&style.kind) && other.name.eq_ignore_ascii_case(&style.name)
        };
        let is_paragraph = matches!(style.kind, StyleKind::Paragraph { .. });
        if is_paragraph && (style.default || self.old.roles.get(&Role::Body) == Some(&style.id)) {
            return self.sheet.roles.get(&Role::Body).cloned();
        }
        if style.default {
            return None;
        }
        if let Some(same) = self.sheet.styles.iter().find(same) {
            return Some(same.id.clone());
        }
        let copy = self.copy(style);
        let id = copy.id.clone();
        self.copied.insert(id.clone());
        self.sheet.styles.push(copy);
        Some(id)
    }

    /// A style of the document with the fonts and the text size of the new look.
    fn copy(&self, style: &Style) -> Style {
        let mut para = ParaProps::default();
        let mut run = RunProps::default();
        for style in self
            .old
            .chain(style)
            .into_iter()
            .filter(|style| !style.default)
        {
            para.over(&style.para);
            run.over(&style.run);
        }
        facts::clear(&mut para, &mut run);
        // The text around code can have the font of the code.
        let is_code = style.kind == StyleKind::Character
            || self.old.roles.get(&Role::Code) == Some(&style.id);
        for font in run.fonts_mut() {
            let is_look =
                |font: &String| self.fonts.contains(font) && !(is_code && is_content_font(font));
            if font.as_ref().is_some_and(is_look) {
                *font = None;
            }
        }
        let [new, old] = self.sizes.map(|size| u32::from(size.get()));
        for size in [&mut run.size, &mut run.size_complex] {
            *size = size.map(|size| {
                let scaled = (u32::from(size.get()) * new + old / 2) / old;
                HalfPoints::new(u16::try_from(scaled).unwrap_or(u16::MAX))
            });
        }
        let kind = match &style.kind {
            StyleKind::Paragraph { .. } => {
                run.color = None;
                StyleKind::Paragraph {
                    list: self.old.list_of(style),
                }
            }
            kind => kind.clone(),
        };
        let body = self.sheet.roles.get(&Role::Body);
        Style {
            id: self.sheet.free_id(style.id.as_str()),
            based_on: self
                .sheet
                .default_style(&kind)
                .map(|style| style.id.clone()),
            next: style.next.as_ref().and(body).cloned(),
            para,
            run,
            kind,
            ..style.clone()
        }
    }
}

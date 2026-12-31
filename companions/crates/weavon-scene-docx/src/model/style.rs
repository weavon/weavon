//! Named styles, the roles that select them, and the fonts of the document.

use std::collections::BTreeMap;
use std::fmt;

use super::list::ListRef;
use super::props::{ParaProps, RunProps};
use super::table::{CellProps, TableProps};
use crate::units::HeadingLevel;

/// The identifier of a style (`w:styleId`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StyleId(String);

impl StyleId {
    /// An identifier.
    pub fn new(id: impl Into<String>) -> Self {
        let mut id = id.into();
        id.retain(crate::xml_write::is_xml_char);
        Self(id)
    }

    /// The text of the identifier.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for StyleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// What a paragraph is for. The style sheet gives the style of each role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Role {
    /// Body text.
    #[default]
    Body,
    /// A heading.
    Heading(HeadingLevel),
    /// The title of the document.
    Title,
    /// The subtitle.
    Subtitle,
    /// An author.
    Author,
    /// The date.
    Date,
    /// The abstract.
    Abstract,
    /// A block quotation.
    Quote,
    /// A block of code.
    Code,
    /// The caption of a figure or a table.
    Caption,
    /// An item of a list.
    ListItem,
    /// The text of a table cell.
    TableText,
    /// The text of a footnote or an endnote.
    Note,
    /// The text of a comment.
    Comment,
    /// The text of a page header.
    Header,
    /// The text of a page footer.
    Footer,
}

/// A named style (`w:style`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    /// The identifier.
    pub id: StyleId,
    /// The name that Word shows, for example `heading 1`.
    pub name: String,
    /// What the style applies to.
    pub kind: StyleKind,
    /// The style that supplies each value that this one leaves out. The writer
    /// ignores a parent that is missing, has a different kind or is in a cycle.
    pub based_on: Option<StyleId>,
    /// The style of the paragraph that follows when a person presses Enter.
    pub next: Option<StyleId>,
    /// Text with no style of its kind has this style.
    pub default: bool,
    /// Word shows the style in its style gallery.
    pub quick: bool,
    /// The style is not one of the styles that are built into Word.
    pub custom: bool,
    /// The paragraph format.
    pub para: ParaProps,
    /// The run format.
    pub run: RunProps,
}

impl Style {
    /// A style with no format of its own.
    pub fn new(id: &str, name: &str, kind: StyleKind) -> Self {
        Self {
            id: StyleId::new(id),
            name: name.to_owned(),
            kind,
            based_on: None,
            next: None,
            default: false,
            quick: false,
            custom: false,
            para: ParaProps::default(),
            run: RunProps::default(),
        }
    }
}

/// What a style applies to, with the values that only this kind has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StyleKind {
    /// A paragraph style.
    Paragraph {
        /// The list of each paragraph with the style, for a numbered heading.
        list: Option<ListRef>,
    },
    /// A character style.
    Character,
    /// A table style.
    Table(Box<TableStyle>),
}

impl StyleKind {
    /// A paragraph style with no list.
    pub const PARAGRAPH: Self = Self::Paragraph { list: None };

    pub(crate) fn same(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// The values of a table style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableStyle {
    /// The format of the table.
    pub table: TableProps,
    /// The format of each cell.
    pub cell: CellProps,
    /// The formats of some parts of the table, for example the header row.
    pub parts: BTreeMap<TablePart, PartLook>,
}

/// A part of a table with its own format (`w:tblStylePr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TablePart {
    /// The header row.
    FirstRow,
    /// The last row.
    LastRow,
    /// The first column.
    FirstColumn,
    /// The last column.
    LastColumn,
    /// Each odd row.
    OddRows,
    /// Each even row.
    EvenRows,
}

/// The format of a part of a table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartLook {
    /// The paragraph format.
    pub para: ParaProps,
    /// The run format.
    pub run: RunProps,
    /// The cell format.
    pub cell: CellProps,
}

/// The format of text with no style (`w:docDefaults`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Defaults {
    /// The paragraph format.
    pub para: ParaProps,
    /// The run format.
    pub run: RunProps,
}

/// The styles of a document, and the style of each role.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StyleSheet {
    /// The format of text with no style.
    pub defaults: Defaults,
    /// The styles, in the order of the file.
    pub styles: Vec<Style>,
    /// The paragraph style of each role.
    pub roles: BTreeMap<Role, StyleId>,
    /// The style of each table that has no style of its own.
    pub table: Option<StyleId>,
}

impl StyleSheet {
    /// The style with an identifier.
    pub fn get(&self, id: &StyleId) -> Option<&Style> {
        self.styles.iter().find(|style| style.id == *id)
    }

    pub(crate) fn get_mut(&mut self, id: &StyleId) -> Option<&mut Style> {
        self.styles.iter_mut().find(|style| style.id == *id)
    }

    /// The paragraph style of a role.
    pub fn role(&self, role: Role) -> Option<&Style> {
        self.get(self.roles.get(&role)?)
            .filter(|style| matches!(style.kind, StyleKind::Paragraph { .. }))
    }

    /// The default style of the kind of `kind`.
    pub fn default_style(&self, kind: &StyleKind) -> Option<&Style> {
        self.styles
            .iter()
            .find(|style| style.default && style.kind.same(kind))
    }

    /// The style of a paragraph: its own style, or the style of its role.
    pub(crate) fn paragraph_style(&self, own: Option<&StyleId>, role: Role) -> Option<&Style> {
        own.and_then(|id| self.get(id))
            .filter(|style| matches!(style.kind, StyleKind::Paragraph { .. }))
            .or_else(|| self.role(role))
    }

    /// The style that `style` is based on, when Word can use it.
    pub fn parent(&self, style: &Style) -> Option<&Style> {
        let usable = |child: &Style| {
            self.get(child.based_on.as_ref()?)
                .filter(|parent| parent.kind.same(&child.kind))
        };
        let parent = usable(style)?;
        // A chain with more steps than styles has a cycle.
        let mut at = parent;
        for _ in 0..self.styles.len() {
            if at.id == style.id {
                return None;
            }
            match usable(at) {
                Some(next) => at = next,
                None => return Some(parent),
            }
        }
        None
    }

    /// A style and each style that it is based on, from the last one to the
    /// style itself.
    pub(crate) fn chain<'a>(&'a self, style: &'a Style) -> Vec<&'a Style> {
        let mut chain = vec![style];
        let mut at = style;
        while let Some(parent) = self.parent(at) {
            chain.push(parent);
            at = parent;
        }
        chain.reverse();
        chain
    }

    /// The format of a paragraph style, with the values of the styles that it
    /// is based on and of the document defaults.
    pub fn resolve(&self, style: Option<&Style>) -> (ParaProps, RunProps) {
        let mut para = self.defaults.para.clone();
        let mut run = self.defaults.run.clone();
        let style = style.or_else(|| self.default_style(&StyleKind::PARAGRAPH));
        for style in style.map(|style| self.chain(style)).unwrap_or_default() {
            para.over(&style.para);
            run.over(&style.run);
        }
        (para, run)
    }

    /// The format of the paragraphs of a role.
    pub fn look(&self, role: Role) -> (ParaProps, RunProps) {
        self.resolve(self.role(role))
    }

    /// The format of text with a character style, over the format of its
    /// paragraph style.
    pub(crate) fn text_look(&self, para: &RunProps, character: Option<&StyleId>) -> RunProps {
        let style = character
            .and_then(|id| self.get(id))
            .filter(|style| style.kind == StyleKind::Character);
        let mut own = RunProps::default();
        for style in style.map(|style| self.chain(style)).unwrap_or_default() {
            own.over(&style.run);
        }
        // Bold in a bold paragraph style is not bold (ECMA-376 part 1, 17.7.3).
        for (own, para) in [
            (&mut own.bold, para.bold),
            (&mut own.italic, para.italic),
            (&mut own.caps, para.caps),
            (&mut own.small_caps, para.small_caps),
            (&mut own.hidden, para.hidden),
        ] {
            if own.is_some() {
                *own = Some((*own == Some(true)) != (para == Some(true)));
            }
        }
        let mut look = para.clone();
        look.over(&own);
        look
    }

    /// The list of a style, or of the nearest style below it that has one.
    pub(crate) fn list_of(&self, style: &Style) -> Option<ListRef> {
        let chain = self.chain(style);
        chain.iter().rev().find_map(|style| match style.kind {
            StyleKind::Paragraph { list } => list,
            _ => None,
        })
    }

    /// The paragraph style with one of some names.
    pub(crate) fn named(&self, names: &[&str]) -> Option<&Style> {
        names.iter().find_map(|name| {
            self.styles.iter().find(|style| {
                style.name.eq_ignore_ascii_case(name)
                    && matches!(style.kind, StyleKind::Paragraph { .. })
            })
        })
    }

    /// The first identifier of the form `base`, `base1`, `base2` that is free.
    pub(crate) fn free_id(&self, base: &str) -> StyleId {
        let mut id = StyleId::new(base);
        let mut number = 0_u32;
        while self.get(&id).is_some() {
            number = number.saturating_add(1);
            id = StyleId::new(format!("{base}{number}"));
        }
        id
    }
}

/// A font of the document (`w:font`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FontFace {
    /// The name that the runs and styles use.
    pub name: String,
    /// The font that Word uses when `name` is not installed (`w:altName`).
    pub alternative: Option<String>,
}

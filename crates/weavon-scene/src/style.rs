//! Lists, styles, notes, comments, tracked changes and block roles.

use weavon_ast::{Block, Text};

use crate::ids::{ListDefId, ListId, ParaFormatId, RunFormatId};
use crate::para::Align;
use crate::table::TableFormat;
use crate::units::ListLevel;

/// A list definition (`w:abstractNum`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ListDef {
    /// The nine levels.
    pub levels: [LevelDef; 9],
}

impl ListDef {
    /// A definition from its nine levels.
    pub fn new(levels: [LevelDef; 9]) -> Self {
        Self { levels }
    }
}

/// One level of a list definition (`w:lvl`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LevelDef {
    /// The first number.
    pub start: u32,
    /// The number format of the label (`w:numFmt`).
    pub number_format: NumberFormat,
    /// The label pattern (`w:lvlText`), for example `%1.`.
    pub pattern: Text,
    /// The count restarts after this level (`w:lvlRestart`).
    pub restart_after: Option<ListLevel>,
    /// Each number of the label is decimal (`w:isLgl`).
    pub legal: bool,
    /// What follows the label.
    pub suffix: LabelSuffix,
    /// The alignment of the label.
    pub align: Align,
    /// The run format of the label.
    pub format: RunFormatId,
    /// The paragraph format of the level.
    pub para: ParaFormatId,
}

impl LevelDef {
    /// A decimal level that starts at 1.
    pub fn new(pattern: Text, format: RunFormatId, para: ParaFormatId) -> Self {
        Self {
            start: 1,
            number_format: NumberFormat::Decimal,
            pattern,
            restart_after: None,
            legal: false,
            suffix: LabelSuffix::Tab,
            align: Align::Start,
            format,
            para,
        }
    }
}

/// The number format of a list level (`ST_NumberFormat`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum NumberFormat {
    /// 1, 2, 3.
    #[default]
    Decimal,
    /// i, ii, iii.
    LowerRoman,
    /// I, II, III.
    UpperRoman,
    /// a, b, c.
    LowerLetter,
    /// A, B, C.
    UpperLetter,
    /// A bullet: the pattern is the label.
    Bullet,
    /// No number.
    None,
    /// Another format, by its `ST_NumberFormat` name.
    Other {
        /// The `ST_NumberFormat` value, for example `chineseCounting`.
        name: Text,
    },
}

/// What follows a list label (`w:suff`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LabelSuffix {
    /// A tab character (`tab`).
    #[default]
    Tab,
    /// A space character (`space`).
    Space,
    /// No character (`nothing`).
    Nothing,
}

/// A list instance (`w:num`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListInstance {
    /// The definition.
    pub def: ListDefId,
    /// The start value of each level that the instance overrides.
    pub start_overrides: [Option<u32>; 9],
}

impl ListInstance {
    /// An instance with no override.
    pub fn new(def: ListDefId) -> Self {
        Self {
            def,
            start_overrides: [None; 9],
        }
    }
}

/// A list and a level.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListRef {
    /// The list instance.
    pub list: ListId,
    /// The level in the list, from 0.
    pub level: ListLevel,
}

impl ListRef {
    /// A list and a level.
    pub fn new(list: ListId, level: ListLevel) -> Self {
        Self { list, level }
    }
}

/// The list label of a paragraph.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ListMark {
    /// The list and the level.
    pub list: ListRef,
    /// The label as the source shows it.
    pub text: Text,
}

impl ListMark {
    /// A label.
    pub fn new(list: ListRef, text: Text) -> Self {
        Self { list, text }
    }
}

/// A named style (`w:style`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct NamedStyle {
    /// The style id (`w:styleId`).
    pub id: Text,
    /// The display name (`w:name`).
    pub name: Text,
    /// The resolved formats.
    pub body: StyleBody,
}

impl NamedStyle {
    /// A style.
    pub fn new(id: Text, name: Text, body: StyleBody) -> Self {
        Self { id, name, body }
    }
}

/// The resolved formats of a style, by the style type.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum StyleBody {
    /// A paragraph style.
    Paragraph {
        /// The paragraph format.
        para: ParaFormatId,
        /// The run format of the paragraph text.
        run: RunFormatId,
        /// The list of the style.
        list: Option<ListRef>,
    },
    /// A character style.
    Character {
        /// The run format of the text with the style.
        run: RunFormatId,
    },
    /// A table style.
    Table {
        /// The format of a table with this style.
        table: Box<TableFormat>,
        /// The paragraph format of the cells.
        para: ParaFormatId,
        /// The run format of the cells.
        run: RunFormatId,
    },
    /// A numbering style.
    Numbering {
        /// The list definition.
        list: ListDefId,
    },
}

/// A footnote or an endnote.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Note {
    /// A footnote or an endnote.
    pub kind: NoteKind,
    /// The mark of the reference, when it is not a number
    /// (`w:customMarkFollows`).
    pub custom_mark: Option<Text>,
}

impl Note {
    /// A note of a kind, with a number mark.
    pub fn new(kind: NoteKind) -> Self {
        Self {
            kind,
            custom_mark: None,
        }
    }
}

/// The kind of a note.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum NoteKind {
    /// A note at the bottom of the page (`w:footnote`).
    #[default]
    Footnote,
    /// A note at the end of the section or the document (`w:endnote`).
    Endnote,
}

/// A comment (`w:comment`). Its content is the story of the comment.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Comment {
    /// The name of the person who wrote the comment.
    pub author: Text,
    /// The initials of the author.
    pub initials: Option<Text>,
    /// The date and the time of the comment, as the file gives it.
    pub date: Option<Text>,
    /// The comment is resolved.
    pub done: bool,
}

/// A tracked change.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    /// An insert, a delete, a move or a format change.
    pub kind: RevisionKind,
    /// The name of the person who made the change.
    pub author: Text,
    /// The date and the time of the change, as the file gives it.
    pub date: Option<Text>,
}

impl Revision {
    /// A change with no date.
    pub fn new(kind: RevisionKind, author: Text) -> Self {
        Self {
            kind,
            author,
            date: None,
        }
    }
}

/// The kind of a tracked change.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RevisionKind {
    /// Inserted.
    Insert,
    /// Deleted.
    Delete,
    /// Moved away from here.
    MoveFrom,
    /// Moved to here.
    MoveTo,
    /// A format change.
    Format,
}

/// The role of a block: the kind of source format that fits it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// A body paragraph.
    Body,
    /// A heading. Pandoc gives any level, also 0 and levels above 9.
    Heading {
        /// The `Header` level.
        level: i64,
    },
    /// A block of the `title` meta value.
    Title,
    /// A block of the `subtitle` meta value.
    Subtitle,
    /// A block of the `author` meta value.
    Author,
    /// A block of the `date` meta value.
    Date,
    /// A block of the `abstract` meta value.
    Abstract,
    /// A code block.
    Code,
    /// A block quote.
    Quote,
    /// A `LineBlock`.
    LineBlock,
    /// A raw block.
    Raw,
    /// A horizontal rule.
    Rule,
    /// A `BulletList`.
    BulletList,
    /// An `OrderedList`.
    OrderedList,
    /// A `DefinitionList`.
    DefinitionList,
    /// A `Table`.
    Table,
    /// A `Figure`.
    Figure,
    /// A `Div`, with or without a `custom-style`.
    Div,
}

impl Role {
    /// The role of a tree block.
    pub fn of(block: &Block) -> Self {
        match block {
            Block::Plain(_) | Block::Para(_) => Self::Body,
            Block::Header(b) => Self::Heading { level: b.0 },
            Block::CodeBlock(_) => Self::Code,
            Block::BlockQuote(_) => Self::Quote,
            Block::LineBlock(_) => Self::LineBlock,
            Block::RawBlock(_) => Self::Raw,
            Block::HorizontalRule => Self::Rule,
            Block::BulletList(_) => Self::BulletList,
            Block::OrderedList(_) => Self::OrderedList,
            Block::DefinitionList(_) => Self::DefinitionList,
            Block::Table(_) => Self::Table,
            Block::Figure(_) => Self::Figure,
            Block::Div(_) => Self::Div,
        }
    }
}

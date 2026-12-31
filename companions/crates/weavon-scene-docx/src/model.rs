//! The document that the writer reads, and the choice of the writer.
//!
//! [`SceneDoc`] has the logical layout of a document: styles, sections, lists and
//! blocks. It has no measured boxes of a source page. Those are in
//! [`SceneFitTable`].

mod drawing;
mod fit;
mod list;
mod omml;
mod props;
mod section;
mod sheet;
mod style;
mod table;
mod theme;

pub use drawing::{
    Anchor, AnchorBase, AnchorPlace, AnchorPosition, ImageFormat, Media, MediaIx, Picture,
    Placement, Wrap,
};
pub use fit::{BlockFit, BlockIx, CoordOrigin, FitLoss, PageBox, SceneFitTable};
pub use list::{LevelDef, List, ListDef, ListIx, ListRef, NumberFormat, Suffix};
pub use omml::Omml;
pub use props::{
    Align, Baseline, Border, Highlight, LineSpacing, LineStyle, Outline, ParaBorders, ParaProps,
    RunProps, Space, Strike, TabKind, TabLeader, TabStop, Underline, UnderlineKind,
};
pub use section::{
    Column, ColumnLayout, Columns, DocSettings, GridKind, HeaderSet, LayoutRules, LineGrid,
    Margins, PageNumbers, PageSize, Section, SectionProps, SectionStart,
};
pub use sheet::FontPlan;
pub use style::{
    Defaults, FontFace, PartLook, Role, Style, StyleId, StyleKind, StyleSheet, TablePart,
    TableStyle,
};
pub use table::{
    Cell, CellProps, Grid, Insets, MAX_COLUMNS, Row, RowHeight, Table, TableBorders, TableProps,
    VerticalAlign,
};
pub use theme::ThemePart;

pub(crate) use props::majority;
pub(crate) use section::{MAX_TEXT_COLUMNS, is_block_align};
pub(crate) use sheet::{font_face, is_built_in, role_names};
pub(crate) use table::Fill;

use crate::units::ParaId;

/// Whether the output must equal the output of Pandoc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WriteMode {
    /// The native mode, which can use a scene.
    NativeScene,
    /// The mode in which each byte equals the output of Pandoc.
    CompatPandoc,
}

/// The writer of a DOCX file.
#[derive(Debug, Clone, Copy)]
pub enum Route<'a> {
    /// The writer that gives the bytes of Pandoc. It gets no scene.
    Compat,
    /// A copy of the source file, because the document has no change.
    Replay,
    /// The writer of this crate.
    Scene(SceneJob<'a>),
    /// The native writer that has no scene.
    Flow,
}

/// A scene that the native mode can write. Only [`route`] makes one, so no code
/// can write a scene in the mode for Pandoc.
///
/// ```compile_fail
/// use weavon_scene_docx::{SceneDoc, SceneJob};
///
/// let scene = SceneDoc::default();
/// let job = SceneJob { scene: &scene };
/// ```
#[derive(Debug, Clone, Copy)]
pub struct SceneJob<'a> {
    pub(crate) scene: &'a SceneDoc,
}

/// Selects the writer of a DOCX file.
///
/// `requested` is the scene that `decompile` or `--like` made. It is `None` for a
/// plain conversion, also when the reader kept a scene of its source.
/// `source_unchanged` says that the input is a DOCX file with no change.
///
/// ```
/// use weavon_scene_docx::{Route, SceneDoc, WriteMode, route};
///
/// let scene = SceneDoc::default();
/// let route = |mode| route(mode, Some(&scene), true);
/// assert!(matches!(route(WriteMode::CompatPandoc), Route::Compat));
/// assert!(matches!(route(WriteMode::NativeScene), Route::Scene(_)));
/// ```
pub fn route(mode: WriteMode, requested: Option<&SceneDoc>, source_unchanged: bool) -> Route<'_> {
    match (mode, requested) {
        (WriteMode::CompatPandoc, _) => Route::Compat,
        (WriteMode::NativeScene, Some(scene)) => Route::Scene(SceneJob { scene }),
        (WriteMode::NativeScene, None) if source_unchanged => Route::Replay,
        (WriteMode::NativeScene, None) => Route::Flow,
    }
}

/// A document with its logical layout.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneDoc {
    /// The styles, and the style of each role.
    pub styles: StyleSheet,
    /// The fonts with their alternatives. A font that is not here needs no entry.
    pub fonts: Vec<FontFace>,
    /// The settings.
    pub settings: DocSettings,
    /// The definitions of the lists.
    pub list_defs: Vec<ListDef>,
    /// The lists.
    pub lists: Vec<List>,
    /// The sections, in order. A document with none has one empty section.
    pub sections: Vec<Section>,
    /// The footnotes and the endnotes.
    pub notes: Vec<Note>,
    /// The comments.
    pub comments: Vec<Comment>,
    /// The images.
    pub media: Vec<Media>,
    /// The theme, for the colours and fonts that Word offers in its menus.
    pub theme: Option<ThemePart>,
}

impl Default for SceneDoc {
    /// An empty document with the styles of [`FontPlan::default`].
    fn default() -> Self {
        Self::new(&FontPlan::default())
    }
}

impl SceneDoc {
    /// An empty document with the usual styles in the fonts of `plan`.
    pub fn new(plan: &FontPlan) -> Self {
        Self {
            styles: StyleSheet::new(plan),
            fonts: plan.faces(),
            settings: DocSettings::default(),
            list_defs: Vec::new(),
            lists: Vec::new(),
            sections: Vec::new(),
            notes: Vec::new(),
            comments: Vec::new(),
            media: Vec::new(),
            theme: None,
        }
    }

    /// Adds a list with its own definition.
    pub fn add_list(&mut self, def: ListDef) -> ListIx {
        let index = u32::try_from(self.list_defs.len()).unwrap_or(u32::MAX);
        self.list_defs.push(def);
        let list = ListIx(u32::try_from(self.lists.len()).unwrap_or(u32::MAX));
        self.lists.push(List {
            def: index,
            starts: std::collections::BTreeMap::new(),
        });
        list
    }

    /// Adds an image.
    pub fn add_media(&mut self, media: Media) -> MediaIx {
        let index = MediaIx(u32::try_from(self.media.len()).unwrap_or(u32::MAX));
        self.media.push(media);
        index
    }

    /// Whether the body has the mark of a note of a kind.
    pub(crate) fn has_mark_of(&self, kind: NoteKind) -> bool {
        let mut found = false;
        for section in &self.sections {
            for_each_inline(&section.blocks, &mut |inline| {
                if let Inline::Note(note) = inline {
                    let note = self.notes.get(*note as usize);
                    found |= note.is_some_and(|note| note.kind == kind);
                }
            });
        }
        found
    }

    /// Each list of blocks of the document: the sections, the headers, the
    /// footers, the notes and the comments.
    pub(crate) fn stories(&self) -> impl Iterator<Item = &Vec<Block>> {
        let notes = self.notes.iter().map(|note| &note.blocks);
        self.section_stories()
            .chain(notes)
            .chain(self.comments.iter().map(|comment| &comment.blocks))
    }

    pub(crate) fn section_stories(&self) -> impl Iterator<Item = &Vec<Block>> {
        self.sections.iter().flat_map(|section| {
            let headers = section.props.headers.each().into_iter();
            let all = headers.chain(section.props.footers.each());
            std::iter::once(&section.blocks).chain(all.filter_map(|(_, story)| story))
        })
    }

    pub(crate) fn stories_mut(&mut self) -> impl Iterator<Item = &mut Vec<Block>> {
        let sections = self.sections.iter_mut().flat_map(|section| {
            let headers = section.props.headers.each_mut().into_iter();
            let all = headers.chain(section.props.footers.each_mut());
            std::iter::once(&mut section.blocks).chain(all.flatten())
        });
        let notes = self.notes.iter_mut().map(|note| &mut note.blocks);
        let comments = self.comments.iter_mut().map(|comment| &mut comment.blocks);
        sections.chain(notes).chain(comments)
    }
}

/// Calls `visit` on each block, and on the blocks in the cells of a table after
/// the table itself.
pub(crate) fn for_each_block<'a>(blocks: &'a [Block], visit: &mut dyn FnMut(&'a Block)) {
    let mut stack: Vec<&Block> = blocks.iter().rev().collect();
    while let Some(block) = stack.pop() {
        visit(block);
        if let Block::Table(table) = block {
            let cells = table.rows.iter().flat_map(|row| &row.cells);
            let inner: Vec<&Block> = cells.flat_map(|cell| &cell.blocks).collect();
            stack.extend(inner.into_iter().rev());
        }
    }
}

/// Calls `visit` on each inline of the blocks, also in tables and in links.
pub(crate) fn for_each_inline<'a>(blocks: &'a [Block], visit: &mut dyn FnMut(&'a Inline)) {
    for_each_block(blocks, &mut |block| {
        if let Block::Paragraph(paragraph) = block {
            for_each_inline_of(paragraph, visit);
        }
    });
}

/// Calls `visit` on each inline of a paragraph, also in links.
pub(crate) fn for_each_inline_of<'a>(paragraph: &'a Paragraph, visit: &mut dyn FnMut(&'a Inline)) {
    let mut stack: Vec<&Inline> = paragraph.content.iter().rev().collect();
    while let Some(inline) = stack.pop() {
        visit(inline);
        stack.extend(inline.children().iter().rev());
    }
}

/// [`for_each_block`] with blocks that `visit` can change.
pub(crate) fn for_each_block_mut(blocks: &mut [Block], visit: &mut dyn FnMut(&mut Block)) {
    let mut stack: Vec<&mut Block> = blocks.iter_mut().rev().collect();
    while let Some(block) = stack.pop() {
        visit(block);
        if let Block::Table(table) = block {
            let cells = table.rows.iter_mut().flat_map(|row| &mut row.cells);
            let inner: Vec<&mut Block> = cells.flat_map(|cell| &mut cell.blocks).collect();
            stack.extend(inner.into_iter().rev());
        }
    }
}

/// A block of a story.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// A paragraph.
    Paragraph(Paragraph),
    /// A table.
    Table(Table),
}

/// A paragraph.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Paragraph {
    /// What the paragraph is for.
    pub role: Role,
    /// A style in place of the style of the role.
    pub style: Option<StyleId>,
    /// The list and the level, for an item.
    pub list: Option<ListRef>,
    /// The direct format.
    pub props: ParaProps,
    /// The `w14:paraId`. The writer gives one to each paragraph that has none.
    pub id: Option<ParaId>,
    /// The text.
    pub content: Vec<Inline>,
}

impl Paragraph {
    /// A paragraph of a role with one run of text.
    pub fn text(role: Role, text: impl Into<String>) -> Self {
        Self {
            role,
            content: vec![Inline::text(text)],
            ..Self::default()
        }
    }
}

/// A piece of a paragraph.
#[allow(
    clippy::large_enum_variant,
    reason = "most pieces are runs, and a box for each one costs more"
)]
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    /// Text of one format.
    Run(Run),
    /// A break.
    Break(BreakKind),
    /// A field, for example the page number.
    Field(Field),
    /// A hyperlink.
    Link {
        /// Where the link goes.
        target: LinkTarget,
        /// The text of the link.
        content: Vec<Inline>,
    },
    /// A place that a link of the document can go to.
    Bookmark {
        /// The name. The writer changes a name that Word does not accept, and
        /// each link to it.
        name: String,
        /// The text of the place.
        content: Vec<Inline>,
    },
    /// A picture.
    Picture(Picture),
    /// The mark of the note at an index of [`SceneDoc::notes`].
    Note(u32),
    /// The text that a comment is about.
    Commented {
        /// The index in [`SceneDoc::comments`].
        comment: u32,
        /// The text.
        content: Vec<Inline>,
    },
    /// An equation.
    Math(Omml),
}

impl Inline {
    /// Text with no direct format.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Run(Run {
            text: text.into(),
            ..Run::default()
        })
    }

    /// Text with a direct format.
    pub fn formatted(text: impl Into<String>, props: RunProps) -> Self {
        Self::Run(Run {
            text: text.into(),
            style: None,
            props,
        })
    }

    pub(crate) fn children(&self) -> &[Self] {
        match self {
            Self::Link { content, .. }
            | Self::Bookmark { content, .. }
            | Self::Commented { content, .. } => content,
            _ => &[],
        }
    }

    fn children_mut(&mut self) -> &mut [Self] {
        match self {
            Self::Link { content, .. }
            | Self::Bookmark { content, .. }
            | Self::Commented { content, .. } => content,
            _ => &mut [],
        }
    }

    /// The text of a run, or of the result of a field.
    pub(crate) fn runs(&self) -> &[Run] {
        match self {
            Self::Run(run) => std::slice::from_ref(run),
            Self::Field(field) => &field.result,
            _ => &[],
        }
    }

    pub(crate) fn runs_mut(&mut self) -> &mut [Run] {
        match self {
            Self::Run(run) => std::slice::from_mut(run),
            Self::Field(field) => &mut field.result,
            _ => &mut [],
        }
    }
}

/// Calls `visit` on each inline, and then on the inlines in it.
pub(crate) fn for_each_inline_mut(content: &mut [Inline], visit: &mut dyn FnMut(&mut Inline)) {
    let mut stack: Vec<&mut Inline> = content.iter_mut().rev().collect();
    while let Some(inline) = stack.pop() {
        visit(inline);
        stack.extend(inline.children_mut().iter_mut().rev());
    }
}

/// Text of one format. A tab and a line feed in the text become a tab and a line
/// break of Word.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Run {
    /// The text.
    pub text: String,
    /// The character style.
    pub style: Option<StyleId>,
    /// The direct format.
    pub props: RunProps,
}

/// The kind of a break.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BreakKind {
    /// To the next line.
    Line,
    /// To the next page.
    Page,
    /// To the next text column.
    Column,
}

/// A field of Word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The instruction, for example `PAGE`.
    pub instruction: String,
    /// The text that shows until Word computes the field.
    pub result: Vec<Run>,
}

/// Where a hyperlink goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// To an address.
    Url(String),
    /// To a bookmark of the document.
    Bookmark(String),
}

/// A footnote or an endnote.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    /// Where the note is.
    pub kind: NoteKind,
    /// The text.
    pub blocks: Vec<Block>,
}

/// Where a note is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteKind {
    /// At the end of the page.
    Footnote,
    /// At the end of the document.
    Endnote,
}

/// A comment.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Comment {
    /// The person who wrote the comment.
    pub author: String,
    /// The initials of the person.
    pub initials: Option<String>,
    /// The date and time, for example `2026-12-25T10:00:00Z`. The writer leaves
    /// out a text with a different form.
    pub date: Option<String>,
    /// The text.
    pub blocks: Vec<Block>,
}

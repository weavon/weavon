//! The builder of a scene.

use std::fmt;
use std::mem::size_of;
use std::ops::Range;
use weavon_ast::slicing::SliceExt as _;

use weavon_ast::{Block, Pandoc, SortCold as _, Text};

use crate::doc::{
    Attach, Content, Family, Interner, ParaPlace, SceneDoc, SourceNode, Story, StoryKind, cell_key,
};
use crate::ids::{
    CommentId, DrawingId, FontId, ListDefId, ListId, NodeIx, NoteId, ParaFormatId, ParaId,
    RevisionId, RunFormatId, SectionId, StoryId, StyleId, TableId, next_tag,
};
use crate::page::{DocDefaults, DocSettings, Section, SectionKind};
use crate::para::{FontFace, FontSet, ParaFormat, Paragraph, RunFormat, RunKind};
use crate::style::{Comment, ListDef, ListInstance, NamedStyle, Note, Revision, Role, StyleBody};
use crate::table::{Drawing, DrawingContent, DrawingPlacement, FloatAnchor, Table};
use crate::tree::{self, MetaPath, NodeRef, PandocCell, PathIndex, Slot, TreePath, table_rows};

mod leaves;
mod section;

/// The result of [`SceneBuilder::finish`].
#[non_exhaustive]
#[derive(Debug)]
pub struct Built {
    /// The layout model of the source document.
    pub scene: SceneDoc,
    /// The source facts that the builder normalized.
    pub warnings: Vec<SceneWarning>,
    /// The faults of the calling code that `finish` found: an attach to a
    /// path that does not exist or to a node of the wrong kind. `finish`
    /// drops each such attach.
    pub faults: Vec<SceneError>,
}

/// A source fact that the builder normalized, as Word draws it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneWarning {
    /// The name, for example `scene-style-duplicate`.
    pub name: &'static str,
    /// A description of the fact, for a person.
    pub detail: Text,
}

/// A fault of the calling code. A fact of a source file is never one of
/// these.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneError {
    /// An id of a different builder.
    ForeignId,
    /// A tree path that does not exist in the document of `finish`.
    NoSuchPath {
        /// The tree path that has no node.
        path: TreePath,
    },
    /// A meta path that does not exist in the document of `finish`.
    NoSuchMeta {
        /// The meta path that has no value.
        path: MetaPath,
    },
    /// An attach of a kind that does not fit the node at its path.
    AttachKind {
        /// The tree path of the node that the attach does not fit.
        path: TreePath,
    },
    /// A run range outside its paragraph.
    RunsOutside {
        /// The paragraph.
        para: ParaId,
    },
    /// Two pieces of one paragraph that overlap.
    PiecesOverlap {
        /// The paragraph.
        para: ParaId,
    },
    /// A table cell outside the grid or over another cell, or a cell of
    /// [`SceneBuilder::attach_cell`] that does not exist.
    CellOutside {
        /// The index of the cell.
        cell: u32,
    },
    /// A group child whose group is a drawing of a different kind.
    NotAGroup {
        /// The drawing that is not a group.
        drawing: DrawingId,
    },
    /// A drawing that cannot be a shape of a slide, a master, a layout or a
    /// sheet. Such a drawing floats, its owner is the body story, no run holds
    /// it, and only one list has it, one time.
    ShapeList {
        /// The drawing.
        drawing: DrawingId,
    },
    /// A story that is not of the kind that its place needs.
    StoryKind {
        /// The story.
        story: StoryId,
    },
    /// An [`Attach::Sheet`] to a section that is not a sheet.
    NotASheet {
        /// The section.
        section: SectionId,
    },
    /// The scene reached its memory budget.
    Budget {
        /// The budget in bytes.
        max_bytes: u64,
    },
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForeignId => f.write_str("an id of a different scene builder"),
            Self::NoSuchPath { path } => write!(f, "no tree node at {:?}", path.steps()),
            Self::NoSuchMeta { path } => write!(f, "no meta value at {path:?}"),
            Self::AttachKind { path } => {
                write!(f, "the attach does not fit the node at {:?}", path.steps())
            }
            Self::RunsOutside { para } => write!(f, "runs outside paragraph {}", para.ix),
            Self::PiecesOverlap { para } => {
                write!(f, "two pieces of paragraph {} overlap", para.ix)
            }
            Self::CellOutside { cell } => write!(f, "cell {cell} is outside its table"),
            Self::NotAGroup { drawing } => write!(f, "drawing {} is not a group", drawing.ix),
            Self::ShapeList { drawing } => {
                write!(f, "drawing {} cannot be in this list of shapes", drawing.ix)
            }
            Self::StoryKind { story } => write!(f, "story {} is of a different kind", story.ix),
            Self::NotASheet { section } => write!(f, "section {} is not a sheet", section.ix),
            Self::Budget { max_bytes } => write!(f, "the scene is above {max_bytes} bytes"),
        }
    }
}

impl std::error::Error for SceneError {}

/// A [`SceneError`] in one word, for the checks that each object runs.
struct Fault(Box<SceneError>);

impl From<SceneError> for Fault {
    fn from(error: SceneError) -> Self {
        Self(Box::new(error))
    }
}

impl From<Fault> for SceneError {
    fn from(fault: Fault) -> Self {
        *fault.0
    }
}

/// Builds a [`SceneDoc`]. Each method that adds an object returns its id.
/// The builder charges each object to a budget of bytes.
pub struct SceneBuilder {
    doc: SceneDoc,
    used: u64,
    max: u64,
    warnings: Vec<SceneWarning>,
    run_index: Interner,
    para_index: Interner,
    font_index: Interner,
    attaches: Vec<(TreePath, Attach)>,
    meta_attaches: Vec<(MetaPath, Attach)>,
    cell_attaches: Vec<(TreePath, PandocCell, u32)>,
    /// The attached runs of each paragraph.
    claimed: Vec<Vec<Range<u32>>>,
    box_prev: Vec<Option<DrawingId>>,
    /// Whether a list of shapes has each drawing.
    listed: Vec<bool>,
    section_start: u32,
}

impl SceneBuilder {
    /// A builder with a budget of `max_bytes`. The defaults are the Word
    /// built-in formats until [`SceneBuilder::defaults`] sets others.
    pub fn new(family: Family, settings: DocSettings, max_bytes: u64) -> Self {
        let tag = next_tag();
        let body = StoryId { tag, ix: 0 };
        let defaults = DocDefaults::new(ParaFormatId { tag, ix: 0 }, RunFormatId { tag, ix: 0 });
        let doc = SceneDoc {
            tag,
            family,
            settings,
            defaults,
            sections: Vec::new(),
            section_ranges: Vec::new(),
            stories: vec![Story {
                kind: StoryKind::Body,
                items: Vec::new(),
            }],
            body,
            paras: Vec::new(),
            para_places: Vec::new(),
            tables: Vec::new(),
            table_places: Vec::new(),
            cell_stories: Vec::new(),
            drawings: Vec::new(),
            drawing_owner: Vec::new(),
            drawing_story: Vec::new(),
            drawing_anchor: Vec::new(),
            next_box: Vec::new(),
            group_children: Vec::new(),
            themes: Vec::new(),
            slide_masters: Vec::new(),
            slide_layouts: Vec::new(),
            sheet_styles: Vec::new(),
            notes: Vec::new(),
            note_stories: Vec::new(),
            comments: Vec::new(),
            comment_parents: Vec::new(),
            comment_stories: Vec::new(),
            revisions: Vec::new(),
            styles: Vec::new(),
            style_ids: Interner::default(),
            style_names: Interner::default(),
            role_styles: Vec::new(),
            lists: Vec::new(),
            list_defs: Vec::new(),
            fonts: Vec::new(),
            run_formats: vec![RunFormat::default()],
            para_formats: vec![ParaFormat::default()],
            mirror: Vec::new(),
            leaves: Vec::new(),
            cells: Vec::new(),
            meta_roots: Vec::new(),
            table_rows: Vec::new(),
        };
        Self {
            doc,
            used: 0,
            max: max_bytes,
            warnings: Vec::new(),
            run_index: Interner::of_one(&RunFormat::default()),
            para_index: Interner::of_one(&ParaFormat::default()),
            font_index: Interner::default(),
            attaches: Vec::new(),
            meta_attaches: Vec::new(),
            cell_attaches: Vec::new(),
            claimed: Vec::new(),
            box_prev: Vec::new(),
            listed: Vec::new(),
            section_start: 0,
        }
    }

    fn tag(&self) -> u32 {
        self.doc.tag
    }

    /// The body story.
    pub fn body(&self) -> StoryId {
        self.doc.body
    }

    /// The defaults so far.
    pub fn current_defaults(&self) -> DocDefaults {
        self.doc.defaults
    }

    #[cfg(test)]
    pub(crate) fn text_box_story(&self, id: DrawingId) -> StoryId {
        self.doc.drawing_story[id.index()].unwrap_or(self.doc.body)
    }

    fn charge(&mut self, bytes: usize) -> Result<(), Fault> {
        let used = self.used.saturating_add(bytes as u64);
        if used > self.max {
            return Err(SceneError::Budget {
                max_bytes: self.max,
            }
            .into());
        }
        self.used = used;
        Ok(())
    }

    fn warn(&mut self, name: &'static str, detail: impl Into<Text>) {
        self.warnings.push(SceneWarning {
            name,
            detail: detail.into(),
        });
    }

    fn check(&self, tag: u32, ix: u32, len: usize) -> Result<(), Fault> {
        if tag == self.tag() && (ix as usize) < len {
            Ok(())
        } else {
            Err(SceneError::ForeignId.into())
        }
    }

    fn check_story(&self, id: StoryId) -> Result<(), Fault> {
        self.check(id.tag, id.ix, self.doc.stories.len())
    }

    fn check_run_format(&self, id: RunFormatId) -> Result<(), Fault> {
        self.check(id.tag, id.ix, self.doc.run_formats.len())
    }

    fn check_para_format(&self, id: ParaFormatId) -> Result<(), Fault> {
        self.check(id.tag, id.ix, self.doc.para_formats.len())
    }

    fn check_style(&self, id: StyleId) -> Result<(), Fault> {
        self.check(id.tag, id.ix, self.doc.styles.len())
    }

    fn check_list(&self, id: ListId) -> Result<(), Fault> {
        self.check(id.tag, id.ix, self.doc.lists.len())
    }

    fn check_revision(&self, id: Option<RevisionId>) -> Result<(), Fault> {
        match id {
            Some(id) => self.check(id.tag, id.ix, self.doc.revisions.len()),
            None => Ok(()),
        }
    }

    fn check_drawing(&self, id: DrawingId) -> Result<(), Fault> {
        self.check(id.tag, id.ix, self.doc.drawings.len())
    }

    fn check_table(&self, id: TableId) -> Result<(), Fault> {
        self.check(id.tag, id.ix, self.doc.tables.len())
    }

    fn check_para(&self, id: ParaId) -> Result<(), Fault> {
        self.check(id.tag, id.ix, self.doc.paras.len())
    }

    fn check_fonts(&self, format: &RunFormat) -> Result<(), Fault> {
        self.check_font_set(&format.fonts)?;
        if let Some(style) = format.style {
            self.check_style(style)?;
        }
        Ok(())
    }

    fn check_font_set(&self, fonts: &FontSet) -> Result<(), Fault> {
        for font in [fonts.ascii, fonts.h_ansi, fonts.east_asia, fonts.cs]
            .into_iter()
            .flatten()
        {
            self.check(font.tag, font.ix, self.doc.fonts.len())?;
        }
        Ok(())
    }

    fn new_story(&mut self, kind: StoryKind) -> Result<StoryId, Fault> {
        self.charge(size_of::<Story>())?;
        let id = StoryId {
            tag: self.tag(),
            ix: self.doc.stories.len() as u32,
        };
        self.doc.stories.push(Story {
            kind,
            items: Vec::new(),
        });
        Ok(id)
    }

    /// Sets the format of a paragraph and of a run that has no style
    /// (`w:docDefaults`).
    pub fn defaults(
        &mut self,
        para: ParaFormat,
        run: RunFormat,
    ) -> Result<DocDefaults, SceneError> {
        let para = self.para_format(para)?;
        let run = self.run_format(run)?;
        self.doc.defaults = DocDefaults::new(para, run);
        Ok(self.doc.defaults)
    }

    /// Adds a font face, or returns the face with the same name.
    pub fn font(&mut self, face: FontFace) -> Result<FontId, SceneError> {
        let tag = self.tag();
        let same = |ix: usize| self.doc.fonts.at(ix).name == face.name;
        let slot = match self.font_index.find(&face.name, &same) {
            Ok(ix) => return Ok(FontId { tag, ix }),
            Err(slot) => slot,
        };
        self.charge(size_of::<FontFace>() + face.name.len())?;
        let ix = self.doc.fonts.len() as u32;
        self.font_index.insert(slot, ix);
        self.doc.fonts.push(face);
        Ok(FontId { tag, ix })
    }

    /// Adds a run format, or returns the equal format.
    pub fn run_format(&mut self, format: RunFormat) -> Result<RunFormatId, SceneError> {
        let tag = self.tag();
        let same = |ix: usize| *self.doc.run_formats.at(ix) == format;
        let slot = match self.run_index.find(&format, &same) {
            Ok(ix) => return Ok(RunFormatId { tag, ix }),
            Err(slot) => slot,
        };
        self.check_fonts(&format)?;
        self.charge(2 * size_of::<RunFormat>())?;
        let ix = self.doc.run_formats.len() as u32;
        self.run_index.insert(slot, ix);
        self.doc.run_formats.push(format);
        Ok(RunFormatId { tag, ix })
    }

    /// Adds a paragraph format, or returns the equal format.
    pub fn para_format(&mut self, format: ParaFormat) -> Result<ParaFormatId, SceneError> {
        let tag = self.tag();
        let same = |ix: usize| *self.doc.para_formats.at(ix) == format;
        let slot = match self.para_index.find(&format, &same) {
            Ok(ix) => return Ok(ParaFormatId { tag, ix }),
            Err(slot) => slot,
        };
        let tabs = std::mem::size_of_val(format.tabs.get());
        self.charge(2 * (size_of::<ParaFormat>() + tabs))?;
        let ix = self.doc.para_formats.len() as u32;
        self.para_index.insert(slot, ix);
        self.doc.para_formats.push(format);
        Ok(ParaFormatId { tag, ix })
    }

    /// Adds a style. A second style with the same `w:styleId` is a source
    /// fact: the first one stays, and the warning is
    /// `scene-style-duplicate`.
    pub fn style(&mut self, style: NamedStyle) -> Result<StyleId, SceneError> {
        let tag = self.tag();
        let same = |ix: usize| self.doc.styles.at(ix).id == style.id;
        let slot = match self.doc.style_ids.find(&style.id, &same) {
            Ok(ix) => {
                self.warn("scene-style-duplicate", style.id);
                return Ok(StyleId { tag, ix });
            }
            Err(slot) => slot,
        };
        match &style.body {
            StyleBody::Paragraph { para, run, list } => {
                self.check_para_format(*para)?;
                self.check_run_format(*run)?;
                if let Some(list) = list {
                    self.check_list(list.list)?;
                }
            }
            StyleBody::Character { run } => self.check_run_format(*run)?,
            StyleBody::Table { para, run, .. } => {
                self.check_para_format(*para)?;
                self.check_run_format(*run)?;
            }
            StyleBody::Numbering { list } => {
                self.check(list.tag, list.ix, self.doc.list_defs.len())?
            }
        }
        self.charge(size_of::<NamedStyle>() + 2 * (style.id.len() + style.name.len()))?;
        let ix = self.doc.styles.len() as u32;
        self.doc.style_ids.insert(slot, ix);
        let same = |ix: usize| self.doc.styles.at(ix).name == style.name;
        if let Err(slot) = self.doc.style_names.find(&style.name, &same) {
            self.doc.style_names.insert(slot, ix);
        }
        self.doc.styles.push(style);
        Ok(StyleId { tag, ix })
    }

    /// Sets the style of the source document for a role, for example the
    /// style `Heading1` for `Role::Heading { level: 1 }`.
    pub fn role_style(&mut self, role: Role, style: StyleId) -> Result<(), SceneError> {
        self.check_style(style)?;
        self.charge(size_of::<(Role, StyleId)>())?;
        let known = self
            .doc
            .role_styles
            .iter_mut()
            .find(|entry| entry.0 == role);
        match known {
            Some(entry) => entry.1 = style,
            None => self.doc.role_styles.push((role, style)),
        }
        Ok(())
    }

    /// Adds a list definition.
    pub fn list_def(&mut self, def: ListDef) -> Result<ListDefId, SceneError> {
        for level in &def.levels {
            self.check_run_format(level.format)?;
            self.check_para_format(level.para)?;
        }
        let text: usize = def.levels.iter().map(|l| l.pattern.len()).sum();
        self.charge(size_of::<ListDef>() + text)?;
        let id = ListDefId {
            tag: self.tag(),
            ix: self.doc.list_defs.len() as u32,
        };
        self.doc.list_defs.push(def);
        Ok(id)
    }

    /// Adds a list instance.
    pub fn list(&mut self, instance: ListInstance) -> Result<ListId, SceneError> {
        self.check(instance.def.tag, instance.def.ix, self.doc.list_defs.len())?;
        self.charge(size_of::<ListInstance>())?;
        let id = ListId {
            tag: self.tag(),
            ix: self.doc.lists.len() as u32,
        };
        self.doc.lists.push(instance);
        Ok(id)
    }

    /// Adds a tracked change.
    pub fn revision(&mut self, revision: Revision) -> Result<RevisionId, SceneError> {
        self.charge(size_of::<Revision>() + revision.author.len())?;
        let id = RevisionId {
            tag: self.tag(),
            ix: self.doc.revisions.len() as u32,
        };
        self.doc.revisions.push(revision);
        Ok(id)
    }

    /// Adds a comment and its story. `parent` is a comment that exists
    /// already, so a reply cycle cannot be built.
    pub fn comment(
        &mut self,
        comment: Comment,
        parent: Option<CommentId>,
    ) -> Result<(CommentId, StoryId), SceneError> {
        if let Some(parent) = parent {
            self.check(parent.tag, parent.ix, self.doc.comments.len())?;
        }
        self.charge(size_of::<Comment>() + comment.author.len())?;
        let id = CommentId {
            tag: self.tag(),
            ix: self.doc.comments.len() as u32,
        };
        let story = self.new_story(StoryKind::Comment { comment: id })?;
        self.doc.comments.push(comment);
        self.doc.comment_parents.push(parent);
        self.doc.comment_stories.push(story);
        Ok((id, story))
    }

    /// Adds a note and its story.
    pub fn note(&mut self, note: Note) -> Result<(NoteId, StoryId), SceneError> {
        self.charge(size_of::<Note>())?;
        let id = NoteId {
            tag: self.tag(),
            ix: self.doc.notes.len() as u32,
        };
        let story = self.new_story(StoryKind::Note { note: id })?;
        self.doc.notes.push(note);
        self.doc.note_stories.push(story);
        Ok((id, story))
    }

    /// Adds a header story.
    pub fn header(&mut self) -> Result<StoryId, SceneError> {
        Ok(self.new_story(StoryKind::Header)?)
    }

    /// Adds a footer story.
    pub fn footer(&mut self) -> Result<StoryId, SceneError> {
        Ok(self.new_story(StoryKind::Footer)?)
    }

    /// Adds a drawing whose run or anchor is in `story`. A text box gets its
    /// own content story.
    pub fn drawing(
        &mut self,
        story: StoryId,
        drawing: Drawing,
    ) -> Result<(DrawingId, Option<StoryId>), SceneError> {
        self.check_story(story)?;
        let group = match &drawing.placement {
            DrawingPlacement::InGroup { group, .. } => {
                self.check_drawing(*group)?;
                if self.doc.drawings.at(group.index()).content != DrawingContent::Group {
                    return Err(SceneError::NotAGroup { drawing: *group });
                }
                Some(*group)
            }
            DrawingPlacement::Floating { floating } => {
                if let FloatAnchor::Section { section } = floating.anchor {
                    self.check(section.tag, section.ix, self.doc.sections.len())?;
                }
                None
            }
            DrawingPlacement::Inline => None,
        };
        self.charge(size_of::<Drawing>() + drawing.heap_bytes())?;
        let id = DrawingId {
            tag: self.tag(),
            ix: self.doc.drawings.len() as u32,
        };
        let content = match drawing.content {
            DrawingContent::TextBox { .. } => {
                Some(self.new_story(StoryKind::TextBox { drawing: id })?)
            }
            _ => None,
        };
        self.doc.drawings.push(drawing);
        self.doc.drawing_owner.push(story);
        self.doc.drawing_story.push(content);
        self.doc.drawing_anchor.push(None);
        self.doc.next_box.push(None);
        self.doc.group_children.push(Vec::new());
        if let Some(group) = group {
            self.doc.group_children.at_mut(group.index()).push(id);
        }
        self.box_prev.push(None);
        self.listed.push(false);
        Ok((id, content))
    }

    /// Sets the next box of a text box chain, after both boxes exist. A link
    /// that makes a cycle or a second predecessor, or that joins a drawing
    /// that is not a text box, is a source fact: the link is dropped, and
    /// the warning is `scene-text-box-link`.
    pub fn link_text_boxes(&mut self, from: DrawingId, to: DrawingId) -> Result<(), SceneError> {
        self.check_drawing(from)?;
        self.check_drawing(to)?;
        let is_box = |id: DrawingId| self.doc.drawing_story[id.index()].is_some();
        if !is_box(from) || !is_box(to) || from == to {
            self.warn("scene-text-box-link", "not two text boxes");
            return Ok(());
        }
        if self.box_prev[to.index()].is_some() || self.doc.next_box[from.index()].is_some() {
            self.warn("scene-text-box-link", "a second link");
            return Ok(());
        }
        let mut at = Some(to);
        let mut steps = 0;
        while let Some(next) = at {
            if next == from || steps > self.doc.drawings.len() {
                self.warn("scene-text-box-link", "a cycle");
                return Ok(());
            }
            at = self.doc.next_box[next.index()];
            steps += 1;
        }
        self.doc.next_box[from.index()] = Some(to);
        self.box_prev[to.index()] = Some(from);
        Ok(())
    }

    fn check_runs(&self, para: &Paragraph) -> Result<(), Fault> {
        for run in &para.runs {
            self.check_run_format(run.format)?;
            self.check_revision(run.revision)?;
            match &run.kind {
                RunKind::NoteRef { note } => self.check(note.tag, note.ix, self.doc.notes.len())?,
                RunKind::Drawing { drawing } => {
                    self.check_drawing(*drawing)?;
                    if self.listed.copy_at(drawing.index()) {
                        return Err(SceneError::ShapeList { drawing: *drawing }.into());
                    }
                }
                RunKind::CommentStart { comment }
                | RunKind::CommentEnd { comment }
                | RunKind::CommentRef { comment } => {
                    self.check(comment.tag, comment.ix, self.doc.comments.len())?
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Adds a paragraph at the end of `story`.
    pub fn para(&mut self, story: StoryId, para: Paragraph) -> Result<ParaId, SceneError> {
        self.check_story(story)?;
        if let Some(style) = para.style {
            self.check_style(style)?;
        }
        self.check_para_format(para.format)?;
        self.check_run_format(para.mark)?;
        if let Some(list) = &para.list {
            self.check_list(list.list.list)?;
        }
        self.check_revision(para.revision)?;
        self.check_runs(&para)?;
        let text: usize = para
            .runs
            .iter()
            .map(|run| match &run.kind {
                RunKind::Text { text } => text.len(),
                RunKind::Math { omml, .. } => omml.len(),
                RunKind::FieldBegin { instruction, .. } => instruction.len(),
                _ => 0,
            })
            .sum();
        let bytes = size_of::<Paragraph>()
            + size_of::<ParaPlace>()
            + size_of::<Content>()
            + para.runs.len() * size_of::<crate::para::Run>()
            + text;
        self.charge(bytes)?;
        let id = ParaId {
            tag: self.tag(),
            ix: self.doc.paras.len() as u32,
        };
        for run in &para.runs {
            if let RunKind::Drawing { drawing } = run.kind {
                let anchor = self.doc.drawing_anchor.at_mut(drawing.index());
                anchor.get_or_insert(id);
            }
        }
        let items = &mut self.doc.stories[story.index()].items;
        let index = items.len() as u32;
        items.push(Content::Para { para: id });
        self.doc.paras.push(para);
        self.claimed.push(Vec::new());
        self.doc.para_places.push(ParaPlace {
            story,
            index,
            section: None,
        });
        Ok(id)
    }

    /// Adds a table at the end of `story`, with one story for each cell.
    pub fn table(
        &mut self,
        story: StoryId,
        table: Table,
    ) -> Result<(TableId, Vec<StoryId>), SceneError> {
        self.check_story(story)?;
        let bytes = size_of::<Table>()
            + std::mem::size_of_val(table.grid())
            + std::mem::size_of_val(table.rows())
            + std::mem::size_of_val(table.cells());
        self.charge(bytes)?;
        let id = TableId {
            tag: self.tag(),
            ix: self.doc.tables.len() as u32,
        };
        let mut cells = Vec::with_capacity(table.cells().len());
        for cell in 0..table.cells().len() as u32 {
            cells.push(self.new_story(StoryKind::Cell { table: id, cell })?);
        }
        let items = &mut self.doc.stories[story.index()].items;
        let index = items.len() as u32;
        items.push(Content::Table { table: id });
        self.doc.tables.push(table);
        self.doc.table_places.push((story, index));
        self.doc.cell_stories.push(cells.clone());
        Ok((id, cells))
    }

    fn check_attach(&mut self, attach: &Attach) -> Result<(), Fault> {
        match attach {
            Attach::Paras { pieces } => {
                for piece in pieces.get() {
                    self.check_para(piece.para)?;
                    let runs = self.doc.paras.at(piece.para.index()).runs.len() as u32;
                    if piece.runs.start > piece.runs.end || piece.runs.end > runs {
                        return Err(SceneError::RunsOutside { para: piece.para }.into());
                    }
                    let claimed = self.claimed.at_mut(piece.para.index());
                    let overlaps = claimed.iter().any(|r| {
                        r.start < piece.runs.end && piece.runs.start < r.end || r == &piece.runs
                    });
                    if overlaps {
                        return Err(SceneError::PiecesOverlap { para: piece.para }.into());
                    }
                    claimed.push(piece.runs.clone());
                }
                let bytes = std::mem::size_of_val(pieces.get());
                self.charge(size_of::<(TreePath, Attach)>() + bytes)
            }
            Attach::Table { table } => {
                self.check_table(*table)?;
                self.charge(size_of::<(TreePath, Attach)>())
            }
            Attach::Drawing { drawing } => {
                self.check_drawing(*drawing)?;
                self.charge(size_of::<(TreePath, Attach)>())
            }
            Attach::Sheet { section } => {
                self.check(section.tag, section.ix, self.doc.sections.len())?;
                if self.doc.sheet(*section).is_none() {
                    return Err(SceneError::NotASheet { section: *section }.into());
                }
                self.charge(size_of::<(TreePath, Attach)>())
            }
        }
    }

    /// Joins the node at `path` of the reader document to its source.
    pub fn attach(&mut self, path: TreePath, attach: Attach) -> Result<(), SceneError> {
        self.check_attach(&attach)?;
        self.attaches.push((path, attach));
        Ok(())
    }

    /// Joins a cell of the table at `table` to its source cell. `source_cell` is
    /// an index in [`Table::cells`], or in
    /// [`SheetGrid::cells`](crate::SheetGrid::cells) for an
    /// [`Attach::Sheet`]. A Pandoc cell with no call is a cell that Pandoc
    /// made.
    pub fn attach_cell(
        &mut self,
        table: TreePath,
        cell: PandocCell,
        source_cell: u32,
    ) -> Result<(), SceneError> {
        self.charge(size_of::<(TreePath, PandocCell, u32)>())?;
        self.cell_attaches.push((table, cell, source_cell));
        Ok(())
    }

    /// Joins the meta value at `path` to its source paragraphs.
    pub fn attach_meta(&mut self, path: MetaPath, attach: Attach) -> Result<(), SceneError> {
        self.check_attach(&attach)?;
        self.meta_attaches.push((path, attach));
        Ok(())
    }

    /// Ends the scene. `doc` is the reader document. `finish` never fails:
    /// an attach that the checks refuse is dropped and listed in
    /// [`Built::faults`].
    pub fn finish(mut self, doc: &Pandoc) -> Built {
        if self.doc.sections.is_empty() {
            let section = Section::new(SectionKind::Word {
                section: Box::default(),
            });
            let _ = self.end_section(section);
        }
        let body_len = self.doc.stories.at(0).items.len() as u32;
        if let Some(last) = self.doc.section_ranges.last_mut() {
            last.end = body_len;
        }
        self.place_sections();
        let mut faults = Vec::new();
        let nodes = tree::nodes(doc);
        let mirror_bytes = nodes.len() * (size_of::<SourceNode>() + size_of::<(u32, Slot, u32)>());
        if self.charge(mirror_bytes).is_err() {
            self.warn("scene-budget", "the key mirror is above the budget");
            return self.built(faults);
        }
        let index = PathIndex::new(&nodes);
        let mut attach: Vec<Option<Attach>> = vec![None; nodes.len()];
        for (path, value) in std::mem::take(&mut self.attaches) {
            match index.resolve(&path) {
                None => faults.push(SceneError::NoSuchPath { path }),
                Some(at) if !fits(nodes.at(at as usize), &value) => {
                    faults.push(SceneError::AttachKind { path })
                }
                Some(at) => *attach.at_mut(at as usize) = Some(value),
            }
        }
        for (path, value) in std::mem::take(&mut self.meta_attaches) {
            match index.resolve_meta(doc, &path) {
                Some(at) if fits(&nodes[at as usize], &value) => attach[at as usize] = Some(value),
                _ => faults.push(SceneError::NoSuchMeta { path }),
            }
        }
        let mirror: Vec<SourceNode> = nodes
            .iter()
            .zip(attach)
            .map(|(node, attach)| SourceNode {
                key: node.key,
                role: node.role,
                kind: node.kind(),
                parent: node.parent.map(NodeIx),
                slot: node.slot,
                index: node.index,
                end: NodeIx(node.end),
                attach,
                custom_style: node
                    .custom_style
                    .and_then(|name| self.doc.style_named(name)),
                transparent: node.is_transparent(),
            })
            .collect();
        self.doc.mirror = mirror;
        for (path, cell, source_cell) in std::mem::take(&mut self.cell_attaches) {
            match self.resolve_cell(&nodes, &index, &path, cell, source_cell) {
                Ok(at) => self.doc.cells.push((NodeIx(at), cell, source_cell)),
                Err(fault) => faults.push(fault),
            }
        }
        let cells = &mut self.doc.cells;
        cells.sort_cold_by_key(|&(node, cell, _)| cell_key(node, cell));
        for (i, node) in nodes.iter().enumerate() {
            if let NodeRef::Block(Block::Table(table)) = node.node {
                let rows = tree::table_shape(table);
                if self.charge(size_of_val(rows.as_slice())).is_err() {
                    self.warn("scene-budget", "the table shapes are above the budget");
                    return self.built(faults);
                }
                self.doc.table_rows.push((NodeIx(i as u32), rows));
            }
            if node.parent.is_none()
                && let Slot::Meta { key } = node.slot
                && let Some(name) = doc.meta.0.keys().nth(key as usize)
            {
                self.doc.meta_roots.push((name.clone(), NodeIx(i as u32)));
            }
        }
        if self.leaf_sources(&nodes).is_err() {
            self.warn("scene-budget", "the leaf tokens are above the budget");
            self.doc.leaves.clear();
            for node in &mut self.doc.mirror {
                node.attach = None;
            }
            self.doc.cells.clear();
        }
        self.built(faults)
    }

    fn built(self, faults: Vec<SceneError>) -> Built {
        Built {
            scene: self.doc,
            warnings: self.warnings,
            faults,
        }
    }

    fn resolve_cell(
        &self,
        nodes: &[tree::TreeNode<'_>],
        index: &PathIndex<'_>,
        path: &TreePath,
        cell: PandocCell,
        source_cell: u32,
    ) -> Result<u32, SceneError> {
        let at = index
            .resolve(path)
            .ok_or_else(|| SceneError::NoSuchPath { path: path.clone() })?;
        let NodeRef::Block(Block::Table(tree_table)) = nodes.at(at as usize).node else {
            return Err(SceneError::AttachKind { path: path.clone() });
        };
        let cells = match &self.doc.mirror[at as usize].attach {
            Some(Attach::Table { table }) => self.doc.tables.at(table.index()).cells().len(),
            Some(Attach::Sheet { section }) => {
                let sheet = self.doc.sheet(*section);
                sheet.map_or(0, |sheet| sheet.grid.cells().len())
            }
            _ => return Err(SceneError::AttachKind { path: path.clone() }),
        };
        let exists = table_rows(tree_table)
            .nth(cell.row as usize)
            .is_some_and(|row| (cell.col as usize) < row.cells.len());
        if !exists || source_cell as usize >= cells {
            return Err(SceneError::CellOutside { cell: source_cell });
        }
        Ok(at)
    }
}

fn fits(node: &tree::TreeNode<'_>, attach: &Attach) -> bool {
    match attach {
        Attach::Paras { .. } => node.is_leaf(),
        Attach::Table { .. } | Attach::Sheet { .. } => {
            matches!(node.node, NodeRef::Block(Block::Table(_)))
        }
        Attach::Drawing { .. } => matches!(
            node.node,
            NodeRef::Block(Block::HorizontalRule | Block::Para(_) | Block::Plain(_))
        ),
    }
}

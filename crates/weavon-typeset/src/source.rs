//! The page and paragraph formats of a Word source, for the layout.

use std::collections::HashMap;

use weavon_align::{TreeIx, link};
use weavon_ast::{Block, Pandoc, Table};
use weavon_scene::tree::{NodeRef, Slot, TreeNode};
use weavon_scene::{
    Align as SourceAlign, Attach, Border, BreakKind, ColorRef, Columns, Content, FieldKind,
    HeaderSet, Indent, LabelSuffix, Length, LineSpacing, NodeIx, ParaFormat, ParaId, Paragraph,
    PtabAlign, Run, RunKind, SceneDoc, SectionId, SectionKind, SectionStart, SignedLength, Space,
    StoryId, WordSection,
};

use weavon_core::{Context, Diagnostic};

use super::css::{ContentItem, CounterStyle, MarginBoxRule, Size};
use super::font::Rgb;
use super::hyphen::Hyphens;
use super::layout::{Align, Settings};

mod table;

pub(crate) use table::{Pad, RowRule, SourceTable};

const HALF_EMU_PER_POINT: f64 = 25_400.0;

/// The narrowest text column that a source indent leaves, in points.
const MIN_INDENTED_WIDTH: f64 = 36.0;

/// The height of a line with single spacing, as a factor of the font size,
/// for a font with no entry in [`LINE_FACTORS`]. It is the factor of Times
/// New Roman, Arial and their metric twins.
const SINGLE_LINE: f64 = 1.15;

/// The height of a line with single spacing of a Word font, as a factor of
/// the font size. Word takes the height from the font metrics, as
/// (ascent + descent + line gap) / units per em.
const LINE_FACTORS: [(&str, f64); 10] = [
    ("Calibri", 1.2207),
    ("Calibri Light", 1.2207),
    ("Carlito", 1.2207),
    ("Cambria", 1.1724),
    ("Caladea", 1.1724),
    ("Segoe UI", 1.3301),
    ("Verdana", 1.2153),
    ("Tahoma", 1.207),
    ("Georgia", 1.1362),
    ("Courier New", 1.1328),
];

fn line_factor(font: Option<&str>) -> f64 {
    LINE_FACTORS
        .iter()
        .find(|(name, _)| font.is_some_and(|font| font.eq_ignore_ascii_case(name)))
        .map_or(SINGLE_LINE, |(_, factor)| *factor)
}

/// The largest font size of Word, 1,638 points.
const MAX_SIZE: f64 = 1638.0;

/// The distance between the default tab stops of Word, 720 twips.
const WORD_TAB: f64 = 36.0;

/// The space of HTML auto spacing (`w:beforeAutospacing` and
/// `w:afterAutospacing`), 14 points.
const AUTO_SPACE: f64 = 14.0;

/// The page setup of the first section, with the sizes in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FirstSectionPage {
    /// The page width.
    pub width: f64,
    /// The page height.
    pub height: f64,
    /// The top margin.
    pub top: f64,
    /// The right margin.
    pub right: f64,
    /// The bottom margin.
    pub bottom: f64,
    /// The left margin.
    pub left: f64,
    /// The number of columns, 1 or 2.
    pub columns: usize,
    /// A header or a footer has a page number.
    pub has_page_field: bool,
}

impl FirstSectionPage {
    /// Returns `true` when the layout can use the sizes.
    pub fn fits(&self) -> bool {
        let side = |value: f64| (72.0..=14_400.0).contains(&value);
        side(self.width)
            && side(self.height)
            && self.width - self.left - self.right >= 72.0
            && self.height - self.top - self.bottom >= 72.0
    }
}

/// Gives `settings` the source layout. With `word_defaults`, text is flush
/// left with no hyphens, as the defaults of `w:jc` and `w:autoHyphenation`
/// set it, and Word has no protrusion and no font expansion.
pub fn use_source(settings: &mut Settings, source: SourceLayout, word_defaults: bool) {
    if word_defaults {
        settings.text_align = Align::Start;
        settings.hyphens = Hyphens::None;
        settings.protrusion = false;
        settings.expansion = false;
    }
    settings.source = source;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LineRule {
    Multiple(f64),
    AtLeast(f64),
    Exact(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BlockFormat {
    pub(crate) before: f64,
    pub(crate) after: f64,
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) first_line: f64,
    pub(crate) align: Align,
    pub(crate) line: LineRule,
    pub(crate) size: f64,
    /// The height of a line with single spacing, in points.
    pub(crate) single: f64,
    pub(crate) color: Option<Rgb>,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) break_after: bool,
    pub(crate) keep_next: bool,
    pub(crate) keep_lines: bool,
    pub(crate) fill: Option<Rgb>,
    /// The borders of the paragraph (`w:pBdr`), in the order of
    /// [`SourceCell::edges`].
    pub(crate) edges: [Option<Edge>; 4],
}

impl BlockFormat {
    /// The size, the line height, the start and the width of the text of
    /// the block in a column at `x` that is `w` wide.
    pub(crate) fn frame(&self, x: f64, w: f64) -> (f64, f64, f64, f64) {
        let (start, width) = indented(self.start, self.end, w);
        (self.size, self.line_height(), x + start, width)
    }

    pub(crate) fn boxed(&self) -> bool {
        self.fill.is_some() || self.edges.iter().any(Option::is_some)
    }

    pub(crate) fn line_height(&self) -> f64 {
        match self.line {
            LineRule::Multiple(lines) => self.single * lines,
            LineRule::AtLeast(height) => self.single.max(height),
            LineRule::Exact(height) => height,
        }
    }
}

/// The start and the width of the text in a column that is `w` wide, for the
/// indents `start` and `end`.
pub(crate) fn indented(start: f64, end: f64, w: f64) -> (f64, f64) {
    let start = start.min((w - MIN_INDENTED_WIDTH).max(0.0));
    (start, (w - start - end).max(MIN_INDENTED_WIDTH))
}

/// A border line of a Word table cell or paragraph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Edge {
    /// The width in points.
    pub(crate) width: f64,
    pub(crate) color: Rgb,
    /// The space between the line and the text of a paragraph, in points.
    pub(crate) space: f64,
}

fn edge(border: Option<Border>) -> Option<Edge> {
    border.map(|border| Edge {
        width: points(border.width).max(0.25),
        color: rgb(border.color).unwrap_or_default(),
        space: points(border.space),
    })
}

/// The source of a block, or of the table of a `Block::Table`.
#[derive(Debug)]
enum Source {
    Block(Box<BlockFormat>),
    Table(SourceTable),
}

#[derive(Debug)]
pub(crate) struct Label {
    pub(crate) text: String,
    pub(crate) suffix: LabelSuffix,
}

/// The Word source of a tree block and what comes before it in Word.
#[derive(Debug)]
struct Entry {
    /// The height of the empty paragraphs before the block, in points.
    /// The reader leaves them out of the tree.
    lead: f64,
    break_before: bool,
    source: Source,
    label: Option<Label>,
}

/// The formats of the source file, by the address of each block of the tree.
#[derive(Debug, Default)]
pub struct SourceLayout {
    /// The page setup. `None` when the source has none.
    pub page: Option<FirstSectionPage>,
    /// The distance between the default tab stops, in points.
    pub(crate) tab: f64,
    first_para: Option<BlockFormat>,
    entries: HashMap<usize, Entry>,
    /// The page margin boxes with the text of the Word header and footer.
    pub running: [Option<MarginBoxRule>; 6],
}

impl SourceLayout {
    /// The font size of the first body paragraph with text, in points.
    pub fn body_size(&self) -> Option<f64> {
        self.first_para.map(|format| format.size)
    }

    /// The height of a line with single spacing of the body text, as a
    /// multiple of the font size.
    pub fn body_line_height(&self) -> f64 {
        self.first_para
            .map_or(SINGLE_LINE, |format| format.single / format.size)
    }

    /// Reads the scene of `context`. The result is empty without a scene or
    /// when `native` is `false`.
    pub fn for_context(context: &Context, doc: &Pandoc, native: bool) -> Self {
        match context.scene.as_deref() {
            Some(scene) if native => {
                Self::new(scene, doc, context.conversion_limits().max_xml_memory)
            }
            _ => Self::default(),
        }
    }

    fn new(scene: &SceneDoc, doc: &Pandoc, max_bytes: u64) -> Self {
        let linked = link(scene, doc, max_bytes);
        let mut entries = HashMap::new();
        let mut walk = StoryWalk::default();
        let mut first_para = None;
        let nodes = linked.nodes();
        let node_source = |index: usize| {
            let placed = linked.placed(TreeIx::new(u32::try_from(index).ok()?))?;
            Some((placed, placed.format.source()))
        };
        let mut ends = HashMap::new();
        for (index, node) in nodes.iter().enumerate() {
            if matches!(node.node, NodeRef::Block(_))
                && let Some((_, Some(source))) = node_source(index)
                && let Some((story, _, last)) = story_items(scene, source)
            {
                let end = ends.entry(story).or_insert(0);
                *end = last.max(*end);
            }
        }
        for (index, node) in nodes.iter().enumerate() {
            let NodeRef::Block(block) = node.node else {
                continue;
            };
            let in_cell = in_cell(nodes, node);
            if !in_cell && !in_flow(nodes, node) {
                continue;
            }
            let Some((placed, source)) = node_source(index) else {
                continue;
            };
            let (mut lead, mut break_before) = source
                .and_then(|source| story_items(scene, source))
                .map_or((0.0, false), |items| walk.gap(scene, items));
            if walk.enter(scene, placed.at.sections.first) {
                (lead, break_before) = (0.0, true);
            }
            let mut label = None;
            let source = match (block, source) {
                (Block::Table(tree), Some(source)) => {
                    SourceTable::new(scene, source, tree, &ends).map(Source::Table)
                }
                (_, source) => source
                    .and_then(|source| scene.node(source).attach.as_ref())
                    .and_then(|attach| scene.attach_paras(attach).next())
                    .map(|para| {
                        label = list_label(scene, scene.para(para));
                        let (format, page) = placed_format(scene, para);
                        break_before |= page;
                        if first_para.is_none()
                            && !in_cell
                            && matches!(block, Block::Para(_) | Block::Plain(_))
                        {
                            first_para = Some(format);
                        }
                        Source::Block(Box::new(format))
                    }),
            };
            if let Some(source) = source {
                let entry = Entry {
                    lead,
                    break_before,
                    source,
                    label,
                };
                entries.insert(key(block), entry);
            }
        }
        Self {
            page: page(scene),
            tab: Some(points(scene.settings().default_tab))
                .filter(|tab| *tab > 0.0)
                .unwrap_or(WORD_TAB),
            first_para,
            entries,
            running: running(scene),
        }
    }

    pub(crate) fn block(&self, block: &Block) -> Option<&BlockFormat> {
        match &self.entries.get(&key(block))?.source {
            Source::Block(format) => Some(format),
            Source::Table(_) => None,
        }
    }

    pub(crate) fn table(&self, table: &Table) -> Option<&SourceTable> {
        match &self.entries.get(&address(table))?.source {
            Source::Table(table) => Some(table),
            Source::Block(_) => None,
        }
    }

    #[inline(never)]
    pub(crate) fn label(&self, block: &Block) -> Option<&Label> {
        self.entries.get(&key(block))?.label.as_ref()
    }

    /// The height of the empty Word paragraphs before `block`, in points.
    pub(crate) fn lead(&self, block: &Block) -> f64 {
        self.entries
            .get(&key(block))
            .map_or(0.0, |entry| entry.lead)
    }

    pub(crate) fn break_before(&self, block: &Block) -> bool {
        self.entries
            .get(&key(block))
            .is_some_and(|entry| entry.break_before)
    }
}

/// The walk over the items of the scene in the order of the tree.
#[derive(Default)]
struct StoryWalk {
    /// The item of each story after the last item of the block before.
    next: HashMap<StoryId, usize>,
    section: Option<SectionId>,
}

impl StoryWalk {
    /// The lead and the page break of the paragraphs before a block that
    /// has the items from `first` to `last` of `story`.
    fn gap(
        &mut self,
        scene: &SceneDoc,
        (story, first, last): (StoryId, usize, usize),
    ) -> (f64, bool) {
        let next = self.next.entry(story).or_default();
        let items = scene.story(story).items();
        let gap = items.get(*next..first).unwrap_or_default();
        *next = (last + 1).max(*next);
        let (mut lead, mut page) = (0.0, false);
        for item in gap {
            let Content::Para { para } = item else {
                continue;
            };
            if let Some(at) = scene.para_section(*para)
                && self.enter(scene, at)
            {
                (lead, page) = (0.0, true);
            }
            match blank(scene, *para) {
                Some(Blank::Line(height)) => lead += height,
                Some(Blank::PageBreak) => (lead, page) = (0.0, true),
                None => {}
            }
        }
        (lead, page)
    }

    /// Moves the walk into the section `at`. Returns true when `at` is a
    /// new section that starts on a new page.
    fn enter(&mut self, scene: &SceneDoc, at: SectionId) -> bool {
        let before = self.section.replace(at);
        before.is_some_and(|before| before != at)
            && word_section(scene, at).is_some_and(|s| s.start != SectionStart::Continuous)
    }
}

/// What a paragraph with no text shows in Word.
enum Blank {
    /// An empty line of this height with its spacing, in points.
    Line(f64),
    PageBreak,
}

fn blank(scene: &SceneDoc, id: ParaId) -> Option<Blank> {
    let para = scene.para(id);
    let mut page = false;
    for run in &para.runs {
        match &run.kind {
            RunKind::Text { text } if !text.trim().is_empty() => return None,
            RunKind::NoteRef { .. } | RunKind::Math { .. } => return None,
            RunKind::Break {
                kind: BreakKind::Page,
            } => page = true,
            _ => {}
        }
    }
    if page {
        return Some(Blank::PageBreak);
    }
    if scene.run_format(para.mark).hidden {
        return None;
    }
    let (format, _) = placed_format(scene, id);
    Some(Blank::Line(
        format.before + format.line_height() + format.after,
    ))
}

/// The node is at the top level, or only in block quotes, divs and lists.
/// The reader makes a block quote of an indented Word paragraph.
fn in_flow(nodes: &[TreeNode<'_>], node: &TreeNode<'_>) -> bool {
    flow_root(nodes, node).parent.is_none()
}

/// The node is in a cell of a table in the flow, or only in block quotes,
/// divs and lists of the cell.
fn in_cell(nodes: &[TreeNode<'_>], node: &TreeNode<'_>) -> bool {
    let root = flow_root(nodes, node);
    let table = root.parent.and_then(|at| nodes.get(at as usize));
    matches!(root.slot, Slot::Cell { .. }) && table.is_some_and(|table| in_flow(nodes, table))
}

/// The outermost node around `node` with only block quotes, divs and lists
/// between them.
fn flow_root<'a, 't>(nodes: &'a [TreeNode<'t>], node: &'a TreeNode<'t>) -> &'a TreeNode<'t> {
    let mut root = node;
    while let Some(up) = root.parent.and_then(|at| nodes.get(at as usize))
        && matches!(
            up.node,
            NodeRef::Block(
                Block::BlockQuote(_) | Block::Div(_) | Block::BulletList(_) | Block::OrderedList(_)
            )
        )
    {
        root = up;
    }
    root
}

/// The story of the source node `source`, and its first and its last item
/// there.
fn story_items(scene: &SceneDoc, source: NodeIx) -> Option<(StoryId, usize, usize)> {
    let attach = scene.node(source).attach.as_ref()?;
    if let Attach::Table { table } = attach {
        let (story, index) = scene.table_place(*table);
        return Some((story, index as usize, index as usize));
    }
    let mut paras = scene
        .attach_paras(attach)
        .map(|para| scene.para_place(para));
    let first = paras.next()?;
    let last = paras.last().unwrap_or(first);
    (first.story == last.story).then_some((first.story, first.index as usize, last.index as usize))
}

#[inline(never)]
fn list_label(scene: &SceneDoc, para: &Paragraph) -> Option<Label> {
    let mark = para.list.as_ref()?;
    let def = scene.list_def(scene.list(mark.list.list).def);
    let level = def.levels.get(usize::from(mark.list.level.get()))?;
    Some(Label {
        text: mark.text.to_string(),
        suffix: level.suffix,
    })
}

fn key(block: &Block) -> usize {
    match block {
        Block::Table(table) => address::<Table>(table),
        _ => address(block),
    }
}

fn address<T>(value: &T) -> usize {
    std::ptr::from_ref(value) as usize
}

fn word_section(scene: &SceneDoc, id: SectionId) -> Option<&WordSection> {
    match &scene.section(id).kind {
        SectionKind::Word { section } => Some(section),
        _ => None,
    }
}

fn column_count(section: &WordSection) -> usize {
    match &section.columns.columns {
        Columns::Equal { count, .. } => usize::from(count.get()),
        Columns::Custom { columns } => columns.get().len(),
        _ => 1,
    }
}

/// Returns a `W_LAYOUT_UNSUPPORTED` warning for each Word section whose
/// number of columns is not the `columns` of the PDF.
pub fn column_losses(context: &Context, columns: usize) -> Vec<Diagnostic> {
    let Some(scene) = context.scene.as_deref() else {
        return Vec::new();
    };
    scene
        .sections()
        .iter()
        .filter_map(|section| match &section.kind {
            SectionKind::Word { section } => Some(column_count(section)),
            _ => None,
        })
        .filter(|count| *count != columns)
        .map(|count| {
            let message = if count == 1 {
                "The Word section has 1 column, and the PDF lays it out in 2.".to_owned()
            } else {
                weavon_ast::join_text!(
                    "The Word section has ",
                    count,
                    " columns, and the PDF lays it out in ",
                    columns,
                    "."
                )
            };
            Diagnostic::warning("W_LAYOUT_UNSUPPORTED", message)
        })
        .collect()
}

fn page(scene: &SceneDoc) -> Option<FirstSectionPage> {
    let section = word_section(scene, scene.first_section())?;
    let setup = &section.page;
    let size = setup.size();
    let margins = setup.margins();
    let columns = column_count(section);
    let stories = [section.headers, section.footers];
    Some(FirstSectionPage {
        width: points(size.width.get()),
        height: points(size.height.get()),
        top: signed_points(margins.top).abs(),
        right: points(margins.right),
        bottom: signed_points(margins.bottom).abs(),
        left: points(margins.left) + points(margins.gutter),
        columns: columns.clamp(1, 2),
        has_page_field: stories
            .iter()
            .any(|set| stories_have_page_field(scene, set)),
    })
}

/// The margin boxes of the default header and the default footer of the
/// first section. Each one has the text of the first paragraph with text in
/// its story.
fn running(scene: &SceneDoc) -> [Option<MarginBoxRule>; 6] {
    let mut boxes: [Option<MarginBoxRule>; 6] = Default::default();
    let Some(section) = word_section(scene, scene.first_section()) else {
        return boxes;
    };
    for (story, row) in [(section.headers.default, 0), (section.footers.default, 3)] {
        let Some(para) = story.and_then(|story| text_para(scene, story)) else {
            continue;
        };
        let format = para
            .runs
            .iter()
            .find(|run| matches!(run.kind, RunKind::Text { .. }))
            .map_or(para.mark, |run| run.format);
        let format = scene.run_format(format);
        let parts = running_parts(scene, para);
        for (slot, items) in boxes.iter_mut().skip(row).zip(parts) {
            *slot = (!items.is_empty()).then(|| MarginBoxRule {
                content: Some(Some(items)),
                font_size: Some(Size::Points(points(format.size.get()))),
                color: Some(rgb(format.color).unwrap_or_default()),
                bold: Some(format.bold),
                italic: Some(format.italic),
                ..MarginBoxRule::default()
            });
        }
    }
    boxes
}

/// The first paragraph of the story `story` with text or a page field.
fn text_para(scene: &SceneDoc, story: StoryId) -> Option<&Paragraph> {
    scene.story(story).items().iter().find_map(|item| {
        let Content::Para { para } = item else {
            return None;
        };
        let para = scene.para(*para);
        para.runs
            .iter()
            .any(|run| match &run.kind {
                RunKind::Text { text } => !text.trim().is_empty(),
                RunKind::FieldBegin { kind, .. } => counter(*kind).is_some(),
                _ => false,
            })
            .then_some(para)
    })
}

/// The text of a header or footer paragraph at the left, the centre and
/// the right of the page. The alignment of the paragraph gives the first
/// place, and each tab moves the text to the next place.
fn running_parts(scene: &SceneDoc, para: &Paragraph) -> [Vec<ContentItem>; 3] {
    let mut parts: [Vec<ContentItem>; 3] = Default::default();
    let mut slot = match align(scene.para_format(para.format)) {
        Align::Center => 1,
        Align::End => 2,
        _ => 0,
    };
    let mut counter_fields = Vec::new();
    for run in &para.runs {
        let replaced = counter_fields.contains(&true);
        match &run.kind {
            RunKind::FieldBegin { kind, .. } => {
                let item = counter(*kind);
                counter_fields.push(item.is_some());
                if let (Some(item), Some(part), false) = (item, parts.get_mut(slot), replaced) {
                    part.push(item);
                }
            }
            RunKind::FieldEnd => {
                counter_fields.pop();
            }
            _ if replaced => {}
            RunKind::Text { text } => {
                if let Some(part) = parts.get_mut(slot) {
                    part.push(ContentItem::Text(text.to_string()));
                }
            }
            RunKind::Tab => slot = (slot + 1).min(2),
            RunKind::PositionalTab { align, .. } => {
                slot = match align {
                    PtabAlign::Center => 1,
                    PtabAlign::Right => 2,
                    _ => 0,
                };
            }
            _ => {}
        }
    }
    parts
}

fn counter(kind: FieldKind) -> Option<ContentItem> {
    match kind {
        FieldKind::Page => Some(ContentItem::CounterPage(CounterStyle::Decimal)),
        FieldKind::NumPages => Some(ContentItem::CounterPages),
        _ => None,
    }
}

fn stories_have_page_field(scene: &SceneDoc, set: &HeaderSet) -> bool {
    let stories: [Option<StoryId>; 3] = [set.default, set.first, set.even];
    stories.into_iter().flatten().any(|story| {
        scene.story(story).items().iter().any(|item| match item {
            Content::Para { para } => scene.para(*para).runs.iter().any(|run| {
                matches!(
                    run.kind,
                    RunKind::FieldBegin {
                        kind: FieldKind::Page,
                        ..
                    }
                )
            }),
            _ => false,
        })
    })
}

/// The [`block_format`] of the paragraph `id` between the paragraphs of its
/// story. Contextual spacing drops its space to a paragraph of the same style.
fn placed_format(scene: &SceneDoc, id: ParaId) -> (BlockFormat, bool) {
    let para = scene.para(id);
    let (mut format, page) = block_format(scene, para);
    if scene.para_format(para.format).contextual_spacing {
        let place = scene.para_place(id);
        let items = scene.story(place.story).items();
        let same = |index: Option<usize>| match index.and_then(|index| items.get(index)) {
            Some(Content::Para { para: other }) => scene.para(*other).style == para.style,
            _ => false,
        };
        let index = place.index as usize;
        if same(index.checked_sub(1)) {
            format.before = 0.0;
        }
        if same(index.checked_add(1)) {
            format.after = 0.0;
        }
    }
    (format, page)
}

/// The format of the paragraph `para`, and whether a page break comes
/// before its text.
fn block_format(scene: &SceneDoc, para: &Paragraph) -> (BlockFormat, bool) {
    let p = scene.para_format(para.format);
    let has_text =
        |run: &Run| matches!(&run.kind, RunKind::Text { text } if !text.trim().is_empty());
    let first_text = para.runs.iter().position(has_text);
    let last_text = para.runs.iter().rposition(has_text);
    let text_formats = || {
        para.runs
            .iter()
            .filter(|run| has_text(run))
            .map(|run| scene.run_format(run.format))
    };
    let first_text_format = text_formats()
        .next()
        .unwrap_or_else(|| scene.run_format(para.mark));
    let size = points(first_text_format.size.get()).clamp(1.0, MAX_SIZE);
    let font = first_text_format
        .fonts
        .ascii
        .map(|id| &*scene.font(id).name);
    let single = size * line_factor(font);
    let page_break = |run: &Run| {
        matches!(
            run.kind,
            RunKind::Break {
                kind: BreakKind::Page
            }
        )
    };
    let break_before = para
        .runs
        .iter()
        .take(first_text.unwrap_or(usize::MAX))
        .any(page_break);
    let break_after = last_text.is_some_and(|at| para.runs.iter().skip(at + 1).any(page_break));
    let start = indent(p.start, size).max(0.0);
    let b = p.borders;
    let format = BlockFormat {
        before: space(p.space_before, single),
        after: space(p.space_after, single),
        start,
        end: indent(p.end, size).max(0.0),
        first_line: indent(p.first_line, size).max(-start),
        align: align(p),
        line: line(p.line),
        size,
        single,
        color: rgb(first_text_format.color)
            .filter(|_| text_formats().all(|f| f.color == first_text_format.color)),
        bold: first_text_format.bold && text_formats().all(|f| f.bold),
        italic: first_text_format.italic && text_formats().all(|f| f.italic),
        break_after,
        keep_next: p.keep_next,
        keep_lines: p.keep_lines,
        fill: p.shading.and_then(|shading| rgb(shading.fill)),
        edges: [edge(b.top), edge(b.end), edge(b.bottom), edge(b.start)],
    };
    (format, p.page_break_before || break_before)
}

fn points(length: Length) -> f64 {
    length.half_emu() as f64 / HALF_EMU_PER_POINT
}

fn signed_points(length: SignedLength) -> f64 {
    length.half_emu() as f64 / HALF_EMU_PER_POINT
}

fn space(space: Space, single: f64) -> f64 {
    match space {
        Space::Abs { length } => points(length),
        Space::Lines { lines } => f64::from(lines.get()) / 100.0 * single,
        Space::Auto => AUTO_SPACE,
        _ => 0.0,
    }
}

fn indent(indent: Indent, size: f64) -> f64 {
    match indent {
        Indent::Abs { length } => signed_points(length),
        Indent::Chars { chars } => f64::from(chars.get()) / 100.0 * size,
        _ => 0.0,
    }
}

fn line(line: LineSpacing) -> LineRule {
    match line {
        LineSpacing::Auto { lines } => LineRule::Multiple(f64::from(lines.get()) / 240.0),
        LineSpacing::AtLeast { length } => LineRule::AtLeast(points(length)),
        LineSpacing::Exact { length } => LineRule::Exact(points(length.get())),
        _ => LineRule::Multiple(1.0),
    }
}

fn align(format: &ParaFormat) -> Align {
    match format.align {
        SourceAlign::Center => Align::Center,
        SourceAlign::End => Align::End,
        SourceAlign::Both | SourceAlign::Distribute => Align::Justify,
        _ => Align::Start,
    }
}

fn rgb(color: ColorRef) -> Option<Rgb> {
    match color {
        ColorRef::Rgb { color } => Some([
            f64::from(color.r) / 255.0,
            f64::from(color.g) / 255.0,
            f64::from(color.b) / 255.0,
        ]),
        _ => None,
    }
}

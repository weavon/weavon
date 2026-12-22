//! The page and paragraph formats of a Word source, for the layout.

use std::collections::{HashMap, HashSet, VecDeque};

use weavon_align::{TreeIx, link};
use weavon_ast::walk::query_inlines;
use weavon_ast::{Attr, Block, Inline, Pandoc, Table, Text};
use weavon_scene::tree::{NodeRef, Slot, TreeNode};
use weavon_scene::{
    Align as SourceAlign, Attach, Border, BreakKind, ColorRef, Columns, Content, DrawingContent,
    FieldKind, Fill, FontId, HeaderSet, Indent, LabelSuffix, Length, LineSpacing, NodeIx,
    ParaFormat, ParaId, Paragraph, RelativeRect, Run, RunFormat, RunFormatId, RunKind, SceneDoc,
    SectionId, SectionKind, SectionStart, SignedLength, Space, StoryId, StoryKind, WordSection,
};

use weavon_core::{Context, Diagnostic};
use weavon_data::fonts::office_font;

use super::css::{FontFamily, MarginBoxRule};
use super::font::office::{Metrics, first_name, has_widths_of, is_symbol_font};
use super::font::{Fonts, Rgb};
use super::hyphen::Hyphens;
use super::layout::{Align, Settings};

mod running;
mod table;

pub(crate) use running::{
    Float, FloatContent, PagePlace, Running, Span, SpanStyle, Story, StoryBlock, StoryCell,
    StoryImage, StoryPara, StoryTable, has_stories,
};
pub(crate) use table::{Pad, RowRule, SourceTable, TablePlace};

use table::pad;

const HALF_EMU_PER_POINT: f64 = 25_400.0;

/// The narrowest text column that a source indent leaves, in points.
const MIN_INDENTED_WIDTH: f64 = 36.0;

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
    /// The font of the text. A paragraph has one font.
    pub(crate) font: Option<FontId>,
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

    /// The height of a line whose largest text has the font size `size`.
    pub(crate) fn line_height_at(&self, size: f64) -> f64 {
        let exact = matches!(self.line, LineRule::Exact(_));
        let factor = if exact { 1.0 } else { size / self.size };
        self.line_height() * factor.max(1.0)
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
    /// A horizontal rule that is no paragraph border.
    Rule,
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
    /// The index of the section that starts with the block.
    section: Option<usize>,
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
    /// The family of each font of the text.
    families: HashMap<FontId, FontFamily>,
    /// Each font that the text names, with the font that the layout uses.
    named: Vec<(FontId, Option<FontId>)>,
    entries: HashMap<usize, Entry>,
    /// The rules that the paragraph before draws as its bottom border.
    borders: HashSet<usize>,
    /// The crop of each cropped image, by the address of its attributes.
    crops: HashMap<usize, RelativeRect>,
    /// The page margin boxes that select the Word headers and footers.
    pub running: [Option<MarginBoxRule>; 6],
    pub(crate) stories: Running,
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
            .map_or(single_line(""), |format| format.single / format.size)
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
        let sections: HashMap<_, _> = (0..scene.sections().len())
            .filter_map(|index| Some((scene.section_id(index)?, index)))
            .collect();
        let mut shown = Some(scene.first_section());
        let nodes = linked.nodes();
        let node_source = |index: usize| {
            let placed = linked.placed(TreeIx::new(u32::try_from(index).ok()?))?;
            Some((placed, placed.format.source()))
        };
        let mut ends = HashMap::new();
        let mut crops = HashMap::new();
        for (index, node) in nodes.iter().enumerate() {
            let (NodeRef::Block(block), Some((_, Some(source)))) = (node.node, node_source(index))
            else {
                continue;
            };
            add_crops(scene, source, block, &mut crops);
            if let Some((story, _, last)) = story_items(scene, source) {
                let end = ends.entry(story).or_insert(0);
                *end = last.max(*end);
            }
        }
        // The paragraph before has a bottom border.
        let mut ruled = false;
        let mut borders = HashSet::new();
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
            let attach = source.and_then(|source| scene.node(source).attach.as_ref());
            if matches!(block, Block::HorizontalRule) && attach.is_none() && (ruled || in_cell) {
                borders.insert(key(block));
                continue;
            }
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
                _ => attach
                    .and_then(|attach| scene.attach_paras(attach).next())
                    .map(|para| {
                        let borders = scene.para_format(scene.para(para).format).borders;
                        ruled = borders.bottom.is_some();
                        if matches!(block, Block::HorizontalRule) && !ruled {
                            return Source::Rule;
                        }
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
                let section = walk.section.filter(|at| Some(*at) != shown);
                shown = walk.section;
                let entry = Entry {
                    lead,
                    break_before,
                    section: section.and_then(|at| sections.get(&at).copied()),
                    source,
                    label,
                };
                entries.insert(key(block), entry);
            }
        }
        let stories = Running::new(scene);
        let named = named_fonts(scene, &stories);
        let used = named.iter().filter_map(|(_, used)| *used);
        Self {
            families: used
                .map(|id| (id, FontFamily::named(&scene.font(id).name)))
                .collect(),
            named,
            page: page(scene, &stories),
            tab: Some(points(scene.settings().default_tab))
                .filter(|tab| *tab > 0.0)
                .unwrap_or(WORD_TAB),
            first_para,
            entries,
            borders,
            crops,
            running: stories.boxes(),
            stories,
        }
    }

    /// Reports the fonts of `scene` whose place another font takes. Changes
    /// the labels to symbols that `fonts` can draw.
    pub fn use_fonts(&mut self, scene: &SceneDoc, fonts: &Fonts, context: &mut Context) {
        self.fit_labels(fonts);
        self.report_fonts(scene, fonts, context);
    }

    /// Gives each label symbol with no outline in `fonts` the nearest symbol
    /// of the text font.
    fn fit_labels(&mut self, fonts: &Fonts) {
        for label in self.entries.values_mut().filter_map(|e| e.label.as_mut()) {
            let shown = |c| {
                if fonts.has_outline(c) {
                    c
                } else {
                    near_symbol(c)
                }
            };
            label.text = label.text.chars().map(shown).collect();
        }
    }

    /// Gives the text the main font of the options in place of its own fonts.
    pub fn use_main_font(&mut self) {
        self.families.clear();
    }

    /// The family of the font `font`, or of the body text without a font.
    pub(crate) fn family(&self, font: Option<FontId>) -> Option<&FontFamily> {
        let body = || self.first_para.and_then(|format| format.font);
        self.families.get(&font.or_else(body)?)
    }

    /// Reports each font of the text whose place another font takes.
    fn report_fonts(&self, scene: &SceneDoc, fonts: &Fonts, context: &mut Context) {
        let mut told = HashSet::new();
        let mut helps = !context.host().is_sandboxed();
        for (named, used) in &self.named {
            let name = first_name(&scene.font(*named).name);
            let family = self.family(*used).and_then(|family| family.names.first());
            let drawn = fonts.drawn_family(family);
            if name.is_empty() || has_widths_of(drawn, name) || !told.insert((name, drawn)) {
                continue;
            }
            let mut warning = Diagnostic::warning(
                "W_FONT_SUBSTITUTED",
                weavon_ast::join_text!("The PDF uses ", drawn, " in place of the font ", name, "."),
            );
            if helps
                && family.is_some()
                && *used == Some(*named)
                && let Some(font) = office_font(name)
            {
                helps = false;
                warning = warning.with_help(weavon_ast::join_text!(
                    "Run `weavon setup --fonts office` to use ",
                    font.open,
                    ", an open font in place of ",
                    font.office,
                    "."
                ));
            }
            context.emit_diagnostic(warning);
        }
    }

    pub(crate) fn block(&self, block: &Block) -> Option<&BlockFormat> {
        match &self.entries.get(&key(block))?.source {
            Source::Block(format) => Some(format),
            Source::Table(_) | Source::Rule => None,
        }
    }

    pub(crate) fn table(&self, table: &Table) -> Option<&SourceTable> {
        match &self.entries.get(&address(table))?.source {
            Source::Table(table) => Some(table),
            Source::Block(_) | Source::Rule => None,
        }
    }

    /// Tells whether the rule `block` is the border of a paragraph before it.
    pub(crate) fn is_border(&self, block: &Block) -> bool {
        self.borders.contains(&key(block))
    }

    /// The part of the image with the attributes `attr` that Word shows.
    pub(crate) fn crop(&self, attr: &Attr) -> RelativeRect {
        self.crops.get(&address(attr)).copied().unwrap_or_default()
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

    /// The section that starts with `block`, by its index.
    pub(crate) fn section_start(&self, block: &Block) -> Option<usize> {
        self.entries.get(&key(block))?.section
    }

    pub(crate) fn break_before(&self, block: &Block) -> bool {
        self.entries
            .get(&key(block))
            .is_some_and(|entry| entry.break_before)
    }
}

/// The image of a picture and its crop.
fn picture(content: &DrawingContent) -> Option<(&Text, RelativeRect)> {
    match content {
        DrawingContent::Picture { src } => Some((src, RelativeRect::default())),
        DrawingContent::Shape { format } => match &format.fill {
            Some(Fill::Image { image }) => Some((&image.src, image.crop)),
            _ => None,
        },
        _ => None,
    }
}

/// Adds the crop of each image of `block`. The images and the pictures of
/// the paragraphs of `source` that show one file have the same order.
fn add_crops(
    scene: &SceneDoc,
    source: NodeIx,
    block: &Block,
    crops: &mut HashMap<usize, RelativeRect>,
) {
    let attach = scene.node(source).attach.iter();
    let paras = attach.flat_map(|attach| scene.attach_paras(attach));
    let mut pictures: HashMap<&Text, VecDeque<RelativeRect>> = HashMap::new();
    for run in paras.flat_map(|para| &scene.para(para).runs) {
        if let RunKind::Drawing { drawing } = &run.kind
            && let Some((src, crop)) = picture(&scene.drawing(*drawing).content)
        {
            pictures.entry(src).or_default().push_back(crop);
        }
    }
    if pictures.is_empty() {
        return;
    }
    query_inlines(block, |inline| {
        if let Inline::Image(image) = inline
            && let Some(crop) = pictures.get_mut(&image.2.url).and_then(VecDeque::pop_front)
            && crop != RelativeRect::default()
        {
            crops.insert(address(&image.0), crop);
        }
    });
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
    /// new section that starts on a new page. One page has one size, so a
    /// section with another page size also starts on a new page.
    fn enter(&mut self, scene: &SceneDoc, at: SectionId) -> bool {
        let Some(before) = self.section.replace(at).filter(|before| *before != at) else {
            return false;
        };
        let size = |id| word_section(scene, id).map(|section| section.page.size());
        word_section(scene, at).is_some_and(|s| s.start != SectionStart::Continuous)
            || size(before) != size(at)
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

fn near_symbol(c: char) -> char {
    match c {
        '➢' | '➣' | '▸' | '‣' => '►',
        '❖' | '◆' | '⬥' | '⬧' | '⟡' => '♦',
        '⚫' => '●',
        '⚪' | '◉' | '◎' => '○',
        '⇒' => '→',
        _ => c,
    }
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

fn page(scene: &SceneDoc, running: &Running) -> Option<FirstSectionPage> {
    let section = word_section(scene, scene.first_section())?;
    let columns = column_count(section);
    let stories = [section.headers, section.footers];
    let page = running.page(running.first_page())?;
    Some(FirstSectionPage {
        width: page.width,
        height: page.height,
        top: page.top,
        right: page.right,
        bottom: page.bottom,
        left: page.left,
        columns: columns.clamp(1, 2),
        has_page_field: stories
            .iter()
            .any(|set| stories_have_page_field(scene, set)),
    })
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

/// Each font that the text of `scene` names, with the font that the layout
/// uses. Only a header or a footer has a font for each run.
fn named_fonts(scene: &SceneDoc, running: &Running) -> Vec<(FontId, Option<FontId>)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for story in scene.story_ids() {
        let each_run = running.has(story);
        for item in scene.story(story).items() {
            let Content::Para { para } = item else {
                continue;
            };
            let para = scene.para(*para);
            let main = text_font(scene, main_format(scene, para));
            for run in para.runs.iter().filter(|run| has_text(run)) {
                let format = scene.run_format(run.format);
                let used = if each_run {
                    text_font(scene, format)
                } else {
                    main
                };
                let pair = latin_font(format).map(|named| (named, used));
                out.extend(pair.filter(|pair| seen.insert(*pair)));
            }
        }
    }
    out
}

fn has_text(run: &Run) -> bool {
    matches!(&run.kind, RunKind::Text { text } if !text.trim().is_empty())
}

/// The [`block_format`] of the paragraph `id` between the paragraphs of its
/// story. Contextual spacing drops its space to a paragraph of the same style.
fn placed_format(scene: &SceneDoc, id: ParaId) -> (BlockFormat, bool) {
    let para = scene.para(id);
    let (mut format, page) = block_format(scene, para);
    let place = scene.para_place(id);
    let story = scene.story(place.story);
    // Only a body paragraph goes into the margin of the page.
    if story.kind() != StoryKind::Body {
        format.start = format.start.max(0.0);
        format.end = format.end.max(0.0);
        format.first_line = format.first_line.max(-format.start);
    }
    let items = story.items();
    let item = |index: Option<usize>| match index.and_then(|index| items.get(index)) {
        Some(Content::Para { para }) => Some(scene.para(*para)),
        _ => None,
    };
    let index = place.index as usize;
    let (previous, next) = (item(index.checked_sub(1)), item(index.checked_add(1)));
    let own = scene.para_format(para.format);
    let same_style = |other: &Paragraph| own.contextual_spacing && other.style == para.style;
    if previous.is_some_and(same_style) {
        format.before = 0.0;
    }
    if next.is_some_and(same_style) {
        format.after = 0.0;
    }
    // Neighbours with the same borders and indents are in one box.
    let same_box = |other: &Paragraph| {
        let other = scene.para_format(other.format);
        (other.borders, other.start, other.end) == (own.borders, own.start, own.end)
    };
    let [top, _, bottom, _] = &mut format.edges;
    if top.is_some() && previous.is_some_and(same_box) {
        *top = None;
    }
    if bottom.is_some() && next.is_some_and(same_box) {
        *bottom = edge(own.borders.between);
    }
    (format, page)
}

/// The format that has the most text of `para`, or the format of its mark
/// when it has no text.
fn main_format<'s>(scene: &'s SceneDoc, para: &Paragraph) -> &'s RunFormat {
    let mut lengths: HashMap<RunFormatId, usize> = HashMap::new();
    let mut main = (0, para.mark);
    for run in para.runs.iter().filter(|run| has_text(run)) {
        let RunKind::Text { text } = &run.kind else {
            continue;
        };
        let length = lengths.entry(run.format).or_default();
        *length += text.len();
        if *length > main.0 {
            main = (*length, run.format);
        }
    }
    scene.run_format(main.1)
}

/// The format of the paragraph `para`, and whether a page break comes
/// before its text.
fn block_format(scene: &SceneDoc, para: &Paragraph) -> (BlockFormat, bool) {
    let p = scene.para_format(para.format);
    let first_text = para.runs.iter().position(has_text);
    let last_text = para.runs.iter().rposition(has_text);
    let text_formats = || {
        para.runs
            .iter()
            .filter(|run| has_text(run))
            .map(|run| scene.run_format(run.format))
    };
    let main = main_format(scene, para);
    let size = points(main.size.get()).clamp(1.0, MAX_SIZE);
    let name = latin_font(main).map_or("", |id| &*scene.font(id).name);
    let single = size * single_line(name);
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
    let b = p.borders;
    let format = BlockFormat {
        before: space(p.space_before, single),
        after: space(p.space_after, single),
        start: indent(p.start, size),
        end: indent(p.end, size),
        first_line: indent(p.first_line, size),
        align: align(p),
        line: line(p.line),
        size,
        font: text_font(scene, main),
        single,
        color: rgb(main.color).filter(|_| text_formats().all(|f| f.color == main.color)),
        bold: main.bold && text_formats().all(|f| f.bold),
        italic: main.italic && text_formats().all(|f| f.italic),
        break_after,
        keep_next: p.keep_next,
        keep_lines: p.keep_lines,
        fill: p.shading.and_then(|shading| rgb(shading.fill)),
        edges: [edge(b.top), edge(b.end), edge(b.bottom), edge(b.start)],
    };
    (format, p.page_break_before || break_before)
}

/// The height of a line with single spacing of the font `name`, as a factor
/// of the font size.
fn single_line(name: &str) -> f64 {
    let (above, below) = Metrics::of(name).line();
    above + below
}

fn latin_font(format: &RunFormat) -> Option<FontId> {
    format.fonts.ascii.or(format.fonts.h_ansi)
}

/// The font that `format` gives to letters. A symbol font has none.
fn text_font(scene: &SceneDoc, format: &RunFormat) -> Option<FontId> {
    latin_font(format).filter(|id| !is_symbol_font(&scene.font(*id).name))
}

fn points(length: Length) -> f64 {
    length.half_emu() as f64 / HALF_EMU_PER_POINT
}

pub(crate) fn signed_points(length: SignedLength) -> f64 {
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

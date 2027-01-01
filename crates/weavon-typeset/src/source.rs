//! The page and paragraph formats of a Word source, for the layout.

use std::collections::VecDeque;
use weavon_scene::SceneContext as _;

use weavon_align::{TreeIx, link};
use weavon_ast::walk::query_inlines;
use weavon_ast::{Attr, Block, Inline, Pandoc, Table, Text};
use weavon_ast::{SortCold as _, SortColdFn as _};
use weavon_scene::tree::{NodeRef, Slot, TreeNode};
use weavon_scene::{
    Align as SourceAlign, Attach, Border, BreakKind, ColorRef, Columns, Content, DrawingContent,
    DrawingPlacement, FieldKind, Fill, FontId, HPos, HeaderSet, Indent, LabelSuffix, Length,
    LineSpacing, NodeIx, ParaFormat, ParaId, Paragraph, RelativeRect, Run, RunFormat, RunFormatId,
    RunKind, SceneDoc, SectionId, SectionKind, SectionStart, SignedLength, Space, StoryId,
    StoryKind, WordSection,
};

use weavon_core::{Context, Diagnostic};
use weavon_data::fonts::office_font;

use super::cold_tables;
use super::css::{FontFamily, MarginBoxRule};
use super::font::office::{Metrics, first_name, has_widths_of, is_symbol_font};
use super::font::{Fonts, Rgb};
use super::hyphen::Hyphens;
use super::layout::{Align, Settings};

mod blank;
mod running;
mod table;

pub(crate) use blank::BlankLine;
pub(crate) use running::{
    Float, FloatContent, PagePlace, Running, Span, SpanStyle, Story, StoryBlock, StoryCell,
    StoryImage, StoryPara, StoryTable, has_stories,
};
pub(crate) use table::{Pad, RowRule, SourceTable, TablePlace};

use blank::{Blank, StoryWalk, blank, goes_on};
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
    /// The paragraph is in the box of the paragraph before it.
    pub(crate) joined: bool,
}

impl BlockFormat {
    /// The size, the line height, the start and the width of the text of
    /// the block in a column at `x` that is `w` wide.
    pub(crate) fn frame(&self, x: f64, w: f64) -> (f64, f64, f64, f64) {
        let (start, width) = indented(self.start, self.end, w);
        (self.size, self.line_height(), x + start, width)
    }

    /// The height of a line with the space before and after it.
    fn full_height(&self) -> f64 {
        self.before + self.line_height() + self.after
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
    /// The empty paragraphs before the block. The reader leaves them out of
    /// the tree.
    lead: Vec<BlankLine>,
    break_before: bool,
    /// The index of the section that starts with the block.
    section: Option<usize>,
    source: Source,
    label: Option<Label>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct BodyPicture {
    pub(crate) crop: RelativeRect,
    /// The horizontal place of a floating picture.
    pub(crate) place: Option<HPos>,
}

/// The formats of the source file, by the address of each block of the tree.
#[derive(Debug, Default)]
pub struct SourceLayout {
    /// The page setup. `None` when the source has none.
    pub page: Option<FirstSectionPage>,
    /// Each page has the size and the margins of its section, because no
    /// option and no page rule sets them.
    pub has_section_pages: bool,
    /// The distance between the default tab stops, in points.
    pub(crate) tab: f64,
    first_para: Option<BlockFormat>,
    families: Vec<(FontId, FontFamily)>,
    named: Vec<(FontId, Option<FontId>)>,
    entries: Vec<(usize, Entry)>,
    border_rules: Vec<usize>,
    pictures: Vec<(usize, BodyPicture)>,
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
        match context.scene() {
            Some(scene) if native => {
                Self::new(scene, doc, context.conversion_limits().max_xml_memory)
            }
            _ => Self::default(),
        }
    }

    fn new(scene: &SceneDoc, doc: &Pandoc, max_bytes: u64) -> Self {
        let linked = link(scene, doc, max_bytes);
        let mut entries = Vec::new();
        let mut walk = StoryWalk::default();
        let mut first_para = None;
        let sections: Vec<_> = (0..scene.sections().len())
            .filter_map(|index| Some((scene.section_id(index)?, index)))
            .collect();
        let mut shown = Some(scene.first_section());
        let nodes = linked.nodes();
        let node_source = |index: usize| {
            let placed = linked.placed(TreeIx::new(u32::try_from(index).ok()?))?;
            Some((placed, placed.format.source()))
        };
        let mut ends: Vec<(StoryId, usize)> = Vec::new();
        let mut pictures = Vec::new();
        for (index, node) in nodes.iter().enumerate() {
            let (NodeRef::Block(block), Some((_, Some(source)))) = (node.node, node_source(index))
            else {
                continue;
            };
            add_pictures(scene, source, block, &mut pictures);
            if let Some((story, _, last)) = story_items(scene, source) {
                match ends.binary_search_by_key(&story, |&(id, _)| id) {
                    Ok(at) => ends[at].1 = last.max(ends[at].1),
                    Err(at) => ends.insert(at, (story, last)),
                }
            }
        }
        let mut after_border = false;
        let mut border_rules = Vec::new();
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
            if matches!(block, Block::HorizontalRule)
                && attach.is_none()
                && (after_border || in_cell)
            {
                border_rules.push(key(block));
                continue;
            }
            let (mut lead, mut break_before) = source
                .and_then(|source| story_items(scene, source))
                .map_or((Vec::new(), false), |items| walk.gap(scene, items));
            if walk.enter(scene, placed.at.sections.first) {
                (lead, break_before) = (Vec::new(), true);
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
                        after_border = borders.bottom.is_some();
                        if matches!(block, Block::HorizontalRule) && !after_border {
                            return Source::Rule;
                        }
                        label = list_label(scene, scene.para(para));
                        let (mut format, page) = placed_format(scene, para);
                        break_before |= page;
                        if after_border
                            && !matches!(block, Block::HorizontalRule)
                            && !goes_on(scene, para)
                        {
                            format.edges[2] = edge(borders.bottom);
                        }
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
                    section: section.and_then(|at| {
                        sections
                            .iter()
                            .find(|(id, _)| *id == at)
                            .map(|&(_, idx)| idx)
                    }),
                    source,
                    label,
                };
                entries.push((key(block), entry));
            }
        }
        entries.sort_cold_fn(|a, b| a.0.cmp(&b.0));
        entries.dedup_by_key(|(k, _)| *k);
        pictures.sort_cold_fn(|a, b| a.0.cmp(&b.0));
        pictures.dedup_by_key(|(k, _)| *k);
        border_rules.sort_cold();
        let stories = Running::new(scene);
        let named = named_fonts(scene, &stories);
        let mut families: Vec<(FontId, FontFamily)> = Vec::new();
        for id in named.iter().filter_map(|(_, used)| *used) {
            if !families.iter().any(|(known, _)| *known == id) {
                families.push((id, FontFamily::named(&scene.font(id).name)));
            }
        }
        Self {
            families,
            named,
            page: page(scene, &stories),
            has_section_pages: false,
            tab: Some(points(scene.settings().default_tab))
                .filter(|tab| *tab > 0.0)
                .unwrap_or(WORD_TAB),
            first_para,
            entries,
            border_rules,
            pictures,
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

    fn fit_labels(&mut self, fonts: &Fonts) {
        for (_, entry) in &mut self.entries {
            let Some(label) = entry.label.as_mut() else {
                continue;
            };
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

    pub(crate) fn family(&self, font: Option<FontId>) -> Option<&FontFamily> {
        let body = || self.first_para.and_then(|format| format.font);
        let target = font.or_else(body)?;
        self.families
            .iter()
            .find(|(id, _)| *id == target)
            .map(|(_, family)| family)
    }

    fn report_fonts(&self, scene: &SceneDoc, fonts: &Fonts, context: &mut Context) {
        let mut told: Vec<(&str, &str)> = Vec::new();
        let mut helps = !context.host().is_sandboxed();
        for (named, used) in &self.named {
            let name = first_name(&scene.font(*named).name);
            let family = self.family(*used).and_then(|family| family.names.first());
            let drawn = fonts.drawn_family(family);
            if name.is_empty() || has_widths_of(drawn, name) || told.contains(&(name, drawn)) {
                continue;
            }
            told.push((name, drawn));
            let mut warning = Diagnostic::warning(
                "W_FONT_SUBSTITUTED",
                cold_tables::message(cold_tables::FONT_SUBSTITUTED, &[drawn, name]),
            );
            if helps
                && family.is_some()
                && *used == Some(*named)
                && let Some(font) = office_font(name)
            {
                helps = false;
                warning = warning.with_help(cold_tables::message(
                    cold_tables::OFFICE_FONT_HELP,
                    &[font.open, font.office],
                ));
            }
            context.emit_diagnostic(warning);
        }
    }

    #[inline(never)]
    fn entry(&self, k: usize) -> Option<&Entry> {
        self.entries
            .binary_search_by_key(&k, |&(id, _)| id)
            .ok()
            .and_then(|i| self.entries.get(i))
            .map(|(_, e)| e)
    }

    pub(crate) fn block(&self, block: &Block) -> Option<&BlockFormat> {
        match &self.entry(key(block))?.source {
            Source::Block(format) => Some(format),
            Source::Table(_) | Source::Rule => None,
        }
    }

    pub(crate) fn table(&self, table: &Table) -> Option<&SourceTable> {
        match &self.entry(address(table))?.source {
            Source::Table(table) => Some(table),
            Source::Block(_) | Source::Rule => None,
        }
    }

    pub(crate) fn is_border(&self, block: &Block) -> bool {
        self.border_rules.binary_search(&key(block)).is_ok()
    }

    pub(crate) fn picture(&self, attr: &Attr) -> BodyPicture {
        let k = address(attr);
        self.pictures
            .binary_search_by_key(&k, |&(id, _)| id)
            .ok()
            .and_then(|i| self.pictures.get(i))
            .map_or_else(BodyPicture::default, |&(_, p)| p)
    }

    #[inline(never)]
    pub(crate) fn label(&self, block: &Block) -> Option<&Label> {
        self.entry(key(block))?.label.as_ref()
    }

    /// The empty Word paragraphs before `block`.
    pub(crate) fn lead(&self, block: &Block) -> &[BlankLine] {
        self.entry(key(block)).map_or(&[], |entry| &entry.lead)
    }

    /// The section that starts with `block`, by its index.
    pub(crate) fn section_start(&self, block: &Block) -> Option<usize> {
        self.entry(key(block))?.section
    }

    pub(crate) fn break_before(&self, block: &Block) -> bool {
        self.entry(key(block))
            .is_some_and(|entry| entry.break_before)
    }
}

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

fn add_pictures(
    scene: &SceneDoc,
    source: NodeIx,
    block: &Block,
    out: &mut Vec<(usize, BodyPicture)>,
) {
    let mut pictures: Vec<(&Text, VecDeque<BodyPicture>)> = Vec::new();
    if let Some(attach) = &scene.node(source).attach {
        for para in scene.attach_paras(attach) {
            for run in &scene.para(para).runs {
                let RunKind::Drawing { drawing } = &run.kind else {
                    continue;
                };
                let drawing = scene.drawing(*drawing);
                if let Some((src, crop)) = picture(&drawing.content) {
                    let place = match &drawing.placement {
                        DrawingPlacement::Floating { floating } => Some(floating.position.h),
                        _ => None,
                    };
                    let shown = BodyPicture { crop, place };
                    if let Some((_, queue)) = pictures.iter_mut().find(|(k, _)| *k == src) {
                        queue.push_back(shown);
                    } else {
                        let mut queue = VecDeque::new();
                        queue.push_back(shown);
                        pictures.push((src, queue));
                    }
                }
            }
        }
    }
    if pictures.is_empty() {
        return;
    }
    query_inlines(block, |inline| {
        if let Inline::Image(image) = inline
            && let Some((_, queue)) = pictures.iter_mut().find(|(k, _)| **k == image.2.url)
            && let Some(shown) = queue.pop_front()
            && shown != BodyPicture::default()
        {
            out.push((address(&image.0), shown));
        }
    });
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
    let Some(scene) = context.scene() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for section in scene.sections() {
        let SectionKind::Word { section } = &section.kind else {
            continue;
        };
        let count = column_count(section);
        if count == columns {
            continue;
        }
        let message = if count == 1 {
            cold_tables::text(cold_tables::ONE_COLUMN_LOST).to_owned()
        } else {
            cold_tables::message(
                cold_tables::COLUMNS_LOST,
                &[&count.to_string(), &columns.to_string()],
            )
        };
        out.push(Diagnostic::warning("W_LAYOUT_UNSUPPORTED", message));
    }
    out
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

fn named_fonts(scene: &SceneDoc, running: &Running) -> Vec<(FontId, Option<FontId>)> {
    let mut out = Vec::new();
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
                if let Some(named) = latin_font(format) {
                    let pair = (named, used);
                    if !out.contains(&pair) {
                        out.push(pair);
                    }
                }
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
    // HTML auto spacing does not add up. Two list items have none.
    if own.space_before == Space::Auto
        && previous.is_some_and(|other| scene.para_format(other.format).space_after == Space::Auto)
    {
        format.before = 0.0;
    }
    let auto_item = |other: &Paragraph| {
        other.list.is_some() && scene.para_format(other.format).space_before == Space::Auto
    };
    if own.space_after == Space::Auto && para.list.is_some() && next.is_some_and(auto_item) {
        format.after = 0.0;
    }
    // Neighbours with the same borders and indents are in one box.
    let same_box = |other: &Paragraph| {
        let other = scene.para_format(other.format);
        (other.borders, other.start, other.end) == (own.borders, own.start, own.end)
    };
    format.joined = format.boxed() && previous.is_some_and(same_box);
    let [top, _, bottom, _] = &mut format.edges;
    if format.joined {
        *top = None;
    }
    if bottom.is_some() && next.is_some_and(same_box) {
        *bottom = edge(own.borders.between);
    }
    (format, page)
}

fn main_format<'s>(scene: &'s SceneDoc, para: &Paragraph) -> &'s RunFormat {
    let mut lengths: Vec<(RunFormatId, usize)> = Vec::new();
    let mut main = (0, para.mark);
    for run in para.runs.iter().filter(|run| has_text(run)) {
        let RunKind::Text { text } = &run.kind else {
            continue;
        };
        let len = if let Some((_, total)) = lengths.iter_mut().find(|(id, _)| *id == run.format) {
            *total += text.len();
            *total
        } else {
            lengths.push((run.format, text.len()));
            text.len()
        };
        if len > main.0 {
            main = (len, run.format);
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
        joined: false,
    };
    (format, p.page_break_before || break_before)
}

fn single_line(name: &str) -> f64 {
    let (above, below) = Metrics::of(name).line();
    above + below
}

fn latin_font(format: &RunFormat) -> Option<FontId> {
    format.fonts.ascii.or(format.fonts.h_ansi)
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::{
        Alignment, Caption, Cell as AstCell, ColSpec, ColWidth, Meta, Row as AstRow, TableBody,
        TableFoot, TableHead,
    };
    use weavon_scene::tree::{PandocCell, TreePath};
    use weavon_scene::{
        Cell as SceneCell, DocSettings, Family, NonEmpty, ParaPiece, Row as SceneRow, SceneBuilder,
        Section, Table as SceneTable, TableFormat,
    };

    fn text_para(builder: &mut SceneBuilder, story: StoryId, text: &str) -> ParaId {
        let defaults = builder.current_defaults();
        let mut para = Paragraph::new(defaults.para, defaults.run);
        if !text.is_empty() {
            para.runs
                .push(Run::new(RunKind::Text { text: text.into() }, defaults.run));
        }
        builder.para(story, para).unwrap()
    }

    #[test]
    fn large_out_of_order_word_table_story_lookups_stay_accurate_and_sorted() {
        const ROWS: usize = 200;
        const COLS: usize = 10;
        const TOTAL: usize = ROWS * COLS;
        const STRIDE: usize = 7919;

        let mut builder = SceneBuilder::new(Family::Docx, DocSettings::default(), 1 << 26);
        let body = builder.body();
        let scene_cells: Vec<SceneCell> = (0..ROWS as u32)
            .flat_map(|r| (0..COLS as u32).map(move |c| SceneCell::new(r, c)))
            .collect();
        let scene_table = SceneTable::new(
            vec![Length::twips(1000); COLS],
            vec![SceneRow::default(); ROWS],
            scene_cells,
            TableFormat::default(),
        )
        .unwrap();
        let (table_id, stories) = builder.table(body, scene_table).unwrap();
        builder
            .attach(TreePath::top(0), Attach::Table { table: table_id })
            .unwrap();

        let mut sample_blank = None;
        let mut ast_rows = Vec::with_capacity(ROWS);
        for r in 0..ROWS {
            let mut row_cells = Vec::with_capacity(COLS);
            for c in 0..COLS {
                let flat = r * COLS + c;
                let word = (flat * STRIDE) % TOTAL;
                let story = stories[word];
                builder
                    .attach_cell(
                        TreePath::top(0),
                        PandocCell::new(r as u32, c as u32),
                        word as u32,
                    )
                    .unwrap();
                if word.is_multiple_of(17) {
                    let blank_id = text_para(&mut builder, story, "");
                    if sample_blank.is_none() {
                        sample_blank = Some(blank_id);
                    }
                    row_cells.push(AstCell::default());
                    continue;
                }
                let leading = word % 2;
                let trailing = word % 3;
                for _ in 0..leading {
                    let blank_id = text_para(&mut builder, story, "");
                    if sample_blank.is_none() {
                        sample_blank = Some(blank_id);
                    }
                }
                let label = format!("c{word}");
                let para_id = text_para(&mut builder, story, &label);
                for _ in 0..trailing {
                    let blank_id = text_para(&mut builder, story, "");
                    if sample_blank.is_none() {
                        sample_blank = Some(blank_id);
                    }
                }
                let path = TreePath::top(0).child(
                    Slot::Cell {
                        row: r as u32,
                        col: c as u32,
                    },
                    0,
                );
                let pieces = NonEmpty::new(vec![ParaPiece::new(para_id, 0..1)]).unwrap();
                builder.attach(path, Attach::Paras { pieces }).unwrap();
                row_cells.push(AstCell {
                    content: vec![Block::Para(vec![Inline::Str(label.into())])],
                    ..Default::default()
                });
            }
            ast_rows.push(AstRow {
                attr: Attr::default(),
                cells: row_cells,
            });
        }
        builder
            .end_section(Section::new(SectionKind::Word {
                section: Box::new(WordSection::default()),
            }))
            .unwrap();

        let table_block = Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidthDefault,
                };
                COLS
            ]
            .into(),
            head: TableHead::default(),
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: Vec::new(),
                body: ast_rows,
            }],
            foot: TableFoot::default(),
        }));
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![table_block],
        };
        let built = builder.finish(&doc);
        assert!(built.faults.is_empty(), "{:?}", built.faults);

        let single_blank = placed_format(&built.scene, sample_blank.unwrap())
            .0
            .full_height();
        assert!(single_blank > 0.0);

        let layout = SourceLayout::new(&built.scene, &doc, 1 << 30);
        let Block::Table(ast_table) = &doc.blocks[0] else {
            panic!("expected table");
        };
        let source_table = layout.table(ast_table).expect("source table");
        for r in 0..ROWS {
            for c in 0..COLS {
                let flat = r * COLS + c;
                let word = (flat * STRIDE) % TOTAL;
                let cell = source_table.cell(r, c);
                let expected_tail = if word.is_multiple_of(17) {
                    single_blank
                } else {
                    (word % 3) as f64 * single_blank
                };
                assert!(
                    (cell.tail - expected_tail).abs() < 1e-6,
                    "cell ({r},{c}) word {word}: expected tail {expected_tail}, got {}",
                    cell.tail
                );
                if !word.is_multiple_of(17) {
                    let ast_para = &ast_table.bodies[0].body[r].cells[c].content[0];
                    let leading_height: f64 =
                        layout.lead(ast_para).iter().map(BlankLine::height).sum();
                    let expected_lead = (word % 2) as f64 * single_blank;
                    assert!(
                        (leading_height - expected_lead).abs() < 1e-6,
                        "cell ({r},{c}) word {word}: expected lead {expected_lead}, got {leading_height}"
                    );
                }
            }
        }

        let mut walk = StoryWalk::default();
        for pass in 0..2usize {
            for step in 0..TOTAL {
                let word = (step * STRIDE) % TOTAL;
                if word.is_multiple_of(17) {
                    continue;
                }
                let story = stories[word];
                let leading = word % 2;
                let item_idx = if pass == 0 {
                    leading
                } else {
                    leading + 1 + (word % 3)
                };
                let (lead, page_break) = walk.gap(&built.scene, (story, item_idx, item_idx));
                assert!(!page_break);
                let height: f64 = lead.iter().map(BlankLine::height).sum();
                let expected = if pass == 0 {
                    leading as f64 * single_blank
                } else {
                    (word % 3) as f64 * single_blank
                };
                assert!(
                    (height - expected).abs() < 1e-6,
                    "pass {pass} word {word}: expected {expected}, got {height}"
                );
            }
        }
        let entries = walk.next_stories();
        assert_eq!(entries.len(), TOTAL - TOTAL.div_ceil(17));
        assert!(entries.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}

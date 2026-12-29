//! The headers and the footers of a Word source.

use weavon_scene::{
    Baseline, DrawingContent, DrawingId, DrawingPlacement, FieldKind, Fill, FontId, HAlign, HPos,
    HRef, HeaderSet, Position, PtabAlign, RunFormatId, Strike, TabAlign, TableId, VAlign, VPos,
    VRef, Width,
};

use crate::css::{ContentItem, CounterStyle, MarginBoxPos, StringPolicy};
use crate::font::Font;
use crate::font::office::Metrics;
use crate::layout::PageGeom;

use super::table::{RowRule, SourceCell, cell_items, row_rule, source_cell};
use super::*;

/// The deepest nesting of tables and text boxes that a story shows.
const MAX_DEPTH: usize = 8;

/// The most columns of a table with no full grid.
const MAX_COLUMNS: usize = 512;

/// The largest height of a picture on a line of a header, in points.
const MAX_LINE_PICTURE: f64 = 200.0;

/// The content of a header, a footer, a table cell or a text box.
#[derive(Debug, Default)]
pub(crate) struct Story {
    pub(crate) blocks: Vec<StoryBlock>,
}

#[derive(Debug)]
pub(crate) enum StoryBlock {
    Para(Box<StoryPara>),
    Table(StoryTable),
}

#[derive(Debug)]
pub(crate) struct StoryPara {
    pub(crate) format: BlockFormat,
    /// The tab stops, with their distance from the start of the column.
    pub(crate) tabs: Vec<(f64, Align)>,
    pub(crate) spans: Vec<Span>,
}

#[derive(Debug)]
pub(crate) enum Span {
    Text(String, SpanStyle),
    PageNumber(SpanStyle),
    PageCount(SpanStyle),
    Tab,
    /// A tab to the start, the centre or the end of the text column.
    PositionalTab(Align),
    Break,
    Picture(Picture),
    Float(Float),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SpanStyle {
    pub(crate) size: f64,
    pub(crate) font: Option<FontId>,
    width_factor: f64,
    pub(crate) color: Rgb,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) small_caps: bool,
    pub(crate) baseline: Baseline,
}

#[derive(Debug)]
pub(crate) struct StoryImage {
    pub(crate) src: String,
    pub(crate) crop: RelativeRect,
}

#[derive(Debug)]
pub(crate) struct Picture {
    pub(crate) image: StoryImage,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

/// A picture or a text box with its own place on the page.
#[derive(Debug)]
pub(crate) struct Float {
    pub(crate) wrap: weavon_scene::Wrap,
    pub(crate) mode: u8,
    pub(crate) position: Position,
    /// The place in the group that holds the drawing.
    pub(crate) offset: (f64, f64),
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) content: FloatContent,
}

#[derive(Debug)]
pub(crate) enum FloatContent {
    Picture(StoryImage),
    TextBox {
        story: Story,
        pad: Pad,
        fill: Option<Rgb>,
        line: Option<Edge>,
    },
}

#[derive(Debug)]
pub(crate) struct StoryTable {
    /// The source sets no width, so the table is not wider than its column.
    pub(crate) fits: bool,
    pub(crate) place: TablePlace,
    pub(crate) grid: Vec<f64>,
    pub(crate) rows: Vec<RowRule>,
    pub(crate) cells: Vec<StoryCell>,
    pub(crate) pad: Pad,
}

#[derive(Debug)]
pub(crate) struct StoryCell {
    pub(crate) row: usize,
    pub(crate) col: usize,
    pub(crate) rows: usize,
    pub(crate) cols: usize,
    pub(crate) format: SourceCell,
    pub(crate) story: Story,
}

#[derive(Debug)]
struct Section {
    title_page: bool,
    even_and_odd: bool,
    headers: HeaderSet,
    footers: HeaderSet,
    /// The distances of the header and the footer from the edges of the page.
    distance: [f64; 2],
    /// The page, with a negative top or bottom margin when the margin does
    /// not move for a high header or footer.
    page: PageGeom,
    start: Option<u64>,
    style: CounterStyle,
}

/// The name of the running string that selects the headers and the footers of
/// the source.
const STORIES: &str = "-weavon-stories";

/// Tells whether the margin boxes come from [`SourceLayout::running`].
pub(crate) fn has_stories(boxes: &[Option<MarginBoxRule>]) -> bool {
    let content = boxes
        .get(MarginBoxPos::TopLeft.index())
        .and_then(|box_rule| box_rule.as_ref())
        .and_then(|rule| rule.style.content.as_ref());
    let items = content.and_then(Option::as_ref);
    matches!(items.and_then(|items| items.first()), Some(ContentItem::StringRef(name, _)) if name == STORIES)
}

/// The headers and the footers of a Word source.
#[derive(Debug, Default)]
pub(crate) struct Running {
    sections: Vec<Section>,
    /// The stories, each with its height.
    stories: Vec<(StoryId, (Story, f64))>,
}

/// The place of a page in the sections of the source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PagePlace {
    pub(crate) section: usize,
    /// The page is the first page of its section.
    pub(crate) first: bool,
    /// The page number that Word shows.
    pub(crate) number: u64,
}

impl PagePlace {
    /// The place `pages` pages after this place in the same section.
    pub(crate) fn after(self, pages: usize) -> Self {
        Self {
            first: self.first && pages == 0,
            number: self.number + pages as u64,
            ..self
        }
    }

    /// The text form for the running strings of the pages.
    pub(crate) fn to_text(self) -> String {
        crate::text::cat_u2(
            "",
            self.section as u64,
            " ",
            self.number,
            if self.first { " 1" } else { " 0" },
        )
    }

    pub(crate) fn from_text(text: &str) -> Option<Self> {
        let mut parts = text.split(' ');
        Some(Self {
            section: parts.next()?.parse().ok()?,
            number: parts.next()?.parse().ok()?,
            first: parts.next()? == "1",
        })
    }
}

impl Running {
    pub(super) fn new(scene: &SceneDoc) -> Self {
        let even_and_odd = scene.settings().even_and_odd_headers;
        let mut out = Self::default();
        for section in scene.sections() {
            let SectionKind::Word { section } = &section.kind else {
                continue;
            };
            let margins = section.page.margins();
            let size = section.page.size();
            let left = points(margins.left) + points(margins.gutter);
            let width = points(size.width.get()) - left - points(margins.right);
            for set in [&section.headers, &section.footers] {
                for id in [set.default, set.first, set.even].into_iter().flatten() {
                    if !out.has(id) {
                        let story = story(scene, scene.story(id).items(), 0);
                        let height = story.estimated_height(width);
                        out.stories.push((id, (story, height)));
                    }
                }
            }
            let format = section.numbering.format.as_deref().unwrap_or_default();
            out.sections.push(Section {
                title_page: section.title_page,
                even_and_odd,
                headers: section.headers,
                footers: section.footers,
                distance: [points(margins.header), points(margins.footer)],
                page: PageGeom {
                    width: points(size.width.get()),
                    height: points(size.height.get()),
                    top: signed_points(margins.top),
                    right: points(margins.right),
                    bottom: signed_points(margins.bottom),
                    left,
                    margin_top: signed_points(margins.top),
                    margin_right: points(margins.right),
                    margin_bottom: signed_points(margins.bottom),
                    margin_left: left,
                },
                start: section.numbering.start.map(u64::from),
                style: weavon_ast::match_name! { format,
                    "lowerRoman" => CounterStyle::LowerRoman,
                    "upperRoman" => CounterStyle::UpperRoman,
                    "lowerLetter" => CounterStyle::LowerAlpha,
                    "upperLetter" => CounterStyle::UpperAlpha,
                    _ => CounterStyle::Decimal,
                },
            });
        }
        out
    }

    /// The margin boxes that select the headers and the footers of the
    /// source. They draw nothing.
    pub(super) fn boxes(&self) -> [Option<MarginBoxRule>; 6] {
        let mut boxes: [Option<MarginBoxRule>; 6] = Default::default();
        if !self.stories.is_empty() {
            let content = ContentItem::StringRef(STORIES.to_owned(), StringPolicy::First);
            boxes[MarginBoxPos::TopLeft.index()] = Some(MarginBoxRule::with_content(content));
        }
        boxes
    }

    pub(super) fn has(&self, story: StoryId) -> bool {
        self.stories.iter().any(|(id, _)| *id == story)
    }

    pub(crate) fn first_page(&self) -> PagePlace {
        self.start(0, 1, true)
    }

    /// The place of a page where `section` starts. The page has the number
    /// `number` when the section does not set one.
    pub(crate) fn start(&self, section: usize, number: u64, first: bool) -> PagePlace {
        let own = self.sections.get(section).and_then(|section| section.start);
        PagePlace {
            section,
            first,
            number: own.unwrap_or(number),
        }
    }

    fn pick(&self, at: PagePlace, set: fn(&Section) -> &HeaderSet) -> Option<&(Story, f64)> {
        let section = self.sections.get(at.section)?;
        let set = set(section);
        use weavon_office_layout_rules::sections_headers::{HeaderKind, header_kind};
        let id = match header_kind(
            section.title_page,
            section.even_and_odd,
            at.first,
            (at.number % 2) as i64,
        ) {
            HeaderKind::First => set.first,
            HeaderKind::Even => set.even,
            HeaderKind::Default => set.default,
        };
        let id = id?;
        self.stories
            .iter()
            .find(|(story, _)| *story == id)
            .map(|(_, entry)| entry)
    }

    /// The header of a page and its distance from the top of the page.
    pub(crate) fn header(&self, at: PagePlace) -> Option<(&Story, f64)> {
        let (story, _) = self.pick(at, |section| &section.headers)?;
        Some((story, self.sections.get(at.section)?.distance[0]))
    }

    /// The footer of a page and its distance from the bottom of the page.
    pub(crate) fn footer(&self, at: PagePlace) -> Option<(&Story, f64)> {
        let (story, _) = self.pick(at, |section| &section.footers)?;
        Some((story, self.sections.get(at.section)?.distance[1]))
    }

    /// The text of the page number of a page.
    pub(crate) fn number(&self, at: PagePlace) -> String {
        let style = self.sections.get(at.section).map(|section| section.style);
        style.unwrap_or_default().format(at.number)
    }

    /// The size and the margins of a page. A high header or footer takes space
    /// from the body.
    pub(crate) fn page(&self, at: PagePlace) -> Option<PageGeom> {
        let section = self.sections.get(at.section)?;
        let room = |margin: f64, distance: f64, story: Option<&(Story, f64)>| match story {
            Some((_, height)) if margin >= 0.0 => margin.max(distance + height),
            _ => margin.abs(),
        };
        let (page, [above, below]) = (section.page, section.distance);
        let top = room(page.top, above, self.pick(at, |section| &section.headers));
        let bottom = room(
            page.bottom,
            below,
            self.pick(at, |section| &section.footers),
        );
        Some(PageGeom {
            top,
            bottom,
            margin_top: top,
            margin_bottom: bottom,
            ..page
        })
    }
}

fn story(scene: &SceneDoc, items: &[Content], depth: usize) -> Story {
    let mut blocks = Vec::new();
    if depth < MAX_DEPTH {
        for item in items {
            match item {
                Content::Para { para } => {
                    blocks.push(StoryBlock::Para(Box::new(para_of(scene, *para, depth))));
                }
                Content::Table { table } => {
                    blocks.push(StoryBlock::Table(table_of(scene, *table, depth)));
                }
                _ => {}
            }
        }
    }
    Story { blocks }
}

fn para_of(scene: &SceneDoc, id: ParaId, depth: usize) -> StoryPara {
    let para = scene.para(id);
    let (mut format, _) = placed_format(scene, id);
    let source = scene.para_format(para.format);
    format.start = indent(source.start, format.size);
    format.end = indent(source.end, format.size);
    format.first_line = indent(source.first_line, format.size);
    let mut spans = Vec::new();
    if let Some(label) = list_label(scene, para) {
        spans.push(Span::Text(label.text, span_style(scene, para.mark)));
        spans.push(Span::Tab);
    }
    let mut counters = Vec::new();
    for run in &para.runs {
        let style = span_style(scene, run.format);
        let replaced = counters.contains(&true);
        if scene.run_format(run.format).hidden {
            continue;
        }
        match &run.kind {
            RunKind::FieldBegin { kind, .. } => {
                let span = match kind {
                    FieldKind::Page => Some(Span::PageNumber(style)),
                    FieldKind::NumPages => Some(Span::PageCount(style)),
                    _ => None,
                };
                counters.push(span.is_some());
                spans.extend(span.filter(|_| !replaced));
            }
            RunKind::FieldEnd => {
                counters.pop();
            }
            _ if replaced => {}
            RunKind::Text { text } if scene.run_format(run.format).caps => {
                spans.push(Span::Text(text.to_uppercase().to_string(), style));
            }
            RunKind::Text { text } => spans.push(Span::Text(text.to_string(), style)),
            RunKind::Tab => spans.push(Span::Tab),
            RunKind::PositionalTab { align, .. } => {
                spans.push(Span::PositionalTab(match align {
                    PtabAlign::Center => Align::Center,
                    PtabAlign::Right => Align::End,
                    _ => Align::Start,
                }));
            }
            RunKind::Break {
                kind: BreakKind::Line | BreakKind::TextWrapping,
            } => spans.push(Span::Break),
            RunKind::Drawing { drawing } => spans.extend(drawing_of(scene, *drawing, depth)),
            _ => {}
        }
    }
    let tabs = source.tabs.get().iter().filter_map(|stop| {
        let align = match stop.align {
            TabAlign::Center => Align::Center,
            TabAlign::End | TabAlign::Decimal => Align::End,
            TabAlign::Clear | TabAlign::Bar => return None,
            _ => Align::Start,
        };
        Some((signed_points(stop.pos), align))
    });
    StoryPara {
        format,
        tabs: tabs.collect(),
        spans,
    }
}

fn span_style(scene: &SceneDoc, id: RunFormatId) -> SpanStyle {
    let format = scene.run_format(id);
    let font = text_font(scene, format);
    let name = font.map_or("", |id| &*scene.font(id).name);
    SpanStyle {
        size: points(format.size.get()).clamp(1.0, MAX_SIZE),
        font,
        width_factor: Metrics::of(name).width(format.bold),
        color: rgb(format.color).unwrap_or_default(),
        bold: format.bold,
        italic: format.italic,
        underline: format.underline.is_some(),
        strike: format.strike != Strike::None,
        small_caps: format.small_caps,
        baseline: format.baseline,
    }
}

/// The picture or the text box `id`. The parts of a group have their own runs,
/// so the group itself gives nothing.
fn drawing_of(scene: &SceneDoc, id: DrawingId, depth: usize) -> Option<Span> {
    let drawing = scene.drawing(id);
    let (width, height) = (points(drawing.extent.width), points(drawing.extent.height));
    let (placement, offset) = match &drawing.placement {
        DrawingPlacement::InGroup { group, offset } => {
            let offset = (points(offset.width), points(offset.height));
            (&scene.drawing(*group).placement, offset)
        }
        placement => (placement, (0.0, 0.0)),
    };
    let position = match placement {
        DrawingPlacement::Floating { floating } => Some(floating.position),
        _ => None,
    };
    let (position, content) = match (picture(&drawing.content), &drawing.content) {
        (Some((src, crop)), _) => {
            let image = StoryImage {
                src: src.to_string(),
                crop,
            };
            let watermark = (height > MAX_LINE_PICTURE).then(page_centre);
            match position.or(watermark) {
                None => {
                    return Some(Span::Picture(Picture {
                        image,
                        width,
                        height,
                    }));
                }
                Some(position) => (position, FloatContent::Picture(image)),
            }
        }
        (None, DrawingContent::TextBox { format }) => {
            let text = scene.text_box_story(id).map(|id| scene.story(id).items());
            let content = FloatContent::TextBox {
                story: story(scene, text.unwrap_or_default(), depth + 1),
                pad: pad(format.insets),
                fill: match &format.shape.fill {
                    Some(Fill::Solid { paint }) => rgb(paint.color),
                    _ => None,
                },
                line: format.shape.line.as_ref().map(|line| Edge {
                    width: points(line.width).max(0.25),
                    color: rgb(line.paint.color).unwrap_or_default(),
                    space: 0.0,
                }),
            };
            (position.unwrap_or_default(), content)
        }
        _ => return None,
    };
    let wrap = match placement {
        DrawingPlacement::Floating { floating } => floating.wrap,
        _ => weavon_scene::Wrap::None { behind: false },
    };
    Some(Span::Float(Float {
        wrap,
        mode: scene.settings().compatibility_mode.unwrap_or(12).min(255) as u8,
        position,
        offset,
        width,
        height,
        content,
    }))
}

/// The centre of the area between the page margins.
fn page_centre() -> Position {
    let mut position = Position::default();
    position.h = HPos::Align {
        from: HRef::Margin,
        align: HAlign::Center,
    };
    position.v = VPos::Align {
        from: VRef::Margin,
        align: VAlign::Center,
    };
    position
}

fn table_of(scene: &SceneDoc, id: TableId, depth: usize) -> StoryTable {
    let table = scene.table(id);
    let cells = table
        .cells()
        .iter()
        .zip(0..)
        .map(|(cell, index)| StoryCell {
            row: cell.row as usize,
            col: cell.col as usize,
            rows: cell.rows.get() as usize,
            cols: cell.cols.get() as usize,
            format: source_cell(&cell.format, 0.0),
            story: scene
                .cell_story(id, index)
                .map(|id| story(scene, cell_items(scene, id, cell), depth + 1))
                .unwrap_or_default(),
        });
    let format = table.format();
    StoryTable {
        fits: format.width == Width::Auto,
        place: TablePlace::of(format),
        grid: table.grid().iter().map(|width| points(*width)).collect(),
        rows: table.rows().iter().map(row_rule).collect(),
        cells: cells.collect(),
        pad: pad(format.cell_margins),
    }
}

impl Story {
    fn estimated_height(&self, width: f64) -> f64 {
        let blocks = self.blocks.iter().map(|block| match block {
            StoryBlock::Para(para) => para.estimated_height(width),
            StoryBlock::Table(table) => table.estimated_height(width),
        });
        blocks.sum()
    }
}

/// The number of lines that words of known widths take.
struct LineCount {
    lines: f64,
    used: f64,
    room: f64,
}

impl LineCount {
    fn add(&mut self, width: f64) {
        if self.used > 0.0 && self.used + width > self.room {
            self.end_line();
        }
        self.used += width;
    }

    fn end_line(&mut self) {
        self.lines += 1.0;
        self.used = 0.0;
    }
}

impl StoryPara {
    fn estimated_height(&self, width: f64) -> f64 {
        let format = &self.format;
        let has_tabs = self.spans.iter().any(|span| matches!(span, Span::Tab));
        let mut count = LineCount {
            lines: 1.0,
            used: 0.0,
            room: if has_tabs {
                f64::INFINITY
            } else {
                indented(format.start, format.end, width).1
            },
        };
        let (mut picture, mut size) = (0.0f64, 0.0f64);
        for span in &self.spans {
            match span {
                Span::Text(text, style) => {
                    size = size.max(style.size);
                    for word in text.split_inclusive(' ') {
                        count.add(text_width(word.trim_end(), style));
                        count.used += text_width(" ", style);
                    }
                }
                Span::Picture(image) => {
                    picture = picture.max(image.height);
                    count.add(image.width);
                }
                Span::Break => count.end_line(),
                Span::PositionalTab(Align::Start) if count.used > 0.0 => count.end_line(),
                _ => {}
            }
        }
        let line = format.line_height_at(size);
        let exact = matches!(format.line, LineRule::Exact(_));
        let picture = if exact { 0.0 } else { picture };
        format.before + count.lines * line + (picture - line * 0.8).max(0.0) + format.after
    }
}

impl StoryTable {
    /// The widths of the columns. A table with no full grid shares the width
    /// `available` equally.
    pub(crate) fn columns(&self, available: f64) -> Vec<f64> {
        let count = self.cells.iter().map(|cell| cell.col + cell.cols).max();
        let count = count.unwrap_or_default().min(MAX_COLUMNS);
        if self.grid.len() >= count && self.grid.iter().all(|width| *width > 0.0) {
            let total: f64 = self.grid.iter().sum();
            let scale = if self.fits {
                (available / total).min(1.0)
            } else {
                1.0
            };
            return self.grid.iter().map(|width| width * scale).collect();
        }
        vec![available / count as f64; count]
    }

    fn estimated_height(&self, available: f64) -> f64 {
        let columns = self.columns(available);
        let row_height = |(index, rule): (usize, &RowRule)| {
            if rule.exact {
                return rule.least;
            }
            let cells = self
                .cells
                .iter()
                .filter(|cell| cell.row == index && cell.rows == 1);
            let heights = cells.map(|cell| {
                let width = cell.width(&columns) - self.pad.x();
                cell.story.estimated_height(width) + self.pad.y()
            });
            heights.fold(rule.least, f64::max)
        };
        self.rows.iter().enumerate().map(row_height).sum()
    }
}

impl StoryCell {
    pub(crate) fn width(&self, columns: &[f64]) -> f64 {
        columns.iter().skip(self.col).take(self.cols).sum()
    }
}

/// The width of `text` in Helvetica, the default font of the layout.
fn text_width(text: &str, style: &SpanStyle) -> f64 {
    let font = Font::pick(style.bold, style.italic, false);
    let width = |c: char| match u8::try_from(c) {
        Ok(byte) => font.glyph_width(byte),
        Err(_) if c >= '\u{2E80}' => 1000,
        Err(_) => 556,
    };
    text.chars().map(width).map(f64::from).sum::<f64>() * style.size * style.width_factor / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_continues_the_page_numbers_or_sets_its_own() {
        let section = |start| Section {
            title_page: false,
            even_and_odd: false,
            headers: HeaderSet::default(),
            footers: HeaderSet::default(),
            distance: [0.0; 2],
            page: PageGeom::default(),
            start,
            style: CounterStyle::Decimal,
        };
        let running = Running {
            sections: vec![section(None), section(None), section(Some(1))],
            stories: Vec::new(),
        };
        let next = running.first_page().after(2);
        assert_eq!((next.section, next.first, next.number), (0, false, 3));
        let second = running.start(1, next.number, true);
        assert_eq!((second.section, second.first, second.number), (1, true, 3));
        let third = running.start(2, second.after(4).number, true);
        assert_eq!((third.section, third.first, third.number), (2, true, 1));
        assert_eq!(PagePlace::from_text(&third.to_text()), Some(third));
    }
}

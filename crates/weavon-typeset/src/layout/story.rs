//! Lays out and draws the paragraphs, the tables and the floats of a Word
//! header or footer.

use std::mem::replace;

use weavon_ast::slicing::EditExt as _;
use weavon_scene::{Baseline, HAlign, HPos, HRef, VAlign, VPos, VRef};

use super::*;
use crate::display::Artifact;
use crate::source::{
    Float, FloatContent, LineRule, PagePlace, Span, SpanStyle, Story, StoryBlock, StoryCell,
    StoryImage, StoryPara, StoryTable, signed_points,
};
use crate::tags::DOCUMENT;

/// The narrowest column of a story, in points.
const MIN_COLUMN: f64 = 12.0;

/// The lines at one height of a story, each with its left edge, width and
/// alignment.
type StoryRow = Vec<(f64, f64, Align, Line)>;

struct StoryPage {
    even: bool,
    geom: PageGeom,
    number: String,
    count: String,
}

#[derive(Clone, Copy)]
pub(super) struct Column {
    pub(super) x: f64,
    pub(super) w: f64,
}

enum Shape {
    Line {
        line: Line,
        lh: f64,
        size: f64,
        align: Align,
    },
    Image(ImageView),
    Fill(Rgb),
    Edges([Option<Edge>; 4]),
}

/// A drawn part of a story. `top` is the distance from the top of the story,
/// or from the top of the page for an item that is `on_page`.
struct Item {
    shape: Shape,
    x: f64,
    top: f64,
    w: f64,
    h: f64,
    on_page: bool,
}

/// A story with a place for each of its parts.
#[derive(Default)]
struct Laid {
    items: Vec<Item>,
    height: f64,
}

impl Laid {
    fn add(&mut self, mut other: Self, down: f64, on_page: bool) {
        for item in &mut other.items {
            if !item.on_page {
                item.top += down;
                item.on_page = on_page;
            }
        }
        self.items.append(&mut other.items);
    }
}

/// The text between two tabs of a line.
struct Segment {
    tab: Option<Tab>,
    pieces: Vec<Piece>,
}

#[derive(Clone, Copy)]
enum Tab {
    Next,
    Column(Align),
}

impl Layout<'_, '_> {
    /// Draws the header and the footer of the page `index`.
    pub(super) fn story_layer(&mut self, index: usize, count: usize) -> Result<DisplayList> {
        let settings = self.s;
        let stories = &settings.source.stories;
        let place = self.page_place(index);
        self.switch_page(index);
        self.col_dx = 0.0;
        let geom = self.page_geom(index);
        self.x_ref_left = geom.left;
        let column = Column {
            x: geom.left,
            w: geom.width - geom.left - geom.right,
        };
        let page = self.story_page(place, count, geom);
        let canvas = self.canvas;
        let body = replace(self.page(), PageBuf::new(canvas));
        if let Some((story, distance)) = stories.header(place) {
            let laid = self.lay_story(story, column, &page)?;
            self.draw_story(laid, Artifact::Header, page.geom.height - distance);
        }
        if let Some((story, distance)) = stories.footer(place) {
            let laid = self.lay_story(story, column, &page)?;
            let top = distance + laid.height;
            self.draw_story(laid, Artifact::Footer, top);
        }
        self.check_size()?;
        let layer = replace(self.page(), body).fg;
        self.content_bytes = self.content_bytes.saturating_add(layer.byte_len());
        Ok(layer)
    }

    fn story_page(&self, place: PagePlace, count: usize, geom: PageGeom) -> StoryPage {
        let before = self.s.prepend_pages;
        let place = PagePlace {
            number: place.number + before as u64,
            ..place
        };
        StoryPage {
            even: place.number.is_multiple_of(2),
            geom,
            number: self.s.source.stories.number(place),
            count: (before + count + self.s.append_pages).to_string(),
        }
    }

    fn draw_story(&mut self, laid: Laid, kind: Artifact, top: f64) {
        let height = self.page_geom(self.page).height;
        self.tags.begin_artifact(kind);
        for item in laid.items {
            let top = if item.on_page { height } else { top } - item.top;
            let bottom = top - item.h;
            match item.shape {
                Shape::Line {
                    line,
                    lh,
                    size,
                    align,
                } => self.draw_line(&line, item.x, item.w, top, lh, size, align),
                Shape::Image(image) => {
                    let rect = [item.x, bottom, item.x + item.w, top];
                    self.draw_image(image, rect, &ImageAlt::Decorative, DOCUMENT);
                }
                Shape::Fill(color) => {
                    let out = self.fg(Mark::Artifact);
                    fill(out, color, item.x, bottom, item.w, item.h);
                }
                Shape::Edges(edges) => {
                    let rect = [item.x, bottom, item.w, item.h];
                    stroke_edges(self.fg(Mark::Artifact), &edges, rect, true, true);
                }
            }
        }
        let page = self.page;
        if let Some(page) = self.pages.get_mut(page) {
            self.tags.close(&mut page.fg);
        }
        self.tags.end_artifact();
    }

    fn lay_story(&mut self, story: &Story, column: Column, page: &StoryPage) -> Result<Laid> {
        let mut out = Laid::default();
        for block in &story.blocks {
            self.ctx.check_deadline()?;
            match block {
                StoryBlock::Para(para) => self.lay_para(para, column, page, &mut out)?,
                StoryBlock::Table(table) => self.lay_story_table(table, column, page, &mut out)?,
            }
        }
        Ok(out)
    }

    fn lay_para(
        &mut self,
        para: &StoryPara,
        column: Column,
        page: &StoryPage,
        out: &mut Laid,
    ) -> Result<()> {
        let format = &para.format;
        let text = Column {
            x: column.x + format.start,
            w: (column.w - format.start - format.end).max(MIN_COLUMN),
        };
        out.height += format.before;
        let top = out.height;
        let from = out.items.len();
        for (index, spans) in para.spans.split(|s| matches!(s, Span::Break)).enumerate() {
            let mut segments = vec![Segment {
                tab: None,
                pieces: Vec::new(),
            }];
            let mut size: f64 = 0.0;
            for span in spans {
                let tab = match span {
                    Span::Tab => Tab::Next,
                    Span::PositionalTab(align) => Tab::Column(*align),
                    Span::Float(float) => {
                        self.lay_float(float, column, top, page, out)?;
                        continue;
                    }
                    _ => {
                        if let Some(segment) = segments.last_mut() {
                            size = size.max(self.span_pieces(span, page, &mut segment.pieces)?);
                        }
                        continue;
                    }
                };
                segments.push(Segment {
                    tab: Some(tab),
                    pieces: Vec::new(),
                });
            }
            let size = if size > 0.0 { size } else { format.size };
            let first = if index == 0 { format.first_line } else { 0.0 };
            let lines = if segments.len() == 1 {
                self.lay_text(&segments, text, first, size, format.align)?
            } else {
                self.lay_tabs(segments, para, column, first, size)?
            };
            self.place_lines(lines, format, size, out);
        }
        let rect = |shape| Item {
            shape,
            x: text.x,
            top,
            w: text.w,
            h: out.height - top,
            on_page: false,
        };
        let back = format.fill.map(|color| rect(Shape::Fill(color)));
        let edges = rect(Shape::Edges(format.edges));
        out.items.push(edges);
        if let Some(back) = back {
            out.items.insert_at(from, back);
        }
        out.height += format.after;
        Ok(())
    }

    /// The pieces of a span with text or a picture. Returns the font size.
    fn span_pieces(&mut self, span: &Span, page: &StoryPage, out: &mut Vec<Piece>) -> Result<f64> {
        let unless_bates = |text| if self.s.has_bates { "" } else { text };
        let (text, style) = match span {
            Span::Text(text, style) => (text.as_str(), style),
            Span::PageNumber(style) => (unless_bates(page.number.as_str()), style),
            Span::PageCount(style) => (unless_bates(page.count.as_str()), style),
            Span::Picture(picture) => {
                if let Some(image) = self.story_image(&picture.image)? {
                    let style = self.style(self.s.font_size);
                    out.push(Piece::Image(Box::new(ImagePiece {
                        image,
                        width: picture.width,
                        height: picture.height,
                        alt: ImageAlt::Decorative,
                        style: self.ts.intern(&style)?,
                        size: style.size,
                        align: None,
                        baseline: Some(0.0),
                    })));
                }
                return Ok(0.0);
            }
            _ => return Ok(0.0),
        };
        let run = self.story_style(style);
        self.words(out, text, &run)?;
        Ok(style.size)
    }

    fn story_style(&mut self, span: &SpanStyle) -> RunStyle {
        let mut style = self.style_in(span.size, span.font);
        style.color = span.color;
        style.bold = span.bold;
        style.italic = span.italic;
        style.underline = span.underline;
        style.strike = span.strike;
        style.caps = span.small_caps;
        match span.baseline {
            Baseline::Super => {
                style.rise = 0.33;
                style.scale = 0.7;
            }
            Baseline::Sub => {
                style.rise = -0.15;
                style.scale = 0.7;
            }
            _ => {}
        }
        style
    }

    fn story_image(&mut self, image: &StoryImage) -> Result<Option<ImageView>> {
        let graphic = self.graphics.image(self.ctx, &image.src, "")?;
        Ok(graphic.map(|graphic| ImageView {
            index: graphic.index,
            crop: image.crop,
            ..ImageView::full(graphic.index)
        }))
    }

    fn story_lines(
        &mut self,
        pieces: &[Piece],
        w: f64,
        size: f64,
        align: Align,
    ) -> Result<Vec<Line>> {
        let dir = paragraph_base_direction(pieces, self.effective_dir());
        self.wrap_table_cell(pieces, w, size, align, dir)
    }

    /// The lines of a paragraph part with no tab. Each result is one line of
    /// the page.
    fn lay_text(
        &mut self,
        segments: &[Segment],
        column: Column,
        first: f64,
        size: f64,
        align: Align,
    ) -> Result<Vec<StoryRow>> {
        let pieces = segments.first().map(|segment| segment.pieces.as_slice());
        let pieces = pieces.unwrap_or_default();
        if pieces.is_empty() {
            return Ok(vec![Vec::new()]);
        }
        // A font that is wider than the font of Word must not split a word.
        let config = self.table_cell_break_config(f64::INFINITY, size, align);
        let (_, widest) = knuth_plass::measure_cell_bounds(pieces, config, &mut self.ts)?;
        let w = column.w.max(widest);
        let lines = self.story_lines(pieces, w, size, align)?;
        if lines.is_empty() {
            return Ok(vec![Vec::new()]);
        }
        let lines = lines.into_iter().enumerate();
        Ok(lines
            .map(|(index, line)| {
                let first = if index == 0 { first } else { 0.0 };
                vec![(column.x + first, w - first, align, line)]
            })
            .collect())
    }

    /// The lines of a paragraph part with tabs. Only the text after the last
    /// tab can take more than one line.
    fn lay_tabs(
        &mut self,
        segments: Vec<Segment>,
        para: &StoryPara,
        column: Column,
        first: f64,
        size: f64,
    ) -> Result<Vec<StoryRow>> {
        let format = &para.format;
        let end = column.w - format.end;
        let mut cursor = format.start + first;
        let mut out = vec![Vec::new()];
        let mut moves = matches!(format.align, Align::Center | Align::End);
        let last = segments.len() - 1;
        for (index, segment) in segments.into_iter().enumerate() {
            let lines = self.story_lines(&segment.pieces, f64::INFINITY, size, Align::Left)?;
            let mut lines = lines.into_iter();
            let line = lines.next();
            let width = line.as_ref().map_or(0.0, |line| line.width);
            let (mut stop, align) = match segment.tab {
                None => (cursor, Align::Start),
                Some(Tab::Next) => self.next_stop(para, cursor),
                Some(Tab::Column(Align::Center)) => (column.w / 2.0, Align::Center),
                Some(Tab::Column(Align::End)) => (column.w, Align::End),
                Some(Tab::Column(_)) => (0.0, Align::Start),
            };
            moves &= align == Align::Start;
            // Word starts a new line when the text has passed the tab stop, or
            // when the stop is after the end of the column.
            let past = stop < cursor || (align == Align::Start && stop > end);
            let used = out.last().is_some_and(|row| !row.is_empty());
            if past && used && !segment.pieces.is_empty() {
                out.push(Vec::new());
                cursor = format.start.min(stop);
                if align == Align::Start {
                    stop = cursor;
                }
            }
            let start = match align {
                Align::Center => stop - width / 2.0,
                Align::End => stop - width,
                _ => stop,
            };
            let start = start.max(cursor);
            let room = end - start;
            if index == last && align == Align::Start && width > room && room > MIN_COLUMN {
                let lines = self.story_lines(&segment.pieces, room, size, Align::Left)?;
                for (k, line) in lines.into_iter().enumerate() {
                    if k > 0 {
                        out.push(Vec::new());
                    }
                    if let Some(row) = out.last_mut() {
                        row.push((column.x + start, room, Align::Left, line));
                    }
                }
                return Ok(out);
            }
            if let (Some(row), Some(line)) = (out.last_mut(), line) {
                row.push((column.x + start, width, Align::Left, line));
            }
            cursor = start + width;
        }
        if moves {
            let part = if format.align == Align::Center {
                0.5
            } else {
                1.0
            };
            let shift = ((end - cursor) * part).max(0.0);
            for (x, ..) in out.iter_mut().flatten() {
                *x += shift;
            }
        }
        Ok(out)
    }

    fn next_stop(&self, para: &StoryPara, cursor: f64) -> (f64, Align) {
        let after = |stop: &f64| *stop > cursor + 0.01;
        let own = para.tabs.iter().copied().find(|(stop, _)| after(stop));
        let hanging = Some(para.format.start).filter(after);
        match (own, hanging) {
            (Some(own), Some(start)) if start < own.0 => (start, Align::Start),
            (Some(own), _) => own,
            (None, Some(start)) => (start, Align::Start),
            (None, None) => {
                let step = self.s.source.tab.max(1.0);
                (((cursor / step).floor() + 1.0) * step, Align::Start)
            }
        }
    }

    fn place_lines(&self, rows: Vec<StoryRow>, format: &BlockFormat, size: f64, out: &mut Laid) {
        let exact = matches!(format.line, LineRule::Exact(_));
        let lh = format.line_height_at(size);
        for row in rows {
            let extra = |(above, below): (f64, f64), line: &Line| {
                let extra = line.line_vertical_extra(size, lh, &self.ts);
                (above.max(extra.0), below.max(extra.1))
            };
            let lines = row.iter().map(|(.., line)| line);
            let (above, below) = if exact {
                (0.0, 0.0)
            } else {
                lines.fold((0.0, 0.0), extra)
            };
            let top = out.height + above;
            out.items
                .extend(row.into_iter().map(|(x, w, align, line)| Item {
                    shape: Shape::Line {
                        line,
                        lh,
                        size,
                        align,
                    },
                    x,
                    top,
                    w,
                    h: lh,
                    on_page: false,
                }));
            out.height = top + lh + below;
        }
    }

    fn lay_float(
        &mut self,
        float: &Float,
        column: Column,
        para_top: f64,
        page: &StoryPage,
        out: &mut Laid,
    ) -> Result<()> {
        let geom = &page.geom;
        let (vertical, on_page) = vertical(float.position.v);
        let (x, top) = placed(
            float.position.h,
            vertical,
            (float.width, float.height),
            column,
            geom,
            para_top,
            (float.mode, float.wrap, page.even),
        );
        let x = x + float.offset.0;
        let top = top + float.offset.1;
        let frame = |shape| Item {
            shape,
            x,
            top,
            w: float.width,
            h: float.height,
            on_page,
        };
        match &float.content {
            FloatContent::Picture(image) => {
                if let Some(image) = self.story_image(image)? {
                    out.items.push(frame(Shape::Image(image)));
                }
            }
            FloatContent::TextBox {
                story,
                pad,
                fill,
                line,
            } => {
                let inner = Column {
                    x: x + pad.start,
                    w: (float.width - pad.x()).max(MIN_COLUMN),
                };
                let laid = self.lay_story(story, inner, page)?;
                let back = fill.map(|color| frame(Shape::Fill(color)));
                out.items.extend(back);
                out.items.push(frame(Shape::Edges([*line; 4])));
                out.add(laid, top + pad.top, on_page);
            }
        }
        Ok(())
    }

    fn lay_story_table(
        &mut self,
        table: &StoryTable,
        column: Column,
        page: &StoryPage,
        out: &mut Laid,
    ) -> Result<()> {
        let pad = table.pad;
        let columns = table.columns(column.w);
        let left = table.place.left(column.x, column.w, columns.iter().sum());
        let mut cells = Vec::with_capacity(table.cells.len());
        let mut heights: Vec<f64> = table.rows.iter().map(|row| row.least).collect();
        for cell in &table.cells {
            let start: f64 = columns.iter().take(cell.col).sum();
            let inner = Column {
                x: left + start + pad.start,
                w: (cell.width(&columns) - pad.x()).max(MIN_COLUMN),
            };
            let laid = self.lay_story(&cell.story, inner, page)?;
            cells.push((cell, left + start, laid));
        }
        cells.sort_cold_by_key(|(cell, ..)| cell.row + cell.rows);
        for (cell, _, laid) in &cells {
            let last = cell.row + cell.rows.max(1) - 1;
            let above: f64 = rows_height(&heights, cell.row, last);
            let exact = table.rows.get(last).is_some_and(|row| row.exact);
            if let Some(height) = heights.get_mut(last).filter(|_| !exact) {
                *height = height.max(laid.height + pad.y() - above);
            }
        }
        let top = out.height;
        for (cell, x, laid) in cells {
            let StoryCell {
                row, rows, format, ..
            } = cell;
            let cell_top = top + rows_height(&heights, 0, *row);
            let height = rows_height(&heights, *row, row + rows);
            let rect = |shape| Item {
                shape,
                x,
                top: cell_top,
                w: cell.width(&columns),
                h: height,
                on_page: false,
            };
            out.items
                .extend(format.fill.map(|color| rect(Shape::Fill(color))));
            let free = (height - pad.y() - laid.height).max(0.0);
            out.add(laid, cell_top + pad.top + format.valign * free, false);
            out.items.push(rect(Shape::Edges(format.edges)));
        }
        out.height = top + heights.iter().sum::<f64>();
        Ok(())
    }
}

fn rows_height(heights: &[f64], from: usize, to: usize) -> f64 {
    heights
        .get(from..to.min(heights.len()))
        .unwrap_or_default()
        .iter()
        .sum()
}

/// The left edge of a float that is `width` wide.
pub(super) fn float_x(place: HPos, width: f64, column: Column, geom: &PageGeom) -> f64 {
    placed(
        place,
        (draw::VerticalBase::Page, draw::Position::Offset(Emu::ZERO)),
        (width, 0.0),
        column,
        geom,
        0.0,
        (12, weavon_scene::Wrap::Square, false),
    )
    .0
}

use weavon_office_layout_rules::{CompatMode, drawing_wrap as draw, units::Emu};
fn emu(pt: f64) -> Emu {
    Emu((pt * 12700.0).round() as i64)
}
fn horizontal(place: HPos) -> (draw::HorizontalBase, draw::Position) {
    use draw::{Align, HorizontalBase as Base, Position};
    let (from, position) = match place {
        HPos::Offset { from, by } => (from, Position::Offset(emu(signed_points(by)))),
        HPos::Align { from, align } => (
            from,
            Position::Align(match align {
                HAlign::Center => Align::Center,
                HAlign::Right => Align::End,
                HAlign::Inside => Align::Inside,
                HAlign::Outside => Align::Outside,
                _ => Align::Start,
            }),
        ),
        HPos::Pct { from, pct } => (from, Position::Percent(i64::from(pct.get()))),
        _ => (HRef::Column, Position::Offset(Emu::ZERO)),
    };
    let base = match from {
        HRef::Page => Base::Page,
        HRef::Margin => Base::Margin,
        HRef::Character => Base::Character,
        HRef::LeftMargin => Base::LeftMargin,
        HRef::RightMargin => Base::RightMargin,
        HRef::InsideMargin => Base::InsideMargin,
        HRef::OutsideMargin => Base::OutsideMargin,
        _ => Base::Column,
    };
    (base, position)
}
fn vertical(place: VPos) -> ((draw::VerticalBase, draw::Position), bool) {
    use draw::{Align, Position, VerticalBase as Base};
    let (from, position) = match place {
        VPos::Offset { from, by } => (from, Position::Offset(emu(signed_points(by)))),
        VPos::Align { from, align } => (
            from,
            Position::Align(match align {
                VAlign::Center => Align::Center,
                VAlign::Bottom => Align::End,
                VAlign::Inside => Align::Inside,
                VAlign::Outside => Align::Outside,
                _ => Align::Start,
            }),
        ),
        VPos::Pct { from, pct } => (from, Position::Percent(i64::from(pct.get()))),
        _ => (VRef::Paragraph, Position::Offset(Emu::ZERO)),
    };
    let base = match from {
        VRef::Page => Base::Page,
        VRef::Margin => Base::Margin,
        VRef::Line => Base::Line,
        VRef::TopMargin => Base::TopMargin,
        VRef::BottomMargin => Base::BottomMargin,
        VRef::InsideMargin => Base::InsideMargin,
        VRef::OutsideMargin => Base::OutsideMargin,
        _ => Base::Paragraph,
    };
    (
        (base, position),
        !matches!(base, Base::Paragraph | Base::Line),
    )
}
fn placed(
    place: HPos,
    vertical: (draw::VerticalBase, draw::Position),
    size: (f64, f64),
    column: Column,
    geom: &PageGeom,
    para_top: f64,
    (mode, wrap, even): (u8, weavon_scene::Wrap, bool),
) -> (f64, f64) {
    use draw::wrap::Wrap;
    let page = draw::Page {
        size: draw::Size {
            width: emu(geom.width),
            height: emu(geom.height),
        },
        text: draw::Rect {
            left: emu(geom.left),
            right: emu(geom.width - geom.right),
            top: emu(geom.top),
            bottom: emu(geom.height - geom.bottom),
        },
        even,
    };
    let anchor = draw::Anchor {
        column_left: emu(column.x),
        column_width: emu(column.w),
        character: emu(column.x),
        paragraph_top: emu(para_top),
        line_top: emu(para_top),
        ..Default::default()
    };
    let wrap = match wrap {
        weavon_scene::Wrap::None { behind } => Wrap::None { behind },
        weavon_scene::Wrap::Tight => Wrap::Tight,
        weavon_scene::Wrap::Through => Wrap::Through,
        weavon_scene::Wrap::TopAndBottom => Wrap::TopAndBottom,
        _ => Wrap::Square,
    };
    let drawing = draw::Anchored {
        size: draw::Size {
            width: emu(size.0),
            height: emu(size.1),
        },
        horizontal: horizontal(place),
        vertical,
        wrap,
        distances: Default::default(),
    };
    let rect = drawing.place(CompatMode(mode), &page, &anchor);
    (rect.left.to_points(), rect.top.to_points())
}

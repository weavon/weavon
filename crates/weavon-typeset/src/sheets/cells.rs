//! The text of a cell.

use std::collections::HashMap;

use weavon_scene::{
    CellHAlign, CellPos, CellRotation, CellText, CellVAlign, CellValue, ColIx, GridIndex,
    RowHeight, RowIx, SheetCell, SheetSection, SheetStyle, Span,
};

use super::style::{self, Styles};
use super::{column_width, pane::Pane};
use crate::PdfResult as Result;
use crate::layout::{Align, grapheme_clusters};
use crate::slides::stage::{Area, BLACK, Stage};
use crate::slides::text::{self, Laid, Para, Piece, Tagging, advance};

/// The space between the sides of a cell and its text, in points.
const PAD: f64 = 2.0;
/// The space between the bottom of a cell and its text, in points.
const PAD_BOTTOM: f64 = 1.0;
/// The part of a row that its text leaves empty, in points.
const ROW_GAP: f64 = 1.5;
/// The width of one step of an indent, in points.
const INDENT: f64 = 6.75;
/// The smallest scale of a number that is a little wider than its cell. The
/// font of the file and its substitute can have different widths.
const SHRINK_LIMIT: f64 = 0.85;
/// A width without a limit, in points.
const OPEN: f64 = 1.0e6;

pub(super) fn has_text(cell: &SheetCell) -> bool {
    match &cell.text {
        CellText::Plain { text } => !text.is_empty(),
        CellText::Rich { runs } => runs.get().iter().any(|run| !run.text.is_empty()),
        _ => false,
    }
}

/// The parts of a style that change the layout of the text.
struct Shape {
    wrap: bool,
    align: Align,
    /// The space at the start edge and the end edge, in points.
    sides: (f64, f64),
}

impl Shape {
    fn of(style: Option<&SheetStyle>, value: CellValue, scale: f64) -> Self {
        let align = style::align(style, value);
        let indent = style.map_or(0.0, |style| f64::from(style.indent) * INDENT * scale);
        let pad = PAD * scale;
        Self {
            wrap: style.is_some_and(|style| {
                style.wrap
                    || matches!(style.h, CellHAlign::Justify | CellHAlign::Distributed)
                    || matches!(style.v, CellVAlign::Justify | CellVAlign::Distributed)
            }),
            align,
            sides: match align {
                Align::Right | Align::End => (pad, pad + indent),
                Align::Center => (pad, pad),
                _ => (pad + indent, pad),
            },
        }
    }

    fn width(&self, cell: f64) -> f64 {
        (cell - self.sides.0 - self.sides.1).max(1.0)
    }
}

fn angle(style: Option<&SheetStyle>) -> f64 {
    match style.map(|style| style.rotation) {
        Some(CellRotation::Turned { angle }) => f64::from(angle.get()),
        _ => 0.0,
    }
}

/// The text of a cell as a paragraph. A line break in the text starts a line.
fn para(
    stage: &mut Stage,
    styles: &Styles,
    cell: &SheetCell,
    style: Option<&SheetStyle>,
    align: Align,
    scale: f64,
) -> Result<Para> {
    let scene = stage.scene;
    let strut = match style {
        Some(style) => stage.look(scene.run_format(style.font), scale)?,
        None => {
            let mut look = styles.look;
            look.size *= scale;
            look
        }
    };
    let mut para = Para::new(align, strut);
    let mut add = |text: &str, look| {
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                para.pieces.push(Piece::Break);
            }
            let line = line.trim_end_matches('\r');
            if !line.is_empty() {
                para.pieces.push(Piece::Text(line.to_owned(), look));
            }
        }
    };
    match &cell.text {
        CellText::Plain { text } => add(text, strut),
        CellText::Rich { runs } => {
            for run in runs.get() {
                let look = stage.look(scene.run_format(run.format), scale)?;
                add(&run.text, look);
            }
        }
        _ => {}
    }
    Ok(para)
}

fn is_merged(sheet: &SheetSection, pos: CellPos) -> bool {
    let merges = sheet.grid.merges();
    merges
        .binary_search_by_key(&pos, |merge| merge.first())
        .is_ok()
}

/// The heights of the rows whose text needs more than one line, or a larger
/// font than the row has.
pub(super) fn row_heights(
    stage: &mut Stage,
    sheet: &SheetSection,
    styles: &Styles,
    span: Span<RowIx>,
) -> Result<HashMap<u32, f64>> {
    let scene = stage.scene;
    let mut out: HashMap<u32, f64> = HashMap::new();
    let cells = sheet.grid.cells();
    let first = cells.partition_point(|cell| cell.pos.row < span.first());
    for cell in cells.get(first..).unwrap_or_default() {
        if cell.pos.row > span.last() {
            break;
        }
        let height = sheet.rows.at(cell.pos.row).map(|band| band.size);
        if matches!(height, Some(RowHeight::Exact { .. })) || !has_text(cell) {
            continue;
        }
        let style = style::at(scene, sheet, cell.pos, Some(cell));
        let shape = Shape::of(style, cell.value, 1.0);
        let lines = shape.wrap || has_line_break(cell);
        // The program that wrote the file knows the height of one line.
        let known = matches!(height, Some(RowHeight::AtLeast { .. })) && !lines;
        if known || angle(style) != 0.0 || is_merged(sheet, cell.pos) {
            continue;
        }
        let para = para(stage, styles, cell, style, shape.align, 1.0)?;
        let width = shape.width(column_width(sheet, styles, cell.pos.col.get()));
        let laid = text::lay_out(stage, &[para], width, shape.wrap);
        let need = laid.height + ROW_GAP;
        if laid.line_count() > 1 || !matches!(height, Some(RowHeight::AtLeast { .. })) {
            let height = out.entry(cell.pos.row.get()).or_default();
            *height = height.max(need);
        }
    }
    Ok(out)
}

fn has_line_break(cell: &SheetCell) -> bool {
    match &cell.text {
        CellText::Plain { text } => text.contains('\n'),
        CellText::Rich { runs } => runs.get().iter().any(|run| run.text.contains('\n')),
        _ => false,
    }
}

/// Returns `true` for a text that continues over the empty cells beside it.
fn overflows(cell: &SheetCell, style: Option<&SheetStyle>, shape: &Shape) -> bool {
    let keeps = style.is_some_and(|style| style.shrink || style.h == CellHAlign::Fill);
    cell.value == CellValue::Text && !shape.wrap && !keeps && angle(style) == 0.0
}

/// The last column that the text of the last cell of a row reaches.
pub(super) fn end_of_text(
    stage: &mut Stage,
    sheet: &SheetSection,
    styles: &Styles,
    cell: &SheetCell,
) -> Result<ColIx> {
    let col = cell.pos.col;
    let style = style::at(stage.scene, sheet, cell.pos, Some(cell));
    let shape = Shape::of(style, cell.value, 1.0);
    let to_the_right = matches!(shape.align, Align::Start | Align::Left);
    if !overflows(cell, style, &shape) || !to_the_right || is_merged(sheet, cell.pos) {
        return Ok(col);
    }
    let para = para(stage, styles, cell, style, shape.align, 1.0)?;
    let laid = text::lay_out(stage, &[para], OPEN, false);
    let mut left = laid.width + shape.sides.0 - column_width(sheet, styles, col.get());
    let mut last = col;
    while left > 0.0
        && let Some(next) = ColIx::new(last.get() + 1)
    {
        last = next;
        left -= column_width(sheet, styles, last.get());
    }
    Ok(last)
}

/// The place of a cell on a page.
pub(super) struct Place {
    /// The full area of the cell or of its merged range.
    pub(super) area: Area,
    /// The left and the right limit of a text that is wider than the cell.
    pub(super) limits: (f64, f64),
}

/// Draws the text of a cell. Returns without a mark when the text has no part
/// in the pane.
pub(super) fn draw(
    stage: &mut Stage,
    styles: &Styles,
    pane: &Pane,
    cell: &SheetCell,
    place: &Place,
) -> Result<()> {
    let scene = stage.scene;
    let Place { area, limits } = place;
    let style = style::at(scene, pane.sheet, cell.pos, Some(cell));
    let mut shape = Shape::of(style, cell.value, pane.scale);
    let mut para = para(stage, styles, cell, style, shape.align, pane.scale)?;
    let link = pane.links.get(&cell.pos).copied();
    for piece in &mut para.pieces {
        if let Piece::Text(_, look) = piece {
            look.link = link;
            if pane.sheet.page.black_and_white {
                (look.color, look.highlight) = (BLACK, None);
            }
        }
    }
    if style.is_some_and(|style| style.rotation == CellRotation::Stacked) {
        stack(&mut para);
        shape.wrap = false;
    }
    let turn = angle(style);
    if turn != 0.0 {
        return draw_turned(stage, pane, &para, &shape, style, *area, turn);
    }
    let width = shape.width(area.w);
    let mut laid = text::lay_out(stage, std::slice::from_ref(&para), width, shape.wrap);
    if laid.width > width && !shape.wrap {
        let number = matches!(cell.value, CellValue::Number { .. });
        if number {
            fit_number(stage, &mut para, cell, style, width, laid.width);
        } else if style.is_some_and(|style| style.shrink) {
            resize(&mut para, width / laid.width);
        }
        laid = text::lay_out(stage, std::slice::from_ref(&para), width, false);
    }
    if style.is_some_and(|style| style.h == CellHAlign::Fill) && laid.width > 0.0 {
        let times = (width / laid.width).floor().clamp(1.0, 256.0) as usize;
        para.pieces = std::iter::repeat_n(para.pieces, times).flatten().collect();
        laid = text::lay_out(stage, std::slice::from_ref(&para), width, false);
    }
    let above = style::free_above(style);
    let free = area.h - laid.height - PAD_BOTTOM * pane.scale;
    let text = Area::new(
        area.x + shape.sides.0,
        area.y + free * above,
        width,
        laid.height,
    );
    let mut visible = *area;
    if laid.width > width && overflows(cell, style, &shape) {
        let (left, right) = *limits;
        visible = Area::new(left, area.y, right - left, area.h);
    }
    let Some(shown) = visible.intersect(&pane.area) else {
        return Ok(());
    };
    // The box of the drawn text, for the choice of a clip.
    let over = laid.width - width;
    let (before, after) = match shape.align {
        Align::Right | Align::End => (over, 0.0),
        Align::Center => (over / 2.0, over / 2.0),
        _ => (0.0, over),
    };
    let inked = Area::new(
        text.x - before.max(0.0),
        text.y,
        text.w + before.max(0.0) + after.max(0.0),
        text.h,
    );
    if inked.intersect(&shown).is_none() {
        return Ok(());
    }
    let inside = inked.x >= shown.x - 0.01
        && inked.right() <= shown.right() + 0.01
        && inked.y >= shown.y - 0.01
        && inked.bottom() <= shown.bottom() + 0.01;
    draw_laid(stage, &laid, text, (!inside).then_some(shown))
}

fn draw_laid(stage: &mut Stage, laid: &Laid, area: Area, clip: Option<Area>) -> Result<()> {
    let body = |stage: &mut Stage| {
        text::draw(stage, laid, area, Tagging::Inside);
        Ok(())
    };
    match clip {
        Some(clip) => stage.clipped(clip, body),
        None => body(stage),
    }
}

fn draw_turned(
    stage: &mut Stage,
    pane: &Pane,
    para: &Para,
    shape: &Shape,
    style: Option<&SheetStyle>,
    area: Area,
    turn: f64,
) -> Result<()> {
    let Some(shown) = area.intersect(&pane.area) else {
        return Ok(());
    };
    let (sin, cos) = turn.to_radians().sin_cos();
    // A text that goes straight up wraps at the height of the cell.
    let wrap = shape.wrap && cos.abs() < 0.01;
    let room = if wrap { shape.width(area.h) } else { OPEN };
    let laid = text::lay_out(stage, std::slice::from_ref(para), room, wrap);
    let laid = if wrap {
        laid
    } else {
        text::lay_out(stage, std::slice::from_ref(para), laid.width, false)
    };
    let (w, h) = (laid.width, laid.height);
    let bounds = (w * cos.abs() + h * sin.abs(), w * sin.abs() + h * cos.abs());
    let pad = PAD * pane.scale;
    let free = (area.w - bounds.0, area.h - bounds.1);
    let across = match shape.align {
        Align::Left => pad,
        Align::Right | Align::End => free.0 - pad,
        _ => free.0 / 2.0,
    };
    let center = (
        area.x + across + bounds.0 / 2.0,
        area.y + pad + (free.1 - 2.0 * pad) * style::free_above(style) + bounds.1 / 2.0,
    );
    stage.clipped(shown, |stage| {
        stage.turned(-turn, center, |stage| {
            let text = Area::new(center.0 - w / 2.0, center.1 - h / 2.0, w, h);
            draw_laid(stage, &laid, text, None)
        })
    })
}

/// Puts each character on its own line.
fn stack(para: &mut Para) {
    let mut pieces = Vec::new();
    for piece in &para.pieces {
        let Piece::Text(text, look) = piece else {
            continue;
        };
        for cluster in grapheme_clusters(text) {
            if !pieces.is_empty() {
                pieces.push(Piece::Break);
            }
            pieces.push(Piece::Text(cluster.to_owned(), *look));
        }
    }
    para.pieces = pieces;
    para.align = Align::Center;
}

fn resize(para: &mut Para, scale: f64) {
    for piece in &mut para.pieces {
        if let Piece::Text(_, look) = piece {
            look.size *= scale;
        }
    }
}

/// Makes a number fit in its cell. A number in the general format loses
/// decimals. A number that still does not fit shows as `#` characters.
fn fit_number(
    stage: &mut Stage,
    para: &mut Para,
    cell: &SheetCell,
    style: Option<&SheetStyle>,
    width: f64,
    used: f64,
) {
    let look = match para.pieces.first() {
        Some(Piece::Text(_, look)) => *look,
        _ => para.strut,
    };
    let general = style
        .and_then(|style| style.number_format.as_deref())
        .is_none_or(|code| code.eq_ignore_ascii_case("general"));
    if let (true, CellValue::Number { value }) = (general, cell.value) {
        let shorter = (0..10)
            .rev()
            .map(|digits| format!("{value:.digits$}"))
            .find(|text| advance(stage, text, &look) <= width);
        if let Some(text) = shorter {
            let text = match text.split_once('.') {
                Some(_) => text.trim_end_matches('0').trim_end_matches('.').to_owned(),
                None => text,
            };
            para.pieces = vec![Piece::Text(text, look)];
            return;
        }
    }
    if used * SHRINK_LIMIT <= width {
        resize(para, width / used * 0.999);
        return;
    }
    let mark = advance(stage, "#", &look);
    let count = (width / mark).floor().clamp(1.0, 256.0) as usize;
    para.pieces = vec![Piece::Text("#".repeat(count), look)];
}

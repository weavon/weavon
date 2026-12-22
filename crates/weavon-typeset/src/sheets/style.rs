//! The style of each cell, from the cell, its row or its column.

use weavon_scene::{
    Border, CellHAlign, CellPos, CellVAlign, CellValue, SceneDoc, SheetCell, SheetSection,
    SheetStyle, SheetStyleId,
};

use super::digit_pixels;
use crate::PdfResult as Result;
use crate::layout::Align;
use crate::slides::stage::{Look, Stage, points};

/// The sizes that come from the default font of the workbook.
pub(super) struct Styles {
    /// The width of the widest digit of the default font, in pixels.
    pub(super) digit_pixels: f64,
    /// The height of a row without its own height, in points.
    pub(super) default_height: f64,
    /// The look of text without a style.
    pub(super) look: Look,
}

impl Styles {
    pub(super) fn new(stage: &mut Stage) -> Result<Self> {
        let scene = stage.scene;
        let format = scene.run_format(scene.defaults().run);
        let look = stage.look(format, 1.0)?;
        let name = format.fonts.ascii.map(|font| &*scene.font(font).name);
        let size = points(format.size.get());
        Ok(Self {
            digit_pixels: digit_pixels(name.unwrap_or("Calibri"), format.size.get()),
            // Excel gives 15 points to a font of 11 points, in steps of a
            // pixel.
            default_height: ((size * 1.22 + 1.5) / 0.75).round() * 0.75,
            look,
        })
    }
}

/// The style that a conditional format gives to `cell`, or its own style.
pub(super) fn of_cell(cell: &SheetCell) -> Option<SheetStyleId> {
    let conditional = cell.conditional.as_ref().and_then(|format| format.style);
    conditional.or(cell.style)
}

/// The style of the cell at `pos`, which can be a cell without content.
pub(super) fn at<'s>(
    scene: &'s SceneDoc,
    sheet: &SheetSection,
    pos: CellPos,
    cell: Option<&SheetCell>,
) -> Option<&'s SheetStyle> {
    let own = cell.and_then(of_cell);
    own.or_else(|| sheet.rows.at(pos.row).and_then(|band| band.style))
        .or_else(|| sheet.columns.at(pos.col).and_then(|band| band.style))
        .map(|id| scene.sheet_style(id))
}

pub(super) fn has_borders(style: &SheetStyle) -> bool {
    let b = &style.borders;
    [
        b.top,
        b.bottom,
        b.start,
        b.end,
        b.diagonal_down,
        b.diagonal_up,
    ]
    .iter()
    .any(Option::is_some)
}

/// Returns `true` for a cell with a fill or a border.
pub(super) fn is_visible(scene: &SceneDoc, cell: &SheetCell) -> bool {
    of_cell(cell)
        .map(|id| scene.sheet_style(id))
        .is_some_and(|style| style.fill.is_some() || has_borders(style))
}

/// The alignment of the text of a cell. Without its own alignment, a number is
/// at the right, and a truth value and an error are in the center.
pub(super) fn align(style: Option<&SheetStyle>, value: CellValue) -> Align {
    match style.map_or(CellHAlign::General, |style| style.h) {
        CellHAlign::Center | CellHAlign::CenterAcross => Align::Center,
        CellHAlign::Right => Align::Right,
        CellHAlign::Justify | CellHAlign::Distributed => Align::Justify,
        CellHAlign::Left | CellHAlign::Fill => Align::Left,
        _ => match value {
            CellValue::Number { .. } => Align::Right,
            CellValue::Bool { .. } | CellValue::Error => Align::Center,
            _ => Align::Start,
        },
    }
}

/// The part of the free height above the text of a cell.
pub(super) fn free_above(style: Option<&SheetStyle>) -> f64 {
    match style.map_or(CellVAlign::Bottom, |style| style.v) {
        CellVAlign::Top | CellVAlign::Justify | CellVAlign::Distributed => 0.0,
        CellVAlign::Center => 0.5,
        _ => 1.0,
    }
}

/// The order of two borders on the same line. The heavier one shows.
pub(super) fn weight(border: &Border) -> (u64, bool) {
    let solid = border.style.basic() == weavon_scene::BasicBorder::Solid;
    (border.width.half_emu(), solid)
}

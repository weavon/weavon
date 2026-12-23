use std::ops::Range;

use weavon_scene::{
    CellRange, ColorRef, DataBar, Fill, Fraction, Gradient, GradientPath, GradientStop,
    GradientStops, GridIndex as _, Paint,
};

use super::contents::indexes_of;
use super::icon;
use super::pane::Pane;
use super::strips::{MergeStyle, Strips};
use super::track::Track;
use super::work::{PATH, TEXT, Work};
use crate::PdfResult as Result;
use crate::font::Rgb;
use crate::slides::paint::fill_area;
use crate::slides::stage::{Area, Stage, WHITE, part};

struct Patch {
    rows: Range<u32>,
    cols: Range<u32>,
    color: Rgb,
}

/// Joins the cells of one color where possible, because some PDF viewers show a
/// thin line between two rectangles that touch.
pub(super) fn draw(stage: &mut Stage, pane: &Pane, work: &mut Work) -> Result<()> {
    let bounds = (pane.rows.shown.bounds(), pane.cols.shown.bounds());
    let mut strips = Strips::new(
        stage.context,
        stage.scene,
        pane.contents,
        bounds,
        MergeStyle::OfFirstCell,
        work,
    )?;
    let mut open: Vec<Patch> = Vec::new();
    let mut formats = Vec::new();
    while let Some((rows, parts)) = strips.next(stage.context, work)? {
        let Some(rows) = pane.rows.shown.trim(&rows) else {
            continue;
        };
        let mut runs: Vec<Patch> = Vec::with_capacity(parts.len());
        for part in parts {
            let Some(cols) = pane.cols.shown.trim(&part.cols) else {
                continue;
            };
            if let Some(cell) = part.cell
                && let Some(format) = &cell.conditional
            {
                let own = CellRange::new(cell.pos, cell.pos);
                let range = *part.merge.unwrap_or(&own);
                let row = pane.rows.track.first_shown(range.rows.first().get());
                let col = pane.cols.track.first_shown(range.cols.first().get());
                if row.is_some_and(|row| rows.contains(&row))
                    && col.is_some_and(|col| cols.contains(&col))
                {
                    formats.push((range, format));
                }
            }
            match part.style.and_then(|style| style.fill.as_ref()) {
                Some(Fill::Solid { paint }) => {
                    let (color, _) = stage.paint(paint, WHITE);
                    match runs.last_mut() {
                        Some(run)
                            if run.color == color
                                && touch(pane.cols.track, run.cols.end, cols.start) =>
                        {
                            run.cols.end = cols.end;
                        }
                        _ => runs.push(Patch {
                            rows: rows.clone(),
                            cols,
                            color,
                        }),
                    }
                }
                Some(fill) => {
                    for row in pane.rows.shown.each(&rows) {
                        for col in pane.cols.shown.each(&cols) {
                            work.draw(stage.context, TEXT)?;
                            if let Some(area) = pane.shown_area(&(row..row + 1), &(col..col + 1)) {
                                fill_area(stage, area, fill)?;
                            }
                        }
                    }
                }
                None => {}
            }
        }
        let mut above = std::mem::take(&mut open).into_iter().peekable();
        for run in &mut runs {
            while let Some(patch) = above.next_if(|patch| patch.cols.start <= run.cols.start) {
                if patch.cols == run.cols
                    && patch.color == run.color
                    && touch(pane.rows.track, patch.rows.end, run.rows.start)
                {
                    run.rows.start = patch.rows.start;
                } else {
                    fill(stage, pane, &patch, work)?;
                }
            }
        }
        for patch in above {
            fill(stage, pane, &patch, work)?;
        }
        open = runs;
    }
    for patch in &open {
        fill(stage, pane, patch, work)?;
    }
    for (range, format) in formats {
        work.draw(stage.context, TEXT)?;
        let area = pane.area_of(&indexes_of(range.rows), &indexes_of(range.cols));
        if let Some(bar) = &format.bar {
            draw_bar(stage, pane, area, bar)?;
        }
        if let Some(icon) = &format.icon {
            icon::draw(stage, pane.scale, area, icon)?;
        }
    }
    Ok(())
}

fn touch(track: &Track, end: u32, start: u32) -> bool {
    (track.start(start) - track.start(end)).abs() < 0.01
}

fn fill(stage: &mut Stage, pane: &Pane, patch: &Patch, work: &mut Work) -> Result<()> {
    if let Some(area) = pane.shown_area(&patch.rows, &patch.cols) {
        work.draw(stage.context, PATH)?;
        stage.fill(area, patch.color);
    }
    Ok(())
}

fn draw_bar(stage: &mut Stage, pane: &Pane, cell: Area, bar: &DataBar) -> Result<()> {
    let inset = 1.0 * pane.scale;
    let width = (cell.w - 2.0 * inset).max(0.0);
    let (axis, end) = (part(bar.axis) * width, part(bar.end) * width);
    let area = Area::new(
        cell.x + inset + axis.min(end),
        cell.y + inset,
        (end - axis).abs(),
        cell.h - 2.0 * inset,
    );
    let Some(area) = area.intersect(&pane.area) else {
        return Ok(());
    };
    let (color, _) = stage.paint(&bar.paint, WHITE);
    let light = color.map(|channel| channel + (1.0 - channel) * 0.85);
    let stops = [(0, color), (Fraction::FULL.get(), light)].map(|(at, color)| {
        let [r, g, b] = color.map(|channel| (channel * 255.0).round() as u8);
        let color = ColorRef::Rgb {
            color: weavon_scene::Color::rgb(r, g, b),
        };
        GradientStop::new(Fraction::new(at).unwrap_or_default(), Paint::new(color))
    });
    match GradientStops::from_source(stops.to_vec()) {
        Some(stops) if bar.gradient => {
            let mut angle = weavon_scene::Rotation::default();
            if end < axis {
                angle.angle = 180 * 60_000;
            }
            let path = GradientPath::Linear {
                angle,
                scaled: false,
            };
            let gradient = Gradient::new(stops, path);
            fill_area(stage, area, &Fill::Gradient { gradient })
        }
        _ => {
            stage.fill(area, color);
            Ok(())
        }
    }
}

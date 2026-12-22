//! The icons of conditional formats.

use weavon_scene::{Adjust, CellIcon, Geometry, PrstGeom};

use crate::PdfResult as Result;
use crate::display::{Cap, Join, PaintOp, Pen};
use crate::font::Rgb;
use crate::slides::outline::{Outline, Step};
use crate::slides::stage::{Area, Stage, WHITE};

const RED: Rgb = [0.85, 0.24, 0.22];
const YELLOW: Rgb = [0.95, 0.71, 0.13];
const GREEN: Rgb = [0.30, 0.65, 0.33];
const GRAY: Rgb = [0.45; 3];
const PALE: Rgb = [0.82; 3];
/// The height of an icon at full scale, in points.
const SIZE: f64 = 9.0;

/// Draws an icon at the left side of a cell. The set has the name of
/// `ST_IconSetType`, which starts with the number of its icons.
pub(super) fn draw(stage: &mut Stage, scale: f64, cell: Area, icon: &CellIcon) -> Result<()> {
    let name = icon.set.as_str();
    let count = name.chars().next().and_then(|c| c.to_digit(10));
    let last = f64::from(count.unwrap_or(3).max(2) - 1);
    let level = (f64::from(icon.index) / last).clamp(0.0, 1.0);
    let size = (SIZE * scale).min(cell.h);
    let area = Area::new(
        cell.x + 2.0 * scale,
        cell.y + (cell.h - size) / 2.0,
        size,
        size,
    );
    let color = if name.contains("Gray") || name.contains("Black") {
        GRAY
    } else if level < 0.34 {
        RED
    } else if level < 0.67 {
        YELLOW
    } else {
        GREEN
    };
    if name.contains("Arrows") {
        // The highest level points up, and the lowest level points down.
        return stage.turned(90.0 - 180.0 * level, area.center(), |stage| {
            shape(stage, area, PrstGeom::RightArrow, Vec::new(), color);
            Ok(())
        });
    }
    if name.contains("Triangles") {
        return triangle(stage, area, level, color);
    }
    if name.contains("Rating") || name.contains("Boxes") {
        bars(stage, area, level);
    } else if name.contains("Quarters") {
        shape(stage, area, PrstGeom::Ellipse, Vec::new(), PALE);
        if level > 0.0 {
            let end = (270.0 + 359.9 * level).rem_euclid(360.0) * 60_000.0;
            let angles = [("adj1", 270 * 60_000), ("adj2", end as i64)];
            let angles = angles.map(|(name, value)| Adjust::new(name.into(), value));
            shape(stage, area, PrstGeom::Pie, angles.to_vec(), GRAY);
        }
    } else if name.contains("Stars") {
        let color = if level > 0.0 { YELLOW } else { PALE };
        shape(stage, area, PrstGeom::Star5, Vec::new(), color);
    } else {
        shape(stage, area, PrstGeom::Ellipse, Vec::new(), color);
        if name.contains("Symbols") {
            symbol(stage, area, level);
        }
    }
    Ok(())
}

fn shape(stage: &mut Stage, area: Area, shape: PrstGeom, adjust: Vec<Adjust>, color: Rgb) {
    let geometry = Geometry::Preset { shape, adjust };
    let outline = Outline::of(&geometry, area.w, area.h);
    for part in &outline.parts {
        let segments = crate::slides::paint::place(stage, area, &part.steps);
        stage.segments(Pen::fill(color), segments, PaintOp::Fill);
    }
}

fn triangle(stage: &mut Stage, area: Area, level: f64, color: Rgb) -> Result<()> {
    if level > 0.34 && level < 0.67 {
        let bar = Area::new(area.x, area.y + area.h * 0.4, area.w, area.h * 0.2);
        stage.fill(bar, color);
        return Ok(());
    }
    let turn = if level > 0.5 { 0.0 } else { 180.0 };
    stage.turned(turn, area.center(), |stage| {
        shape(stage, area, PrstGeom::Triangle, Vec::new(), color);
        Ok(())
    })
}

fn bars(stage: &mut Stage, area: Area, level: f64) {
    const BARS: usize = 4;
    let step = area.w / BARS as f64;
    for index in 0..BARS {
        let part = (index + 1) as f64 / BARS as f64;
        let height = area.h * part;
        let color = if part <= level + 0.01 { GRAY } else { PALE };
        let x = area.x + step * index as f64;
        let bar = Area::new(x, area.bottom() - height, step * 0.8, height);
        stage.fill(bar, color);
    }
}

/// A cross, an exclamation mark or a check mark in a circle.
fn symbol(stage: &mut Stage, area: Area, level: f64) {
    let line = |points: &[(f64, f64)]| -> Vec<Step> {
        let mut steps = Vec::with_capacity(points.len());
        for &(x, y) in points {
            let to = (area.w * x, area.h * y);
            steps.push(if steps.is_empty() {
                Step::Move(to)
            } else {
                Step::Line(to)
            });
        }
        steps
    };
    let lines = if level < 0.34 {
        vec![
            line(&[(0.32, 0.32), (0.68, 0.68)]),
            line(&[(0.68, 0.32), (0.32, 0.68)]),
        ]
    } else if level < 0.67 {
        vec![
            line(&[(0.5, 0.22), (0.5, 0.56)]),
            line(&[(0.5, 0.72), (0.5, 0.76)]),
        ]
    } else {
        vec![line(&[(0.28, 0.52), (0.44, 0.68), (0.74, 0.34)])]
    };
    for steps in lines {
        let segments = crate::slides::paint::place(stage, area, &steps);
        let pen = Pen::stroke(WHITE, area.w * 0.12).with_ends(Cap::Round, Join::Round);
        stage.segments(pen, segments, PaintOp::Stroke);
    }
}

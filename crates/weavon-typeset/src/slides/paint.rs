//! The fills and the lines of shapes, slides and cells.
//!
//! The display list draws solid colors. A gradient, a pattern, transparent
//! paint, a dashed line or an image in an outline becomes a small SVG
//! graphic, and the output writes it with its own shadings and masks.

use std::fmt::Write as _;

use weavon_scene::{
    ArrowForm, ArrowSize, Fill, Fraction, Gradient, GradientPath, ImageFill, ImageFit, Line,
    LineCap, LineEnd, LineJoin, PathFill, PatternFill,
};

use super::outline::{Outline, Step, degrees, path_data};
use super::stage::{Area, BLACK, Stage, WHITE, part, points};
use crate::PdfResult as Result;
use crate::display::{Cap, Join, PaintOp, Pen, Segment};
use crate::font::Rgb;
use crate::text::cat2;

/// The most tiles of an image fill.
const MAX_TILES: f64 = 2500.0;
/// The narrowest line of a shape, in points.
const MIN_LINE: f64 = 0.25;

/// Fills a rectangle.
pub(crate) fn fill_area(stage: &mut Stage, area: Area, fill: &Fill) -> Result<()> {
    let outline = Outline::of(&weavon_scene::Geometry::default(), area.w, area.h);
    draw(stage, area, &outline, Some(fill), None)
}

/// Draws an outline with its fill and its line. The outline starts at the top
/// left corner of `area`.
pub(crate) fn draw(
    stage: &mut Stage,
    area: Area,
    outline: &Outline,
    fill: Option<&Fill>,
    line: Option<&Line>,
) -> Result<()> {
    if let Some(fill) = fill {
        draw_fill(stage, area, outline, fill)?;
    }
    if let Some(line) = line {
        draw_line(stage, area, outline, line)?;
    }
    Ok(())
}

fn draw_fill(stage: &mut Stage, area: Area, outline: &Outline, fill: &Fill) -> Result<()> {
    let is_rect = outline.is_rect(area.w, area.h);
    let defs = match fill {
        Fill::Solid { paint } => {
            let (color, opacity) = stage.paint(paint, WHITE);
            if opacity <= 0.0 {
                return Ok(());
            }
            if opacity < 1.0 {
                let paint = format!(r#"fill="{}" fill-opacity="{opacity}""#, hex(color));
                return svg_fill(stage, area, outline, "", &paint);
            }
            if is_rect {
                stage.fill(area, color);
                return Ok(());
            }
            for part in outline
                .parts
                .iter()
                .filter(|part| part.fill != PathFill::None)
            {
                let segments = place(stage, area, &part.steps);
                let pen = Pen::fill(shaded(color, part.fill));
                stage.segments(pen, segments, PaintOp::Fill);
            }
            return Ok(());
        }
        Fill::Gradient { gradient } => gradient_defs(stage, gradient, area),
        Fill::Pattern { pattern } => pattern_defs(stage, pattern),
        Fill::Image { image } => {
            if is_rect && image.opacity == Fraction::FULL {
                return image_area(stage, area, image);
            }
            let Some(url) = stage.graphics.data_uri(stage.context, &image.src) else {
                return Ok(());
            };
            let (x, y, w, h) = image_box(image, area.w, area.h);
            let clip: String = outline.parts.iter().map(|p| path_data(&p.steps)).collect();
            let body = format!(
                r#"<clipPath id="c"><path d="{clip}"/></clipPath><g clip-path="url(#c)"><image x="{x}" y="{y}" width="{w}" height="{h}" preserveAspectRatio="none" opacity="{}" href="{url}"/></g>"#,
                part(image.opacity)
            );
            stage.svg(&body, area)?;
            return Ok(());
        }
        _ => return Ok(()),
    };
    svg_fill(stage, area, outline, &defs, r#"fill="url(#p)""#)
}

fn svg_fill(
    stage: &mut Stage,
    area: Area,
    outline: &Outline,
    defs: &str,
    paint: &str,
) -> Result<()> {
    let mut body = format!("<defs>{defs}</defs>");
    for part in outline
        .parts
        .iter()
        .filter(|part| part.fill != PathFill::None)
    {
        let _ = write!(body, r#"<path {paint} d="{}"/>"#, path_data(&part.steps));
        let over = match part.fill {
            PathFill::Lighten => ("#fff", 0.4),
            PathFill::LightenLess => ("#fff", 0.2),
            PathFill::Darken => ("#000", 0.4),
            PathFill::DarkenLess => ("#000", 0.2),
            _ => continue,
        };
        let _ = write!(
            body,
            r#"<path fill="{}" fill-opacity="{}" d="{}"/>"#,
            over.0,
            over.1,
            path_data(&part.steps)
        );
    }
    stage.svg(&body, area)?;
    Ok(())
}

fn hex(color: Rgb) -> String {
    let [r, g, b] = color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn shaded(color: Rgb, fill: PathFill) -> Rgb {
    let (to, amount) = match fill {
        PathFill::Lighten => (1.0, 0.4),
        PathFill::LightenLess => (1.0, 0.2),
        PathFill::Darken => (0.0, 0.4),
        PathFill::DarkenLess => (0.0, 0.2),
        _ => return color,
    };
    color.map(|channel| channel + (to - channel) * amount)
}

pub(crate) fn place(stage: &Stage, area: Area, steps: &[Step]) -> Vec<Segment> {
    let at = |(x, y): (f64, f64)| stage.point(area.x + x, area.y + y);
    steps
        .iter()
        .map(|step| match *step {
            Step::Move(to) => Segment::Move(at(to)),
            Step::Line(to) => Segment::Line(at(to)),
            Step::Cubic(a, b, to) => Segment::Curve(at(a), at(b), at(to)),
            Step::Close => Segment::Close,
        })
        .collect()
}

fn gradient_defs(stage: &Stage, gradient: &Gradient, Area { w, h, .. }: Area) -> String {
    let mut stops = String::new();
    for stop in gradient.stops.get() {
        let (color, opacity) = stage.paint(&stop.paint, WHITE);
        let _ = write!(
            stops,
            r#"<stop offset="{}" stop-color="{}" stop-opacity="{opacity}"/>"#,
            part(stop.at),
            hex(color)
        );
    }
    match gradient.path {
        GradientPath::Radial { focus, .. } => {
            let cx = w * (part(focus.left()) + 1.0 - part(focus.right())) / 2.0;
            let cy = h * (part(focus.top()) + 1.0 - part(focus.bottom())) / 2.0;
            let r = cx.max(w - cx).hypot(cy.max(h - cy));
            format!(
                r#"<radialGradient id="p" gradientUnits="userSpaceOnUse" cx="{cx}" cy="{cy}" r="{r}">{stops}</radialGradient>"#
            )
        }
        GradientPath::Linear { angle, scaled } => {
            let (mut dy, mut dx) = degrees(angle.angle).to_radians().sin_cos();
            if scaled && w > 0.0 && h > 0.0 {
                (dx, dy) = (dx * w, dy * h);
                let length = dx.hypot(dy);
                (dx, dy) = (dx / length, dy / length);
            }
            // The first and the last color are at the corners of the box.
            let half = (w * dx.abs() + h * dy.abs()) / 2.0;
            let (cx, cy) = (w / 2.0, h / 2.0);
            format!(
                r#"<linearGradient id="p" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}">{stops}</linearGradient>"#,
                cx - dx * half,
                cy - dy * half,
                cx + dx * half,
                cy + dy * half
            )
        }
        _ => String::new(),
    }
}

fn pattern_defs(stage: &Stage, pattern: &PatternFill) -> String {
    const DOT: f64 = 0.75;
    let (front, front_opacity) = stage.paint(&pattern.foreground, BLACK);
    let (back, back_opacity) = stage.paint(&pattern.background, WHITE);
    let mut dots = String::new();
    for (y, row) in pattern.tile.iter().enumerate() {
        let mut x = 0;
        while x < 8 {
            let run = (row << x).leading_ones();
            if run > 0 {
                let left = f64::from(x) * DOT;
                let _ = write!(
                    dots,
                    "M{left} {}h{}v{DOT}h-{}z",
                    y as f64 * DOT,
                    f64::from(run) * DOT,
                    f64::from(run) * DOT
                );
            }
            x += run + 1;
        }
    }
    let size = 8.0 * DOT;
    format!(
        r#"<pattern id="p" patternUnits="userSpaceOnUse" width="{size}" height="{size}"><rect width="{size}" height="{size}" fill="{}" fill-opacity="{back_opacity}"/><path fill="{}" fill-opacity="{front_opacity}" d="{dots}"/></pattern>"#,
        hex(back),
        hex(front)
    )
}

/// The box of the full image for the visible part that `image` keeps in a box
/// of `w` by `h`.
fn image_box(image: &ImageFill, w: f64, h: f64) -> (f64, f64, f64, f64) {
    let part = |value: weavon_scene::PctThousandths| f64::from(value.get()) / 100_000.0;
    let (mut x, mut y, mut w, mut h) = (0.0, 0.0, w, h);
    if let ImageFit::Stretch { area } = &image.fit {
        (x, y) = (part(area.left()) * w, part(area.top()) * h);
        w *= 1.0 - part(area.left()) - part(area.right());
        h *= 1.0 - part(area.top()) - part(area.bottom());
    }
    let crop = &image.crop;
    let full_w = w / (1.0 - part(crop.left()) - part(crop.right()));
    let full_h = h / (1.0 - part(crop.top()) - part(crop.bottom()));
    (
        x - part(crop.left()) * full_w,
        y - part(crop.top()) * full_h,
        full_w,
        full_h,
    )
}

fn image_area(stage: &mut Stage, area: Area, image: &ImageFill) -> Result<()> {
    if let ImageFit::Tile { tile } = &image.fit {
        let Some((w, h)) = stage.image_size(&image.src)? else {
            return Ok(());
        };
        let scale = |scale: weavon_scene::Scale| f64::from(scale.get()) / 100_000.0;
        let (w, h) = (w * scale(tile.scale_x), h * scale(tile.scale_y));
        // Larger tiles keep the count of the tiles below the limit.
        let grow = (area.w * area.h / (w * h) / MAX_TILES).sqrt().max(1.0);
        let (w, h) = (w * grow, h * grow);
        return stage.clipped(area, |stage| {
            for row in 0..(area.h / h).ceil() as usize {
                for col in 0..(area.w / w).ceil() as usize {
                    let (x, y) = (area.x + col as f64 * w, area.y + row as f64 * h);
                    stage.image(&image.src, Area::new(x, y, w, h))?;
                }
            }
            Ok(())
        });
    }
    let (x, y, w, h) = image_box(image, area.w, area.h);
    let full = Area::new(area.x + x, area.y + y, w, h);
    if (full.w - area.w).abs() < 0.01 && (full.h - area.h).abs() < 0.01 {
        return stage.image(&image.src, area).map(drop);
    }
    stage.clipped(area, |stage| stage.image(&image.src, full).map(drop))
}

fn draw_line(stage: &mut Stage, area: Area, outline: &Outline, line: &Line) -> Result<()> {
    let (color, opacity) = stage.paint(&line.paint, BLACK);
    if opacity <= 0.0 {
        return Ok(());
    }
    let width = points(line.width).max(MIN_LINE);
    let parts = outline.parts.iter().filter(|part| part.line);
    if opacity < 1.0 || !line.dashes.is_empty() {
        let dashes: Vec<String> = line
            .dashes
            .iter()
            .flat_map(|dash| [dash.on, dash.off])
            .map(|length| (f64::from(length.get()) / 100_000.0 * width).to_string())
            .collect();
        let cap = match line.cap {
            LineCap::Round => "round",
            LineCap::Square => "square",
            _ => "butt",
        };
        let join = match line.join {
            LineJoin::Bevel => "bevel",
            LineJoin::Miter { .. } => "miter",
            _ => "round",
        };
        let mut body = format!(
            r#"<g transform="translate({width} {width})" fill="none" stroke="{}" stroke-opacity="{opacity}" stroke-width="{width}" stroke-linecap="{cap}" stroke-linejoin="{join}""#,
            hex(color)
        );
        if !dashes.is_empty() {
            let _ = write!(body, r#" stroke-dasharray="{}""#, dashes.join(" "));
        }
        body.push('>');
        for part in parts {
            let _ = write!(body, r#"<path d="{}"/>"#, path_data(&part.steps));
        }
        body.push_str("</g>");
        let around = Area::new(
            area.x - width,
            area.y - width,
            area.w + 2.0 * width,
            area.h + 2.0 * width,
        );
        stage.svg(&body, around)?;
    } else {
        let cap = match line.cap {
            LineCap::Round => Cap::Round,
            LineCap::Square => Cap::Square,
            _ => Cap::Butt,
        };
        let join = match line.join {
            LineJoin::Miter { .. } => Join::Miter,
            _ => Join::Round,
        };
        for part in parts {
            let mut steps = part.steps.clone();
            shorten(&mut steps, line, width);
            let segments = place(stage, area, &steps);
            let pen = Pen::stroke(color, width).with_ends(cap, join);
            stage.segments(pen, segments, PaintOp::Stroke);
        }
    }
    for part in outline.parts.iter().filter(|part| part.line) {
        if matches!(part.steps.last(), Some(Step::Close)) {
            continue;
        }
        if let (Some(end), Some((tip, back))) = (line.head, first_direction(&part.steps)) {
            arrow(stage, area, end, tip, back, width, color);
        }
        if let (Some(end), Some((tip, back))) = (line.tail, last_direction(&part.steps)) {
            arrow(stage, area, end, tip, back, width, color);
        }
    }
    Ok(())
}

type Point = (f64, f64);

fn unit(from: Point, to: Point) -> Option<Point> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy);
    (length > 1e-6).then(|| (dx / length, dy / length))
}

/// The first point of an open path and the direction into the path.
fn first_direction(steps: &[Step]) -> Option<(Point, Point)> {
    let [Step::Move(tip), next, ..] = steps else {
        return None;
    };
    let to = match next {
        Step::Line(to) | Step::Cubic(_, _, to) | Step::Move(to) => match next {
            Step::Cubic(control, _, _) if unit(*tip, *control).is_some() => control,
            _ => to,
        },
        Step::Close => return None,
    };
    Some((*tip, unit(*tip, *to)?))
}

/// The last point of an open path and the direction into the path.
fn last_direction(steps: &[Step]) -> Option<(Point, Point)> {
    let end = |step: &Step| match *step {
        Step::Move(to) | Step::Line(to) | Step::Cubic(_, _, to) => Some(to),
        Step::Close => None,
    };
    let [.., before, last] = steps else {
        return None;
    };
    let tip = end(last)?;
    let from = match last {
        Step::Cubic(_, control, _) if unit(tip, *control).is_some() => *control,
        _ => end(before)?,
    };
    Some((tip, unit(tip, from)?))
}

fn arrow_size(end: LineEnd, width: f64) -> (f64, f64) {
    let size = |size: ArrowSize| {
        let times = match size {
            ArrowSize::Small => 2.0,
            ArrowSize::Large => 5.0,
            _ => 3.0,
        };
        times * width.max(1.5)
    };
    (size(end.length), size(end.width))
}

/// Ends a line inside its filled arrows, so that the tips stay sharp.
fn shorten(steps: &mut [Step], line: &Line, width: f64) {
    if matches!(steps.last(), Some(Step::Close)) {
        return;
    }
    let filled = |end: Option<LineEnd>| {
        end.filter(|end| matches!(end.form, ArrowForm::Triangle | ArrowForm::Stealth))
            .map(|end| arrow_size(end, width).0 * 0.6)
    };
    let (first, last) = (first_direction(steps), last_direction(steps));
    let moved = |(at, into): (Point, Point), by: f64| (at.0 + into.0 * by, at.1 + into.1 * by);
    if let (Some(by), Some(place), Some(Step::Move(to))) =
        (filled(line.head), first, steps.first_mut())
    {
        *to = moved(place, by);
    }
    if let (Some(by), Some(place), Some(Step::Line(to) | Step::Cubic(_, _, to))) =
        (filled(line.tail), last, steps.last_mut())
    {
        *to = moved(place, by);
    }
}

/// Draws an arrow at `tip`. `back` is the direction from the tip along the
/// line.
fn arrow(
    stage: &mut Stage,
    area: Area,
    end: LineEnd,
    tip: Point,
    back: Point,
    width: f64,
    color: Rgb,
) {
    let (length, across) = arrow_size(end, width);
    let at = |along: f64, side: f64| {
        (
            tip.0 + back.0 * along - back.1 * side,
            tip.1 + back.1 * along + back.0 * side,
        )
    };
    let half = across / 2.0;
    let points = match end.form {
        ArrowForm::Stealth => vec![
            at(0.0, 0.0),
            at(length, half),
            at(length * 0.7, 0.0),
            at(length, -half),
        ],
        ArrowForm::Diamond => vec![
            at(-length / 2.0, 0.0),
            at(0.0, half),
            at(length / 2.0, 0.0),
            at(0.0, -half),
        ],
        ArrowForm::Oval => {
            let place = |x: f64, y: f64| stage.point(area.x + x, area.y + y);
            let segments = Segment::circle(&place, tip, half);
            stage.segments(Pen::fill(color), segments, PaintOp::Fill);
            return;
        }
        ArrowForm::Open => {
            let steps = [
                Step::Move(at(length, half)),
                Step::Line(at(0.0, 0.0)),
                Step::Line(at(length, -half)),
            ];
            let segments = place(stage, area, &steps);
            let pen = Pen::stroke(color, width).with_ends(Cap::Round, Join::Round);
            stage.segments(pen, segments, PaintOp::Stroke);
            return;
        }
        _ => vec![at(0.0, 0.0), at(length, half), at(length, -half)],
    };
    let mut steps: Vec<Step> = points.into_iter().map(Step::Line).collect();
    if let Some(first) = steps.first_mut()
        && let Step::Line(to) = *first
    {
        *first = Step::Move(to);
    }
    steps.push(Step::Close);
    let segments = place(stage, area, &steps);
    stage.segments(Pen::fill(color), segments, PaintOp::Fill);
}

/// The alternate text of a picture without its own text.
pub(crate) fn picture_name(src: &str) -> String {
    let name = src.rsplit(['/', '\\']).next().unwrap_or(src);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() && !src.starts_with("data:") => cat2("Picture ", stem),
        _ => "Picture".to_owned(),
    }
}

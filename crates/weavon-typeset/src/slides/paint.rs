//! The fills and the lines of shapes, slides and cells.
//!
//! The display list draws solid colors. A gradient, a pattern, transparent
//! paint, a dashed line or an image in an outline becomes a small SVG
//! graphic, and the output writes it with its own shadings and masks.

use std::fmt::Write as _;
use std::ops::Range;

use weavon_scene::{
    ArrowForm, ArrowSize, Fill, Fraction, Gradient, GradientPath, ImageFill, ImageFit, Line,
    LineCap, LineEnd, LineJoin, PathFill, PatternFill,
};

use super::outline::{Outline, Step, degrees, path_data};
use super::stage::{Area, BLACK, Stage, WHITE, part, points};
use crate::PdfResult as Result;
use crate::cold_tables;
use crate::display::{Cap, Join, PaintOp, Pen, Segment};
use crate::font::Rgb;
use crate::graphics::uncropped;
use crate::text::{cat2, cat3, push_parts};

enum SvgArg<'a> {
    S(&'a str),
    F(f64),
}

#[inline(never)]
fn push_svg(out: &mut String, template: Range<usize>, args: &[SvgArg<'_>]) {
    let mut pieces = cold_tables::text(template).split("{}");
    out.push_str(pieces.next().unwrap_or_default());
    for (arg, piece) in args.iter().zip(pieces) {
        match *arg {
            SvgArg::S(s) => out.push_str(s),
            SvgArg::F(v) => {
                let _ = write!(out, "{v}");
            }
        }
        out.push_str(piece);
    }
}

#[inline(never)]
fn svg_str(template: Range<usize>, args: &[SvgArg<'_>]) -> String {
    let mut out = String::new();
    push_svg(&mut out, template, args);
    out
}

const MAX_TILES: f64 = 2500.0;
const MIN_LINE: f64 = 0.25;

/// Fills a rectangle.
pub(crate) fn fill_area(stage: &mut Stage, area: Area, fill: &Fill) -> Result<()> {
    let outline = Outline::of(&weavon_scene::Geometry::default(), area.w, area.h);
    draw(stage, area, &outline, Some(fill), None)
}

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
                let color = hex(color);
                let paint = svg_str(
                    cold_tables::SVG_SOLID_PAINT,
                    &[SvgArg::S(&color), SvgArg::F(opacity)],
                );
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
            let body = svg_str(
                cold_tables::SVG_IMAGE_CLIP,
                &[
                    SvgArg::S(&clip),
                    SvgArg::F(x),
                    SvgArg::F(y),
                    SvgArg::F(w),
                    SvgArg::F(h),
                    SvgArg::F(part(image.opacity)),
                    SvgArg::S(&url),
                ],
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
    let mut body = cat3("<defs>", defs, "</defs>");
    for part in outline
        .parts
        .iter()
        .filter(|part| part.fill != PathFill::None)
    {
        let d = path_data(&part.steps);
        push_svg(
            &mut body,
            cold_tables::SVG_PATH_PAINT,
            &[SvgArg::S(paint), SvgArg::S(&d)],
        );
        let over = match part.fill {
            PathFill::Lighten => ("#fff", 0.4),
            PathFill::LightenLess => ("#fff", 0.2),
            PathFill::Darken => ("#000", 0.4),
            PathFill::DarkenLess => ("#000", 0.2),
            _ => continue,
        };
        push_svg(
            &mut body,
            cold_tables::SVG_PATH_OVER,
            &[SvgArg::S(over.0), SvgArg::F(over.1), SvgArg::S(&d)],
        );
    }
    stage.svg(&body, area)?;
    Ok(())
}

#[inline(never)]
fn hex(color: Rgb) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(7);
    out.push('#');
    for channel in color {
        let byte = (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 0x0f)] as char);
    }
    out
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
        let color = hex(color);
        push_svg(
            &mut stops,
            cold_tables::SVG_STOP,
            &[
                SvgArg::F(part(stop.at)),
                SvgArg::S(&color),
                SvgArg::F(opacity),
            ],
        );
    }
    match gradient.path {
        GradientPath::Radial { focus, .. } => {
            let cx = w * (part(focus.left()) + 1.0 - part(focus.right())) / 2.0;
            let cy = h * (part(focus.top()) + 1.0 - part(focus.bottom())) / 2.0;
            let r = cx.max(w - cx).hypot(cy.max(h - cy));
            svg_str(
                cold_tables::SVG_RADIAL_GRAD,
                &[
                    SvgArg::F(cx),
                    SvgArg::F(cy),
                    SvgArg::F(r),
                    SvgArg::S(&stops),
                ],
            )
        }
        GradientPath::Linear { angle, scaled } => {
            let (mut dy, mut dx) = degrees(angle.angle).to_radians().sin_cos();
            if scaled && w > 0.0 && h > 0.0 {
                (dx, dy) = (dx * w, dy * h);
                let length = dx.hypot(dy);
                (dx, dy) = (dx / length, dy / length);
            }
            let half = (w * dx.abs() + h * dy.abs()) / 2.0;
            let (cx, cy) = (w / 2.0, h / 2.0);
            svg_str(
                cold_tables::SVG_LINEAR_GRAD,
                &[
                    SvgArg::F(cx - dx * half),
                    SvgArg::F(cy - dy * half),
                    SvgArg::F(cx + dx * half),
                    SvgArg::F(cy + dy * half),
                    SvgArg::S(&stops),
                ],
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
                let rw = f64::from(run) * DOT;
                push_svg(
                    &mut dots,
                    cold_tables::SVG_PATTERN_DOT,
                    &[
                        SvgArg::F(left),
                        SvgArg::F(y as f64 * DOT),
                        SvgArg::F(rw),
                        SvgArg::F(DOT),
                        SvgArg::F(rw),
                    ],
                );
            }
            x += run + 1;
        }
    }
    let size = 8.0 * DOT;
    let back_hex = hex(back);
    let front_hex = hex(front);
    svg_str(
        cold_tables::SVG_PATTERN,
        &[
            SvgArg::F(size),
            SvgArg::F(size),
            SvgArg::F(size),
            SvgArg::F(size),
            SvgArg::S(&back_hex),
            SvgArg::F(back_opacity),
            SvgArg::S(&front_hex),
            SvgArg::F(front_opacity),
            SvgArg::S(&dots),
        ],
    )
}

fn image_box(image: &ImageFill, w: f64, h: f64) -> (f64, f64, f64, f64) {
    let part = |value: weavon_scene::PctThousandths| f64::from(value.get()) / 100_000.0;
    let (mut x, mut y, mut w, mut h) = (0.0, 0.0, w, h);
    if let ImageFit::Stretch { area } = &image.fit {
        (x, y) = (part(area.left()) * w, part(area.top()) * h);
        w *= 1.0 - part(area.left()) - part(area.right());
        h *= 1.0 - part(area.top()) - part(area.bottom());
    }
    let (dx, dy, full_w, full_h) = uncropped(&image.crop, w, h);
    (x + dx, y + dy, full_w, full_h)
}

fn image_area(stage: &mut Stage, area: Area, image: &ImageFill) -> Result<()> {
    if let ImageFit::Tile { tile } = &image.fit {
        let Some((w, h)) = stage.image_size(&image.src)? else {
            return Ok(());
        };
        let scale = |scale: weavon_scene::Scale| f64::from(scale.get()) / 100_000.0;
        let (w, h) = (w * scale(tile.scale_x), h * scale(tile.scale_y));
        let grow = (area.w * area.h / (w * h) / MAX_TILES).sqrt().max(1.0);
        let (w, h) = (w * grow, h * grow);
        return stage.clipped(area, &mut |stage| {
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
    stage.clipped(area, &mut |stage| stage.image(&image.src, full).map(drop))
}

fn draw_line(stage: &mut Stage, area: Area, outline: &Outline, line: &Line) -> Result<()> {
    let (color, opacity) = stage.paint(&line.paint, BLACK);
    if opacity <= 0.0 {
        return Ok(());
    }
    let width = points(line.width).max(MIN_LINE);
    let parts = outline.parts.iter().filter(|part| part.line);
    if opacity < 1.0 || !line.dashes.is_empty() {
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
        let color_hex = hex(color);
        let mut body = svg_str(
            cold_tables::SVG_LINE_GROUP,
            &[
                SvgArg::F(width),
                SvgArg::F(width),
                SvgArg::S(&color_hex),
                SvgArg::F(opacity),
                SvgArg::F(width),
                SvgArg::S(cap),
                SvgArg::S(join),
            ],
        );
        if !line.dashes.is_empty() {
            body.push_str(r#" stroke-dasharray=""#);
            for (idx, length) in line
                .dashes
                .iter()
                .flat_map(|dash| [dash.on, dash.off])
                .enumerate()
            {
                if idx > 0 {
                    body.push(' ');
                }
                let _ = write!(body, "{}", f64::from(length.get()) / 100_000.0 * width);
            }
            body.push('"');
        }
        body.push('>');
        for part in parts {
            push_parts(
                &mut body,
                &[r#"<path d=""#, &path_data(&part.steps), "\"/>"],
            );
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
    let fill_poly = |stage: &mut Stage, pts: &[Point]| {
        let mut steps = Vec::with_capacity(pts.len() + 1);
        for (i, &p) in pts.iter().enumerate() {
            steps.push(if i == 0 { Step::Move(p) } else { Step::Line(p) });
        }
        steps.push(Step::Close);
        let segments = place(stage, area, &steps);
        stage.segments(Pen::fill(color), segments, PaintOp::Fill);
    };
    match end.form {
        ArrowForm::Stealth => fill_poly(
            stage,
            &[
                at(0.0, 0.0),
                at(length, half),
                at(length * 0.7, 0.0),
                at(length, -half),
            ],
        ),
        ArrowForm::Diamond => fill_poly(
            stage,
            &[
                at(-length / 2.0, 0.0),
                at(0.0, half),
                at(length / 2.0, 0.0),
                at(0.0, -half),
            ],
        ),
        ArrowForm::Oval => {
            let place = |x: f64, y: f64| stage.point(area.x + x, area.y + y);
            let segments = Segment::circle(&place, tip, half);
            stage.segments(Pen::fill(color), segments, PaintOp::Fill);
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
        }
        _ => fill_poly(stage, &[at(0.0, 0.0), at(length, half), at(length, -half)]),
    }
}

pub(crate) fn picture_name(src: &str) -> String {
    let name = src.rsplit(['/', '\\']).next().unwrap_or(src);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() && !src.starts_with("data:") => cat2("Picture ", stem),
        _ => "Picture".to_owned(),
    }
}

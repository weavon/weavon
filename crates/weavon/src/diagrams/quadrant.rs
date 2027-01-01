//! Mermaid `quadrantChart` diagrams.

use super::chart::{
    Chart, NO_BORDER, after_word, number, plain_text, series_color, text_size, wrap,
};
use super::style::{Property, Style};
use super::svg::{Anchor, Paint, TextPaint, text_width};

const SIDE: f64 = 440.0;
const HALF: f64 = SIDE / 2.0;
const POINT_FONT: f64 = 12.0;
const AXIS_FONT: f64 = 13.0;
const AXIS_WIDTH: f64 = 110.0;

struct Point {
    label: String,
    /// The place in the plot, from 0 to `SIDE`.
    at: (f64, f64),
    radius: Option<f64>,
    class: Option<String>,
    style: Style,
}

impl Point {
    /// The distance from the center to the outline.
    fn reach(&self) -> f64 {
        self.radius.unwrap_or(5.0)
    }
}

type Rect = (f64, f64, f64, f64);

pub(super) fn render_quadrant(chart: &Chart<'_>) -> crate::StrResult<String> {
    let statements = chart.statements()?;
    let mut x_axis = (String::new(), String::new());
    let mut y_axis = (String::new(), String::new());
    let mut names: [String; 4] = Default::default();
    let mut points: Vec<Point> = Vec::new();
    let mut classes: Vec<(&str, &str)> = Vec::new();
    for &(line, text) in &statements.lines {
        chart.budget.step()?;
        if let Some(rest) = after_word(text, "x-axis") {
            x_axis = axis(rest, line)?;
        } else if let Some(rest) = after_word(text, "y-axis") {
            y_axis = axis(rest, line)?;
        } else if let Some(rest) = after_word(text, "classDef") {
            if let Some((name, style)) = rest.split_once(char::is_whitespace) {
                classes.push((name, style));
            }
        } else if let Some((slot, rest)) = quadrant_name(text) {
            names[slot] = plain_text(rest, line)?;
        } else if points.len() >= chart.limits.max_nodes {
            return Err(crate::StrErr::from(cold!(
                "the quadrant chart has too many points (the node limit)"
            ))
            .at_line(line));
        } else {
            points.push(point(text, line)?);
        }
    }
    for point in &mut points {
        chart.budget.step()?;
        let class = point.class.as_deref();
        if let Some((_, style)) = classes.iter().find(|(name, _)| Some(*name) == class) {
            point.radius = point.radius.or(radius(style));
            point.style = point_style(style).over(&point.style);
        }
    }

    let theme = &chart.theme;
    let mut svg = chart.svg();
    let corners = [(HALF, 0.0), (0.0, 0.0), (0.0, HALF), (HALF, HALF)];
    let mut taken: Vec<Rect> = Vec::new();
    for (index, (name, &(x, y))) in names.iter().zip(&corners).enumerate() {
        let fill = if index % 2 == 0 {
            theme.group_fill
        } else {
            theme.background
        };
        svg.rect_painted(x, y, HALF, HALF, 0.0, fill, NO_BORDER, false);
        if name.is_empty() {
            continue;
        }
        let lines = wrap(name, HALF - 24.0, 14.0);
        let (width, height) = text_size(&lines, 14.0);
        // The name leaves the middle free when the chart has points.
        let middle = if points.is_empty() {
            y + HALF / 2.0
        } else {
            y + 12.0 + height / 2.0
        };
        let center = x + HALF / 2.0;
        taken.push((
            center - width / 2.0,
            middle - height / 2.0,
            center + width / 2.0,
            middle + height / 2.0,
        ));
        let paint = TextPaint {
            fill: Some(theme.muted),
            bold: true,
            ..TextPaint::default()
        };
        svg.text_painted(center, middle, &lines, Anchor::Middle, paint);
    }
    svg.line_styled((HALF, 0.0), (HALF, SIDE), theme.group_stroke, false);
    svg.line_styled((0.0, HALF), (SIDE, HALF), theme.group_stroke, false);
    svg.rect_styled(0.0, 0.0, SIDE, SIDE, 0.0, "none", theme.group_stroke, false);

    let ink = TextPaint {
        font_size: Some(AXIS_FONT),
        ..TextPaint::default()
    };
    for (text, center) in [(&x_axis.0, HALF / 2.0), (&x_axis.1, HALF * 1.5)] {
        if !text.is_empty() {
            let lines = wrap(text, HALF - 16.0, AXIS_FONT);
            let height = text_size(&lines, AXIS_FONT).1;
            let y = SIDE + 10.0 + height / 2.0;
            svg.text_painted(center, y, &lines, Anchor::Middle, ink);
        }
    }
    for (text, center) in [(&y_axis.0, HALF * 1.5), (&y_axis.1, HALF / 2.0)] {
        if !text.is_empty() {
            let lines = wrap(text, AXIS_WIDTH, AXIS_FONT);
            svg.text_painted(-10.0, center, &lines, Anchor::End, ink);
        }
    }

    taken.extend(points.iter().map(|point| {
        let ((x, y), r) = (point.at, point.reach());
        (x - r, y - r, x + r, y + r)
    }));
    for point in &points {
        chart.budget.step()?;
        let fill = point
            .style
            .get(Property::Fill)
            .unwrap_or(series_color(theme, 0));
        let paint = Paint {
            stroke: point.style.get(Property::Stroke).or(Some(theme.background)),
            stroke_width: point.style.get(Property::StrokeWidth),
            ..Paint::default()
        };
        let (x, y) = point.at;
        svg.ellipse_painted(x, y, point.reach(), point.reach(), fill, paint);
    }
    for point in &points {
        chart.budget.step()?;
        let place = label_place(point, &taken);
        taken.push(place);
        svg.text_styled(
            f64::midpoint(place.0, place.2),
            f64::midpoint(place.1, place.3),
            &point.label,
            Anchor::Middle,
            POINT_FONT,
            theme.ink,
            false,
            false,
        );
    }
    statements.finish(svg, "Quadrant chart")
}

/// Reads `low --> high` of an axis.
fn axis(text: &str, line: usize) -> crate::StrResult<(String, String)> {
    let (low, high) = text.split_once("-->").unwrap_or((text, ""));
    Ok((plain_text(low, line)?, plain_text(high, line)?))
}

fn quadrant_name(text: &str) -> Option<(usize, &str)> {
    let rest = text.strip_prefix("quadrant-")?;
    let slot = "1234".find(rest.chars().next()?)?;
    Some((slot, rest.get(1..)?))
}

/// Reads `label:::class: [x, y] radius: 12, color: #ff3300`.
fn point(text: &str, line: usize) -> crate::StrResult<Point> {
    let fail = |message: &'static str| crate::StrErr::from(message).at_line(line);
    let (head, rest) = text.rsplit_once('[').ok_or_else(|| {
        fail(cold!(
            "a point needs a label and its place, for example 'A: [0.3, 0.6]'"
        ))
    })?;
    let (place, style) = rest
        .split_once(']')
        .ok_or_else(|| fail(cold!("the place of a point has no closing ']'")))?;
    let place = place
        .split_once(',')
        .and_then(|(x, y)| Some((number(x)?, number(y)?)))
        .filter(|&(x, y)| (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y))
        .ok_or_else(|| fail(cold!("the place of a point is not two numbers from 0 to 1")))?;
    let head = head.trim_end();
    let head = head
        .strip_suffix(':')
        .ok_or_else(|| fail(cold!("a point has no ':' after its label")))?;
    let (label, class) = match head.split_once(":::") {
        Some((label, class)) => (label, Some(class.trim().to_owned())),
        None => (head, None),
    };
    Ok(Point {
        label: plain_text(label, line)?,
        at: (place.0 * SIDE, (1.0 - place.1) * SIDE),
        radius: radius(style),
        class,
        style: point_style(style),
    })
}

fn radius(style: &str) -> Option<f64> {
    style.split(',').find_map(|setting| {
        let (name, value) = setting.split_once(':')?;
        (name.trim() == "radius")
            .then(|| number(value))
            .flatten()
            .map(|radius| radius.clamp(1.0, 60.0))
    })
}

/// The colors of a point style. Mermaid names the fill `color` here.
fn point_style(style: &str) -> Style {
    let mut css = String::with_capacity(style.len());
    for setting in style.split(',') {
        if let Some((name, value)) = setting.split_once(':') {
            let name = weavon_ast::match_name! { name.trim(),
                "color" => "fill",
                "stroke-color" => "stroke",
                "stroke-width" => "stroke-width",
                _ => continue,
            };
            crate::util::push_parts(&mut css, &[name, ":", value.trim(), ","]);
        }
    }
    Style::parse(&css)
}

/// The box of the label of a point, at the side where it covers
/// the fewest other labels and points.
fn label_place(point: &Point, taken: &[Rect]) -> Rect {
    let width = text_width(&point.label) * POINT_FONT / 14.0;
    let (x, y) = point.at;
    let gap = point.reach() + 4.0;
    let place = |left: f64, middle: f64| (left, middle - 7.0, left + width, middle + 7.0);
    let choices = [
        place(x + gap, y),
        place(x - gap - width, y),
        place(x - width / 2.0, y + gap + 5.0),
        place(x - width / 2.0, y - gap - 5.0),
        place(x + gap, y + 13.0),
        place(x + gap, y - 13.0),
        place(x - gap - width, y + 13.0),
        place(x - gap - width, y - 13.0),
    ];
    let covered = |rect: &Rect| {
        let outside = rect.0 < 0.0 || rect.2 > SIDE || rect.3 > SIDE;
        let others = taken
            .iter()
            .filter(|t| rect.0 < t.2 && t.0 < rect.2 && rect.1 < t.3 && t.1 < rect.3);
        others.count() + usize::from(outside)
    };
    choices.into_iter().min_by_key(covered).unwrap_or_default()
}

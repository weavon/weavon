//! Mermaid `mindmap` diagrams.

use super::chart::{Chart, after_word, text_size, wrap};
use super::graph::check_label;
use super::source::strip_comment;
use super::svg::{Anchor, BOLD_WIDTH_SCALE, Paint, Svg, TextPaint, push_command};

/// The space between two levels.
const LEVEL_GAP: f64 = 56.0;
/// The space between two branches.
const BRANCH_GAP: f64 = 14.0;
const TEXT_WIDTH: f64 = 180.0;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Rounded,
    Square,
    Circle,
    Hexagon,
    Cloud,
    Bang,
}

struct Topic {
    lines: Vec<String>,
    shape: Shape,
    parent: usize,
    depth: usize,
    /// The branch of the root, which gives the color.
    branch: usize,
    children: Vec<usize>,
    size: (f64, f64),
    /// The height of the topic with all its children.
    height: f64,
    center: (f64, f64),
}

/// Draws a `mindmap` diagram. `text` is the whole source, because the
/// indentation of a line gives its level.
pub(super) fn render_mindmap(chart: &Chart<'_>, text: &str) -> crate::StrResult<String> {
    let mut topics = parse(chart, text)?;
    if topics.is_empty() {
        return Err("the mindmap has no topic".into());
    }
    // A parent comes before its children in the list.
    for index in (0..topics.len()).rev() {
        let children = topics[index].children.iter();
        let below = stack_height(children.map(|&child| topics[child].height));
        let topic = &mut topics[index];
        topic.height = topic.size.1.max(below);
    }
    place(chart, &mut topics)?;
    let mut svg = chart.svg();
    for topic in topics.iter().skip(1) {
        chart.budget.step()?;
        draw_branch(chart, &mut svg, &topics[topic.parent], topic);
    }
    for topic in &topics {
        chart.budget.step()?;
        draw_topic(chart, &mut svg, topic);
    }
    svg.finish("Mindmap")
}

fn stack_height(heights: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = heights.fold((0.0, 0), |(sum, count), height| (sum + height, count + 1));
    sum + BRANCH_GAP * f64::from((count - 1).max(0))
}

fn parse(chart: &Chart<'_>, text: &str) -> crate::StrResult<Vec<Topic>> {
    let mut topics: Vec<Topic> = Vec::new();
    // The indentation and the topic of each open level.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut raw = text.lines().enumerate();
    for &(number, line) in &chart.source.body {
        chart.budget.step()?;
        let fail = |message: &'static str| crate::StrErr::from(message).at_line(number);
        let line = strip_comment(line).trim();
        // An icon and a class do not change the drawing.
        if line.is_empty()
            || line.starts_with(":::")
            || line.starts_with("::icon")
            || after_word(line, "accTitle").is_some()
            || after_word(line, "accDescr").is_some()
        {
            continue;
        }
        let indent = raw
            .by_ref()
            .find(|(index, _)| index + 1 == number)
            .map_or(0, |(_, raw)| {
                raw.chars().take_while(|c| c.is_whitespace()).count()
            });
        while open.last().is_some_and(|&(other, _)| other >= indent) {
            open.pop();
        }
        if topics.len() >= chart.limits.max_nodes {
            return Err(fail("the mindmap has too many topics (the node limit)"));
        }
        let parent = open.last().map(|&(_, topic)| topic);
        if parent.is_none() && !topics.is_empty() {
            return Err(fail("the mindmap has more than one root"));
        }
        let (label, shape) = topic_text(line);
        check_label(label).map_err(|error| error.at_line(number))?;
        let index = topics.len();
        let depth = open.len();
        if depth > MAX_DEPTH {
            return Err(fail("the mindmap is nested too deeply"));
        }
        let parent = parent.unwrap_or(0);
        let branch = if depth <= 1 {
            topics.first().map_or(0, |root| root.children.len())
        } else {
            topics[parent].branch
        };
        let lines = wrap(label, TEXT_WIDTH, font(depth));
        let size = outline(&lines, shape, depth);
        topics.push(Topic {
            lines,
            shape,
            parent,
            depth,
            branch,
            children: Vec::new(),
            size,
            height: 0.0,
            center: (0.0, 0.0),
        });
        if index > 0 {
            topics[parent].children.push(index);
        }
        open.push((indent, index));
    }
    Ok(topics)
}

/// Splits `id[text]` into the text and its shape. A line without a shape is
/// a text.
fn topic_text(line: &str) -> (&str, Shape) {
    let line = line.split_once(":::").map_or(line, |(text, _)| text).trim();
    const SHAPES: [(&str, &str, Shape); 6] = [
        ("((", "))", Shape::Circle),
        ("{{", "}}", Shape::Hexagon),
        ("))", "((", Shape::Bang),
        ("[", "]", Shape::Square),
        ("(", ")", Shape::Rounded),
        (")", "(", Shape::Cloud),
    ];
    for (start, end, shape) in SHAPES {
        let id_end = line.find(['(', ')', '[', '{']).unwrap_or(line.len());
        if let Some(text) = line[id_end..]
            .strip_prefix(start)
            .and_then(|text| text.strip_suffix(end))
        {
            let text = text.trim().trim_matches('"').trim_matches('`');
            return (text.trim(), shape);
        }
    }
    (line, Shape::Rounded)
}

fn font(depth: usize) -> f64 {
    match depth {
        0 => 17.0,
        1 => 14.0,
        _ => 13.0,
    }
}

fn outline(lines: &[String], shape: Shape, depth: usize) -> (f64, f64) {
    let (width, height) = text_size(lines, font(depth));
    // The text of the first two levels is bold.
    let width = if depth < 2 {
        width * BOLD_WIDTH_SCALE
    } else {
        width
    };
    let (width, height) = (width + 24.0, height + 14.0);
    match shape {
        Shape::Circle => {
            let side = width.hypot(height).max(48.0);
            (side, side)
        }
        Shape::Hexagon => (width + 20.0, height),
        Shape::Cloud | Shape::Bang => (width + 28.0, height + 24.0),
        Shape::Rounded | Shape::Square => (width, height),
    }
}

/// Puts the branches on the two sides of the root, with about the same
/// height on each side, and each topic beside its parent.
fn place(chart: &Chart<'_>, topics: &mut [Topic]) -> crate::StrResult<()> {
    let branches = topics[0].children.clone();
    let total = stack_height(branches.iter().map(|&branch| topics[branch].height));
    let mut used = 0.0;
    let mut split = branches.len();
    for (index, &branch) in branches.iter().enumerate() {
        let height = topics[branch].height;
        if index > 0 && used + height / 2.0 > total / 2.0 {
            split = index;
            break;
        }
        used += height + BRANCH_GAP;
    }
    let (right, left) = branches.split_at(split);
    let mut stack: Vec<(usize, f64, Vec<usize>)> =
        vec![(0, 1.0, right.to_vec()), (0, -1.0, left.to_vec())];
    while let Some((parent, side, children)) = stack.pop() {
        chart.budget.step()?;
        let (x, y) = topics[parent].center;
        let edge = x + side * (topics[parent].size.0 / 2.0 + LEVEL_GAP);
        let mut top = y - stack_height(children.iter().map(|&child| topics[child].height)) / 2.0;
        for child in children {
            let topic = &mut topics[child];
            topic.center = (edge + side * topic.size.0 / 2.0, top + topic.height / 2.0);
            top += topic.height + BRANCH_GAP;
            stack.push((child, side, topic.children.clone()));
        }
    }
    Ok(())
}

/// The fill and the border of a topic.
fn colors(chart: &Chart<'_>, topic: &Topic) -> (&'static str, &'static str) {
    let theme = &chart.theme;
    if topic.depth == 0 {
        return (theme.ink, theme.ink);
    }
    theme
        .neo_color(topic.branch)
        .unwrap_or((theme.node_fill, theme.node_stroke))
}

fn draw_branch(chart: &Chart<'_>, svg: &mut Svg, parent: &Topic, topic: &Topic) {
    let side = (topic.center.0 - parent.center.0).signum();
    let start = (
        parent.center.0 + side * parent.size.0 / 2.0,
        parent.center.1,
    );
    let end = (topic.center.0 - side * topic.size.0 / 2.0, topic.center.1);
    let bend = side * LEVEL_GAP * 0.55;
    let mut data = String::new();
    push_command(&mut data, 'M', &[start]);
    let curve = [(start.0 + bend, start.1), (end.0 - bend, end.1), end];
    push_command(&mut data, 'C', &curve);
    let paint = Paint {
        stroke: Some(colors(chart, topic).1),
        stroke_width: Some(match topic.depth {
            1 => "4",
            2 => "2.5",
            _ => "1.5",
        }),
        ..Paint::default()
    };
    let (top, height) = (start.1.min(end.1), (start.1 - end.1).abs());
    let bounds = (start.0.min(end.0), top, (start.0 - end.0).abs(), height);
    svg.raw_path(&data, "none", paint, bounds);
}

fn draw_topic(chart: &Chart<'_>, svg: &mut Svg, topic: &Topic) {
    let (fill, stroke) = colors(chart, topic);
    let (x, y) = topic.center;
    let (width, height) = topic.size;
    let (left, top) = (x - width / 2.0, y - height / 2.0);
    let paint = Paint {
        stroke: Some(stroke),
        stroke_width: (topic.depth == 1).then_some("2"),
        ..Paint::default()
    };
    match topic.shape {
        Shape::Rounded | Shape::Square => {
            let radius = if topic.shape == Shape::Rounded {
                8.0
            } else {
                0.0
            };
            svg.rect_painted(left, top, width, height, radius, fill, paint, false);
        }
        Shape::Circle => svg.ellipse_painted(x, y, width / 2.0, height / 2.0, fill, paint),
        Shape::Hexagon => {
            let right = left + width;
            let (inner, bottom) = (12.0, top + height);
            svg.polygon_painted(
                &[
                    (left + inner, top),
                    (right - inner, top),
                    (right, y),
                    (right - inner, bottom),
                    (left + inner, bottom),
                    (left, y),
                ],
                fill,
                paint,
            );
        }
        Shape::Cloud | Shape::Bang => {
            let data = wavy_outline(topic.center, topic.size, topic.shape == Shape::Bang);
            svg.raw_path(&data, fill, paint, (left, top, width, height));
        }
    }
    let theme = &chart.theme;
    let ink = if topic.depth == 0 {
        theme.background
    } else {
        theme.ink
    };
    let paint = TextPaint {
        fill: Some(ink),
        font_size: Some(font(topic.depth)),
        bold: topic.depth < 2,
        ..TextPaint::default()
    };
    svg.text_painted(x, y, &topic.lines, Anchor::Middle, paint);
}

/// An ellipse with bumps, or with spikes for a bang.
fn wavy_outline((x, y): (f64, f64), (width, height): (f64, f64), spikes: bool) -> String {
    let count = if spikes { 18 } else { 11 };
    let point = |index: f64, reach: f64| {
        let (sin, cos) = (index / f64::from(count) * std::f64::consts::TAU).sin_cos();
        (
            x + cos * width / 2.0 * reach,
            y + sin * height / 2.0 * reach,
        )
    };
    let mut data = String::new();
    push_command(&mut data, 'M', &[point(0.0, 0.86)]);
    for index in 0..count {
        let index = f64::from(index);
        let next = point(index + 1.0, 0.86);
        if spikes {
            push_command(&mut data, 'L', &[point(index + 0.5, 1.0)]);
            push_command(&mut data, 'L', &[next]);
        } else {
            push_command(&mut data, 'Q', &[point(index + 0.5, 1.14), next]);
        }
    }
    data.push_str(" Z");
    data
}

//! Mermaid `pie` charts.

use std::f64::consts::TAU;

use super::chart::{
    Chart, LEGEND_ROW, Statements, after_word, draw_legend, ink_on, number, plain_text, push_arc,
    series_color, value_text,
};
use super::svg::{Anchor, Paint, push_command};

const RADIUS: f64 = 140.0;
/// A slice with a smaller part of the circle has its label outside.
const INNER_LABEL: f64 = 0.055;
const LABEL_FONT: f64 = 12.0;
const LABEL_ROW: f64 = 15.0;

struct Slice {
    label: String,
    value: f64,
}

pub(super) fn render_pie(chart: &Chart<'_>) -> crate::StrResult<String> {
    let mut statements = chart.statements()?;
    let mut show_data = false;
    let mut head = statements.head;
    if let Some(rest) = after_word(head, "showData") {
        show_data = true;
        head = rest;
    }
    if let Some(title) = after_word(head, "title") {
        statements.title = Some(plain_text(title, chart.source.header_line)?);
    }
    let mut slices: Vec<Slice> = Vec::new();
    for &(line, text) in &statements.lines {
        chart.budget.step()?;
        let fail = |message: &'static str| crate::StrErr::from(message).at_line(line);
        if text == "showData" {
            show_data = true;
            continue;
        }
        let (label, value) = text
            .rsplit_once(':')
            .ok_or_else(|| fail(cold!("a pie slice needs a label, ':' and a number")))?;
        let value = number(value)
            .filter(|value| *value >= 0.0)
            .ok_or_else(|| fail(cold!("the value of a pie slice is not a positive number")))?;
        if slices.len() >= chart.limits.max_nodes {
            return Err(fail(cold!(
                "the pie chart has too many slices (the node limit)"
            )));
        }
        slices.push(Slice {
            label: plain_text(label, line)?,
            value,
        });
    }
    draw(chart, &statements, &slices, show_data)
}

fn draw(
    chart: &Chart<'_>,
    statements: &Statements<'_>,
    slices: &[Slice],
    show_data: bool,
) -> crate::StrResult<String> {
    let total: f64 = slices.iter().map(|slice| slice.value).sum();
    if total <= 0.0 {
        return Err(cold!("the pie chart has no slice with a value").into());
    }
    let theme = &chart.theme;
    let mut svg = chart.svg();
    let point = |part: f64, radius: f64| {
        let (sin, cos) = (part * TAU).sin_cos();
        (sin * radius, -cos * radius)
    };
    let border = Paint {
        stroke: Some(theme.background),
        stroke_width: Some("2"),
        ..Paint::default()
    };
    let bounds = (-RADIUS, -RADIUS, 2.0 * RADIUS, 2.0 * RADIUS);
    let mut start = 0.0;
    let mut labels = Vec::with_capacity(slices.len());
    for (index, slice) in slices.iter().enumerate() {
        chart.budget.step()?;
        let part = slice.value / total;
        if part <= 0.0 {
            continue;
        }
        let end = start + part;
        let fill = series_color(theme, index);
        if part > 0.9999 {
            svg.circle(0.0, 0.0, RADIUS, fill, theme.background);
        } else {
            let mut data = String::new();
            push_command(&mut data, 'M', &[(0.0, 0.0)]);
            push_command(&mut data, 'L', &[point(start, RADIUS)]);
            push_arc(&mut data, RADIUS, (part > 0.5, true), point(end, RADIUS));
            data.push_str(" Z");
            svg.raw_path(&data, fill, border, bounds);
        }
        labels.push((f64::midpoint(start, end), part, fill));
        start = end;
    }
    // The labels outside go down on the right side and up on the left side,
    // so each one starts after the label before it.
    let (mut below, mut above) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut right = RADIUS;
    for (middle, part, fill) in labels {
        let text = percent(part);
        if part >= INNER_LABEL {
            let reach = if part > 0.9999 { 0.0 } else { RADIUS * 0.7 };
            let (x, y) = point(middle, reach);
            svg.text_styled(
                x,
                y,
                &text,
                Anchor::Middle,
                LABEL_FONT,
                ink_on(fill),
                true,
                false,
            );
            continue;
        }
        let edge = point(middle, RADIUS);
        let (mut x, mut y) = point(middle, RADIUS + 16.0);
        let anchor = if middle < 0.5 {
            y = y.max(below + LABEL_ROW);
            below = y;
            x = x.max(edge.0) + 4.0;
            right = right.max(x + 40.0);
            Anchor::Start
        } else {
            y = y.min(above - LABEL_ROW);
            above = y;
            x = x.min(edge.0) - 4.0;
            Anchor::End
        };
        let side = if anchor == Anchor::Start { -2.0 } else { 2.0 };
        svg.line_styled(edge, (x + side, y), theme.muted, false);
        svg.text_styled(x, y, &text, anchor, LABEL_FONT, theme.ink, false, false);
    }
    let names: Vec<String> = slices
        .iter()
        .map(|slice| {
            if show_data {
                weavon_ast::join_text!(&slice.label, " [", value_text(slice.value), "]")
            } else {
                slice.label.clone()
            }
        })
        .collect();
    let top = -(slices.len() as f64 - 1.0) * LEGEND_ROW / 2.0;
    draw_legend(
        &mut svg,
        (right + 28.0, top),
        names
            .iter()
            .enumerate()
            .map(|(index, name)| (name.as_str(), series_color(theme, index))),
    );
    statements.finish(svg, "Pie chart")
}

/// A part of the circle as a whole percentage. A small part is not zero.
fn percent(part: f64) -> String {
    let whole = (part * 100.0).round();
    if whole < 1.0 {
        "<1%".to_owned()
    } else {
        weavon_ast::join_text!(whole as u32, "%")
    }
}

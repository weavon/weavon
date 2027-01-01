//! Mermaid `timeline` diagrams.

use super::chart::{
    Chart, NO_BORDER, Statements, after_word, ink_on, lines_height, plain_text, series_color, wrap,
};
use super::svg::{Anchor, Marker, Stroke, TextPaint};

const COLUMN: f64 = 156.0;
const GAP: f64 = 14.0;
const PAD: f64 = 10.0;
const FONT: f64 = 13.0;
const SECTION_HEIGHT: f64 = 30.0;

struct Period {
    name: String,
    events: Vec<String>,
    /// The index of the section, when the source has sections.
    section: Option<usize>,
}

pub(super) fn render_timeline(chart: &Chart<'_>) -> crate::StrResult<String> {
    let statements = chart.statements()?;
    let mut sections: Vec<String> = Vec::new();
    let mut periods: Vec<Period> = Vec::new();
    let mut events = 0;
    for &(line, text) in &statements.lines {
        chart.budget.step()?;
        let fail = |message: &'static str| crate::StrErr::from(message).at_line(line);
        if let Some(name) = after_word(text, "section") {
            if sections.len() >= chart.limits.max_nodes {
                return Err(fail(cold!(
                    "the timeline has too many sections (the node limit)"
                )));
            }
            sections.push(plain_text(name, line)?);
            continue;
        }
        let mut parts = split_events(text).into_iter();
        let name = parts.next().unwrap_or_default();
        if !name.is_empty() {
            if periods.len() >= chart.limits.max_nodes {
                return Err(fail(cold!(
                    "the timeline has too many periods (the node limit)"
                )));
            }
            periods.push(Period {
                name: plain_text(name, line)?,
                events: Vec::new(),
                section: sections.len().checked_sub(1),
            });
        }
        let period = periods
            .last_mut()
            .ok_or_else(|| fail(cold!("an event has no time period before it")))?;
        for event in parts.filter(|event| !event.is_empty()) {
            events += 1;
            if events > chart.limits.max_edges {
                return Err(fail(cold!(
                    "the timeline has too many events (the edge limit)"
                )));
            }
            period.events.push(plain_text(event, line)?);
        }
    }
    if periods.is_empty() {
        return Err(cold!("the timeline has no time period").into());
    }
    draw(chart, &statements, &sections, &periods)
}

/// Splits `period : event : event`. A colon separates when a space or the
/// end of the line is after it, so a time such as 10:30 stays in one part.
fn split_events(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (index, _) in text.match_indices(':') {
        let after = &text[index + 1..];
        if after.is_empty() || after.starts_with(char::is_whitespace) {
            parts.push(text[start..index].trim());
            start = index + 1;
        }
    }
    parts.push(text[start..].trim());
    parts
}

fn draw(
    chart: &Chart<'_>,
    statements: &Statements<'_>,
    sections: &[String],
    periods: &[Period],
) -> crate::StrResult<String> {
    let theme = &chart.theme;
    let mut svg = chart.svg();
    let left = |column: usize| column as f64 * (COLUMN + GAP);
    let color = |index: usize| {
        let period = &periods[index];
        series_color(theme, period.section.unwrap_or(index))
    };
    let bold = |fill: &'static str| TextPaint {
        fill: Some(ink_on(fill)),
        font_size: Some(FONT),
        bold: true,
        ..TextPaint::default()
    };

    let mut top = 0.0;
    if !sections.is_empty() {
        for (index, name) in sections.iter().enumerate() {
            chart.budget.step()?;
            let mut columns = (0..periods.len()).filter(|&p| periods[p].section == Some(index));
            let Some(first) = columns.next() else {
                continue;
            };
            let last = columns.next_back().unwrap_or(first);
            let (x, right) = (left(first), left(last) + COLUMN);
            let fill = series_color(theme, index);
            let lines = wrap(name, right - x - 2.0 * PAD, FONT);
            let height = lines_height(lines.len(), FONT) + 12.0;
            svg.rect_painted(x, -height, right - x, height, 6.0, fill, NO_BORDER, false);
            let middle = f64::midpoint(x, right);
            svg.text_painted(middle, -height / 2.0, &lines, Anchor::Middle, bold(fill));
        }
        top = SECTION_HEIGHT / 2.0;
    }

    let names: Vec<Vec<String>> = periods
        .iter()
        .map(|period| wrap(&period.name, COLUMN - 2.0 * PAD, FONT))
        .collect();
    let tallest = names.iter().map(Vec::len).max().unwrap_or(1);
    let height = lines_height(tallest, FONT) + 2.0 * PAD;
    let axis = top + height + 22.0;
    let end = left(periods.len() - 1) + COLUMN + 16.0;
    svg.polyline(
        &[(-8.0, axis), (end, axis)],
        Stroke::Thick,
        None,
        Some(Marker::Arrow),
    );
    for (index, (period, name)) in periods.iter().zip(&names).enumerate() {
        chart.budget.step()?;
        let fill = color(index);
        let (x, middle) = (left(index), left(index) + COLUMN / 2.0);
        svg.rect_painted(x, top, COLUMN, height, 6.0, fill, NO_BORDER, false);
        svg.text_painted(middle, top + height / 2.0, name, Anchor::Middle, bold(fill));
        svg.line_styled((middle, top + height), (middle, axis), theme.muted, false);
        let mut y = axis + 22.0;
        let mut from = axis;
        for event in &period.events {
            chart.budget.step()?;
            let lines = wrap(event, COLUMN - 2.0 * PAD, FONT);
            let height = lines_height(lines.len(), FONT) + 14.0;
            svg.line_styled((middle, from), (middle, y), theme.muted, true);
            svg.rect_styled(x, y, COLUMN, height, 6.0, theme.background, fill, false);
            let text = TextPaint {
                font_size: Some(FONT),
                ..TextPaint::default()
            };
            svg.text_painted(middle, y + height / 2.0, &lines, Anchor::Middle, text);
            from = y + height;
            y = from + 10.0;
        }
        svg.circle(middle, axis, 6.0, fill, theme.background);
    }
    statements.finish(svg, "Timeline")
}

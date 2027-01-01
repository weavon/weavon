//! Mermaid `xychart` diagrams (bars and lines on two axes).

use super::chart::{
    Chart, NO_BORDER, Statements, after_word, draw_legend, number, plain_text, series_color,
    split_list, text_size, tick_step, tick_text, ticks, value_text, wrap,
};
use super::svg::{Anchor, Paint, Stroke, Svg, TextPaint, text_width};

/// The length of the value axis.
const VALUE_LENGTH: f64 = 300.0;
/// The limits of the length of the category axis.
const MIN_LENGTH: f64 = 420.0;
const MAX_LENGTH: f64 = 1100.0;
const AXIS_FONT: f64 = 12.0;
const TITLE_FONT: f64 = 13.0;
/// The largest width of one bar.
const MAX_BAR: f64 = 40.0;
/// The largest width of a category label.
const MAX_CATEGORY: f64 = 110.0;
/// A line with more points has no dots.
const MAX_DOTS: usize = 40;

struct Series {
    name: String,
    bar: bool,
    values: Vec<f64>,
}

#[derive(Default)]
enum Scale {
    /// The axis has no labels in the source.
    #[default]
    Free,
    Range(f64, f64),
    Categories(Vec<String>),
}

#[derive(Default)]
struct AxisSpec {
    title: String,
    scale: Scale,
}

pub(super) fn render_xychart(chart: &Chart<'_>) -> crate::StrResult<String> {
    let statements = chart.statements()?;
    let mut x_axis = AxisSpec::default();
    let mut y_axis = AxisSpec::default();
    let mut series: Vec<Series> = Vec::new();
    let mut values = 0;
    for &(line, text) in &statements.lines {
        chart.budget.step()?;
        if let Some(rest) = after_word(text, "x-axis") {
            x_axis = axis(rest, line)?;
        } else if let Some(rest) = after_word(text, "y-axis") {
            y_axis = axis(rest, line)?;
        } else if let Some((bar, rest)) = after_word(text, "bar")
            .map(|rest| (true, rest))
            .or_else(|| after_word(text, "line").map(|rest| (false, rest)))
        {
            let one = read_series(bar, rest, line)?;
            values += one.values.len();
            if series.len() >= chart.limits.max_nodes || values > chart.limits.max_edges {
                return Err(crate::StrErr::from(cold!(
                    "the chart has too many values (the edge limit)"
                ))
                .at_line(line));
            }
            series.push(one);
        } else {
            return Err(crate::StrErr::from(cold!(
                "a statement is not an axis, a 'bar' or a 'line'"
            ))
            .at_line(line));
        }
    }
    if series.is_empty() {
        return Err(cold!("the chart has no 'bar' and no 'line'").into());
    }
    let horizontal = statements.head.starts_with("horizontal")
        || chart.source.config.text("xyChart.chartOrientation") == Some("horizontal");
    Plot::new(&x_axis, &y_axis, &series, horizontal).draw(chart, &statements)
}

/// Reads `"title" [a, b]`, `title low --> high` or `title`.
fn axis(text: &str, line: usize) -> crate::StrResult<AxisSpec> {
    let fail = |message: &'static str| crate::StrErr::from(message).at_line(line);
    if let Some((title, list)) = text.split_once('[') {
        let list = list
            .trim_end()
            .strip_suffix(']')
            .ok_or_else(|| fail(cold!("the list of an axis has no closing ']'")))?;
        let names = split_list(list, ',')
            .into_iter()
            .map(|name| plain_text(name, line))
            .collect::<Result<_, _>>()?;
        return Ok(AxisSpec {
            title: plain_text(title, line)?,
            scale: Scale::Categories(names),
        });
    }
    let Some((left, high)) = text.split_once("-->") else {
        return Ok(AxisSpec {
            title: plain_text(text, line)?,
            scale: Scale::Free,
        });
    };
    let left = left.trim();
    let (title, low) = left
        .rsplit_once(|c: char| c.is_whitespace() || c == '"')
        .map_or(("", left), |(title, low)| (title.trim_matches('"'), low));
    match (number(low), number(high)) {
        (Some(low), Some(high)) if low != high => Ok(AxisSpec {
            title: plain_text(title, line)?,
            scale: Scale::Range(low, high),
        }),
        _ => Err(fail(cold!(
            "the range of an axis is not two different numbers"
        ))),
    }
}

/// Reads `"name" [1, 2.5, 3]`.
fn read_series(bar: bool, text: &str, line: usize) -> crate::StrResult<Series> {
    let fail = |message: &'static str| crate::StrErr::from(message).at_line(line);
    let (name, list) = text
        .split_once('[')
        .and_then(|(name, list)| Some((name, list.trim_end().strip_suffix(']')?)))
        .ok_or_else(|| fail(cold!("a series needs a list of numbers in '[' and ']'")))?;
    let values = split_list(list, ',')
        .into_iter()
        .map(|value| {
            number(value).ok_or_else(|| fail(cold!("a value of a series is not a number")))
        })
        .collect::<Result<_, _>>()?;
    Ok(Series {
        name: plain_text(name, line)?,
        bar,
        values,
    })
}

fn part_of_range(value: f64, low: f64, high: f64) -> f64 {
    ((value - low) / (high - low)).clamp(0.0, 1.0)
}

/// The scales and the size of the drawing.
struct Plot<'a> {
    x_title: &'a str,
    y_title: &'a str,
    series: &'a [Series],
    horizontal: bool,
    /// The labels of the category axis and their places.
    labels: Vec<(f64, Vec<String>)>,
    count: usize,
    length: f64,
    low: f64,
    high: f64,
    ticks: Vec<Tick>,
}

struct Tick {
    value: f64,
    label: String,
}

impl<'a> Plot<'a> {
    fn new(
        x_axis: &'a AxisSpec,
        y_axis: &'a AxisSpec,
        series: &'a [Series],
        horizontal: bool,
    ) -> Plot<'a> {
        let names = match &x_axis.scale {
            Scale::Categories(names) => names.len(),
            Scale::Free | Scale::Range(..) => 0,
        };
        let count = series
            .iter()
            .map(|one| one.values.len())
            .fold(names, usize::max)
            .max(1);
        let bars = series.iter().filter(|one| one.bar).count();
        let label = |name: &str| (text_width(name) * AXIS_FONT / 14.0).min(MAX_CATEGORY);
        let widest = match &x_axis.scale {
            Scale::Categories(names) if !horizontal => {
                names.iter().map(|name| label(name)).fold(0.0, f64::max)
            }
            _ => 16.0,
        };
        let band = (widest + 14.0).max(bars as f64 * 16.0 + 14.0);
        let length =
            (count as f64 * band).clamp(if horizontal { 200.0 } else { MIN_LENGTH }, MAX_LENGTH);
        let mut plot = Plot {
            x_title: &x_axis.title,
            y_title: &y_axis.title,
            series,
            horizontal,
            labels: Vec::new(),
            count,
            length,
            low: 0.0,
            high: 1.0,
            ticks: Vec::new(),
        };
        plot.set_labels(&x_axis.scale);
        plot.set_range(&y_axis.scale);
        plot
    }

    fn band(&self) -> f64 {
        self.length / self.count as f64
    }

    fn center(&self, index: usize) -> f64 {
        (index as f64 + 0.5) * self.band()
    }

    fn set_labels(&mut self, scale: &Scale) {
        let band = self.band();
        match scale {
            Scale::Range(low, high) => {
                // The first value is at the start of the range and the last
                // value is at its end.
                let step = tick_step(*low, *high, 8.0);
                let span = self.length - band;
                self.labels = ticks(low.min(*high), low.max(*high), step)
                    .into_iter()
                    .map(|tick| {
                        let place = band / 2.0 + part_of_range(tick, *low, *high) * span;
                        (place, vec![tick_text(tick, step)])
                    })
                    .collect();
            }
            Scale::Categories(names) => {
                let lines: Vec<Vec<String>> = names
                    .iter()
                    .map(|name| {
                        let width = if self.horizontal {
                            MAX_CATEGORY
                        } else {
                            (band - 8.0).max(48.0)
                        };
                        wrap(name, width.min(MAX_CATEGORY), AXIS_FONT)
                    })
                    .collect();
                let size = |lines: &Vec<String>| {
                    let (width, height) = text_size(lines, AXIS_FONT);
                    if self.horizontal { height } else { width + 6.0 }
                };
                // Labels that are wider than their band leave some out.
                let widest = lines.iter().map(size).fold(0.0, f64::max);
                let every = (widest / band).ceil().max(1.0) as usize;
                self.labels = lines
                    .into_iter()
                    .enumerate()
                    .step_by(every)
                    .map(|(index, lines)| (self.center(index), lines))
                    .collect();
            }
            Scale::Free => {
                let every = (22.0 / band).ceil().max(1.0) as usize;
                self.labels = (0..self.count)
                    .step_by(every)
                    .map(|index| (self.center(index), vec![(index + 1).to_string()]))
                    .collect();
            }
        }
    }

    fn set_range(&mut self, scale: &Scale) {
        if let &Scale::Range(low, high) = scale {
            (self.low, self.high) = (low, high);
        } else {
            let values = self.series.iter().flat_map(|one| &one.values);
            let (mut low, mut high) = values
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &value| {
                    (low.min(value), high.max(value))
                });
            // A bar shows its value by its length, so its axis has the zero.
            if self.series.iter().any(|one| one.bar) || low == high {
                (low, high) = (low.min(0.0), high.max(0.0));
            }
            if low >= high {
                (low, high) = (0.0, 1.0);
            }
            let step = tick_step(low, high, 5.0);
            let first = (low / step + 1e-9).floor();
            let last = (high / step - 1e-9).ceil().max(first + 1.0);
            (self.low, self.high) = (first * step, last * step);
        }
        let (low, high) = (self.low.min(self.high), self.low.max(self.high));
        let step = tick_step(low, high, 5.0);
        self.ticks = ticks(low, high, step)
            .into_iter()
            .map(|value| Tick {
                value,
                label: tick_text(value, step),
            })
            .collect();
    }

    /// The place of a value on the value axis, from 0 at the category axis.
    fn along(&self, value: f64) -> f64 {
        part_of_range(value, self.low, self.high) * VALUE_LENGTH
    }

    /// The point of a place on the category axis and on the value axis.
    fn point(&self, across: f64, along: f64) -> (f64, f64) {
        if self.horizontal {
            (along, across)
        } else {
            (across, VALUE_LENGTH - along)
        }
    }

    fn draw(&self, chart: &Chart<'_>, statements: &Statements<'_>) -> crate::StrResult<String> {
        let theme = &chart.theme;
        let mut svg = chart.svg();
        for tick in &self.ticks {
            let along = self.along(tick.value);
            let (from, to) = (self.point(0.0, along), self.point(self.length, along));
            svg.line_styled(from, to, theme.grid, false);
        }
        self.draw_bars(chart, &mut svg)?;
        self.draw_lines(chart, &mut svg)?;
        let zero = self.along(0.0);
        svg.line_styled(
            self.point(0.0, zero),
            self.point(self.length, zero),
            theme.ink,
            false,
        );
        let reach = self.draw_axis_text(&mut svg);
        let named: Vec<(&str, &'static str)> = self
            .series
            .iter()
            .enumerate()
            .filter(|(_, one)| !one.name.is_empty())
            .map(|(index, one)| (one.name.as_str(), series_color(theme, index)))
            .collect();
        draw_legend(&mut svg, (reach + 24.0, 10.0), named.into_iter());
        statements.finish(svg, "XY chart")
    }

    fn draw_bars(&self, chart: &Chart<'_>, svg: &mut Svg) -> crate::StrResult<()> {
        let bars = self.series.iter().filter(|one| one.bar).count();
        let width = (self.band() * 0.75 / bars.max(1) as f64).min(MAX_BAR);
        let gap = if width > 6.0 { 2.0 } else { 0.0 };
        let show_values = chart.source.config.boolean("xyChart.showDataLabel") == Some(true);
        let zero = self.along(0.0);
        let mut slot = 0;
        for (index, one) in self.series.iter().enumerate() {
            if !one.bar {
                continue;
            }
            let start = -(bars as f64) * width / 2.0 + slot as f64 * width;
            slot += 1;
            for (place, &value) in one.values.iter().enumerate() {
                chart.budget.step()?;
                let across = self.center(place) + start + gap / 2.0;
                let along = self.along(value);
                let (x0, y0) = self.point(across, zero);
                let (x1, y1) = self.point(across + width - gap, along);
                svg.rect_painted(
                    x0.min(x1),
                    y0.min(y1),
                    (x1 - x0).abs(),
                    (y1 - y0).abs(),
                    2.0,
                    series_color(&chart.theme, index),
                    NO_BORDER,
                    false,
                );
                if show_values {
                    let (x, y) = self.point(across + (width - gap) / 2.0, along);
                    let up = if along < zero { -1.0 } else { 1.0 };
                    let (x, y, anchor) = match (self.horizontal, along < zero) {
                        (true, false) => (x + 5.0, y, Anchor::Start),
                        (true, true) => (x - 5.0, y, Anchor::End),
                        _ => (x, y - 9.0 * up, Anchor::Middle),
                    };
                    let ink = chart.theme.ink;
                    svg.text_styled(x, y, &value_text(value), anchor, 11.0, ink, false, false);
                }
            }
        }
        Ok(())
    }

    fn draw_lines(&self, chart: &Chart<'_>, svg: &mut Svg) -> crate::StrResult<()> {
        for (index, one) in self.series.iter().enumerate() {
            if one.bar {
                continue;
            }
            chart.budget.step()?;
            let color = series_color(&chart.theme, index);
            let points: Vec<(f64, f64)> = one
                .values
                .iter()
                .enumerate()
                .map(|(place, &value)| self.point(self.center(place), self.along(value)))
                .collect();
            let paint = Paint {
                stroke: Some(color),
                stroke_width: Some("2.5"),
                ..Paint::default()
            };
            svg.polyline_painted(&points, paint, Stroke::Solid, None, None);
            if points.len() <= MAX_DOTS {
                for (x, y) in points {
                    svg.circle(x, y, 4.0, color, chart.theme.background);
                }
            }
        }
        Ok(())
    }

    /// Draws the labels and the titles of the axes. Returns the right side of
    /// the drawing.
    fn draw_axis_text(&self, svg: &mut Svg) -> f64 {
        let theme = svg.theme();
        let small = TextPaint {
            fill: Some(theme.muted),
            font_size: Some(AXIS_FONT),
            ..TextPaint::default()
        };
        let mut left: f64 = 0.0;
        let mut below: f64 = 0.0;
        let bottom = self.point(0.0, 0.0).1;
        let bottom = if self.horizontal { self.length } else { bottom };
        let values = self
            .ticks
            .iter()
            .map(|tick| (self.along(tick.value), vec![tick.label.clone()]));
        let (under, beside): (Vec<_>, Vec<_>) = if self.horizontal {
            (values.collect(), self.labels.clone())
        } else {
            let height = |(place, lines)| (VALUE_LENGTH - place, lines);
            (self.labels.clone(), values.map(height).collect())
        };
        for (x, lines) in under {
            let (_, height) = text_size(&lines, AXIS_FONT);
            below = below.max(height);
            svg.text_painted(
                x,
                bottom + 8.0 + height / 2.0,
                &lines,
                Anchor::Middle,
                small,
            );
        }
        for (y, lines) in beside {
            left = left.max(text_size(&lines, AXIS_FONT).0);
            svg.text_painted(-8.0, y, &lines, Anchor::End, small);
        }
        let width = if self.horizontal {
            VALUE_LENGTH
        } else {
            self.length
        };
        let (under, beside) = if self.horizontal {
            (self.y_title, self.x_title)
        } else {
            (self.x_title, self.y_title)
        };
        let title = |svg: &mut Svg, x: f64, y: f64, text: &str, anchor: Anchor| {
            svg.text_styled(x, y, text, anchor, TITLE_FONT, theme.ink, false, false);
        };
        if !under.is_empty() {
            let y = bottom + below + 24.0;
            title(svg, width / 2.0, y, under, Anchor::Middle);
        }
        // The title of the upright axis is above it, so its text is level.
        if !beside.is_empty() {
            title(svg, -8.0 - left, -20.0, beside, Anchor::Start);
        }
        width
    }
}

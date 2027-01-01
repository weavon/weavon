//! Pure-Rust vector SVG renderer for native data charts: bar (grouped or
//! stacked), line, scatter, area, pie and donut, histogram, and box plot.
//!
//! Emits clean, deterministic, self-contained `<svg>` documents with nice
//! 1/2/5×10^k tick scaling, a colorblind-friendly palette, legends, axis labels,
//! an optional right-hand axis, data labels, gridlines, and negative-value
//! baselines that render identically in HTML and in embedded PDF via
//! `weavon-vector`.

use super::{ChartKind, ResolvedChart, Series};
use crate::diagrams::svg::{
    FONT_SIZE, push_attr_num, push_attr_str, push_esc, push_num, push_svg_header, text_width,
};
use crate::util::push_parts;

mod marks;
pub(super) mod scale;
mod series;

use marks::{Marks, box_categories};
use scale::{AxisScale, compute_nice_scale, format_tick};
use series::{
    draw_bar_series, draw_bins, draw_boxes, draw_line_series, draw_pie, draw_scatter_series,
    draw_stacked_bars,
};

/// Colorblind-friendly Okabe-Ito-inspired palette.
const PALETTE: &str = "#0072B2#E69F00#009E73#D55E00#CC79A7#56B4E9#8C564B#332288";

const TICK_FONT: f64 = 11.5;
const AXIS_TITLE_FONT: f64 = 12.5;
const LEGEND_FONT: f64 = 12.0;
const TITLE_FONT: f64 = 16.0;

fn series_color(idx: usize, custom: Option<&str>) -> &str {
    custom.unwrap_or_else(|| {
        let off = (idx % 8) * 7;
        PALETTE.get(off..off + 7).unwrap_or("#0072B2")
    })
}

/// Renders a [`ResolvedChart`] into a standalone, deterministic SVG string.
pub(crate) fn render_chart(chart: &ResolvedChart) -> crate::StrResult<String> {
    let marks = Marks::new(chart)?;
    let boxed;
    let chart = if matches!(marks, Marks::Boxes(_)) {
        boxed = box_categories(chart);
        &boxed
    } else {
        chart
    };
    let frame = measure_chart(chart, &marks)?;
    let width = chart.width;
    let height = frame.height;

    let aria = chart.title.as_deref().unwrap_or(match chart.kind {
        ChartKind::Bar if chart.stacked => "Stacked bar chart",
        ChartKind::Bar => "Bar chart",
        ChartKind::Line => "Line chart",
        ChartKind::Scatter => "Scatter plot",
        ChartKind::Area => "Area chart",
        ChartKind::Pie if chart.hole > 0.0 => "Donut chart",
        ChartKind::Pie => "Pie chart",
        ChartKind::Histogram => "Histogram",
        ChartKind::Box => "Box plot",
    });

    let mut out = String::with_capacity(4096);
    push_svg_header(&mut out, 0.0, 0.0, width, height, aria, None);
    // Clean white backdrop.
    out.push_str("<rect x=\"0\" y=\"0\"");
    push_attr_num(&mut out, "width", width);
    push_attr_num(&mut out, "height", height);
    out.push_str(" fill=\"#ffffff\"/>\n");

    // Title.
    if let Some(title) = &chart.title {
        svg_text(
            &mut out,
            width / 2.0,
            18.0 + 11.0,
            "middle",
            TITLE_FONT,
            true,
            "#0f172a",
            title,
        );
    }

    draw_legend(&mut out, chart, &frame);
    let axes = !matches!(marks, Marks::Slices(_));
    if axes {
        draw_y_grid(&mut out, chart, &frame);
        draw_x_grid(&mut out, chart, &frame);
    }
    match &marks {
        Marks::Plain => match chart.kind {
            ChartKind::Line | ChartKind::Area => draw_line_series(&mut out, chart, &frame),
            ChartKind::Scatter => draw_scatter_series(&mut out, chart, &frame)?,
            _ => draw_bar_series(&mut out, chart, &frame),
        },
        Marks::Stacked => draw_stacked_bars(&mut out, chart, &frame),
        Marks::Bins(bins) => draw_bins(&mut out, chart, &frame, bins),
        Marks::Boxes(boxes) => draw_boxes(&mut out, chart, &frame, boxes),
        Marks::Slices(slices) => draw_pie(&mut out, chart, &frame, slices),
    }
    if axes {
        draw_axes(&mut out, chart, &frame);
    }

    out.push_str("</svg>");
    Ok(out)
}

struct Axis {
    scale: AxisScale,
    labels: Vec<String>,
}

impl Axis {
    fn new(scale: AxisScale) -> Self {
        let labels = scale
            .ticks
            .iter()
            .map(|&v| format_tick(v, scale.step))
            .collect();
        Self { scale, labels }
    }

    fn widest_label(&self, tick_scale: f64) -> f64 {
        self.labels
            .iter()
            .map(|s| text_width(s) * tick_scale)
            .fold(28.0_f64, f64::max)
    }
}

struct ChartFrame {
    y: Axis,
    y2: Option<Axis>,
    x_scale: Option<AxisScale>,
    legend_rows: Vec<Vec<LegendItem>>,
    y_label: Option<String>,
    height: f64,
    title_h: f64,
    tick_scale: f64,
    plot_x: f64,
    plot_y: f64,
    plot_w: f64,
    plot_h: f64,
}

impl ChartFrame {
    fn map_x(&self, scale: &AxisScale, v: f64) -> f64 {
        self.plot_x + ((v - scale.min) / (scale.max - scale.min)) * self.plot_w
    }

    fn map_on(&self, scale: &AxisScale, v: f64) -> f64 {
        let y_span = scale.max - scale.min;
        self.plot_y + self.plot_h - ((v - scale.min) / y_span) * self.plot_h
    }

    fn map_y(&self, v: f64) -> f64 {
        self.map_on(&self.y.scale, v)
    }

    fn zero_on(&self, scale: &AxisScale) -> f64 {
        self.map_on(scale, 0.0_f64.clamp(scale.min, scale.max))
    }

    fn scale_of(&self, series: &Series) -> &AxisScale {
        match &self.y2 {
            Some(axis) if series.right => &axis.scale,
            _ => &self.y.scale,
        }
    }
}

fn widen(span: &mut (f64, f64), v: f64) {
    span.0 = span.0.min(v);
    span.1 = span.1.max(v);
}

fn stack_totals(chart: &ResolvedChart) -> Vec<(f64, f64)> {
    let cat_count = category_count(chart);
    let mut totals = vec![(0.0, 0.0); cat_count];
    for s in &chart.series {
        let use_slot_x = has_slot_numbers(s, cat_count);
        for (pt_idx, &(x, y)) in s.points.iter().enumerate() {
            if y.is_finite() {
                let total = &mut totals[slot(use_slot_x, x, pt_idx, cat_count)];
                if y < 0.0 {
                    total.0 += y;
                } else {
                    total.1 += y;
                }
            }
        }
    }
    totals
}

fn measure_chart(chart: &ResolvedChart, marks: &Marks) -> crate::StrResult<ChartFrame> {
    let empty = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut left, mut right, mut xs) = (empty, empty, empty);
    let mut y_label = chart.y_label.clone();
    match marks {
        Marks::Plain => {
            for s in &chart.series {
                let span = if s.right { &mut right } else { &mut left };
                for &(x, y) in &s.points {
                    if x.is_finite() && y.is_finite() {
                        widen(&mut xs, x);
                        widen(span, y);
                    }
                }
            }
            if left.0 > left.1 {
                (left, right) = (right, empty);
                y_label = y_label.or_else(|| chart.y2_label.clone());
            }
        }
        Marks::Stacked => {
            for (negative, positive) in stack_totals(chart) {
                widen(&mut left, negative);
                widen(&mut left, positive);
            }
        }
        Marks::Bins(bins) => {
            widen(&mut left, 0.0);
            for &count in bins.counts.iter().flatten() {
                widen(&mut left, count as f64);
            }
            widen(&mut xs, bins.lo);
            widen(&mut xs, bins.lo + bins.width * bins.count as f64);
        }
        Marks::Boxes(boxes) => {
            for summary in boxes.iter().flatten() {
                widen(&mut left, summary[0]);
                widen(&mut left, summary[4]);
            }
        }
        Marks::Slices(_) => {
            widen(&mut left, 0.0);
            widen(&mut left, 1.0);
        }
    }
    if !left.0.is_finite() || !left.1.is_finite() {
        return Err(cold!("the chart has no finite numeric values").into());
    }

    let anchor_zero = matches!(
        chart.kind,
        ChartKind::Bar | ChartKind::Area | ChartKind::Histogram
    );
    let y_ticks = match marks {
        Marks::Bins(_) => left.1.min(5.0) as usize,
        _ => 5,
    };
    let y = Axis::new(compute_nice_scale(left.0, left.1, y_ticks, anchor_zero)?);
    let y2 = if right.0 <= right.1 {
        Some(Axis::new(compute_nice_scale(
            right.0,
            right.1,
            5,
            anchor_zero,
        )?))
    } else {
        None
    };
    let categorical_x =
        !matches!(marks, Marks::Bins(_)) && (chart.kind.categorical() || !chart.labels.is_empty());
    let x_scale = if categorical_x {
        None
    } else {
        Some(compute_nice_scale(xs.0, xs.1, 6, false)?)
    };

    let width = chart.width;
    let tick_scale = TICK_FONT / FONT_SIZE;

    // Measure widest Y tick label for left margin.
    let max_y_tick_w = y.widest_label(tick_scale);

    let show_legend = chart.show_legend.unwrap_or(match marks {
        Marks::Slices(_) => true,
        Marks::Boxes(_) => false,
        _ => chart.series.len() >= 2,
    });

    // Lay out legend items into wrapped rows.
    let legend_rows = if show_legend {
        layout_legend_rows(
            legend_entries(chart, marks, y2.is_some()),
            (width - 48.0).max(160.0),
        )
    } else {
        Vec::new()
    };

    let title_h = if chart.title.is_some() { 30.0 } else { 0.0 };
    let legend_h = if legend_rows.is_empty() {
        0.0
    } else {
        legend_rows.len() as f64 * 22.0 + 8.0
    };
    let margin_top = 18.0 + title_h + legend_h;
    let y_title_w = if y_label.is_some() { 22.0 } else { 0.0 };
    let margin_left = (16.0 + y_title_w + max_y_tick_w + 10.0).min(width * 0.35);
    let margin_right = match &y2 {
        Some(axis) => {
            let y2_title_w = if chart.y2_label.is_some() { 22.0 } else { 0.0 };
            (10.0 + axis.widest_label(tick_scale) + y2_title_w + 16.0).min(width * 0.35)
        }
        None => 24.0,
    };
    let height = match marks {
        Marks::Slices(_) => pie_height(chart, margin_top),
        _ => chart.height,
    };
    let x_title_h = if chart.x_label.is_some() { 22.0 } else { 0.0 };
    let margin_bottom = 16.0 + 22.0 + x_title_h;

    Ok(ChartFrame {
        y,
        y2,
        x_scale,
        legend_rows,
        y_label,
        height,
        title_h,
        tick_scale,
        plot_x: margin_left,
        plot_y: margin_top,
        plot_w: (width - margin_left - margin_right).max(80.0),
        plot_h: (height - margin_top - margin_bottom).max(60.0),
    })
}

const PIE_MARGIN: f64 = 16.0;

fn pie_radius(width: f64, room: f64) -> f64 {
    ((width - 48.0).min(room - PIE_MARGIN) / 2.0).max(20.0)
}

/// Returns the height of a pie chart whose plot starts at `plot_y`. The chart
/// grows when its legend leaves less than a quarter of the radius that the pie
/// has without a title and a legend.
fn pie_height(chart: &ResolvedChart, plot_y: f64) -> f64 {
    let min_radius = (pie_radius(chart.width, chart.height - 18.0) / 4.0).max(20.0);
    chart.height.max(plot_y + 2.0 * min_radius + PIE_MARGIN)
}

fn legend_entries(chart: &ResolvedChart, marks: &Marks, dual: bool) -> Vec<(String, String)> {
    if let Marks::Slices(slices) = marks {
        return slices
            .iter()
            .enumerate()
            .map(|(i, s)| (s.label.clone(), series_color(i, None).to_owned()))
            .collect();
    }
    chart
        .series
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let name = if dual && s.right {
                weavon_ast::join_text!(s.name, " (right)")
            } else {
                s.name.clone()
            };
            (name, series_color(i, s.color.as_deref()).to_owned())
        })
        .collect()
}

#[inline(never)]
fn svg_line(out: &mut String, x1: f64, y1: f64, x2: f64, y2: f64, stroke: &str, sw: &str) {
    out.push_str("<line");
    push_attr_num(out, "x1", x1);
    push_attr_num(out, "y1", y1);
    push_attr_num(out, "x2", x2);
    push_attr_num(out, "y2", y2);
    push_attr_str(out, "stroke", stroke);
    push_attr_str(out, "stroke-width", sw);
    out.push_str("/>\n");
}

#[inline(never)]
fn svg_rect(out: &mut String, x: f64, y: f64, w: f64, h: f64, tail: &[&str]) {
    out.push_str("<rect");
    push_attr_num(out, "x", x);
    push_attr_num(out, "y", y);
    push_attr_num(out, "width", w);
    push_attr_num(out, "height", h);
    push_parts(out, tail);
}

#[inline(never)]
#[allow(
    clippy::too_many_arguments,
    reason = "each SVG text attribute is a separate argument"
)]
fn svg_text(
    out: &mut String,
    x: f64,
    y: f64,
    anchor: &str,
    size: f64,
    bold: bool,
    fill: &str,
    text: &str,
) {
    out.push_str("<text");
    push_attr_num(out, "x", x);
    push_attr_num(out, "y", y);
    push_attr_str(out, "text-anchor", anchor);
    out.push_str(" dominant-baseline=\"central\"");
    push_attr_num(out, "font-size", size);
    if bold {
        out.push_str(" font-weight=\"bold\"");
    }
    push_attr_str(out, "fill", fill);
    out.push('>');
    push_esc(out, text);
    out.push_str("</text>\n");
}

fn svg_axis_title(out: &mut String, cx: f64, cy: f64, angle: &str, text: &str) {
    out.push_str("<text");
    push_attr_num(out, "x", cx);
    push_attr_num(out, "y", cy);
    out.push_str(cold!(
        " text-anchor=\"middle\" dominant-baseline=\"central\""
    ));
    push_attr_num(out, "font-size", AXIS_TITLE_FONT);
    out.push_str(cold!(
        " font-weight=\"bold\" fill=\"#334155\" transform=\"rotate("
    ));
    out.push_str(angle);
    out.push(' ');
    push_num(out, cx);
    out.push(' ');
    push_num(out, cy);
    out.push_str(")\">");
    push_esc(out, text);
    out.push_str("</text>\n");
}

#[inline(never)]
fn svg_circle(out: &mut String, cx: f64, cy: f64, r: &str, tail: &[&str]) {
    out.push_str("<circle");
    push_attr_num(out, "cx", cx);
    push_attr_num(out, "cy", cy);
    push_attr_str(out, "r", r);
    push_parts(out, tail);
    out.push_str("/>\n");
}

#[inline(never)]
fn push_path_pt(d: &mut String, prefix: &str, px: f64, py: f64) {
    d.push_str(prefix);
    push_num(d, px);
    d.push(' ');
    push_num(d, py);
}

fn draw_legend(out: &mut String, chart: &ResolvedChart, frame: &ChartFrame) {
    let width = chart.width;
    let legend_top = 18.0 + frame.title_h + 4.0;
    for (row_idx, row) in frame.legend_rows.iter().enumerate() {
        let row_w: f64 = row.iter().map(|item| item.width).sum::<f64>()
            + row.len().saturating_sub(1) as f64 * 16.0;
        let mut cur_x = (width - row_w) / 2.0;
        let cy = legend_top + row_idx as f64 * 22.0 + 9.0;
        for item in row {
            let color = item.color.as_str();
            match chart.kind {
                ChartKind::Line => {
                    svg_line(out, cur_x, cy, cur_x + 14.0, cy, color, "2.4");
                    svg_circle(out, cur_x + 7.0, cy, "3", &[" fill=\"", color, "\""]);
                }
                ChartKind::Scatter => {
                    svg_circle(
                        out,
                        cur_x + 6.0,
                        cy,
                        "4",
                        &[
                            " fill=\"",
                            color,
                            cold!("\" fill-opacity=\"0.8\" stroke=\""),
                            color,
                            "\" stroke-width=\"1\"",
                        ],
                    );
                }
                _ => {
                    out.push_str("<rect");
                    push_attr_num(out, "x", cur_x);
                    push_attr_num(out, "y", cy - 6.0);
                    push_parts(
                        out,
                        &[
                            cold!(" width=\"12\" height=\"12\" rx=\"2\" fill=\""),
                            color,
                            "\"/>\n",
                        ],
                    );
                }
            }
            svg_text(
                out,
                cur_x + 18.0,
                cy,
                "start",
                LEGEND_FONT,
                false,
                "#334155",
                &item.name,
            );
            cur_x += item.width + 16.0;
        }
    }
}

fn draw_y_grid(out: &mut String, chart: &ResolvedChart, frame: &ChartFrame) {
    let y_scale = &frame.y.scale;
    let &ChartFrame { plot_x, plot_w, .. } = frame;
    for (idx, &tick_val) in y_scale.ticks.iter().enumerate() {
        let py = frame.map_y(tick_val);
        if chart.show_grid {
            let is_zero = tick_val.abs() < y_scale.step * 1e-6;
            let zero_axis = is_zero && y_scale.min < 0.0 && y_scale.max > 0.0;
            svg_line(
                out,
                plot_x,
                py,
                plot_x + plot_w,
                py,
                if zero_axis { "#64748b" } else { "#e2e8f0" },
                if zero_axis { "1.2" } else { "1" },
            );
        }
        svg_line(out, plot_x - 4.0, py, plot_x, py, "#64748b", "1");
        svg_text(
            out,
            plot_x - 8.0,
            py,
            "end",
            TICK_FONT,
            false,
            "#475569",
            frame.y.labels.get(idx).map_or("", String::as_str),
        );
    }
}

fn draw_x_grid(out: &mut String, chart: &ResolvedChart, frame: &ChartFrame) {
    let &ChartFrame {
        plot_x,
        plot_y,
        plot_w,
        plot_h,
        tick_scale,
        ..
    } = frame;
    if let Some(xs) = &frame.x_scale {
        for &tick_val in &xs.ticks {
            let px = frame.map_x(xs, tick_val);
            if chart.show_grid {
                svg_line(out, px, plot_y, px, plot_y + plot_h, "#e2e8f0", "1");
            }
            let lbl = format_tick(tick_val, xs.step);
            draw_x_tick(out, px, plot_y + plot_h, &lbl);
        }
    } else {
        let cat_count = category_count(chart);
        let max_lbl_w = chart
            .labels
            .iter()
            .map(|l| text_width(l) * tick_scale)
            .fold(24.0_f64, f64::max);
        let max_fit = ((plot_w / (max_lbl_w + 10.0)).floor() as usize).max(1);
        let stride = cat_count.div_ceil(max_fit).max(1);
        for i in (0..cat_count).step_by(stride) {
            let px = cat_x(chart.kind, i, cat_count, plot_x, plot_w);
            let lbl = chart
                .labels
                .get(i)
                .cloned()
                .unwrap_or_else(|| (i + 1).to_string());
            draw_x_tick(out, px, plot_y + plot_h, &lbl);
        }
    }
}

fn draw_x_tick(out: &mut String, px: f64, axis_y: f64, label: &str) {
    svg_line(out, px, axis_y, px, axis_y + 4.0, "#64748b", "1");
    svg_text(
        out,
        px,
        axis_y + 14.0,
        "middle",
        TICK_FONT,
        false,
        "#475569",
        label,
    );
}

fn category_count(chart: &ResolvedChart) -> usize {
    let points = chart.series.iter().map(|s| s.points.len()).max();
    chart.labels.len().max(points.unwrap_or(1)).max(1)
}

fn has_slot_numbers(series: &Series, cat_count: usize) -> bool {
    series.points.iter().all(|&(x, _)| {
        x.is_finite()
            && x >= -1e-6
            && (x - x.round()).abs() < 1e-6
            && (x.round() as usize) < cat_count
    })
}

fn slot(use_slot_x: bool, x: f64, pt_idx: usize, cat_count: usize) -> usize {
    if use_slot_x {
        x.round() as usize
    } else {
        pt_idx.min(cat_count - 1)
    }
}

fn draw_axes(out: &mut String, chart: &ResolvedChart, frame: &ChartFrame) {
    let &ChartFrame {
        height,
        plot_x,
        plot_y,
        plot_w,
        plot_h,
        ..
    } = frame;
    svg_line(
        out,
        plot_x,
        plot_y,
        plot_x,
        plot_y + plot_h,
        "#334155",
        "1.2",
    );
    svg_line(
        out,
        plot_x,
        plot_y + plot_h,
        plot_x + plot_w,
        plot_y + plot_h,
        "#334155",
        "1.2",
    );

    // Axis titles.
    if let Some(xl) = &chart.x_label {
        svg_text(
            out,
            plot_x + plot_w / 2.0,
            height - 14.0,
            "middle",
            AXIS_TITLE_FONT,
            true,
            "#334155",
            xl,
        );
    }
    if let Some(yl) = &frame.y_label {
        svg_axis_title(out, 16.0, plot_y + plot_h / 2.0, "-90", yl);
    }
    if let Some(axis) = &frame.y2 {
        let right = plot_x + plot_w;
        svg_line(out, right, plot_y, right, plot_y + plot_h, "#334155", "1.2");
        for (&tick, label) in axis.scale.ticks.iter().zip(&axis.labels) {
            let py = frame.map_on(&axis.scale, tick);
            svg_line(out, right, py, right + 4.0, py, "#64748b", "1");
            svg_text(
                out,
                right + 8.0,
                py,
                "start",
                TICK_FONT,
                false,
                "#475569",
                label,
            );
        }
        if let Some(label) = &chart.y2_label {
            svg_axis_title(out, chart.width - 16.0, plot_y + plot_h / 2.0, "90", label);
        }
    }
}

fn cat_x(kind: ChartKind, idx: usize, count: usize, plot_x: f64, plot_w: f64) -> f64 {
    if matches!(kind, ChartKind::Bar | ChartKind::Box) || count <= 1 {
        let slot_w = plot_w / count.max(1) as f64;
        plot_x + (idx as f64 + 0.5) * slot_w
    } else {
        plot_x + (idx as f64 / (count - 1) as f64) * plot_w
    }
}

struct LegendItem {
    name: String,
    color: String,
    width: f64,
}

fn layout_legend_rows(entries: Vec<(String, String)>, max_row_w: f64) -> Vec<Vec<LegendItem>> {
    let scale = LEGEND_FONT / FONT_SIZE;
    let mut rows: Vec<Vec<LegendItem>> = Vec::new();
    let mut cur_row: Vec<LegendItem> = Vec::new();
    let mut cur_w = 0.0_f64;

    for (name, color) in entries {
        let item_w = 18.0 + text_width(&name) * scale;
        let next_w = if cur_row.is_empty() {
            item_w
        } else {
            cur_w + 16.0 + item_w
        };
        if !cur_row.is_empty() && next_w > max_row_w {
            rows.push(cur_row);
            cur_row = Vec::new();
            cur_w = 0.0;
        }
        cur_w = if cur_row.is_empty() {
            item_w
        } else {
            cur_w + 16.0 + item_w
        };
        cur_row.push(LegendItem {
            name,
            color,
            width: item_w,
        });
    }
    if !cur_row.is_empty() {
        rows.push(cur_row);
    }
    rows
}

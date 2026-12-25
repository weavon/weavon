use super::marks::{Bins, Slice};
use super::scale::format_value;
use super::{
    ChartFrame, PIE_MARGIN, cat_x, category_count, has_slot_numbers, pie_radius, push_path_pt,
    series_color, slot, svg_circle, svg_line, svg_rect, svg_text,
};
use crate::charts::{ChartKind, ResolvedChart};
use crate::diagrams::svg::{FONT_SIZE, push_num, text_width};
use crate::util::push_parts;

const LABEL_FONT: f64 = 10.5;
const DARK_INK: &str = "#1e293b";

const MAX_POINT_LABELS: usize = 60;

/// The CSS color names with a luma below the limit in [`ink_on`].
const DARK_COLOR_NAMES: &str = "black blue blueviolet brown cadetblue chocolate \
cornflowerblue crimson darkblue darkcyan darkgoldenrod darkgreen darkmagenta \
darkolivegreen darkorchid darkred darkslateblue darkslategray darkslategrey \
darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick \
forestgreen fuchsia gray green grey indianred indigo lightseagreen lightslategray \
lightslategrey lime limegreen magenta maroon mediumblue mediumorchid mediumpurple \
mediumseagreen mediumslateblue mediumvioletred midnightblue navy olive olivedrab \
orangered palevioletred peru purple rebeccapurple red royalblue saddlebrown seagreen \
sienna slateblue slategray slategrey steelblue teal tomato";

fn ink_on(fill: &str) -> &'static str {
    if DARK_COLOR_NAMES.split(' ').any(|name| name == fill) {
        return "#ffffff";
    }
    let hex = fill.strip_prefix('#').unwrap_or_default();
    let n = hex.len() / 3;
    let channel = |i: usize| {
        let value = u32::from_str_radix(hex.get(i * n..i * n + n)?, 16).ok()?;
        Some(if n == 1 { value * 17 } else { value })
    };
    match (channel(0), channel(1), channel(2)) {
        (Some(r), Some(g), Some(b)) if r * 299 + g * 587 + b * 114 < 150_000 => "#ffffff",
        _ => DARK_INK,
    }
}

fn label_width(text: &str) -> f64 {
    text_width(text) * LABEL_FONT / FONT_SIZE
}

fn draw_value(out: &mut String, x: f64, y: f64, anchor: &str, ink: &str, text: &str) {
    svg_text(out, x, y, anchor, LABEL_FONT, false, ink, text);
}

fn bar_label(
    out: &mut String,
    frame: &ChartFrame,
    [x, y, w, h]: [f64; 4],
    room: f64,
    fill: &str,
    value: f64,
) {
    let text = format_value(value);
    if label_width(&text) > room - 2.0 {
        return;
    }
    let (outside, inside) = if value >= 0.0 {
        (y - 8.0, y + 8.0)
    } else {
        (y + h + 8.0, y + h - 8.0)
    };
    let cx = x + w / 2.0;
    if outside >= frame.plot_y + 6.0 && outside <= frame.plot_y + frame.plot_h - 6.0 {
        draw_value(out, cx, outside, "middle", DARK_INK, &text);
    } else if h >= LABEL_FONT + 4.0 {
        draw_value(out, cx, inside, "middle", ink_on(fill), &text);
    }
}

fn point_label(
    out: &mut String,
    frame: &ChartFrame,
    placed: &mut Vec<[f64; 3]>,
    px: f64,
    py: f64,
    value: f64,
) {
    let text = format_value(value);
    let half = label_width(&text) / 2.0;
    let x = px
        .min(frame.plot_x + frame.plot_w - half)
        .max(frame.plot_x + half);
    let y = if py - 10.0 >= frame.plot_y + 6.0 {
        py - 10.0
    } else {
        py + 12.0
    };
    let covers = |&[x0, y0, half0]: &[f64; 3]| {
        (x - x0).abs() < half + half0 + 2.0 && (y - y0).abs() < LABEL_FONT
    };
    if !placed.iter().any(covers) {
        placed.push([x, y, half]);
        draw_value(out, x, y, "middle", DARK_INK, &text);
    }
}

pub(super) fn draw_bar_series(out: &mut String, chart: &ResolvedChart, frame: &ChartFrame) {
    let &ChartFrame { plot_x, plot_w, .. } = frame;
    let cat_count = category_count(chart);
    let s_count = chart.series.len().max(1);
    let slot_w = plot_w / cat_count as f64;
    let group_w = slot_w * 0.72;
    let gap = if s_count > 1 {
        (group_w * 0.08 / (s_count - 1) as f64).min(4.0)
    } else {
        0.0
    };
    let bar_w = ((group_w - gap * (s_count - 1) as f64) / s_count as f64).max(2.0);
    let room = if s_count > 1 { bar_w + gap } else { slot_w };
    for (s_idx, s) in chart.series.iter().enumerate() {
        let color = series_color(s_idx, s.color.as_deref());
        let scale = frame.scale_of(s);
        let zero_y = frame.zero_on(scale);
        let use_slot_x = has_slot_numbers(s, cat_count);
        for (pt_idx, &(cat_f, y_val)) in s.points.iter().enumerate() {
            if !y_val.is_finite() {
                continue;
            }
            let cat_i = slot(use_slot_x, cat_f, pt_idx, cat_count);
            let group_left = plot_x + (cat_i as f64 + 0.5) * slot_w - group_w / 2.0;
            let bx = group_left + s_idx as f64 * (bar_w + gap);
            let py = frame.map_on(scale, y_val);
            let (by, bh) = if py <= zero_y {
                (py, (zero_y - py).max(1.0))
            } else {
                (zero_y, (py - zero_y).max(1.0))
            };
            let rx = if bar_w >= 6.0 && bh >= 4.0 {
                " rx=\"2\""
            } else {
                ""
            };
            svg_rect(out, bx, by, bar_w, bh, &[rx, " fill=\"", color, "\"/>\n"]);
            if chart.data_labels {
                bar_label(out, frame, [bx, by, bar_w, bh], room, color, y_val);
            }
        }
    }
}

pub(super) fn draw_stacked_bars(out: &mut String, chart: &ResolvedChart, frame: &ChartFrame) {
    let &ChartFrame { plot_x, plot_w, .. } = frame;
    let cat_count = category_count(chart);
    let slot_w = plot_w / cat_count as f64;
    let bar_w = slot_w * 0.72;
    let mut stacks = vec![(0.0_f64, 0.0_f64); cat_count];
    for (s_idx, s) in chart.series.iter().enumerate() {
        let color = series_color(s_idx, s.color.as_deref());
        let use_slot_x = has_slot_numbers(s, cat_count);
        for (pt_idx, &(x, value)) in s.points.iter().enumerate() {
            if !value.is_finite() || value == 0.0 {
                continue;
            }
            let cat_i = slot(use_slot_x, x, pt_idx, cat_count);
            let stack = &mut stacks[cat_i];
            let base = if value < 0.0 {
                &mut stack.0
            } else {
                &mut stack.1
            };
            let (from, to) = (*base, *base + value);
            *base = to;
            let top = frame.map_y(from.max(to));
            let h = (frame.map_y(from.min(to)) - top).max(1.0);
            let bx = plot_x + (cat_i as f64 + 0.5) * slot_w - bar_w / 2.0;
            svg_rect(
                out,
                bx,
                top,
                bar_w,
                h,
                &[
                    " fill=\"",
                    color,
                    "\" stroke=\"#ffffff\" stroke-width=\"1\"/>\n",
                ],
            );
            let text = format_value(value);
            if chart.data_labels && h >= LABEL_FONT + 2.0 && label_width(&text) <= bar_w - 4.0 {
                draw_value(
                    out,
                    bx + bar_w / 2.0,
                    top + h / 2.0,
                    "middle",
                    ink_on(color),
                    &text,
                );
            }
        }
    }
}

pub(super) fn draw_bins(out: &mut String, chart: &ResolvedChart, frame: &ChartFrame, bins: &Bins) {
    let Some(xs) = &frame.x_scale else {
        return;
    };
    let s_count = bins.counts.len().max(1) as f64;
    let zero_y = frame.zero_on(&frame.y.scale);
    for (s_idx, (s, counts)) in chart.series.iter().zip(&bins.counts).enumerate() {
        let color = series_color(s_idx, s.color.as_deref());
        for (i, &count) in counts.iter().enumerate() {
            if count == 0 {
                continue;
            }
            let x0 = frame.map_x(xs, bins.lo + i as f64 * bins.width);
            let x1 = frame.map_x(xs, bins.lo + (i + 1) as f64 * bins.width);
            let w = (x1 - x0) / s_count;
            let bx = x0 + s_idx as f64 * w;
            let top = frame.map_y(count as f64);
            let h = zero_y - top;
            svg_rect(
                out,
                bx,
                top,
                w,
                h,
                &[
                    " fill=\"",
                    color,
                    "\" stroke=\"#ffffff\" stroke-width=\"1\"/>\n",
                ],
            );
            if chart.data_labels {
                bar_label(out, frame, [bx, top, w, h], w, color, count as f64);
            }
        }
    }
}

pub(super) fn draw_boxes(
    out: &mut String,
    chart: &ResolvedChart,
    frame: &ChartFrame,
    boxes: &[Option<[f64; 5]>],
) {
    let cat_count = boxes.len().max(1);
    let slot_w = frame.plot_w / cat_count as f64;
    let box_w = (slot_w * 0.5).min(80.0);
    let half = box_w / 2.0;
    for (i, (s, summary)) in chart.series.iter().zip(boxes).enumerate() {
        let Some(summary) = summary else {
            continue;
        };
        let color = series_color(i, s.color.as_deref());
        let cx = cat_x(ChartKind::Box, i, cat_count, frame.plot_x, frame.plot_w);
        let [y_min, y_q1, y_median, y_q3, y_max] = summary.map(|v| frame.map_y(v));
        svg_line(out, cx, y_max, cx, y_q3, color, "1.4");
        svg_line(out, cx, y_q1, cx, y_min, color, "1.4");
        for y in [y_min, y_max] {
            svg_line(out, cx - half / 2.0, y, cx + half / 2.0, y, color, "1.4");
        }
        svg_rect(
            out,
            cx - half,
            y_q3,
            box_w,
            (y_q1 - y_q3).max(1.0),
            &[
                " fill=\"",
                color,
                "\" fill-opacity=\"0.25\" stroke=\"",
                color,
                "\" stroke-width=\"1.5\"/>\n",
            ],
        );
        svg_line(out, cx - half, y_median, cx + half, y_median, color, "2.4");
        if chart.data_labels {
            let text = format_value(summary[2]);
            let x = cx + half + 4.0;
            let room = (slot_w - box_w - 8.0).min(chart.width - 2.0 - x);
            if label_width(&text) <= room {
                draw_value(out, x, y_median, "start", DARK_INK, &text);
            }
        }
    }
}

type Point = (f64, f64);

/// The longest arc of one path command, in turns. SVG coordinates have one
/// decimal, which moves the center of an arc near a half turn by pixels.
const MAX_ARC_TURN: f64 = 0.375;

fn push_arc(d: &mut String, radius: f64, at: &impl Fn(f64) -> Point, from: f64, to: f64) {
    if (to - from).abs() > MAX_ARC_TURN {
        let mid = (from + to) / 2.0;
        push_arc(d, radius, at, from, mid);
        push_arc(d, radius, at, mid, to);
        return;
    }
    let (x, y) = at(to);
    if at(from) == (x, y) {
        return;
    }
    d.push_str(" A");
    push_num(d, radius);
    d.push(' ');
    push_num(d, radius);
    d.push_str(if to > from { " 0 0 1" } else { " 0 0 0" });
    push_path_pt(d, " ", x, y);
}

pub(super) fn draw_pie(
    out: &mut String,
    chart: &ResolvedChart,
    frame: &ChartFrame,
    slices: &[Slice],
) {
    let total: f64 = slices.iter().map(|s| s.value).sum();
    let cx = chart.width / 2.0;
    let cy = (frame.plot_y + frame.height - PIE_MARGIN) / 2.0;
    let r = pie_radius(chart.width, frame.height - frame.plot_y);
    let inner = r * chart.hole;
    let label_r = if inner > 0.0 {
        (r + inner) / 2.0
    } else {
        r * 0.62
    };
    let at = |radius: f64, turn: f64| {
        let angle = turn * std::f64::consts::TAU - std::f64::consts::FRAC_PI_2;
        let tenths = |v: f64| (v * 10.0).round() / 10.0;
        (
            tenths(cx + radius * angle.cos()),
            tenths(cy + radius * angle.sin()),
        )
    };
    let outer_at = |turn: f64| at(r, turn);
    let inner_at = |turn: f64| at(inner, turn);
    let mut start = 0.0_f64;
    for (i, slice) in slices.iter().enumerate() {
        let color = series_color(i, None);
        let share = slice.value / total;
        let end = start + share;
        let whole = share >= 1.0 - 1e-9;
        let (x0, y0) = outer_at(start);
        let mut d = String::new();
        if inner > 0.0 || whole {
            push_path_pt(&mut d, "M", x0, y0);
        } else {
            push_path_pt(&mut d, "M", cx, cy);
            push_path_pt(&mut d, " L", x0, y0);
        }
        push_arc(&mut d, r, &outer_at, start, end);
        if inner > 0.0 {
            let (x1, y1) = inner_at(end);
            push_path_pt(&mut d, if whole { " Z M" } else { " L" }, x1, y1);
            push_arc(&mut d, inner, &inner_at, end, start);
        }
        d.push_str(" Z");
        push_parts(
            out,
            &[
                "<path d=\"",
                &d,
                "\" fill=\"",
                color,
                "\" fill-rule=\"evenodd\" stroke=\"#ffffff\" stroke-width=\"1.5\"/>\n",
            ],
        );
        let text = format_value(slice.value);
        let arc_room = share * std::f64::consts::TAU * label_r;
        let ring_room = if inner > 0.0 { r - inner } else { r };
        if chart.data_labels
            && arc_room >= label_width(&text) + 6.0
            && ring_room >= LABEL_FONT + 2.0
        {
            let (lx, ly) = if whole && inner == 0.0 {
                (cx, cy)
            } else {
                at(label_r, (start + end) / 2.0)
            };
            draw_value(out, lx, ly, "middle", ink_on(color), &text);
        }
        start = end;
    }
}

pub(super) fn draw_line_series(out: &mut String, chart: &ResolvedChart, frame: &ChartFrame) {
    let &ChartFrame { plot_x, plot_w, .. } = frame;
    let cat_count = category_count(chart);
    let mut placed = Vec::new();
    for (s_idx, s) in chart.series.iter().enumerate() {
        let color = series_color(s_idx, s.color.as_deref());
        let scale = frame.scale_of(s);
        let use_slot_x = has_slot_numbers(s, cat_count);
        let pts: Vec<(f64, f64, f64)> = s
            .points
            .iter()
            .enumerate()
            .filter_map(|(pt_idx, &(x, y))| {
                if !x.is_finite() || !y.is_finite() {
                    return None;
                }
                let px = if let Some(xs) = &frame.x_scale {
                    frame.map_x(xs, x)
                } else {
                    let cat_i = slot(use_slot_x, x, pt_idx, cat_count);
                    cat_x(chart.kind, cat_i, cat_count, plot_x, plot_w)
                };
                Some((px, frame.map_on(scale, y), y))
            })
            .collect();
        if pts.is_empty() {
            continue;
        }
        if chart.kind == ChartKind::Area
            && pts.len() >= 2
            && let (Some(&first), Some(&last)) = (pts.first(), pts.last())
        {
            let zero_y = frame.zero_on(scale);
            let mut area_d = String::new();
            push_path_pt(&mut area_d, "M", first.0, zero_y);
            for &(px, py, _) in &pts {
                push_path_pt(&mut area_d, " L", px, py);
            }
            push_path_pt(&mut area_d, " L", last.0, zero_y);
            area_d.push_str(" Z");
            push_parts(
                out,
                &[
                    "<path d=\"",
                    &area_d,
                    "\" fill=\"",
                    color,
                    "\" fill-opacity=\"0.22\" stroke=\"none\"/>\n",
                ],
            );
        }
        if pts.len() >= 2 {
            let mut d = String::new();
            for (i, &(px, py, _)) in pts.iter().enumerate() {
                push_path_pt(&mut d, if i == 0 { "M" } else { " L" }, px, py);
            }
            push_parts(
                out,
                &[
                    "<path d=\"",
                    &d,
                    "\" fill=\"none\" stroke=\"",
                    color,
                    "\" stroke-width=\"2.2\"/>\n",
                ],
            );
        }
        let marker_cap = if chart.kind == ChartKind::Area {
            40
        } else {
            MAX_POINT_LABELS
        };
        if pts.len() <= marker_cap {
            for &(px, py, _) in &pts {
                svg_circle(
                    out,
                    px,
                    py,
                    "3.5",
                    &[
                        " fill=\"",
                        color,
                        "\" stroke=\"#ffffff\" stroke-width=\"1.2\"",
                    ],
                );
            }
            if chart.data_labels {
                for &(px, py, y) in &pts {
                    point_label(out, frame, &mut placed, px, py, y);
                }
            }
        }
    }
}

pub(super) fn draw_scatter_series(
    out: &mut String,
    chart: &ResolvedChart,
    frame: &ChartFrame,
) -> crate::StrResult<()> {
    let Some(xs) = &frame.x_scale else {
        return Err("scatter chart requires numeric x axis".into());
    };
    let mut placed = Vec::new();
    for (s_idx, s) in chart.series.iter().enumerate() {
        let color = series_color(s_idx, s.color.as_deref());
        let scale = frame.scale_of(s);
        let labelled = chart.data_labels && s.points.len() <= MAX_POINT_LABELS;
        for &(x, y) in &s.points {
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            let px = frame.map_x(xs, x);
            let py = frame.map_on(scale, y);
            svg_circle(
                out,
                px,
                py,
                "4.5",
                &[
                    " fill=\"",
                    color,
                    "\" fill-opacity=\"0.78\" stroke=\"",
                    color,
                    "\" stroke-width=\"1.2\"",
                ],
            );
            if labelled {
                point_label(out, frame, &mut placed, px, py, y);
            }
        }
    }
    Ok(())
}

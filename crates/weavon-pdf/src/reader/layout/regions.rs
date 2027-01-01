use super::*;
use weavon_ast::SortColdFn as _;
use weavon_ast::slicing::{CopyExt as _, SliceExt as _};

/// Bounding box `[x0, y0, x1, y1]` of `runs`.
pub(crate) fn runs_bbox(runs: &[&TextRun]) -> [f64; 4] {
    let mut x0 = f64::INFINITY;
    let mut y0 = f64::INFINITY;
    let mut x1 = f64::NEG_INFINITY;
    let mut y1 = f64::NEG_INFINITY;
    for r in runs {
        x0 = x0.min(r.x);
        x1 = x1.max(r.end_x.max(r.x));
        y0 = y0.min(r.y);
        y1 = y1.max(r.y + r.font_size.max(1.0));
    }
    if !x0.is_finite() {
        [0.0, 0.0, 0.0, 0.0]
    } else {
        [x0, y0, x1, y1]
    }
}

/// Groups borrowed runs into baseline-sorted lines, keeping raised small-font
/// superscript runs attached to their host baseline instead of splitting them
/// into separate lines.
pub(crate) fn lines_of_refs<'r>(runs: &[&'r TextRun]) -> Vec<Line<'r>> {
    let mut sorted: Vec<&'r TextRun> = runs
        .iter()
        .copied()
        .filter(|run| !run.is_artifact && !run.text.trim().is_empty())
        .gather();
    sorted.sort_cold_fn(|a, b| b.y.total_cmp(&a.y).then(a.x.total_cmp(&b.x)));
    let mut lines: Vec<Line<'r>> = Vec::new();
    for run in sorted {
        match lines.last_mut() {
            Some(line) if (line.y - run.y).abs() <= 0.4 * line.size.max(run.font_size).max(0.1) => {
                line.runs.push(run);
                if run.font_size > line.size * 1.12
                    || (run.font_size == line.size && run.x < line.x0)
                {
                    // Dominant body run arrived after a raised superscript run.
                    line.x0 = run.x;
                    line.y = run.y;
                    line.size = run.font_size;
                } else {
                    line.size = line.size.max(run.font_size);
                }
            }
            _ => lines.push(Line {
                runs: vec![run],
                y: run.y,
                x0: run.x,
                size: run.font_size,
                spans: Vec::new(),
            }),
        }
    }

    // Merge orphaned tiny superscript lines into the body line directly beneath
    // them (for example when a superscript footnote marker rises > 0.4 * size).
    let mut merged: Vec<Line<'r>> = Vec::with_capacity(lines.len());
    let mut i = 0usize;
    while let Some(upper) = lines.get(i) {
        if let Some(lower) = lines.get(i + 1) {
            let upper_chars: usize = upper
                .runs
                .iter()
                .map(|r| r.text.trim().chars().count())
                .sum();
            let all_small = upper.runs.len() <= 3
                && upper_chars > 0
                && upper_chars <= 6
                && upper.runs.iter().all(|r| r.font_size <= 0.85 * lower.size);
            let dy = upper.y - lower.y;
            let lower_x0 = lower.runs.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
            let lower_x1 = lower
                .runs
                .iter()
                .map(|r| r.end_x.max(r.x))
                .fold(f64::NEG_INFINITY, f64::max);
            let within_x = upper
                .runs
                .iter()
                .all(|r| r.x >= lower_x0 - lower.size && r.end_x <= lower_x1 + 2.0 * lower.size);
            if all_small && dy > 0.08 * lower.size && dy <= 0.90 * lower.size && within_x {
                let mut combined = lower.runs.clone();
                combined.extend(upper.runs.iter().copied());
                merged.push(Line {
                    runs: combined,
                    y: lower.y,
                    x0: lower.x0,
                    size: lower.size,
                    spans: Vec::new(),
                });
                i += 2;
                continue;
            }
        }
        merged.push(Line {
            runs: upper.runs.clone(),
            y: upper.y,
            x0: upper.x0,
            size: upper.size,
            spans: Vec::new(),
        });
        i += 1;
    }

    for line in &mut merged {
        line.runs.sort_cold_fn(|a, b| a.x.total_cmp(&b.x));
        // Anchor baseline y to the dominant non-superscript runs of the line.
        let max_size = line.runs.iter().map(|r| r.font_size).fold(0.0f64, f64::max);
        if max_size > 0.0 {
            line.size = max_size;
            let mut best_len = 0usize;
            for r in &line.runs {
                if r.font_size >= max_size * 0.90 {
                    let len = r.text.trim().chars().count();
                    if len > best_len {
                        best_len = len;
                        line.y = r.y;
                    }
                }
            }
        }
        line.x0 = line.runs.first().map_or(0.0, |r| r.x);
        let column_gap = if line.bold() { 1.2 } else { COLUMN_GAP };
        let mut start = 0;
        for (offset, pair) in line.runs.windows(2).enumerate() {
            let [prev, cur] = *pair else {
                continue;
            };
            let index = offset + 1;
            let gap = cur.x - prev.end_x;
            if gap >= column_gap * line.size {
                line.spans.push(start..index);
                start = index;
            }
        }
        line.spans.push(start..line.runs.len());
        // Reorder any un-normalized visual-order RTL spans (for example runs
        // emitted out of stream order on an untagged page) into logical order
        // while keeping contiguous LTR sub-sequences forward.
        for span in &line.spans {
            if let Some(slice) = line.runs.get_mut(span.clone())
                && slice.len() >= 2
                && slice
                    .iter()
                    .any(|r| r.text.chars().any(super::super::content::is_strong_rtl))
                && !slice.iter().all(|r| r.rtl_ordered)
                && super::super::content::segment_is_rtl_base(slice, [0.0; 4], false)
            {
                let groups = super::super::content::rtl_visual_groups(slice);
                let mut reordered = Vec::with_capacity(slice.len());
                for group in groups.into_iter().rev() {
                    reordered.extend_from_slice(slice.at(group));
                }
                slice.copy_all(&reordered);
            }
        }
    }
    merged
}

/// Computes the median vertical pitch between consecutive lines.
pub(crate) fn median_line_pitch(lines: &[Line<'_>], body: f64) -> f64 {
    let mut deltas: Vec<f64> = lines
        .windows(2)
        .filter_map(|pair| match pair {
            [a, b] => Some(a.y - b.y),
            _ => None,
        })
        .filter(|delta| *delta > 0.2 * body && *delta < 3.0 * body)
        .gather();
    if deltas.is_empty() {
        return 1.2 * body;
    }
    deltas.sort_cold_fn(f64::total_cmp);
    deltas.get(deltas.len() / 2).copied().unwrap_or(1.2 * body)
}

pub(crate) fn segment_regions_with_layout<'r>(
    runs: &[&'r TextRun],
    rules: &[PageRule],
    graphics: &[PageGraphic],
    media_box: [f64; 4],
    body: f64,
    rtl: bool,
    context: &Context,
) -> Result<Vec<Vec<&'r TextRun>>> {
    use weavon_pages::{
        Rect,
        layout::{LayoutRow, reading_bands},
    };
    let tables = ruled_table_bboxes(rules, body, context)?;
    let mut horizontal = Vec::new();
    let mut vertical = Vec::new();
    for &run in runs {
        if run.vertical {
            vertical.push(run);
        } else if [run.x, run.end_x, run.y, run.y + run.font_size]
            .iter()
            .all(|&v| (v as f32).is_finite())
        {
            horizontal.push(run);
        }
    }
    let mut lines = lines_of_refs(&horizontal);
    let mut rows = Vec::with_capacity(lines.len());
    lines.retain(|line| {
        let [x0, y0, x1, y1] = line.bbox();
        let Some(bbox) = Rect::new(x0 as f32, -(y1 as f32), x1 as f32, -(y0 as f32)) else {
            return false;
        };
        rows.push(LayoutRow {
            bbox,
            spans: Vec::new(),
        });
        true
    });
    let mut barriers = vec![false; lines.len()];
    for graphic in graphics {
        let [left, bottom, right, top] = graphic.bbox;
        if right - left > 0.5 * (media_box[2] - media_box[0]) {
            let next = lines.partition_point(|line| line.y > top);
            if next > 0
                && lines
                    .get(next)
                    .is_some_and(|line| bottom > line.y + line.size)
            {
                barriers[next] = true;
            }
        }
    }
    let aligned = super::super::tables::aligned_rows(&lines, body);
    for ((line, keep_row), row) in lines.iter().zip(aligned).zip(&mut rows) {
        let mut spans: Vec<_> = line
            .runs
            .iter()
            .map(|r| (r.x as f32, r.end_x as f32))
            .gather();
        for &[left, bottom, right, top] in &tables {
            if (bottom..=top).contains(&line.y) {
                spans.push((left as f32, right as f32));
            }
        }
        if keep_row {
            spans.push((row.bbox.x0(), row.bbox.x1()));
        }
        row.spans = spans;
    }
    let mut lines = lines.into_iter();
    let mut regions = Vec::new();
    let mut start = 0;
    let bands = barriers
        .into_iter()
        .enumerate()
        .filter_map(|(i, cut)| cut.then_some(i))
        .chain(std::iter::once(rows.len()))
        .flat_map(|end| {
            let bands = reading_bands(rows.at(start..end), body as f32);
            start = end;
            bands
        });
    for band in bands {
        context.check_deadline()?;
        let mut columns = vec![Vec::new(); band.gutters.len() + 1];
        for line in lines.by_ref().take(band.rows) {
            for run in line.runs {
                let center = ((run.x + run.end_x) * 0.5) as f32;
                let col = band.gutters.partition_point(|&x| x < center);
                columns[col].push(run);
            }
        }
        if rtl {
            columns.reverse();
        }
        regions.extend(columns.into_iter().filter(|v| !v.is_empty()));
    }
    if !vertical.is_empty() {
        regions.push(vertical);
    }
    Ok(regions)
}

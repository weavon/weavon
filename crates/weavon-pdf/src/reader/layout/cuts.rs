use super::*;
use weavon_archive::gather::Put as _;

/// Finds a clean vertical whitespace gutter (`>= 1.2 * body` wide) across `runs`
/// with zero runs straddling it and no active ruled table spanning across it.
/// Returns the cut X coordinate if it passes the prose-column check.
pub(super) fn find_vertical_cut(
    runs: &[&TextRun],
    table_boxes: &[[f64; 4]],
    body: f64,
) -> Option<f64> {
    if runs.len() < 4 {
        return None;
    }
    let min_gutter = MIN_GUTTER_BODY_MULT * body.max(1.0);
    // Sweep X intervals of all runs to find maximal empty gaps.
    let mut intervals: Vec<(f64, f64)> =
        runs.iter().map(|r| (r.x, r.end_x.max(r.x + 0.1))).collect();
    intervals.sort_cold_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));

    let &(_, mut cur_end) = intervals.first()?;
    let mut candidates: Vec<(f64, f64)> = Vec::new(); // (gap_width, cut_x)
    for (x0, x1) in intervals.into_iter().skip(1) {
        let gap = x0 - cur_end;
        if gap >= min_gutter {
            let cut_x = (cur_end + x0) * 0.5;
            candidates.push((gap, cut_x));
        }
        cur_end = cur_end.max(x1);
    }
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_cold_by(|a, b| b.0.total_cmp(&a.0));
    let active_tables = active_ruled_tables(runs, table_boxes);

    for (_, cut_x) in candidates {
        // Never slice vertically through an active ruled table grid.
        if active_tables
            .iter()
            .any(|tb| tb[0] < cut_x - 2.0 && tb[2] > cut_x + 2.0)
        {
            continue;
        }
        let left: Vec<&TextRun> = runs
            .iter()
            .copied()
            .filter(|r| (r.x + r.end_x) * 0.5 < cut_x)
            .gather();
        let right: Vec<&TextRun> = runs
            .iter()
            .copied()
            .filter(|r| (r.x + r.end_x) * 0.5 >= cut_x)
            .gather();
        if is_prose_column_split(&left, &right, body) {
            return Some(cut_x);
        }
    }
    None
}

/// Detects a primary vertical gutter that covers `>= 35%` of the region height
/// even when full-width lines (titles, abstracts, figures), wide graphics, or
/// full-width ruled tables cross it above, between, or below column zones.
/// Returns horizontal bands in top-to-bottom order separating full-width bands
/// from column bands.
pub(super) fn find_spanning_band_split<'r>(
    runs: &[&'r TextRun],
    lines: &[Line<'r>],
    graphics: &[PageGraphic],
    table_boxes: &[[f64; 4]],
    media_box: [f64; 4],
    body: f64,
) -> Option<Vec<Vec<&'r TextRun>>> {
    if lines.len() < 5 {
        return None;
    }
    let bbox = runs_bbox(runs);
    let page_w = bbox[2] - bbox[0];
    let page_h = bbox[3] - bbox[1];
    if page_w < 22.0 * body || page_h <= 0.0 {
        return None;
    }

    // Quantize candidate gutter positions into 64 horizontal buckets across the
    // page so scoring is strictly O(N) regardless of run count.
    const BUCKETS: usize = 64;
    let min_gutter = MIN_GUTTER_BODY_MULT * body.max(1.0);
    let mut votes = [0usize; BUCKETS];
    let mut sum_x = [0.0f64; BUCKETS];
    for line in lines {
        for idx in 1..line.spans.len() {
            let left_end = line.span_end(idx - 1);
            let right_start = line.span_start(idx);
            let gap = right_start - left_end;
            if gap >= min_gutter {
                let mid = (left_end + right_start) * 0.5;
                if mid > bbox[0] + page_w * 0.15 && mid < bbox[2] - page_w * 0.15 {
                    let norm = ((mid - bbox[0]) / page_w).clamp(0.0, 0.999_999);
                    let bucket = ((norm * BUCKETS as f64) as usize).min(BUCKETS - 1);
                    if let (Some(v), Some(s)) = (votes.get_mut(bucket), sum_x.get_mut(bucket)) {
                        *v += 1;
                        *s += mid;
                    }
                }
            }
        }
    }
    let mut ranked: Vec<(usize, f64)> = votes
        .iter()
        .zip(&sum_x)
        .filter(|(count, _)| **count >= 2)
        .map(|(count, sx)| (*count, sx / (*count as f64)))
        .gather();
    if ranked.is_empty() {
        return None;
    }
    ranked.sort_cold_by_key(|a| std::cmp::Reverse(a.0));
    ranked.truncate(4);

    let full_w = (media_box[2] - media_box[0]).abs().max(page_w);
    let full_h = (media_box[3] - media_box[1]).abs().max(page_h);
    let active_tables = active_ruled_tables(runs, table_boxes);

    let mut best_cut: Option<(f64, usize)> = None;
    for (_, cut_x) in ranked {
        // Check how many lines have NO run crossing `cut_x` (with half-gutter margin)
        // and are not part of a ruled table spanning `cut_x`.
        let half = min_gutter * 0.5;
        let spanning_tables: Vec<[f64; 4]> = active_tables
            .iter()
            .copied()
            .filter(|tb| tb[0] < cut_x - 2.0 && tb[2] > cut_x + 2.0)
            .gather();
        let mut clear_y_min = f64::INFINITY;
        let mut clear_y_max = f64::NEG_INFINITY;
        let mut clear_lines = 0usize;
        let mut spanning_lines = 0usize;
        for line in lines {
            let crosses = line
                .runs
                .iter()
                .any(|r| r.x < cut_x + half && r.end_x > cut_x - half)
                || spanning_tables
                    .iter()
                    .any(|&tb| line_in_ruled_table(line, tb));
            if crosses {
                spanning_lines += 1;
            } else {
                clear_lines += 1;
                clear_y_min = clear_y_min.min(line.y);
                clear_y_max = clear_y_max.max(line.y + line.size);
            }
        }
        let spanning_graphic = graphics.iter().any(|g| {
            let gw = g.bbox[2] - g.bbox[0];
            let gh = g.bbox[3] - g.bbox[1];
            !(gw >= 0.90 * full_w && gh >= 0.90 * full_h)
                && g.bbox[0] < cut_x - half
                && g.bbox[2] > cut_x + half
                && g.bbox[1] > bbox[1]
                && g.bbox[3] < bbox[3]
        });
        if (spanning_lines == 0 && !spanning_graphic) || clear_lines < 4 {
            continue;
        }
        let clear_frac = (clear_y_max - clear_y_min).max(0.0) / page_h;
        if clear_frac >= 0.35 && best_cut.is_none_or(|(_, best_count)| clear_lines > best_count) {
            best_cut = Some((cut_x, clear_lines));
        }
    }

    let (cut_x, _) = best_cut?;
    let half = min_gutter * 0.5;
    let spanning_tables: Vec<[f64; 4]> = active_tables
        .iter()
        .copied()
        .filter(|tb| tb[0] < cut_x - 2.0 && tb[2] > cut_x + 2.0)
        .gather();
    // Collect Y intervals of full-width non-background graphics crossing `cut_x`.
    let graphic_barriers: Vec<(f64, f64)> = graphics
        .iter()
        .filter(|g| {
            let gw = g.bbox[2] - g.bbox[0];
            let gh = g.bbox[3] - g.bbox[1];
            !(gw >= 0.90 * full_w && gh >= 0.90 * full_h)
                && g.bbox[0] < cut_x - half
                && g.bbox[2] > cut_x + half
        })
        .map(|g| (g.bbox[1], g.bbox[3]))
        .gather();

    // Partition lines in top-to-bottom order into contiguous full-width vs non-crossing bands,
    // also breaking non-crossing bands when a full-width graphic sits vertically between them.
    let mut bands: Vec<(bool, f64, Vec<&'r TextRun>)> = Vec::new();
    for line in lines {
        let crosses = line
            .runs
            .iter()
            .any(|r| r.x < cut_x + half && r.end_x > cut_x - half)
            || spanning_tables
                .iter()
                .any(|&tb| line_in_ruled_table(line, tb));
        if let Some((last_crosses, last_y, last_runs)) = bands.last_mut() {
            let graphic_between = !crosses
                && !*last_crosses
                && graphic_barriers
                    .iter()
                    .any(|&(gy0, gy1)| gy1 < *last_y && gy0 > line.y + line.size);
            if *last_crosses == crosses && !graphic_between {
                *last_y = line.y;
                last_runs.extend(line.runs.iter().copied());
                continue;
            }
        }
        bands.put((crosses, line.y, line.runs.clone()));
    }
    if bands.len() <= 1 {
        return None;
    }
    // Verify at least one non-crossing band actually splits into prose columns!
    let has_column_band = bands.iter().any(|(crosses, _, band_runs)| {
        !*crosses && find_vertical_cut(band_runs, table_boxes, body).is_some()
    });
    if !has_column_band {
        return None;
    }
    Some(bands.into_iter().map(|(_, _, r)| r).collect())
}

/// Finds a clean horizontal whitespace gap (`>= 1.5 * line_pitch`), ruled-table
/// band boundary, or footnote separator rule that splits `runs` into top and
/// bottom sub-regions when it separates a column zone from a non-column zone
/// (or a footnote block).
pub(super) fn find_horizontal_cut(
    runs: &[&TextRun],
    lines: &[Line<'_>],
    rules: &[PageRule],
    table_boxes: &[[f64; 4]],
    body: f64,
) -> Option<f64> {
    if lines.len() < 3 {
        return None;
    }
    let pitch = median_line_pitch(lines, body);
    let min_gap = MIN_HORIZONTAL_GAP_MULT * pitch;
    // Precompute suffix maximum font size in O(L) to test footnote zones in O(1).
    let mut suffix_max_size = vec![0.0f64; lines.len()];
    let mut cur_max = 0.0f64;
    for (line, slot) in lines.iter().zip(&mut suffix_max_size).rev() {
        cur_max = cur_max.max(line.size);
        *slot = cur_max;
    }

    // When the whole region already has a clean prose gutter, the columns
    // continue across the gap: cut vertically into columns first so per-column
    // footnotes and small tables stay inside their own column.
    let mut whole_has_columns: Option<bool> = None;

    // Check for a horizontal footnote separator rule in the lower portion of the region.
    let bbox = runs_bbox(runs);
    let reg_h = (bbox[3] - bbox[1]).max(1.0);
    for rule in rules {
        if !rule.horizontal {
            continue;
        }
        if rule.x1 - rule.x0 < 20.0
            || rule.x1 < bbox[0] - 10.0
            || rule.x0 > bbox[2] + 10.0
            || rule.y0 > bbox[3] - 0.25 * reg_h
            || rule.y0 < bbox[1]
            || table_boxes
                .iter()
                .any(|tb| rule.y0 >= tb[1] - 2.0 && rule.y0 <= tb[3] + 2.0)
        {
            continue;
        }
        if let Some(idx) = lines.iter().position(|l| l.y < rule.y0)
            && idx >= 1
            && let Some(&smax) = suffix_max_size.get(idx)
            && smax <= body * 0.90
            && smax > 0.0
            && !*whole_has_columns
                .get_or_insert_with(|| find_vertical_cut(runs, table_boxes, body).is_some())
        {
            return Some(rule.y0);
        }
    }

    // Collect gaps >= min_gap and inspect the top 3 largest gaps, plus any
    // horizontal boundaries directly above/below an active ruled table.
    let mut gaps: Vec<(f64, usize)> = Vec::new();
    for (offset, pair) in lines.windows(2).enumerate() {
        let [prev, cur] = pair else {
            continue;
        };
        let gap = prev.y - cur.y;
        if gap >= min_gap {
            gaps.push((gap, offset + 1));
        }
    }
    gaps.sort_cold_by(|a, b| b.0.total_cmp(&a.0));
    gaps.truncate(3);
    for tb in active_ruled_tables(runs, table_boxes) {
        if let Some(first_in) = lines.iter().position(|l| line_in_ruled_table(l, tb))
            && let (Some(prev), Some(cur)) = (
                first_in.checked_sub(1).and_then(|i| lines.get(i)),
                lines.get(first_in),
            )
            && !gaps.iter().any(|&(_, idx)| idx == first_in)
        {
            gaps.push((prev.y - cur.y, first_in));
        }
        if let Some(last_in) = lines.iter().rposition(|l| line_in_ruled_table(l, tb))
            && let (Some(cur), Some(next)) = (lines.get(last_in), lines.get(last_in + 1))
            && !gaps.iter().any(|&(_, idx)| idx == last_in + 1)
        {
            gaps.push((cur.y - next.y, last_in + 1));
        }
    }
    if gaps.is_empty() {
        return None;
    }

    for (_, idx) in gaps {
        let (Some(prev), Some(cur), Some(&smax)) = (
            idx.checked_sub(1).and_then(|i| lines.get(i)),
            lines.get(idx),
            suffix_max_size.get(idx),
        ) else {
            continue;
        };
        let cut_y = (prev.y + cur.y) * 0.5;
        let bottom_is_footnote = smax <= body * 0.88 && smax > 0.0;
        if bottom_is_footnote
            && !*whole_has_columns
                .get_or_insert_with(|| find_vertical_cut(runs, table_boxes, body).is_some())
        {
            return Some(cut_y);
        }
        let top: Vec<&TextRun> = runs.iter().copied().filter(|r| r.y >= cut_y).gather();
        let bottom: Vec<&TextRun> = runs.iter().copied().filter(|r| r.y < cut_y).gather();
        if top.is_empty() || bottom.is_empty() {
            continue;
        }
        let top_cols = find_vertical_cut(&top, table_boxes, body).is_some();
        let bot_cols = find_vertical_cut(&bottom, table_boxes, body).is_some();
        if top_cols != bot_cols {
            let whole = *whole_has_columns
                .get_or_insert_with(|| find_vertical_cut(runs, table_boxes, body).is_some());
            // Also allow cutting a top title banner above a 3-column body even
            // when a short centered title sits inside the middle column track.
            let top_is_banner_title = !top_cols
                && bot_cols
                && idx <= 4
                && lines
                    .get(..idx)
                    .is_some_and(|s| s.iter().any(|l| l.size >= body * 1.25));
            if !whole || top_is_banner_title {
                return Some(cut_y);
            }
        }
    }
    None
}

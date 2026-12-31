use super::*;

type SpanPlacement = (usize, usize, usize);
type Track = (f64, f64);

#[derive(Clone)]
struct GridCell<'r> {
    runs: Vec<(&'r TextRun, Script)>,
    col_span: usize,
    row_span: usize,
}

struct GridRow<'r> {
    y: f64,
    bold: bool,
    cells: Vec<Option<GridCell<'r>>>,
}

/// Keep repeated tracks together until the cell scanner can assign empty cells.
pub(crate) fn aligned_rows(lines: &[Line<'_>], body: f64) -> Vec<bool> {
    let short = |line: &Line<'_>| {
        line.spans.iter().all(|span| {
            line.runs[span.clone()]
                .iter()
                .flat_map(|r| r.text.split_whitespace())
                .nth(4)
                .is_none()
        })
    };
    let mut rows = vec![false; lines.len()];
    for (index, pair) in lines.windows(2).enumerate() {
        let [a, b] = pair else { continue };
        if a.y - b.y > 2.5 * body || a.spans.len().min(b.spans.len()) < 3 {
            continue;
        }
        let (mut i, mut j, mut matches) = (0, 0, 0);
        let mut narrow = false;
        while i < a.spans.len() && j < b.spans.len() {
            let dx = a.span_start(i) - b.span_start(j);
            if dx.abs() < 0.5 * body {
                matches += 1;
                narrow |= (a.span_end(i) - a.span_start(i)).max(b.span_end(j) - b.span_start(j))
                    < 6.0 * body;
                i += 1;
                j += 1;
            } else if dx < 0.0 {
                i += 1;
            } else {
                j += 1;
            }
        }
        if matches >= 3 && narrow && short(a) && short(b) {
            rows[index] = true;
            rows[index + 1] = true;
        }
    }
    rows
}

/// Scans lines starting at `start` for a whitespace-aligned table, supporting
/// `col_span` (spanning headers, centered headers, cmidrule groups) and
/// `row_span` (multi-row headers, vertically-centered labels, grouped first
/// column).
pub(crate) fn scan_whitespace_table(
    lines: &[Line<'_>],
    start: usize,
    body: f64,
    rules: &[PageRule],
    cells_left: &mut usize,
) -> TableScan {
    let Some(anchor) = table_anchor(lines, start, body, rules) else {
        return TableScan::None;
    };
    let Some((tracks, bounds)) = column_tracks(lines, anchor, body) else {
        return TableScan::None;
    };
    let k = tracks.len();
    let mapped_rows = map_lines_to_tracks(lines, start, anchor, body, &tracks, &bounds);
    let Some(&(last_line_idx, _)) = mapped_rows.last() else {
        return TableScan::None;
    };
    let count = last_line_idx + 1 - start;
    let multi_span_rows = mapped_rows
        .iter()
        .filter(|&&(line_idx, _)| lines.get(line_idx).is_some_and(|l| l.spans.len() >= 2))
        .count();
    if count < 2 || multi_span_rows < 2 {
        return TableScan::None;
    }
    let Some(budget_cells) = count.checked_mul(k) else {
        return TableScan::Refused(start + count);
    };
    if budget_cells > *cells_left {
        return TableScan::Refused(start + count);
    }

    let grid_rows = build_grid_rows(lines, &mapped_rows, rules, &tracks, &bounds, body);
    let mut collapsed = collapse_rowspan_lines(grid_rows);
    let num_rows = collapsed.len();
    if num_rows < 2 {
        return TableScan::None;
    }
    let head_rows = whitespace_header_rows(&collapsed);
    let mut occupied = clamp_spans(&mut collapsed, head_rows, k);
    if head_rows >= 2 {
        expand_header_spans(&mut collapsed, &mut occupied, head_rows, &tracks, rules);
    }
    expand_first_column_spans(&mut collapsed, &mut occupied, head_rows, &tracks, rules);

    let Some((head, body_rows)) = collapsed.split_at_checked(head_rows) else {
        return TableScan::None;
    };
    let head = build_section(head, true, k);
    let body_rows = build_section(body_rows, false, k);
    *cells_left -= budget_cells;
    let table = Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![ColSpec::default(); k],
        head: TableHead {
            attr: Attr::default(),
            rows: head,
        },
        bodies: vec![TableBody {
            body: body_rows,
            ..TableBody::default()
        }],
        foot: TableFoot::default(),
    };
    debug_assert!(
        verify_table_grid_invariant(&table),
        "whitespace table violates Pandoc grid invariant"
    );
    TableScan::Table(Block::Table(Box::new(table)), count)
}

fn table_anchor(lines: &[Line<'_>], start: usize, body: f64, rules: &[PageRule]) -> Option<usize> {
    let first = lines.get(start)?;
    if first.size >= 1.18 * body || is_caption_text(&first.text()) {
        return None;
    }

    // Determine whether `start` is a multi-span line or a spanning header line
    // directly above a multi-span line.
    if first.spans.len() >= 2 {
        Some(start)
    } else if first.spans.len() == 1
        && let Some(next) = lines.get(start + 1)
        && next.spans.len() >= 2
        && first.y - next.y <= 2.5 * first.size.max(next.size)
        && (first.bold()
            || has_h_rule_between(
                rules,
                first.y,
                next.y,
                first.span_start(0),
                first.span_end(0),
            ))
        && first.span_start(0) >= next.span_start(0) - 2.0 * body
        && first.span_end(0) <= next.span_end(next.spans.len() - 1) + 2.0 * body
    {
        Some(start + 1)
    } else {
        None
    }
}

fn column_tracks(lines: &[Line<'_>], anchor: usize, body: f64) -> Option<(Vec<Track>, Vec<f64>)> {
    // Inspect a bounded lookahead window from `anchor` to discover the column
    // tracks cleanly in O(1).
    let mut window_end = anchor + 1;
    let lookahead = lines.get(anchor..(anchor + 16).min(lines.len()))?;
    for pair in lookahead.windows(2) {
        let [prev, line] = pair else {
            continue;
        };
        if prev.y - line.y > 2.5 * line.size.max(prev.size)
            || line.size >= 1.18 * body
            || is_caption_text(&line.text())
        {
            break;
        }
        window_end += 1;
    }

    let window = lines.get(anchor..window_end)?;
    let max_spans = window.iter().map(|l| l.spans.len()).max().unwrap_or(0);
    if max_spans < 2 {
        return None;
    }

    // Prefer the highest span count that appears on at least 2 aligned lines,
    // falling back to `lines[anchor].spans.len()`.
    let anchor_line = window.first()?;
    let mut target_cols = anchor_line.spans.len();
    for cand in (2..=max_spans).rev() {
        let matching: Vec<&Line<'_>> = window.iter().filter(|l| l.spans.len() == cand).gather();
        if matching.len() >= 2 {
            target_cols = cand;
            break;
        }
    }

    // Build column tracks from lines in the window with `target_cols` spans.
    let template_lines: Vec<&Line<'_>> = window
        .iter()
        .filter(|l| l.spans.len() == target_cols)
        .gather();
    let &seed = template_lines.first()?;
    let mut tracks: Vec<(f64, f64)> = (0..target_cols)
        .map(|c| (seed.span_start(c), seed.span_end(c)))
        .gather();
    for line in template_lines.iter().skip(1) {
        let aligned = tracks.iter().enumerate().all(|(c, &(left, right))| {
            let start_near = (line.span_start(c) - left).abs() <= 2.0 * line.size;
            let overlaps = line.span_start(c) < right && line.span_end(c) > left;
            start_near || overlaps
        });
        if aligned {
            for (c, track) in tracks.iter_mut().enumerate() {
                track.0 = track.0.min(line.span_start(c));
                track.1 = track.1.max(line.span_end(c));
            }
        }
    }
    // Verify tracks are strictly ordered and non-overlapping.
    if tracks
        .windows(2)
        .any(|pair| matches!(*pair, [a, b] if a.1 >= b.0))
    {
        // Fall back to seed spans if merged tracks overlapped.
        tracks = (0..target_cols)
            .map(|c| (seed.span_start(c), seed.span_end(c)))
            .gather();
    }
    if tracks
        .windows(2)
        .any(|pair| matches!(*pair, [a, b] if a.1 >= b.0))
    {
        return None;
    }

    let k = tracks.len();
    let mut bounds = Vec::with_capacity(k + 1);
    let (Some(&(left, _)), Some(&(_, right))) = (tracks.first(), tracks.last()) else {
        return None;
    };
    bounds.push(left);
    for pair in tracks.windows(2) {
        if let [(_, prev_right), (next_left, _)] = *pair {
            bounds.push((prev_right + next_left) * 0.5);
        }
    }
    bounds.push(right);
    Some((tracks, bounds))
}

fn map_lines_to_tracks(
    lines: &[Line<'_>],
    start: usize,
    anchor: usize,
    body: f64,
    tracks: &[(f64, f64)],
    bounds: &[f64],
) -> Vec<(usize, Vec<SpanPlacement>)> {
    let k = tracks.len();
    // Scan rows from `start` forward using track mapping.
    let mut mapped_rows: Vec<(usize, Vec<SpanPlacement>)> = Vec::new();
    let mut previous: Option<&Line<'_>> = None;
    for (line_index, line) in lines.iter().enumerate().skip(start) {
        if previous.is_some_and(|prev| {
            prev.y - line.y > 2.5 * line.size.max(prev.size)
                || line.size >= 1.18 * body
                || is_caption_text(&line.text())
        }) {
            break;
        }
        previous = Some(line);
        if line.spans.is_empty() || line.spans.len() > k {
            break;
        }
        // Check alignment of every span on this line.
        let mut placements: Vec<(usize, usize, usize)> = Vec::with_capacity(line.spans.len());
        let mut valid = true;
        let mut prev_end: Option<usize> = None;
        for span_idx in 0..line.spans.len() {
            let sx0 = line.span_start(span_idx);
            let sx1 = line.span_end(span_idx);
            let Some((c0, c1)) = map_span_to_tracks(sx0, sx1, tracks, bounds, line.size) else {
                valid = false;
                break;
            };
            // For lines with `k` spans, enforce the strict per-column alignment
            // test so non-table prose lines with coincidental gaps don't merge.
            if line.spans.len() == k {
                let Some(&(t0, t1)) = tracks.get(span_idx) else {
                    valid = false;
                    break;
                };
                let start_near = (sx0 - t0).abs() <= 2.0 * line.size;
                let overlaps = sx0 < t1 && sx1 > t0;
                if !(start_near || overlaps) || c0 != span_idx || c1 != span_idx {
                    valid = false;
                    break;
                }
            }
            if prev_end.is_some_and(|pe| c0 <= pe) {
                valid = false;
                break;
            }
            prev_end = Some(c1);
            placements.push((span_idx, c0, c1));
        }
        if !valid {
            break;
        }
        // A 1-span line after `anchor` is only allowed if it stays strictly
        // inside a single track (potential centered rowspan label) or is a
        // bold interior subheader.
        if line.spans.len() == 1
            && line_index > anchor
            && let Some(&(_, c0, c1)) = placements.first()
            && c0 != c1
            && !line.bold()
        {
            break;
        }
        mapped_rows.put((line_index, placements));
    }

    // Trim trailing 1-span lines so we never absorb body paragraphs after a table.
    while mapped_rows
        .last()
        .is_some_and(|&(line_idx, _)| lines.get(line_idx).is_some_and(|l| l.spans.len() == 1))
    {
        mapped_rows.pop();
    }
    mapped_rows
}

fn build_grid_rows<'r>(
    lines: &[Line<'r>],
    mapped_rows: &[(usize, Vec<SpanPlacement>)],
    rules: &[PageRule],
    tracks: &[(f64, f64)],
    bounds: &[f64],
    body: f64,
) -> Vec<GridRow<'r>> {
    let k = tracks.len();
    let mut grid_rows: Vec<GridRow<'_>> = Vec::with_capacity(mapped_rows.len());
    for &(line_idx, ref placements) in mapped_rows {
        let Some(line) = lines.get(line_idx) else {
            continue;
        };
        let mut cells: Vec<Option<GridCell<'_>>> = vec![None; k];
        for &(span_idx, c0, mut c1) in placements {
            // Check cmidrule directly under this line that groups tracks starting at c0.
            let y = line.y;
            for r in rules {
                if r.horizontal
                    && r.y0 < y
                    && y - r.y0 <= 1.2 * line.size.max(body)
                    && let Some((rc0, rc1)) = map_span_to_tracks(r.x0, r.x1, tracks, bounds, body)
                    && rc0 <= c0
                    && rc1 >= c1
                    && rc1 > c1
                    && (c1 + 1..=rc1)
                        .all(|cc| placements.iter().all(|&(_, oc0, oc1)| cc < oc0 || cc > oc1))
                {
                    c1 = rc1;
                }
            }
            let tagged = line.tagged_span_runs(span_idx);
            if let Some(slot) = cells.get_mut(c0) {
                *slot = Some(GridCell {
                    runs: tagged,
                    col_span: c1 - c0 + 1,
                    row_span: 1,
                });
            }
        }
        grid_rows.push(GridRow {
            y: line.y,
            bold: line.bold(),
            cells,
        });
    }
    grid_rows
}

fn row_slot_occupied(row: &GridRow<'_>, col: usize) -> bool {
    row.cells.iter().enumerate().any(|(c, cell)| {
        cell.as_ref()
            .is_some_and(|cell| col >= c && col < c + cell.col_span)
    })
}

fn collapse_rowspan_lines(mut grid_rows: Vec<GridRow<'_>>) -> Vec<GridRow<'_>> {
    // Collapse vertically-centered single-cell rowspan lines into the row above,
    // respecting full col_span/row_span occupancy on both adjacent rows.
    let mut collapsed: Vec<GridRow<'_>> = Vec::with_capacity(grid_rows.len());
    let mut idx = 0usize;
    while idx < grid_rows.len() {
        let single_col_pos = if idx > 0
            && let Some(cur) = grid_rows.get(idx)
            && let Some(next_row) = grid_rows.get(idx + 1)
        {
            let mut found = None;
            let mut many = false;
            for (c, cell) in cur.cells.iter().enumerate() {
                if cell.is_some() {
                    if found.is_some() {
                        many = true;
                        break;
                    }
                    found = Some(c);
                }
            }
            if !many
                && let Some(c) = found
                && let Some(prev_idx) = collapsed.len().checked_sub(1)
            {
                let prev_occupied = collapsed.iter().enumerate().any(|(ri, row)| {
                    row.cells.iter().enumerate().any(|(cc, cell)| {
                        cell.as_ref().is_some_and(|cell| {
                            c >= cc && c < cc + cell.col_span && ri + cell.row_span > prev_idx
                        })
                    })
                });
                let next_occupied = row_slot_occupied(next_row, c);
                let single_col = cur
                    .cells
                    .get(c)
                    .and_then(Option::as_ref)
                    .is_some_and(|cell| cell.col_span == 1);
                (!prev_occupied && !next_occupied && single_col).then_some(c)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(c) = single_col_pos
            && let Some(cur) = grid_rows.get_mut(idx)
            && let Some(mut cell) = cur.cells.get_mut(c).and_then(Option::take)
            && let Some(prev_row) = collapsed.last_mut()
            && let Some(slot) = prev_row.cells.get_mut(c)
        {
            cell.row_span = 2;
            *slot = Some(cell);
            idx += 1;
            continue;
        }
        // Take row into collapsed.
        if let Some(cur) = grid_rows.get_mut(idx) {
            collapsed.push(GridRow {
                y: cur.y,
                bold: cur.bold,
                cells: std::mem::take(&mut cur.cells),
            });
        }
        idx += 1;
    }
    collapsed
}

fn whitespace_header_rows(collapsed: &[GridRow<'_>]) -> usize {
    let num_rows = collapsed.len();
    // Determine header rows.
    let all_bold = collapsed.iter().all(|r| r.bold);
    let mut head_rows = 0usize;
    if !all_bold && collapsed.first().is_some_and(|r| r.bold) {
        head_rows = 1;
        while collapsed.get(head_rows).is_some_and(|r| r.bold) {
            head_rows += 1;
        }
    }
    // If row 0 has a spanning cell (col_span > 1) and row 1 has blank column 0
    // with sub-headers in remaining columns, include row 1 in header.
    if head_rows <= 1
        && num_rows >= 3
        && let (Some(r0), Some(r1)) = (collapsed.first(), collapsed.get(1))
    {
        let row0_has_span = r0.cells.iter().flatten().any(|c| c.col_span > 1);
        let row1_blank_first = !row_slot_occupied(r1, 0)
            && r1
                .cells
                .get(1..)
                .is_some_and(|s| s.iter().any(Option::is_some));
        if row0_has_span && row1_blank_first {
            head_rows = 2;
        }
    }
    if head_rows >= num_rows {
        head_rows = 0;
    }
    head_rows
}

// Clamp any pre-existing row_spans so they never cross the header/body
// boundary or exceed the table, and build an exact occupancy matrix
// `occupied` covering every cell's full `(row..row+row_span, col..col+col_span)`.
fn clamp_spans(collapsed: &mut [GridRow<'_>], head_rows: usize, k: usize) -> BoolGrid {
    let num_rows = collapsed.len();
    let mut occupied = BoolGrid::new(num_rows, k);
    for (r, row) in collapsed.iter_mut().enumerate() {
        let section_end = if r < head_rows { head_rows } else { num_rows };
        for (c, slot) in row.cells.iter_mut().enumerate() {
            if let Some(cell) = slot {
                cell.col_span = cell.col_span.clamp(1, k - c);
                cell.row_span = cell.row_span.clamp(1, section_end - r);
                occupied.fill_rect(r, c, cell.row_span, cell.col_span);
            }
        }
    }
    occupied
}

fn row_y(rows: &[GridRow<'_>], r: usize) -> f64 {
    rows.get(r).map_or(0.0, |row| row.y)
}

fn cell_spans(rows: &[GridRow<'_>], r: usize, c: usize) -> Option<(usize, usize)> {
    rows.get(r)
        .and_then(|row| row.cells.get(c))
        .and_then(Option::as_ref)
        .map(|cell| (cell.col_span, cell.row_span))
}

fn expand_header_spans(
    collapsed: &mut [GridRow<'_>],
    occupied: &mut BoolGrid,
    head_rows: usize,
    tracks: &[(f64, f64)],
    rules: &[PageRule],
) {
    let k = tracks.len();
    for r in 0..head_rows {
        // Left-aligned header cell above sub-headers in c..=c1.
        let mut c = 0usize;
        while c < k {
            if let Some((mut cs, rs)) = cell_spans(collapsed, r, c) {
                if r + 1 < head_rows {
                    while c + cs < k
                        && (r..r + rs).all(|rr| !occupied.get(rr, c + cs))
                        && cell_spans(collapsed, r + 1, c).is_some()
                        && cell_spans(collapsed, r + 1, c + cs).is_some()
                    {
                        occupied.fill_rect(r, c + cs, rs, 1);
                        cs += 1;
                    }
                }
                if let Some(cell_mut) = collapsed
                    .get_mut(r)
                    .and_then(|row| row.cells.get_mut(c))
                    .and_then(Option::as_mut)
                {
                    cell_mut.col_span = cs;
                }
                c += cs;
            } else {
                c += 1;
            }
        }
        // Header cells whose column is genuinely unoccupied in the sub-header row(s) below.
        for (c, &(tx0, tx1)) in tracks.iter().enumerate().take(k) {
            let Some((1, mut rs)) = cell_spans(collapsed, r, c) else {
                continue;
            };
            while r + rs < head_rows
                && !occupied.get(r + rs, c)
                && !has_h_rule_between(
                    rules,
                    row_y(collapsed, r + rs - 1),
                    row_y(collapsed, r + rs),
                    tx0,
                    tx1,
                )
            {
                occupied.set(r + rs, c, true);
                rs += 1;
            }
            if let Some(cell_mut) = collapsed
                .get_mut(r)
                .and_then(|row| row.cells.get_mut(c))
                .and_then(Option::as_mut)
            {
                cell_mut.row_span = rs;
            }
        }
    }
}

// Expand grouped first-column row_span in body rows (when column 0 is
// unoccupied below a populated cell and other columns are populated
// without an intervening horizontal rule).
fn expand_first_column_spans(
    collapsed: &mut [GridRow<'_>],
    occupied: &mut BoolGrid,
    head_rows: usize,
    tracks: &[(f64, f64)],
    rules: &[PageRule],
) {
    let num_rows = collapsed.len();
    let (t0x0, t0x1) = tracks.first().copied().unwrap_or((0.0, 0.0));
    let mut r = head_rows;
    while r < num_rows {
        let Some((1, mut rs)) = cell_spans(collapsed, r, 0) else {
            r += 1;
            continue;
        };
        while r + rs < num_rows
            && !occupied.get(r + rs, 0)
            && collapsed
                .get(r + rs)
                .and_then(|row| row.cells.get(1..))
                .is_some_and(|s| s.iter().any(Option::is_some))
            && !has_h_rule_between(
                rules,
                row_y(collapsed, r + rs - 1),
                row_y(collapsed, r + rs),
                t0x0,
                t0x1,
            )
        {
            occupied.set(r + rs, 0, true);
            rs += 1;
        }
        if let Some(cell_mut) = collapsed
            .get_mut(r)
            .and_then(|row| row.cells.get_mut(0))
            .and_then(Option::as_mut)
        {
            cell_mut.row_span = rs;
        }
        r += rs.max(1);
    }
}

// Build Pandoc rows while strictly respecting covered slots for row_span / col_span
// so every row satisfies `sum(col_span) + carried_row_spans == k`.
fn build_section(rows: &[GridRow<'_>], is_header: bool, k: usize) -> Vec<Row> {
    let mut covered = BoolGrid::new(rows.len(), k);
    let mut out = Vec::with_capacity(rows.len());
    for (ri, row) in rows.iter().enumerate() {
        let mut pandoc_cells = Vec::new();
        let mut c = 0usize;
        while c < k {
            if covered.get(ri, c) {
                c += 1;
                continue;
            }
            if let Some(cell) = row.cells.get(c).and_then(Option::as_ref) {
                let max_cs = cell.col_span.min(k - c).max(1);
                let mut cs = 1usize;
                while cs < max_cs && !covered.get(ri, c + cs) {
                    cs += 1;
                }
                let max_rs = cell.row_span.min(rows.len() - ri).max(1);
                let mut rs = 1usize;
                while rs < max_rs
                    && rows.get(ri + rs).is_some_and(|nr| {
                        (c..c + cs)
                            .all(|cc| !covered.get(ri + rs, cc) && !row_slot_occupied(nr, cc))
                    })
                {
                    rs += 1;
                }
                covered.fill_rect(ri, c, rs, cs);
                let plain_refs: Vec<&TextRun> = cell.runs.iter().map(|&(run, _)| run).gather();
                let ignore = if is_header {
                    Ignore::uniform(&plain_refs)
                } else {
                    Ignore::default()
                };
                let inlines = assemble_with_scripts(&cell.runs, ignore);
                pandoc_cells.push(Cell {
                    row_span: rs as i64,
                    col_span: cs as i64,
                    content: if inlines.is_empty() {
                        Vec::new()
                    } else {
                        vec![Block::Plain(inlines)]
                    },
                    ..Cell::default()
                });
                c += cs;
            } else {
                covered.set(ri, c, true);
                pandoc_cells.push(Cell::default());
                c += 1;
            }
        }
        out.push(Row {
            attr: Attr::default(),
            cells: pandoc_cells,
        });
    }
    out
}

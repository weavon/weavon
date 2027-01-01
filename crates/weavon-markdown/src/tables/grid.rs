use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use weavon_ast::{SortCold as _, SortColdFn as _};

/// The marker for the second display column of a wide character in the grid.
const WIDE_FILL: char = '\0';

/// The characters of a grid table, one entry for each display column.
pub(super) struct Grid {
    /// The lines of the table, with the table indentation removed.
    pub(super) rows: Vec<Vec<char>>,
    zero_width: Vec<Vec<(usize, char)>>,
    /// For each line, true when `=` and `:` count as `-` in the line: the top line and each `=` separator line.
    rules: Vec<bool>,
    /// For each display column, the sorted lines where the column holds a character other than `|`.
    marks: Vec<Vec<usize>>,
    /// For each display column, the sorted lines where the column holds `|` or `+`.
    verticals: Vec<Vec<usize>>,
    /// For each line, the sorted display columns that hold neither `+` nor a horizontal border character.
    breaks: Vec<Vec<usize>>,
    /// The display column of the right border of the table: the last `+` of
    /// the widest border line, without trailing spaces.
    outer: usize,
    /// The display column where the cells of the last column end. It is
    /// `outer`, but when a text line ends with `|` after `outer` and has no
    /// `|` at `outer` (wide characters), it is the last `|` of the widest
    /// text line, for all lines.
    edge: usize,
}

/// The trace work of one grid table per display column of the table, and
/// the fixed part of the work. The trace of a valid table does work for each
/// border character; a degenerate border can ask for work that grows with
/// the square of the line length. Such a table stops as no table.
const TRACE_WORK_PER_COLUMN: usize = 64;
const TRACE_WORK_BASE: usize = 1 << 16;
/// The number of work units between two stop checks of the parser.
const CHECK_INTERVAL: usize = 64;

/// The scan of a grid table stopped: the trace work ran out, or the
/// deadline or the cancel token of the parser tripped.
struct Stop;

/// The work of one grid table and the stop checks of the parser.
struct Work<'p> {
    /// The trace work that is left.
    trace_left: usize,
    /// The work units since the last stop check.
    unchecked: usize,
    parser: &'p mut dyn CellParser,
}

impl<'p> Work<'p> {
    fn new(parser: &'p mut dyn CellParser) -> Self {
        Work {
            trace_left: TRACE_WORK_BASE,
            unchecked: 0,
            parser,
        }
    }

    /// Counts `n` units of work that grow linearly with the table, and
    /// checks the parser after each `CHECK_INTERVAL` units.
    fn poll(&mut self, n: usize) -> Result<(), Stop> {
        crate::step(n);
        self.unchecked = self.unchecked.saturating_add(n);
        if self.unchecked >= CHECK_INTERVAL {
            self.unchecked = 0;
            if !self.parser.can_read() {
                return Err(Stop);
            }
        }
        Ok(())
    }

    /// Counts `n` units of trace work against the trace budget.
    fn trace(&mut self, n: usize) -> Result<(), Stop> {
        self.trace_left = self.trace_left.checked_sub(n).ok_or(Stop)?;
        self.poll(n)
    }
}

/// The column borders of the bottom border of a cell and the row borders of
/// its left border.
type Borders = (Vec<usize>, Vec<usize>);

/// The cells of a grid, and its sorted row border lines and column border
/// columns.
type GridCells = (Vec<GridCell>, Vec<usize>, Vec<usize>);

/// A traced cell: its bottom line and right column, and the row and column borders that the trace found.
struct Trace {
    /// The line of the bottom border.
    bottom: usize,
    /// The display column of the right border.
    right: usize,
    /// The lines where a `+` is on the left or the right border of the cell.
    row_borders: Vec<usize>,
    /// The display columns where a `+` is on the top or the bottom border of the cell.
    col_borders: Vec<usize>,
}

impl Grid {
    /// Builds the grid and its indexes from the lines of display columns.
    fn new(texts: &[String], rules: Vec<bool>, work: &mut Work) -> Result<Grid, Stop> {
        let mut rows = Vec::with_capacity(texts.len());
        let mut zero_widths = Vec::with_capacity(texts.len());
        for text in texts {
            work.poll(text.len() + 1)?;
            let mut columns = Vec::new();
            let mut zero_width = Vec::new();
            for c in text.chars() {
                let width = char_width(c);
                if width == 0 {
                    zero_width.push((columns.len(), c));
                } else {
                    columns.push(c);
                    columns.extend(std::iter::repeat_n(WIDE_FILL, width - 1));
                }
            }
            rows.push(columns);
            zero_widths.push(zero_width);
        }
        let zero_width = zero_widths;
        let columns: usize = rows.iter().map(Vec::len).sum();
        work.trace_left = columns
            .saturating_mul(TRACE_WORK_PER_COLUMN)
            .saturating_add(TRACE_WORK_BASE);
        let outer = rows
            .iter()
            .filter(|row| row.first() == Some(&'+'))
            .map(|row| row.iter().rposition(|c| *c != ' ').unwrap_or(0))
            .max()
            .unwrap_or(0);
        // Oracle probes: one shifted line moves the edge of all lines to the
        // last `|` of the widest text line.
        let edge = if rows.iter().any(|row| shifted_last_border(outer, row)) {
            rows.iter()
                .filter(|row| row.first() == Some(&'|') && row.last() == Some(&'|'))
                .map(|row| row.len() - 1)
                .fold(outer, usize::max)
        } else {
            outer
        };
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut grid = Grid {
            rows,
            zero_width,
            rules,
            marks: vec![Vec::new(); width],
            verticals: vec![Vec::new(); width],
            breaks: Vec::new(),
            outer,
            edge,
        };
        for (y, row) in grid.rows.iter().enumerate() {
            let mut breaks = Vec::new();
            for (x, c) in row.iter().enumerate() {
                work.poll(1)?;
                if *c != '|'
                    && !(x == outer && shifted_last_border(outer, row))
                    && let Some(list) = grid.marks.get_mut(x)
                {
                    list.push(y);
                }
                if matches!(c, '|' | '+')
                    && let Some(list) = grid.verticals.get_mut(x)
                {
                    list.push(y);
                }
                if *c != '+' && !grid.is_horizontal(y, x) {
                    breaks.push(x);
                }
            }
            grid.breaks.push(breaks);
        }
        Ok(grid)
    }

    /// Returns the character at a line and a display column, or None past the end of the line.
    fn at(&self, y: usize, x: usize) -> Option<char> {
        self.rows.get(y).and_then(|row| row.get(x)).copied()
    }

    /// Returns true when the position is a `-` of a horizontal border.
    fn is_horizontal(&self, y: usize, x: usize) -> bool {
        match self.at(y, x) {
            Some('-') => true,
            Some('=' | ':') => self.rules.get(y).copied().unwrap_or(false),
            _ => false,
        }
    }

    /// Traces the cell with the top-left corner at (`top`, `left`): right along the top border, down the right border, left along the bottom border and up the left border.
    fn scan_cell(&self, top: usize, left: usize, work: &mut Work) -> Result<Option<Trace>, Stop> {
        // Every cell needs a left border on the next line: a `|` or the `+`
        // of its bottom border. This rejects each corner of the last border
        // line, and each corner above a broken row, without a walk along the line.
        if self.at(top, left) != Some('+') || !matches!(self.at(top + 1, left), Some('|' | '+')) {
            return Ok(None);
        }
        let width = self.rows.get(top).map_or(0, Vec::len);
        let mut col_borders = Vec::new();
        for right in left + 1..width {
            work.trace(1)?;
            if self.at(top, right) == Some('+') {
                col_borders.push(right);
                if let Some(mut trace) = self.scan_down(top, left, right, work)? {
                    trace.col_borders.extend(col_borders);
                    return Ok(Some(trace));
                }
            } else if !self.is_horizontal(top, right) {
                return Ok(None);
            }
        }
        Ok(None)
    }

    /// Follows the right border down from a corner until a bottom border closes the cell. A position past the end of the line counts as a vertical border.
    fn scan_down(
        &self,
        top: usize,
        left: usize,
        right: usize,
        work: &mut Work,
    ) -> Result<Option<Trace>, Stop> {
        let Some(marks) = self.marks.get(right) else {
            return Ok(None);
        };
        let first = marks.partition_point(|y| *y <= top);
        let mut row_borders = Vec::new();
        for &bottom in marks.get(first..).unwrap_or_default() {
            work.trace(1)?;
            if self.at(bottom, right) != Some('+') {
                return Ok(None);
            }
            row_borders.push(bottom);
            if let Some((col_borders, left_rows)) =
                self.scan_left(top, left, bottom, right, work)?
            {
                row_borders.extend(left_rows);
                return Ok(Some(Trace {
                    bottom,
                    right,
                    row_borders,
                    col_borders,
                }));
            }
        }
        Ok(None)
    }

    /// Checks the bottom border and the left border of a cell. Returns the column borders of the bottom border and the row borders of the left border.
    fn scan_left(
        &self,
        top: usize,
        left: usize,
        bottom: usize,
        right: usize,
        work: &mut Work,
    ) -> Result<Option<Borders>, Stop> {
        work.trace(1)?;
        if self.at(bottom, left) != Some('+') || self.row_len(bottom) < right {
            return Ok(None);
        }
        let (Some(breaks), Some(verticals)) = (self.breaks.get(bottom), self.verticals.get(left))
        else {
            return Ok(None);
        };
        if breaks
            .get(breaks.partition_point(|x| *x <= left))
            .is_some_and(|x| *x < right)
        {
            return Ok(None);
        }
        let from = verticals.partition_point(|y| *y <= top);
        let to = verticals.partition_point(|y| *y < bottom);
        if to.saturating_sub(from) != bottom.saturating_sub(top + 1) {
            return Ok(None);
        }
        work.trace((right - left).saturating_add(to - from))?;
        let col_borders = (left + 1..right)
            .filter(|x| self.at(bottom, *x) == Some('+'))
            .collect();
        let row_borders = verticals
            .get(from..to)
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|y| self.at(*y, left) == Some('+'))
            .collect();
        Ok(Some((col_borders, row_borders)))
    }

    fn row_len(&self, y: usize) -> usize {
        self.rows.get(y).map_or(0, Vec::len)
    }

    /// Returns the text inside a cell, one line for each grid line, without trailing spaces.
    fn cell_text(&self, cell: &GridCell, work: &mut Work) -> Result<String, Stop> {
        let lines: Vec<String> = (cell.top + 1..cell.bottom)
            .map(|y| {
                let row = self.rows.get(y).map_or(&[][..], Vec::as_slice);
                let right = if cell.right == self.outer {
                    self.edge
                } else {
                    cell.right
                };
                let start = cell.left + 1;
                let end = right.min(row.len());
                let inside = row.get(start..end).unwrap_or(&[]);
                work.poll(inside.len() + 1)?;
                let zero_width = self.zero_width.get(y).map_or(&[][..], Vec::as_slice);
                let before = zero_width.partition_point(|&(column, _)| column < start);
                let mut zero_width = zero_width.iter().skip(before).peekable();
                let mut text = String::new();
                for (column, &c) in (start..).zip(inside) {
                    while let Some(&&(at, c)) = zero_width.peek()
                        && at == column
                    {
                        text.push(c);
                        zero_width.next();
                    }
                    if c != WIDE_FILL {
                        text.push(c);
                    }
                }
                for &(_, c) in zero_width.take_while(|&&(column, _)| column <= end) {
                    text.push(c);
                }
                Ok(text.trim_end_matches(SPACE).to_string())
            })
            .collect::<Result<_, Stop>>()?;
        let all_indented = lines
            .iter()
            .all(|line| line.is_empty() || line.starts_with(' '));
        let lines: Vec<&str> = lines
            .iter()
            .map(|line| {
                if all_indented {
                    line.strip_prefix(' ').unwrap_or(line)
                } else {
                    line
                }
            })
            .collect();
        Ok(lines.join("\n"))
    }
}

/// Tells whether a text line has its right border after the right border
/// `outer` of the table and no `|` at `outer`.
fn shifted_last_border(outer: usize, row: &[char]) -> bool {
    row.len() > outer + 1
        && row.get(outer) != Some(&'|')
        && row.last() == Some(&'|')
        && row.first() == Some(&'|')
}

/// The corners of one grid table cell, as line indexes and display columns.
struct GridCell {
    /// The line of the top border.
    top: usize,
    /// The display column of the left border.
    left: usize,
    /// The line of the bottom border.
    bottom: usize,
    /// The display column of the right border.
    right: usize,
}

/// Returns true when the text (without the indentation) is a grid border line such as `+---+===+`.
fn is_grid_border(text: &str) -> bool {
    let text = text.trim_end_matches(SPACE);
    text.len() > 1
        && text.starts_with('+')
        && text.ends_with('+')
        && text.chars().all(|c| matches!(c, '+' | '-' | '=' | ':'))
        && text.chars().any(|c| matches!(c, '-' | '='))
}

/// Returns true when the text is a border line of `fill` characters with optional alignment colons at the segment ends, such as `+:---+---:+` for `-`.
fn is_rule_line(text: &str, fill: char) -> bool {
    let Some(inner) = text.trim_end_matches(SPACE).strip_prefix('+') else {
        return false;
    };
    let Some(segments) = inner.strip_suffix('+') else {
        return false;
    };
    segments.split('+').all(|segment| {
        let segment = segment.strip_prefix(':').unwrap_or(segment);
        let segment = segment.strip_suffix(':').unwrap_or(segment);
        !segment.is_empty() && segment.chars().all(|c| c == fill)
    })
}

/// Parses a grid table.
pub(super) fn grid_table<L: AsRef<str>>(
    lines: &[L],
    options: &TableOptions,
    parser: &mut dyn CellParser,
) -> Option<(Parts, usize)> {
    let first = lines.first()?.as_ref();
    let margin = indent(first);
    if margin > 3 {
        return None;
    }
    let strip = |line: &str| -> Option<String> {
        if indent(line) < margin {
            return None;
        }
        let text: String = line.chars().skip(margin).collect();
        (text.starts_with('+') || text.starts_with('|')).then_some(text)
    };
    let top_line = strip(first)?;
    if !is_rule_line(&top_line, '-') {
        return None;
    }
    let mut work = Work::new(parser);
    let mut texts = Vec::new();
    for line in lines {
        work.poll(line.as_ref().len() + 1).ok()?;
        let Some(text) = strip(line.as_ref()) else {
            break;
        };
        texts.push(text);
    }
    let last_border = texts.iter().rposition(|text| is_grid_border(text))?;
    if last_border == 0 {
        return None;
    }
    let texts = texts.get(..=last_border)?;
    let grid = Grid::new(
        texts,
        texts
            .iter()
            .enumerate()
            .map(|(y, text)| y == 0 || is_rule_line(text, '='))
            .collect(),
        &mut work,
    )
    .ok()?;
    let (cells, ys, xs) = grid_cells(&grid, &mut work).ok()?;
    if cells.is_empty() {
        return None;
    }
    // Pandoc fills each grid position that no cell covers with an empty
    // cell. A wide row above many narrow rows asks for many such cells.
    let height = ys.len().saturating_sub(1);
    let width = xs.len().saturating_sub(1);
    let limit = work.parser.max_table_cells();
    if height.saturating_mul(width) > limit {
        work.parser.fail(format!(
            "grid table ({height}x{width}) exceeds max_table_cells limit of {limit}"
        ));
        return None;
    }
    let position = |list: &[usize], value: usize| list.binary_search(&value).unwrap_or(0);

    // The parts come from the `=` borders: the first one ends the head, and the two last ones enclose the foot.
    let separators: Vec<usize> = texts
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, text)| is_rule_line(text, '='))
        .map(|(y, _)| y)
        .collect();
    let head_end = separators.first().copied();
    let foot_start = match separators.as_slice() {
        [.., before, last] if *last == last_border => Some(*before),
        _ => None,
    };

    let alignment_line = head_end
        .and_then(|y| grid.rows.get(y))
        .or(grid.rows.first());
    let alignment_line = alignment_line.map_or(&[][..], Vec::as_slice);
    let mut col_specs = grid_col_specs(&xs, alignment_line, options);
    // Oracle probes: a moved edge (wide characters) changes all widths.
    if let [.., right] = xs.as_slice()
        && *right == grid.outer
        && grid.edge > grid.outer
    {
        let mut shifted = xs.clone();
        if let Some(last) = shifted.last_mut() {
            *last = grid.edge;
        }
        col_specs = grid_col_specs(&shifted, alignment_line, options);
        if let Some(last) = col_specs.last_mut() {
            last.align = Alignment::AlignDefault;
        }
    }

    let mut built: Vec<(usize, usize, Cell)> = Vec::with_capacity(cells.len());
    for cell in &cells {
        let text = grid.cell_text(cell, &mut work).ok()?;
        let content = if is_blank(&text) {
            Vec::new()
        } else {
            work.parser.blocks(&text)
        };
        let row = position(&ys, cell.top);
        let left = position(&xs, cell.left);
        built.push((
            row,
            left,
            Cell {
                row_span: span(position(&ys, cell.bottom), row),
                col_span: span(position(&xs, cell.right), left),
                content,
                ..Cell::default()
            },
        ));
    }
    // Each row keeps the column ranges of its cells, so that a large cell
    // costs one range for each row and not one mark for each position.
    let mut ranges: Vec<Vec<(usize, usize)>> = vec![Vec::new(); height];
    for (row, left, cell) in &built {
        let rows = usize::try_from(cell.row_span).unwrap_or(1);
        let cols = usize::try_from(cell.col_span).unwrap_or(1);
        for list in ranges.iter_mut().skip(*row).take(rows) {
            work.poll(1).ok()?;
            list.push((*left, left + cols));
        }
    }
    for (y, list) in ranges.iter_mut().enumerate() {
        list.sort_cold();
        let mut x = 0;
        for &(start, end) in list.iter().chain(std::iter::once(&(width, width))) {
            while x < start.min(width) {
                work.poll(1).ok()?;
                built.push((y, x, Cell::default()));
                x += 1;
            }
            x = x.max(end);
        }
    }
    built.sort_cold_fn(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    // Pandoc keeps paragraphs only when some cell has more than a single paragraph.
    let single_paragraphs = built.iter().all(|(_, _, cell)| {
        matches!(
            cell.content.as_slice(),
            [] | [Block::Para(_)] | [Block::Plain(_)]
        )
    });
    if single_paragraphs {
        for (_, _, cell) in &mut built {
            for block in &mut cell.content {
                if let Block::Para(inlines) = block {
                    *block = Block::Plain(std::mem::take(inlines));
                }
            }
        }
    }
    let mut rows: Vec<Row> = (0..height).map(|_| Row::default()).collect();
    for (row, _, cell) in built {
        if let Some(target) = rows.get_mut(row) {
            target.cells.push(cell);
        }
    }

    let mut head = Vec::new();
    let mut body = Vec::new();
    let mut foot = Vec::new();
    for (index, row) in rows.into_iter().enumerate() {
        let top = ys.get(index).copied().unwrap_or(0);
        if head_end.is_some_and(|end| top < end) {
            head.push(row);
        } else if foot_start.is_some_and(|start| top >= start) {
            foot.push(row);
        } else {
            body.push(row);
        }
    }
    let parts = Parts {
        col_specs: col_specs.into(),
        head,
        body,
        foot,
    };
    Some((parts, last_border + 1))
}

/// Returns the number of boundaries between two boundary indexes, at least 1.
pub(super) fn span(end: usize, start: usize) -> i64 {
    i64::try_from(end.saturating_sub(start).max(1)).unwrap_or(1)
}

/// Finds all cells of a grid, sorted by top line and then by left column.
/// Also returns the sorted row border lines and column border columns. These come from each `+` on a traced cell border, also where no cell starts or ends.
/// Stops when the trace work runs out or the parser deadline or cancel token trips.
fn grid_cells(grid: &Grid, work: &mut Work) -> Result<GridCells, Stop> {
    let mut corners: BinaryHeap<Reverse<(usize, usize)>> = BinaryHeap::new();
    corners.push(Reverse((0, 0)));
    let mut has_row_border = vec![false; grid.rows.len()];
    if let Some(first) = has_row_border.first_mut() {
        *first = true;
    }
    let mut has_col_border = vec![false; grid.marks.len() + 1];
    if let Some(first) = has_col_border.first_mut() {
        *first = true;
    }
    // For each display column, the line above which cells already cover the column.
    let mut done: Vec<usize> = vec![0; grid.marks.len() + 1];
    let mut last_corner: Option<(usize, usize)> = None;
    let mut cells = Vec::new();
    let push_corner = |corners: &mut BinaryHeap<Reverse<(usize, usize)>>, item: (usize, usize)| {
        if corners.peek() == Some(&Reverse(item)) {
            crate::step(1);
            return;
        }
        crate::step((usize::BITS - corners.len().leading_zeros()).max(1) as usize);
        corners.push(Reverse(item));
    };
    while let Some(Reverse((top, left))) = corners.pop() {
        crate::step((usize::BITS - corners.len().leading_zeros()).max(1) as usize);
        if last_corner == Some((top, left)) {
            continue;
        }
        last_corner = Some((top, left));
        work.trace(1)?;
        if done.get(left).is_none_or(|covered| top < *covered) {
            continue;
        }
        let Some(trace) = grid.scan_cell(top, left, work)? else {
            continue;
        };
        for y in trace.row_borders {
            if let Some(flag) = has_row_border.get_mut(y) {
                *flag = true;
            }
        }
        for x in trace.col_borders {
            if let Some(flag) = has_col_border.get_mut(x) {
                *flag = true;
            }
        }
        work.trace(trace.right - left)?;
        for covered in done.iter_mut().take(trace.right).skip(left) {
            *covered = trace.bottom;
        }
        push_corner(&mut corners, (top, trace.right));
        push_corner(&mut corners, (trace.bottom, left));
        cells.push(GridCell {
            top,
            left,
            bottom: trace.bottom,
            right: trace.right,
        });
    }
    debug_assert!(cells.is_sorted_by_key(|cell| (cell.top, cell.left)));
    let row_borders: Vec<usize> = has_row_border
        .into_iter()
        .enumerate()
        .filter_map(|(y, present)| present.then_some(y))
        .collect();
    let col_borders: Vec<usize> = has_col_border
        .into_iter()
        .enumerate()
        .filter_map(|(x, present)| present.then_some(x))
        .collect();
    Ok((cells, row_borders, col_borders))
}

/// Builds the column specifications of a grid table from the column borders and the alignment line.
fn grid_col_specs(xs: &[usize], alignment_line: &[char], options: &TableOptions) -> Vec<ColSpec> {
    let total = xs
        .last()
        .copied()
        .unwrap_or(0)
        .saturating_sub(xs.first().copied().unwrap_or(0));
    // Oracle probes: the divisor is the table width plus the number of
    // columns, less 2 (one column of 90 dashes is 91/90 wide).
    let n = xs.len().saturating_sub(1);
    let quotient = options.columns.max((total + n).saturating_sub(2)).max(1) as f64;
    xs.windows(2)
        .map(|pair| {
            let (left, right) = match pair {
                [left, right] => (*left, *right),
                _ => (0, 0),
            };
            let left_colon = alignment_line.get(left + 1) == Some(&':');
            let right_colon = right > 0 && alignment_line.get(right - 1) == Some(&':');
            let align = match (left_colon, right_colon) {
                (true, true) => Alignment::AlignCenter,
                (true, false) => Alignment::AlignLeft,
                (false, true) => Alignment::AlignRight,
                (false, false) => Alignment::AlignDefault,
            };
            ColSpec {
                align,
                width: ColWidth::ColWidth((right - left) as f64 / quotient),
            }
        })
        .collect()
}

//! Finds all tables of one page.
//!
//! Each caller that has positioned text and drawn lines calls
//! [`extract_tables`], so different outputs of one page have the same
//! tables. The font size comes from the text of each table and not from the
//! document. A caller that reads one page at a time then gets the same
//! result as a caller that knows the whole document.

use std::ops::Range;

use crate::geometry::{GridLine, Interval, SpanBox};
use crate::grid::{Cell, Piece, Row, TableGrid};
use crate::merge_fragments::{FlowItem, MergeOptions, merge_with_budget};
use crate::rules::{CROSS_PT, regions};
use crate::section::{LineClass, SEPARATOR_COVER, Section, class_of};
use crate::words::{Chunk, Line, Word, lines, usual_em};

const ROW_GAP_EM: f32 = 2.5;
const SENTENCE_WORDS: usize = 10;
const MAX_HEADING_LINES: usize = 4;
const PAGE_COLUMN_WORDS: usize = 7;
const MAX_PAGE_COLUMNS: usize = 4;

/// Limits for [`extract_tables`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// The number of grid positions that all tables of the page can have
    /// together. A table that does not fit stays text.
    pub max_cells: usize,
    /// When two fragments are one table.
    pub merge: MergeOptions,
}

impl Default for Options {
    /// 100,000 positions and the default [`MergeOptions`].
    fn default() -> Self {
        Self {
            max_cells: 100_000,
            merge: MergeOptions::default(),
        }
    }
}

/// The result of [`extract_tables`].
#[derive(Clone, Debug, PartialEq)]
pub struct PageTables {
    /// The tables from top to bottom.
    pub tables: Vec<TableGrid>,
    /// The text that is in no table, line by line.
    pub rest: Vec<Piece>,
}

/// Finds the tables of one page from its text and its drawn lines.
///
/// `spans` can have any order. Call this function before a step that cuts
/// the page into columns, because such a cut also goes between the columns
/// of a table.
pub fn extract_tables(spans: &[SpanBox<'_>], rules: &[GridLine], options: &Options) -> PageTables {
    let all = lines(spans, rules);
    let (regions, open_rules) = regions(rules);
    let mut builder = Builder {
        cells_left: options.max_cells,
        grids: Vec::new(),
        used: Vec::new(),
    };
    for region in regions {
        let near = |range: Interval| Interval::new(range.lo - CROSS_PT, range.hi + CROSS_PT);
        let (x, y) = (near(region.x), near(region.y));
        let inside = builder.unused(&all, Some((x, y)));
        for section in Section::walled(inside, region).split_at_headings() {
            builder.add(&section);
        }
    }
    let open = builder.unused(&all, None);
    builder.add_open_tables(&open, &open_rules, MAX_PAGE_COLUMNS);

    let mut items: Vec<(f32, FlowItem)> = Vec::new();
    for line in builder.unused(&all, None) {
        items.push((line.y.lo, FlowItem::Text(line.x())));
    }
    for grid in std::mem::take(&mut builder.grids) {
        items.push((grid.y.lo, FlowItem::Table(grid)));
    }
    weavon_base::sort::sort_by(&mut items, |a, b| a.0.total_cmp(&b.0));
    let items = items.into_iter().map(|(_, item)| item).collect();

    let mut tables = Vec::new();
    for item in merge_with_budget(items, &options.merge, builder.cells_left) {
        if let FlowItem::Table(mut grid) = item
            && !is_form_line(&grid)
            && !is_chart(&grid)
        {
            for row in &mut grid.rows {
                row.source = 0;
            }
            tables.push(grid);
        }
    }
    builder.used.clear();
    builder.mark_used(&tables);
    let mut rest = Vec::new();
    for line in builder.unused(&all, None) {
        rest.extend(line.words.into_iter().flat_map(|word| word.pieces));
    }
    PageTables { tables, rest }
}

fn pieces_of(grids: &[TableGrid]) -> impl Iterator<Item = Piece> {
    let rows = grids.iter().flat_map(|grid| &grid.rows);
    rows.flat_map(|row| &row.cells)
        .flat_map(|cell| cell.pieces.iter().copied())
}

fn is_form_line(grid: &TableGrid) -> bool {
    let [row] = grid.rows.as_slice() else {
        return false;
    };
    let with_number = row
        .cells
        .iter()
        .filter(|cell| cell.text.contains(char::is_numeric));
    with_number.count() < 3
}

fn is_chart(grid: &TableGrid) -> bool {
    has_mirrored_axes(grid) || has_scattered_labels(grid)
}

fn has_mirrored_axes(grid: &TableGrid) -> bool {
    let has_number = |cell: &Cell| cell.text.contains(char::is_numeric);
    let is_tick = |cell: &Cell| has_number(cell) && !cell.text.contains(char::is_alphabetic);
    let ticks = grid
        .rows
        .iter()
        .filter(|row| row.cells.first().is_some_and(is_tick));
    let (mut all, mut mirrored, mut above) = (0, 0, None);
    for row in ticks {
        all += 1;
        let is_pair = |pair: &[Cell]| pair.len() == 2 && pair[0].text == pair[1].text;
        if let [first, between @ .., last] = row.cells.as_slice() {
            let is_axis = first.text == last.text && !between.iter().any(has_number);
            let is_mirrored = is_axis || row.cells.chunks(2).all(is_pair);
            let tick = Some((first.column, &first.text));
            mirrored += usize::from(is_mirrored && tick != above);
            above = tick;
        }
    }
    mirrored >= 2 && mirrored * 3 >= grid.rows.len() && mirrored * 4 >= all * 3
}

fn has_scattered_labels(grid: &TableGrid) -> bool {
    let full = grid.rows.iter().filter(|row| row.cells.len() >= 2).count();
    let at_start = |row: &&Row| row.cells.iter().any(|cell| cell.column == 0);
    (full < 2 || full * 3 < grid.rows.len())
        && grid.rows.iter().filter(at_start).count() * 2 < grid.rows.len()
}

struct Builder {
    cells_left: usize,
    grids: Vec<TableGrid>,
    used: Vec<Piece>,
}

impl Builder {
    #[inline(never)]
    fn mark_used(&mut self, grids: &[TableGrid]) {
        self.used.extend(pieces_of(grids));
        weavon_base::sort::sort_unstable(&mut self.used);
        self.used.dedup();
    }

    #[inline(never)]
    fn unused(&self, lines: &[Line], clip: Option<(Interval, Interval)>) -> Vec<Line> {
        let is_free = |word: &Word| {
            clip.is_none_or(|(x, y)| x.contains(word.x.center()) && y.contains(word.y.center()))
                && !word
                    .pieces
                    .iter()
                    .any(|piece| self.used.binary_search(piece).is_ok())
        };
        lines
            .iter()
            .filter_map(|line| line.filtered(&is_free))
            .collect()
    }

    fn add(&mut self, section: &Section) {
        if let Some(grid) = section.build(self.cells_left) {
            self.cells_left -= grid.rows.len() * grid.columns.len();
            self.mark_used(std::slice::from_ref(&grid));
            self.grids.push(grid);
        }
    }

    fn add_open_tables(&mut self, lines: &[Line], rules: &[GridLine], page_columns: usize) {
        let mut run = 0..0;
        let mut previous_end = 0;
        let mut second_column = f32::NEG_INFINITY;
        for (index, line) in lines.iter().enumerate() {
            let chunks = line.chunks(&[]);
            let class = class_of(&chunks);
            let words = line.words.len();
            let near = index > 0
                && line.y.lo - lines[index - 1].y.hi
                    <= ROW_GAP_EM * line.em.max(lines[index - 1].em);
            let is_in_label_column = chunks.len() == 1 && line.x().hi < second_column;
            let is_prose = words >= SENTENCE_WORDS * chunks.len() && !is_in_label_column;
            let joins = !run.is_empty() && near && !is_prose;
            if joins {
                run.end = index + 1;
                if let Some(second) = chunks.get(1) {
                    second_column = second.x.lo;
                }
                continue;
            }
            if !run.is_empty() {
                self.add_run(lines, previous_end, run.clone(), rules, page_columns);
                previous_end = run.end;
            }
            run = if class == LineClass::Single || is_prose {
                index..index
            } else {
                index..index + 1
            };
            second_column = match chunks.get(1) {
                Some(second) if !run.is_empty() => second.x.lo,
                _ => f32::NEG_INFINITY,
            };
        }
        if !run.is_empty() {
            self.add_run(lines, previous_end, run, rules, page_columns);
        }
    }

    fn add_run(
        &mut self,
        lines: &[Line],
        previous_end: usize,
        mut run: Range<usize>,
        rules: &[GridLine],
        page_columns: usize,
    ) {
        let class = |index: usize| class_of(&lines[index].chunks(&[]));
        while !run.is_empty() && class(run.end - 1) == LineClass::Single {
            run.end -= 1;
        }
        if run.is_empty() {
            return;
        }
        if page_columns > 0
            && let Some(cut) = page_column_edge(&lines[run.clone()])
        {
            for keep_left in [true, false] {
                let side =
                    |line: &Line| line.filtered(&|word| (word.x.center() < cut) == keep_left);
                let side: Vec<Line> = lines[run.clone()].iter().filter_map(side).collect();
                self.add_open_tables(&side, rules, page_columns - 1);
            }
            return;
        }
        let first_data = run
            .clone()
            .find(|&index| class(index) == LineClass::Data)
            .unwrap_or(run.start);
        run.start = heading_start(lines, previous_end, &run, first_data, rules);
        if let Some(section) = Section::open(lines[run].to_vec(), rules.to_vec()) {
            for section in section.split_at_headings() {
                if !section.is_one_line_with_no_border() {
                    self.add(&section);
                }
            }
        }
    }
}

fn heading_start(
    lines: &[Line],
    previous_end: usize,
    run: &Range<usize>,
    first_data: usize,
    rules: &[GridLine],
) -> usize {
    let mut x = lines[first_data].x();
    for line in &lines[first_data..run.end] {
        x = x.union(line.x());
    }
    let above = lines[first_data].y.center();
    let mut long = rules
        .iter()
        .rev()
        .filter(|rule| rule.at < above && rule.extent().overlap(x) >= SEPARATOR_COVER * x.width());
    let (Some(_), Some(top)) = (long.next(), long.next()) else {
        return unruled_heading_start(lines, previous_end, run.start);
    };
    let start = lines.partition_point(|line| line.y.center() <= top.at);
    start.clamp(previous_end, first_data)
}

fn unruled_heading_start(lines: &[Line], previous_end: usize, start: usize) -> usize {
    let left = lines[start].x().lo;
    let mut first = start;
    for index in (previous_end..start).rev().take(MAX_HEADING_LINES) {
        let (line, below) = (&lines[index], &lines[index + 1]);
        let is_near = below.y.lo - line.y.hi <= ROW_GAP_EM * line.em.max(below.em);
        let is_group_name = line.x().lo > left + line.em
            && line.words.len() < SENTENCE_WORDS
            && !line.chunks(&[]).iter().any(Chunk::is_quantity);
        let is_heading = is_group_name || line.is_tight_heading();
        if !is_near || !is_heading {
            break;
        }
        first = index;
    }
    first
}

fn page_column_edge(lines: &[Line]) -> Option<f32> {
    let em = usual_em(&lines.iter().collect::<Vec<_>>());
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for line in lines {
        let chunks = line.chunks(&[]);
        if let [first, .., last] = chunks.as_slice() {
            left.push((first.words.len(), first.x, chunks[1].x.lo));
            right.push((last.words.len(), last.x, chunks[chunks.len() - 2].x.hi));
        }
    }
    let is_prose = |side: &[(usize, Interval, f32)]| {
        let words: usize = side.iter().map(|(words, ..)| words).sum();
        (side.len() >= 3 || (side.len() == 2 && lines.iter().all(|l| l.chunks(&[]).len() >= 3)))
            && words >= PAGE_COLUMN_WORDS * side.len()
    };
    if is_prose(&left) {
        let edge = left.iter().map(|(_, x, _)| x.hi).fold(f32::MIN, f32::max);
        let next = left.iter().map(|&(.., lo)| lo).fold(f32::MAX, f32::min);
        return (next - edge > 0.5 * em).then_some(edge.midpoint(next));
    }
    if is_prose(&right) {
        let edge = right.iter().map(|(_, x, _)| x.lo).fold(f32::MAX, f32::min);
        let next = right.iter().map(|&(.., hi)| hi).fold(f32::MIN, f32::max);
        return (edge - next > 0.5 * em).then_some(edge.midpoint(next));
    }
    None
}

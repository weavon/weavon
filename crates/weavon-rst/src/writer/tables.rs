use std::str::Split;

use crate::CrateResult as Result;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::{EditExt as _, SliceExt as _};
use weavon_ast::{ColSpec, ColWidth, Row, Table};
use weavon_core::shared::blocks_to_inlines;
use weavon_core::{Context, Error, WrapOption};
use weavon_layout::{Doc, Tape, chomp, cr, hang, literal, real_length, tape_to_doc, vcat};

use super::Writer;
use super::nesting::{EXTRA_TABLE_LEVELS, nests_within};
use super::page::{Page, Part};

/// Pandoc writes the cells of a wide table and the caption of a list table two
/// times, so their notes and images get new numbers. This limit on the tables
/// around such a table bounds the time.
const MAX_REPEATS: usize = 4;

const MAX_WIDTH_IN_LINES: f64 = 1e6;

struct OutputBudget<'a> {
    context: &'a Context,
    bytes_left: usize,
}

impl OutputBudget<'_> {
    fn take_lines(&mut self, lines: usize, width: usize) -> Result<()> {
        self.context.check_deadline()?;
        let bytes = lines.saturating_mul(width.saturating_add(1));
        self.bytes_left = self
            .bytes_left
            .checked_sub(bytes)
            .ok_or_else(super::too_long)?;
        Ok(())
    }

    fn render(&self, tape: &Tape, width: Option<usize>, already_taken: usize) -> Result<String> {
        let stop = self.context.layout_stop();
        let left = self.bytes_left.saturating_add(already_taken);
        let text = tape.render_limited_with_stop(width, left, stop);
        self.context.check_deadline()?;
        text.ok_or_else(super::too_long)
    }
}

struct Slot {
    part: Part,
    start: usize,
    end: usize,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Cell,
    Continued,
    Missing,
}

#[derive(Clone, Default)]
struct Above {
    bottom: usize,
    end: usize,
}

struct Layout {
    rows: Vec<Vec<Slot>>,
    fractions: Vec<f64>,
    head: usize,
    foot: usize,
    empty_head: bool,
}

impl Writer<'_> {
    pub(super) fn table(&mut self, out: &mut Page, table: &Table, depth: usize) -> Result<()> {
        self.table_level += 1;
        let result = self.any_table(out, table, depth);
        self.table_level -= 1;
        result
    }

    fn any_table(&mut self, out: &mut Page, table: &Table, depth: usize) -> Result<()> {
        let limit = self.max_depth();
        if !nests_within(&table.caption.long, limit) {
            return Err(super::too_deep());
        }
        let text = blocks_to_inlines(&table.caption.long, limit).ok_or_else(super::too_deep)?;
        if !self.options.list_tables {
            if text.is_empty() {
                out.text(&self.table_body(table, depth)?);
                return Ok(());
            }
            out.ascii(".. table:: ");
            self.inlines(out, &text, depth)?;
            out.blankline();
            let nest = out.open_nest(3);
            out.text(&self.table_body(table, depth)?);
            out.close(nest);
            return Ok(());
        }
        let mut caption = out.record(|out| self.inlines(out, &text, depth))?.tape;
        if self.table_level <= MAX_REPEATS {
            caption = out.record(|out| self.inlines(out, &text, depth))?.tape;
        }
        let mut layout = self.layout(table, depth, table.col_specs.len())?;
        let mut header = table.head.rows.first();
        if header.is_some_and(|row| is_empty_row(row, table.col_specs.len())) {
            layout.rows.remove_at(0);
            header = None;
        }
        out.ascii(".. list-table::");
        if !caption.is_empty() {
            out.ascii(" ");
            out.append(&caption);
        }
        if layout.fractions.iter().any(|width| *width > 0.0) {
            let columns = self.options.columns.max(1) as f64;
            let widths = layout.fractions.iter();
            let widths = widths.map(|width| format!(" {}", (width * columns).round()));
            out.cr();
            out.parts(&["   :widths:", &widths.collect::<String>()]);
        }
        if header.is_some() {
            out.cr();
            out.ascii("   :header-rows: 1");
        }
        out.blankline();
        let nest = out.open_nest(3);
        out.doc(&layout.list());
        out.close(nest);
        Ok(())
    }

    fn table_body(&mut self, table: &Table, depth: usize) -> Result<String> {
        let columns = self
            .width()
            .unwrap_or_else(|| usize::try_from(self.options.columns).unwrap_or(72))
            .clamp(1, 100_000);
        let declared = table.col_specs.len();
        let rows = sections(table).flatten();
        let mut layout = None;
        if declared > 1
            && !table.col_specs.iter().any(|column| fraction(column) > 0.0)
            && !rows
                .clone()
                .any(|row| row.cells.iter().any(|cell| cell.row_span > 1))
        {
            let end = rows.map(|row| {
                let spans = row.cells.iter().map(|cell| cell.col_span.max(1) as usize);
                spans.fold(0, usize::saturating_add)
            });
            // A simple table shows the cells after the last column too.
            let shown = end.max().unwrap_or(0).min(columns + 2).max(declared);
            let before = (self.notes.len(), self.image_number);
            let mut simple = self.layout(table, depth, shown)?;
            if let Some(body) = simple.simple(columns, self.full_output_budget())? {
                return Ok(body);
            }
            if before == (self.notes.len(), self.image_number) || self.table_level > MAX_REPEATS {
                simple.truncate(declared);
                layout = Some(simple);
            }
        }
        let layout = match layout {
            Some(layout) => layout,
            None => self.layout(table, depth, declared)?,
        };
        let unwrapped = self.options.wrap_text == WrapOption::WrapNone;
        layout.grid(
            &layout.grid_widths(columns, unwrapped),
            self.full_output_budget(),
        )
    }

    fn full_output_budget(&self) -> OutputBudget<'_> {
        OutputBudget {
            context: self.context,
            bytes_left: super::output_limit(self.context),
        }
    }

    fn layout(&mut self, table: &Table, depth: usize, columns: usize) -> Result<Layout> {
        let count = sections(table).map(<[Row]>::len).sum::<usize>();
        if columns.max(1).saturating_mul(count.max(1)) > self.context.limits.max_table_cells {
            return Err(crate::BoxError::from(Error::Parse(
                weavon_core::shared::text_from(
                    "The reStructuredText document exceeds the table cell limit.",
                ),
            )));
        }
        self.full_output_budget()
            .take_lines(count - table.head.rows.len(), 0)?;
        let depth = depth + EXTRA_TABLE_LEVELS;
        let mut cells_page = Page::recorder();
        let mut rows = Vec::with_capacity(count);
        for section in sections(table) {
            let mut above = vec![Above::default(); columns];
            for (index, source) in section.iter().enumerate() {
                self.context.check_deadline()?;
                let mut row = Vec::new();
                let mut cells = source.cells.iter();
                let mut start = 0;
                while let Some(&Above { bottom, end }) = above.get(start) {
                    let (mut end, mut kind) = (end, Kind::Continued);
                    let mut part = Part::default();
                    if bottom <= index {
                        (end, kind) = (start + 1, Kind::Missing);
                        if let Some(cell) = cells.next() {
                            kind = Kind::Cell;
                            let free = above.iter().skip(start);
                            let free = free.take(cell.col_span.max(1) as usize);
                            end = start + free.take_while(|above| above.bottom <= index).count();
                            let bottom = index.saturating_add(cell.row_span.max(1) as usize);
                            let covered = above.iter_mut().take(end).skip(start);
                            covered.for_each(|above| *above = Above { bottom, end });
                            part = cells_page.record(|out| {
                                if self.options.list_tables {
                                    self.item(out, ["-", " "], &cell.content, depth)
                                } else {
                                    self.blocks(out, &cell.content, depth)
                                }
                            })?;
                        }
                    }
                    row.push(Slot {
                        part,
                        start,
                        end,
                        kind,
                    });
                    start = end;
                }
                rows.push(row);
            }
        }
        let mut fractions: Vec<_> = table.col_specs.iter().map(fraction).collect();
        fractions.resize(columns, 0.0);
        Ok(Layout {
            rows,
            fractions,
            head: table.head.rows.len(),
            foot: table.foot.rows.len(),
            empty_head: table
                .head
                .rows
                .iter()
                .all(|row| is_empty_row(row, usize::MAX)),
        })
    }
}

fn sections(table: &Table) -> impl Iterator<Item = &[Row]> + Clone {
    let bodies = table.bodies.iter();
    let bodies = bodies.flat_map(|body| [body.head.as_slice(), body.body.as_slice()]);
    let head = std::iter::once(table.head.rows.as_slice());
    let sections = head.chain(bodies).chain([table.foot.rows.as_slice()]);
    sections.filter(|rows| !rows.is_empty())
}

fn is_empty_row(row: &Row, columns: usize) -> bool {
    let mut start = 0_usize;
    let mut cells = row.cells.iter().take_while(|cell| {
        let shown = start < columns;
        start = start.saturating_add(cell.col_span.max(1) as usize);
        shown
    });
    cells.all(|cell| cell.content.is_empty())
}

fn fraction(column: &ColSpec) -> f64 {
    match column.width {
        ColWidth::ColWidth(width) if width.is_finite() && width > 0.0 => {
            width.min(MAX_WIDTH_IN_LINES)
        }
        _ => 0.0,
    }
}

impl Layout {
    fn cells(&self) -> impl Iterator<Item = &Slot> {
        let cells = self.rows.iter().flatten();
        cells.filter(|cell| cell.kind == Kind::Cell)
    }

    fn truncate(&mut self, columns: usize) {
        self.fractions.truncate(columns);
        for row in &mut self.rows {
            row.retain(|cell| cell.start < columns);
            if let Some(cell) = row.last_mut() {
                cell.end = cell.end.min(columns);
            }
        }
    }

    fn list(self) -> Doc {
        vcat(self.rows.into_iter().map(|row| {
            let mut cells = Vec::new();
            for cell in row {
                let empty = cell.end - cell.start - usize::from(cell.kind == Kind::Cell);
                cells.push(tape_to_doc(&cell.part.tape));
                cells.extend((0..empty).map(|_| literal("- ") + cr()));
            }
            hang(2, literal("* "), chomp(vcat(cells))) + cr()
        }))
    }

    fn simple(&mut self, columns: usize, mut budget: OutputBudget) -> Result<Option<String>> {
        let empty = if self.empty_head { self.head } else { 0 };
        let mut widths = vec![0; self.fractions.len()];
        for cell in self.cells() {
            let width = widths.at_mut(cell.start);
            *width = (*width).max(cell.part.width);
        }
        // The first cell of a simple table and of its body cannot be empty.
        let blank = [empty, self.head].map(|index| {
            let first = self.rows.get(index).and_then(|row| row.first());
            let blank =
                first.is_some_and(|cell| cell.kind == Kind::Cell && cell.part.tape.is_empty());
            blank.then_some(index)
        });
        let blank = blank.into_iter().flatten().collect::<Vec<_>>();
        if !blank.is_empty() {
            let width = widths.at_mut(0);
            *width = (*width).max(2);
        }
        let shown = self.rows.iter().skip(empty).flatten();
        let shown = shown.filter(|cell| cell.kind == Kind::Cell);
        let filled = shown.map(|cell| cell.end).max().unwrap_or(0);
        if widths.iter().sum::<usize>() + filled > columns + 1 {
            return Ok(None);
        }
        for index in blank {
            let first = self.rows.get_mut(index).and_then(|row| row.first_mut());
            if let Some(cell) = first {
                let mut tape = Tape::default();
                tape.text("\\ ");
                (cell.part.tape, cell.part.width) = (tape, 2);
            }
        }
        self.rows.drain(..empty);
        self.head -= empty;
        let mut out = String::new();
        let columns = || (0..widths.len()).map(|start| (start, start + 1));
        push_simple_rule(&mut out, "=", &widths, &mut columns());
        for (index, row) in self.rows.iter().enumerate() {
            let cells = row.iter().filter(|cell| cell.kind == Kind::Cell);
            simple_row(&mut out, cells.clone(), &widths, &mut budget)?;
            if cells.clone().any(|cell| cell.end > cell.start + 1) {
                let mut spans = cells.map(|cell| (cell.start, cell.end));
                push_simple_rule(&mut out, "-", &widths, &mut spans);
            }
            if index + 1 == self.head {
                push_simple_rule(&mut out, "=", &widths, &mut columns());
            }
        }
        push_simple_rule(&mut out, "=", &widths, &mut columns());
        Ok(Some(out))
    }

    fn grid_widths(&self, columns: usize, unwrapped: bool) -> Vec<usize> {
        let part = |fractions: &[f64]| {
            let width = (fractions.iter().sum::<f64>() * columns as f64).floor() as usize;
            width.min(100_000).saturating_sub(3)
        };
        let mut fixed = vec![0; self.fractions.len()];
        let mut natural = vec![1; fixed.len()];
        let mut least = vec![0; fixed.len()];
        let widen = |widths: &mut Vec<usize>, cell: &Slot, width: usize| {
            let span = cell.end - cell.start;
            for column in widths.at_mut(cell.start..cell.end) {
                *column = (*column).max(width / span + width % span);
            }
        };
        let cells = self.rows.iter().flatten();
        for cell in cells.filter(|cell| cell.kind != Kind::Continued) {
            let given = part(self.fractions.at(cell.start..cell.end));
            let whole = cell.part.width;
            let word = if unwrapped {
                whole.max(1)
            } else {
                cell.part.word
            };
            widen(&mut least, cell, word);
            if given > 0 {
                widen(&mut fixed, cell, given);
            } else {
                widen(&mut natural, cell, whole);
            }
        }
        for (width, word) in fixed.iter_mut().zip(&least) {
            if *width > 0 {
                *width = (*width).max(*word);
            }
        }
        share_width(&mut fixed, &natural, columns);
        fixed.iter().zip(least).map(|(a, b)| (*a).max(b)).collect()
    }

    fn grid(&self, widths: &[usize], mut budget: OutputBudget) -> Result<String> {
        let count = self.rows.len();
        if widths.is_empty() || count == 0 {
            budget.take_lines(count, "|  |".len())?;
            return Ok(vec!["|  |"; count].join("\n"));
        }
        let line = widths.iter().sum::<usize>() + 3 * widths.len() + 1;
        budget.take_lines(2 * count + 1, line)?;
        let mut out = String::new();
        for (index, row) in self.rows.iter().enumerate() {
            self.push_grid_rule(index, widths, &mut out);
            out.push('\n');
            let mut cells = Vec::with_capacity(row.len());
            for cell in row {
                let width = widths.at(cell.start..cell.end).iter().sum::<usize>()
                    + 3 * (cell.end - cell.start - 1);
                cells.push((
                    width,
                    budget.render(&cell.part.tape, Some(width), line + 1)?,
                ));
            }
            let (height, mut cells) = lines_of_cells(&cells);
            budget.take_lines(height.max(1) - 1, line)?;
            for _ in 0..height {
                budget.context.check_deadline()?;
                out.push('|');
                for (width, lines) in &mut cells {
                    out.push(' ');
                    push_padded(&mut out, lines.next().unwrap_or_default(), *width + 1);
                    out.push('|');
                }
                out.push('\n');
            }
        }
        self.push_grid_rule(count, widths, &mut out);
        Ok(out)
    }

    fn push_grid_rule(&self, index: usize, widths: &[usize], out: &mut String) {
        let count = self.rows.len();
        let strong = self.head > 0 && index == self.head
            || self.foot > 0 && (index == count - self.foot || index == count);
        let mark = if strong { "=" } else { "-" };
        // The first line of the body shows the columns of all rows.
        let near = if index == self.head {
            0..count
        } else {
            index.saturating_sub(1)..(index + 1).min(count)
        };
        let mut edges = vec![false; widths.len()];
        for cell in self.rows.get(near).into_iter().flatten().flatten() {
            *edges.at_mut(cell.start) = true;
        }
        let mut ends = vec![0; widths.len()];
        for cell in self.rows.get(index).into_iter().flatten() {
            if cell.kind == Kind::Continued {
                *ends.at_mut(cell.start) = cell.end;
            }
        }
        let mut open = true;
        let mut start = 0;
        while start < widths.len() {
            let end = ends.copy_at(start);
            let whole = end > 0;
            let end = end.max(start + 1);
            out.push_str(match (open && whole, edges.copy_at(start)) {
                (true, _) => "|",
                (false, true) => "+",
                (false, false) => mark,
            });
            open = whole;
            let width = widths.at(start..end).iter().sum::<usize>() + 3 * (end - start) - 1;
            out.push_str(&if open { " " } else { mark }.repeat(width));
            start = end;
        }
        out.push(if open { '|' } else { '+' });
    }
}

fn share_width(widths: &mut [usize], natural: &[usize], columns: usize) {
    let used = widths.iter().sum::<usize>() + 3 * widths.len() + 1;
    let mut left = columns.saturating_sub(used);
    let columns = widths.iter_mut().zip(natural);
    let mut open: Vec<_> = columns.filter(|(width, _)| **width == 0).collect();
    open.sort_cold_by_key(|(_, natural)| **natural);
    let count = open.len();
    let (mut share, mut before) = (0, 0);
    for (position, (width, natural)) in open.into_iter().enumerate() {
        // The columns that are wider than their share all get one share.
        if before <= share {
            share = left / (count - position);
        }
        before = *natural;
        *width = before.min(share);
        left -= *width;
    }
}

/// Adds a line that `write` makes, unless it is empty.
fn push_line(out: &mut String, write: impl FnOnce(&mut String)) -> usize {
    let end = out.len();
    if end > 0 {
        out.push('\n');
    }
    let start = out.len();
    write(out);
    let len = out.len() - start;
    if len == 0 {
        out.truncate(end);
    }
    len
}

fn push_simple_rule(
    out: &mut String,
    mark: &str,
    widths: &[usize],
    spans: &mut dyn Iterator<Item = (usize, usize)>,
) {
    push_line(out, |out| {
        let mut separator = "";
        for (start, end) in spans {
            let Some(columns) = widths.get(start..end) else {
                continue;
            };
            let width = columns.iter().sum::<usize>() + end - start - 1;
            if width > 0 || mark == "-" {
                out.push_str(separator);
                out.extend(std::iter::repeat_n(mark, width));
                separator = " ";
            }
        }
    });
}

fn simple_row<'c>(
    out: &mut String,
    cells: impl Iterator<Item = &'c Slot>,
    widths: &[usize],
    budget: &mut OutputBudget,
) -> Result<()> {
    let mut cells = cells.peekable();
    let mut texts = Vec::new();
    while let Some(cell) = cells.next() {
        let last = cells.peek().is_none();
        let padded = widths.get(cell.start..cell.end - usize::from(last));
        let padded = padded.unwrap_or_default();
        let width = padded.iter().sum::<usize>() + padded.len();
        let least = if last || cell.part.tape.is_empty() {
            0
        } else {
            2
        };
        texts.push((width.max(least), budget.render(&cell.part.tape, None, 0)?));
    }
    let (height, mut texts) = lines_of_cells(&texts);
    for _ in 0..height {
        let len = push_line(out, |out| {
            for (width, lines) in &mut texts {
                push_padded(out, lines.next().unwrap_or_default(), *width);
            }
        });
        budget.take_lines(1, len)?;
    }
    Ok(())
}

fn lines_of_cells(cells: &[(usize, String)]) -> (usize, Vec<(usize, Split<'_, char>)>) {
    let mut height = 0;
    let mut lines = Vec::with_capacity(cells.len());
    for (width, text) in cells {
        let split = text.strip_suffix('\n').unwrap_or(text).split('\n');
        height = height.max(split.clone().count());
        lines.push((*width, split));
    }
    (height, lines)
}

fn push_padded(out: &mut String, text: &str, width: usize) {
    out.push_str(text);
    let fill = width.saturating_sub(real_length(text));
    out.extend(std::iter::repeat_n(" ", fill));
}

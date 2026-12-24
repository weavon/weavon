use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Alignment, Block, Cell, ColWidth, Row, Table};
use weavon_core::LogMessage;
use weavon_layout::{Sink, Tape, chomp, doc_to_tape, tape_to_doc};

use super::Renderer;
use super::blocks::{Captioned, Place, Vcat};

impl Renderer<'_> {
    pub(super) fn table_into(
        &mut self,
        table: &Table,
        list: super::blocks::ListDepth,
        level: usize,
        out: &mut Sink,
    ) {
        if level > 1 {
            return;
        }
        if level == 1
            && table
                .head
                .rows
                .iter()
                .chain(
                    table
                        .bodies
                        .iter()
                        .flat_map(|body| body.head.iter().chain(&body.body)),
                )
                .chain(&table.foot.rows)
                .flat_map(|row| &row.cells)
                .any(|cell| {
                    is_complex(cell)
                        && (!self.options.native_features || cell.content.iter().any(is_table))
                })
        {
            self.messages
                .push(LogMessage::BlockNotRendered(show_table(table)));
        }
        let width: f64 = table
            .col_specs
            .iter()
            .filter_map(|column| match column.width {
                ColWidth::ColWidth(width) => Some(width),
                _ => None,
            })
            .sum();
        let mut percentages: Vec<_> = table
            .col_specs
            .iter()
            .map(|column| match column.width {
                ColWidth::ColWidth(col) if width > 0.0 => {
                    Some((100.0 * col / width).floor() as i64)
                }
                _ => None,
            })
            .collect();
        let remaining = 100_i64.saturating_sub(
            percentages
                .iter()
                .flatten()
                .copied()
                .fold(0_i64, i64::saturating_add),
        );
        if let Some(first) = percentages.iter_mut().flatten().next() {
            *first = first.saturating_add(remaining);
        }
        let mut columns = String::new();
        for (index, (column, percent)) in table.col_specs.iter().zip(percentages).enumerate() {
            if index > 0 {
                columns.push(',');
            }
            columns.push_str(alignment(column.align));
            if let Some(percent) = percent {
                columns.push_str(&weavon_data::i64_str(percent));
                columns.push('%');
            }
        }
        let mut attributes = String::from("[");
        let width_percent = (width * 100.0).floor() as i64;
        if width_percent > 0 {
            attributes.push_str("width=\"");
            attributes.push_str(&weavon_data::i64_str(width_percent));
            attributes.push_str("%\",");
        }
        weavon_data::push3(&mut attributes, "cols=\"", &columns, "\",");
        let header = !table.head.rows.is_empty();
        let footer = !table.foot.rows.is_empty();
        if header || footer {
            let options = match (header, footer) {
                (true, true) => "header,footer",
                (true, false) => "header",
                _ => "footer",
            };
            weavon_data::push3(&mut attributes, "options=\"", options, "\",");
        }
        attributes.push(']');
        let fence = if level == 0 { "|===" } else { "!===" };
        let mut v = Vcat(false);
        let s = v.begin(out);
        self.caption_into(&table.caption, level, Captioned::Table, out);
        v.end(out, s);
        let s = v.begin(out);
        out.text(&attributes);
        v.end(out, s);
        let s = v.begin(out);
        out.text(fence);
        v.end(out, s);

        let mut head_rows = self.table_rows(
            table,
            &table.head.rows.iter().collect::<Vec<_>>(),
            list,
            level,
            Section::Head,
            out,
        );
        let head_row = if head_rows.is_empty() {
            None
        } else {
            Some(head_rows.remove_at(0))
        };
        let mut body_rows = head_rows;
        for body in &table.bodies {
            let rows = body.head.iter().chain(&body.body).collect::<Vec<_>>();
            body_rows.extend(self.table_rows(table, &rows, list, level, Section::Body, out));
        }
        let mut foot_rows = self.table_rows(
            table,
            &table.foot.rows.iter().collect::<Vec<_>>(),
            list,
            level,
            Section::Foot,
            out,
        );
        let foot_row = foot_rows.pop();
        body_rows.extend(foot_rows);
        let is_wide = self.width().is_some_and(|columns| {
            head_row
                .iter()
                .chain(&body_rows)
                .chain(&foot_row)
                .any(|row| tape_to_doc(row).offset() > columns)
        });
        if let Some(row) = head_row {
            let s = v.begin(out);
            out.append(&row);
            v.end(out, s);
            out.recycle(row);
        }
        if !body_rows.is_empty() {
            let s = v.begin(out);
            let mut any_body = false;
            for row in body_rows {
                if !row.is_empty() {
                    if any_body {
                        if is_wide {
                            out.blankline();
                        } else {
                            out.cr();
                        }
                    }
                    out.append(&row);
                    any_body = true;
                }
                out.recycle(row);
            }
            v.end(out, s);
        }
        if let Some(row) = foot_row {
            let s = v.begin(out);
            out.append(&row);
            v.end(out, s);
            out.recycle(row);
        }
        let s = v.begin(out);
        out.text(fence);
        v.end(out, s);
    }

    fn table_rows(
        &mut self,
        table: &Table,
        rows: &[&Row],
        list: super::blocks::ListDepth,
        level: usize,
        section: Section,
        out: &mut Sink,
    ) -> Vec<Tape> {
        let marker = if level == 0 { '|' } else { '!' };
        let rows = visible_rows(rows, table.col_specs.len(), section);
        rows.iter()
            .map(|row| self.row(row, list, level, marker, out))
            .collect()
    }

    fn row(
        &mut self,
        cells: &[Placement<'_>],
        list: super::blocks::ListDepth,
        level: usize,
        marker: char,
        out: &mut Sink,
    ) -> Tape {
        out.begin();
        for (index, cell) in cells.iter().enumerate() {
            if index > 0 {
                out.space();
            }
            let rows = cell.rows;
            let cols = cell.cols;
            let (align, complex, content) = if let Some(cell) = cell.content {
                let dropped = level > 0
                    && is_complex(cell)
                    && (!self.options.native_features || cell.content.iter().all(is_table));
                let complex = is_complex(cell) && !dropped;
                out.begin();
                match cell.content.as_slice() {
                    [Block::Plain(inlines) | Block::Para(inlines)] => {
                        self.paragraph_block_into(inlines, Place::Inline, list, level + 1, out);
                    }
                    _ if dropped => {}
                    blocks => self.blocks_into(blocks, list, level + 1, out),
                }
                let raw = out.end();
                let chomped = if raw.is_empty() {
                    raw
                } else {
                    let doc = chomp(tape_to_doc(&raw));
                    out.recycle(raw);
                    doc_to_tape(&doc).unwrap_or_default()
                };
                (cell.align, complex, chomped)
            } else {
                (Alignment::AlignDefault, false, Tape::default())
            };
            let mut prefix = String::new();
            if cols > 1 {
                prefix.push_str(&weavon_data::usize_str(cols));
            }
            if rows > 1 {
                prefix.push('.');
                prefix.push_str(&weavon_data::usize_str(rows));
            }
            if cols > 1 || rows > 1 {
                prefix.push('+');
            }
            prefix.push_str(alignment(align));
            if complex {
                prefix.push('a');
            }
            prefix.push(marker);
            let skipped = content.is_empty() && cell.content.is_some_and(is_skipped);
            out.text(&prefix);
            if complex && !skipped {
                out.cr();
                out.append(&content);
                out.blankline();
            } else {
                out.append(&content);
            }
            out.recycle(content);
        }
        out.end()
    }
}

fn is_complex(cell: &Cell) -> bool {
    !matches!(
        cell.content.as_slice(),
        [] | [Block::Plain(_) | Block::Para(_)]
    )
}

/// In a cell with blocks, Pandoc ends the line after an empty list or paragraph,
/// but not after a raw block or a figure.
fn is_skipped(cell: &Cell) -> bool {
    cell.content
        .iter()
        .all(|block| matches!(block, Block::RawBlock(_) | Block::Figure(_)))
}

const fn is_table(block: &Block) -> bool {
    matches!(block, Block::Table(_))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Head,
    Body,
    Foot,
}

struct Placement<'a> {
    content: Option<&'a Cell>,
    cols: usize,
    rows: usize,
}

// First place the original cells. Then shorten row spans when rows disappear
// and split spans that cross the single-row header or footer boundary.
fn visible_rows<'a>(rows: &[&'a Row], width: usize, section: Section) -> Vec<Vec<Placement<'a>>> {
    let mut occupied = vec![0_usize; width];
    let mut placed = Vec::new();
    let mut count = vec![0_usize; rows.len() + 1];
    for (index, row) in rows.iter().enumerate() {
        let mut cells = Vec::new();
        let mut cols = 0;
        for cell in &row.cells {
            while occupied.get(cols).is_some_and(|until| *until > index) {
                cols += 1;
            }
            let end = index
                .saturating_add(cell.row_span.max(1) as usize)
                .min(rows.len());
            let span = cell.col_span.max(1) as usize;
            for until in occupied.iter_mut().skip(cols).take(span) {
                *until = end;
            }
            cells.push((cols, cell, end));
            cols = cols.saturating_add(span);
        }
        let visible = !cells.is_empty() || occupied.iter().all(|until| *until <= index);
        *count.at_mut(index + 1) = count.copy_at(index) + usize::from(visible);
        if visible {
            placed.push((index, cells));
        }
    }
    let total = placed.len();
    let last = total.saturating_sub(1);
    let mut output = Vec::with_capacity(total);
    let mut spans = vec![0_usize; width];
    let mut pending: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); total];
    for (row, (original, cells)) in placed.into_iter().enumerate() {
        let mut result = Vec::new();
        let mut col = 0;
        let conts = std::mem::take(pending.at_mut(row));
        if cells.is_empty() {
            for _ in 0..width {
                result.push(Placement {
                    content: None,
                    rows: 1,
                    cols: 1,
                });
            }
        } else {
            for (start, cell, clamped_end) in cells {
                fill_gaps(&mut result, &mut spans, &conts, &mut col, start, row);
                let cols = cell.col_span.max(1) as usize;
                let raw_rows = cell.row_span.max(1) as usize;
                let dropped = (clamped_end - original)
                    - (count.copy_at(clamped_end) - count.copy_at(original));
                let adjusted = raw_rows.saturating_sub(dropped).max(1);
                let (emitted_rows, active_until) =
                    if section == Section::Head && row == 0 && total > 1 && adjusted > 1 {
                        pending.at_mut(1).push((start, cols, adjusted - 1));
                        (1, 1)
                    } else if section == Section::Foot
                        && row < last
                        && total > 1
                        && row.saturating_add(adjusted) > last
                    {
                        pending.at_mut(last).push((start, cols, 1));
                        (adjusted.saturating_sub(1).max(1), last)
                    } else {
                        (adjusted, row.saturating_add(adjusted))
                    };
                result.push(Placement {
                    content: Some(cell),
                    cols,
                    rows: emitted_rows,
                });
                for until in spans.iter_mut().skip(start).take(cols) {
                    *until = active_until;
                }
                col = start.saturating_add(cols);
            }
            while let Some(&(_, cont_cols, cont_rows)) =
                conts.iter().find(|&&(start, _, _)| start == col)
            {
                if spans.get(col).is_some_and(|&until| until > row) {
                    break;
                }
                result.push(Placement {
                    content: None,
                    rows: cont_rows,
                    cols: cont_cols,
                });
                let until = row.saturating_add(cont_rows);
                for slot in spans.iter_mut().skip(col).take(cont_cols) {
                    *slot = until;
                }
                col = col.saturating_add(cont_cols);
            }
        }
        output.push(result);
    }
    output
}

fn fill_gaps(
    output: &mut Vec<Placement<'_>>,
    spans: &mut [usize],
    conts: &[(usize, usize, usize)],
    col: &mut usize,
    end: usize,
    row: usize,
) {
    while *col < end && *col < spans.len() {
        if spans[*col] > row {
            *col += 1;
            continue;
        }
        if let Some(&(_, cont_cols, cont_rows)) = conts.iter().find(|&&(start, _, _)| start == *col)
        {
            let cols = cont_cols.min(end - *col).max(1);
            output.push(Placement {
                content: None,
                rows: cont_rows,
                cols,
            });
            let until = row.saturating_add(cont_rows);
            for slot in spans.iter_mut().skip(*col).take(cols) {
                *slot = until;
            }
            *col += cols;
        } else {
            output.push(Placement {
                content: None,
                rows: 1,
                cols: 1,
            });
            *col += 1;
        }
    }
}

fn alignment(value: Alignment) -> &'static str {
    match value {
        Alignment::AlignLeft => "<",
        Alignment::AlignCenter => "^",
        Alignment::AlignRight => ">",
        Alignment::AlignDefault => "",
    }
}

/// Shows the table as the Haskell function `show` does, as Pandoc reports
/// it. [`write`](super::write) checks the nesting depth first.
fn show_table(table: &Table) -> weavon_ast::Text {
    weavon_native::show_block(&Block::Table(Box::new(table.clone())), usize::MAX)
}

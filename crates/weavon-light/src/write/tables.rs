use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Alignment, Block, Cell, ColWidth, Row, Table};
use weavon_layout as layout;
use weavon_layout::{Sink, Tape, tape_to_doc};

use super::blocks::textile_native_code;
use super::{Gap, State};
use crate::{Format, output_limit};

impl<'a, 'd> State<'a, 'd> {
    pub(super) fn table(&mut self, table: &'d Table, out: &mut Sink) -> Result<()> {
        let columns = table.col_specs.len();
        if columns == 0 {
            return Ok(());
        }
        let mode = match self.format {
            Format::Textile if !native_textile_table(table) => return self.html_table(table, out),
            Format::Textile => TableMode::Textile,
            Format::Haddock => return self.grid_table(table, true, None, out),
            Format::Muse
                if columns < 2
                    || table
                        .col_specs
                        .iter()
                        .any(|col| col.width != ColWidth::ColWidthDefault) =>
            {
                return self.grid_table(table, false, None, out);
            }
            Format::Muse => TableMode::Muse,
            Format::T2t => TableMode::T2t,
            Format::Vimdoc => TableMode::Vimdoc,
            Format::Opml => return Ok(()),
        };
        let rows = table
            .head
            .rows
            .iter()
            .map(|row| (row, true))
            .chain(table.bodies.iter().flat_map(|body| {
                body.head
                    .iter()
                    .map(|row| (row, true))
                    .chain(body.body.iter().map(|row| (row, false)))
            }))
            .chain(table.foot.rows.iter().map(|row| (row, false)));
        let mut cells = Vec::new();
        let mut muse_tapes: Option<Vec<(*const Cell, Tape)>> =
            (mode == TableMode::Muse).then(Vec::new);
        let mut headers = Vec::new();
        let mut generated = 0usize;
        let mut remaining = self.budget;
        for (row, header) in rows {
            generated = generated.saturating_add(columns.saturating_sub(row.cells.len()));
            if generated > self.context.limits.max_table_cells {
                return Err(crate::BoxError::from(output_limit()));
            }
            let mut rendered = Vec::new();
            for cell in row.cells.iter().take(columns) {
                let mut content = if let Some(tapes) = &mut muse_tapes {
                    out.begin();
                    self.blocks(&cell.content, out)?;
                    let tape = out.end();
                    let content = self.render_tape(&tape, remaining)?;
                    tapes.push((std::ptr::from_ref(cell), tape));
                    content
                } else {
                    self.rendered(remaining, &mut |state, out| {
                        state.blocks(&cell.content, out)
                    })?
                };
                remaining -= content.len();
                if mode == TableMode::T2t {
                    if matches!(cell.content.as_slice(), [Block::Plain(_)])
                        && let Some(stripped) = content.strip_suffix("\\\\\n")
                    {
                        content = stripped.to_owned();
                    }
                    content = content.replace('\n', " ");
                }
                rendered.push(content);
            }
            headers.push(header);
            cells.push(rendered);
        }
        let caption = self.rendered(remaining, &mut |state, out| {
            state.blocks(&table.caption.long, out)
        })?;
        if let Some(tapes) = muse_tapes
            && cells.iter().flatten().any(|s| s.contains('\n'))
        {
            return self.grid_table(table, false, Some(tapes), out);
        }
        let mut widths = vec![0usize; columns];
        for row in &mut cells {
            for (width, content) in widths.iter_mut().zip(row.iter()) {
                *width = (*width).max(display_width(content));
            }
            row.resize_with(columns, String::new);
        }
        let aligns = table
            .col_specs
            .iter()
            .map(|spec| spec.align)
            .collect::<Vec<_>>();
        let result = match mode {
            TableMode::Textile => {
                let mut out = String::new();
                for (index, (row, header)) in cells.iter().zip(&headers).enumerate() {
                    if index > 0 {
                        out.push('\n');
                    }
                    out.push('|');
                    for (i, field) in row.iter().enumerate() {
                        let prefix = if *header {
                            "_. "
                        } else {
                            match aligns.copy_at(i) {
                                Alignment::AlignLeft => "<. ",
                                Alignment::AlignCenter => "=. ",
                                Alignment::AlignRight => ">. ",
                                Alignment::AlignDefault => "",
                            }
                        };
                        out.push_str(prefix);
                        out.push_str(field.trim_end_matches('\n'));
                        out.push('|');
                    }
                }
                out
            }
            TableMode::T2t => {
                for (width, align) in widths.iter_mut().zip(&aligns) {
                    *width += if *align == Alignment::AlignDefault {
                        0
                    } else if *align == Alignment::AlignCenter {
                        4
                    } else {
                        2
                    };
                }
                self.check_table_width(&widths, cells.len(), 1)?;
                let mut out = String::new();
                let mut first = true;
                if !caption.is_empty() {
                    out.push_str(&caption);
                    first = false;
                }
                for row in cells {
                    if !first {
                        out.push('\n');
                    }
                    first = false;
                    out.push('|');
                    for (i, s) in row.iter().enumerate() {
                        if i > 0 {
                            out.push('|');
                        }
                        out.push_str(&pad(s, widths.copy_at(i), aligns.copy_at(i)));
                    }
                    out.push('|');
                }
                out
            }
            TableMode::Muse => {
                self.check_table_width(&widths, cells.len(), 4)?;
                let mut out = String::new();
                let mut first = true;
                for (row, header) in cells.iter().zip(&headers) {
                    if !first {
                        out.push('\n');
                    }
                    first = false;
                    out.push(' ');
                    let sep = if *header {
                        " || "
                    } else if headers.first() == Some(&true) {
                        " |  "
                    } else {
                        " | "
                    };
                    for (i, s) in row.iter().enumerate() {
                        if i > 0 {
                            out.push_str(sep);
                        }
                        if i + 1 == columns {
                            out.push_str(s);
                        } else {
                            out.push_str(&pad(s, widths.copy_at(i), Alignment::AlignLeft));
                        }
                    }
                }
                if !caption.is_empty() {
                    if !first {
                        out.push('\n');
                    }
                    weavon_data::push3(&mut out, " |+ ", &caption, " +|");
                }
                out
            }
            TableMode::Vimdoc => self.vim_table(table, &cells, &headers, &caption, widths)?,
        };
        if result.len() > self.budget {
            return Err(crate::BoxError::from(output_limit()));
        }
        out.text(&result);
        Ok(())
    }

    fn grid_table(
        &mut self,
        table: &'d Table,
        haddock: bool,
        mut prepared: Option<Vec<(*const Cell, Tape)>>,
        out: &mut Sink,
    ) -> Result<()> {
        let mut remaining = self.budget;
        let mut result = weavon_markdown_writer::render_grid_table(
            table,
            self.columns,
            haddock,
            self.context.limits.max_table_cells,
            self.budget,
            |cell| {
                if let Some(prepared) = &mut prepared {
                    let key = std::ptr::from_ref(cell);
                    let doc = prepared
                        .iter()
                        .position(|&(k, _)| k == key)
                        .map(|idx| tape_to_doc(&prepared.swap_remove(idx).1))
                        .unwrap_or_default();
                    return Ok(doc);
                }
                out.begin();
                self.blocks(&cell.content, out)?;
                let tape = out.end();
                remaining -= self.render_tape(&tape, remaining)?.len();
                let doc = tape_to_doc(&tape);
                out.recycle(tape);
                Ok(doc)
            },
        )?;
        if haddock {
            let caption = self.rendered(remaining, &mut |state, out| {
                state.blocks(&table.caption.long, out)
            })?;
            if !caption.is_empty() {
                result.push_str("\n\n");
                result.push_str(&caption);
            }
        }
        if result.len() > self.budget {
            return Err(crate::BoxError::from(output_limit()));
        }
        out.text(&result);
        Ok(())
    }

    fn check_table_width(&self, widths: &[usize], rows: usize, separator: usize) -> Result<()> {
        let bytes = widths
            .iter()
            .copied()
            .fold(1usize, usize::saturating_add)
            .saturating_add(widths.len().saturating_mul(separator))
            .saturating_mul(rows);
        if bytes > self.budget {
            return Err(crate::BoxError::from(output_limit()));
        }
        Ok(())
    }

    fn html_table(&mut self, table: &'d Table, out: &mut Sink) -> Result<()> {
        let columns = table.col_specs.len();
        let rows = table.head.rows.len()
            + table
                .bodies
                .iter()
                .map(|body| body.head.len() + body.body.len())
                .sum::<usize>()
            + table.foot.rows.len();
        if rows.saturating_mul(columns) > self.context.limits.max_table_cells {
            return Err(crate::BoxError::from(output_limit()));
        }

        out.text("<table>");
        if !table.caption.long.is_empty() {
            out.cr();
            out.text("<caption>");
            let start = out.mark();
            for block in &table.caption.long {
                let gap = Gap::after(start, false, out);
                let certain = self.writes(block);
                self.below(out, gap, None, certain, &mut |state, out| {
                    state.block(block, out)
                })?;
            }
            out.text("</caption>");
        }
        if table
            .col_specs
            .iter()
            .any(|spec| spec.width != ColWidth::ColWidthDefault)
        {
            for spec in &table.col_specs {
                let percent = match spec.width {
                    ColWidth::ColWidthDefault => 0.0,
                    ColWidth::ColWidth(width) => (width * 100.0).floor(),
                };
                out.cr();
                out.text(&format!("<col width=\"{percent:.0}%\" />"));
            }
        }

        let mut spans = vec![0; columns];
        let mut head = table.head.rows.iter();
        if let Some(row) = head.next()
            && row.cells.iter().any(|cell| !cell.content.is_empty())
        {
            out.cr();
            out.text("<thead>");
            self.textile_table_row(table, row, &mut spans, "th", out)?;
            out.cr();
            out.text("</thead>");
        }
        out.cr();
        out.text("<tbody>");
        for row in head {
            self.textile_table_row(table, row, &mut spans, "td", out)?;
        }
        for body in &table.bodies {
            spans.fill(0);
            for row in body.head.iter().chain(&body.body) {
                self.textile_table_row(table, row, &mut spans, "td", out)?;
            }
        }
        spans.fill(0);
        for row in &table.foot.rows {
            self.textile_table_row(table, row, &mut spans, "td", out)?;
        }
        out.cr();
        out.text("</tbody>");
        out.cr();
        out.text("</table>");
        Ok(())
    }

    fn textile_table_row(
        &mut self,
        table: &Table,
        row: &'d Row,
        spans: &mut [i64],
        tag: &str,
        out: &mut Sink,
    ) -> Result<()> {
        out.cr();
        out.text("<tr>");
        let mut cells = row.cells.iter();
        for (column, spec) in table.col_specs.iter().enumerate() {
            let align = match spec.align {
                Alignment::AlignCenter => "center",
                Alignment::AlignRight => "right",
                _ => "left",
            };
            out.cr();
            out.text_parts(&["<", tag, " align=\"", align, "\">"]);
            if spans.copy_at(column) == 0
                && let Some(cell) = cells.next()
            {
                let width = usize::try_from(cell.col_span.max(1)).unwrap_or(usize::MAX);
                let end = column.saturating_add(width).min(spans.len());
                spans[column..end].fill(cell.row_span.max(1));
                self.blocks(&cell.content, out)?;
                match cell.content.last() {
                    Some(Block::Para(_)) => out.cr(),
                    Some(Block::CodeBlock(b)) if textile_native_code(&b.1) => out.blankline(),
                    _ => {}
                }
            }
            spans[column] = spans[column].saturating_sub(1).max(0);
            out.text_parts(&["</", tag, ">"]);
        }
        out.cr();
        out.text("</tr>");
        Ok(())
    }
}

pub(super) fn wrap_words(text: &str, width: usize) -> String {
    let mut sink = Sink::new(Some(width), usize::MAX);
    for (index, word) in text.split_whitespace().enumerate() {
        if index > 0 {
            sink.space();
        }
        sink.text(word);
    }
    sink.finish().unwrap_or_default()
}

pub(super) fn wrap_cell(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = wrap_words(line, width);
        out.extend(line.split('\n').map(str::to_owned));
    }
    out
}

pub(super) fn display_width(text: &str) -> usize {
    layout::real_length(text)
}

pub(super) fn pad(text: &str, width: usize, align: Alignment) -> String {
    let gap = width.saturating_sub(display_width(text));
    let left = match align {
        Alignment::AlignRight => gap,
        Alignment::AlignCenter => gap / 2,
        _ => 0,
    };
    weavon_data::concat3(&(" ".repeat(left)), text, &(" ".repeat(gap - left)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TableMode {
    Textile,
    Muse,
    T2t,
    Vimdoc,
}

fn native_textile_table(table: &Table) -> bool {
    table.caption.long.is_empty()
        && table.attr.is_empty()
        && table.head.rows.len() <= 1
        && table.foot.rows.is_empty()
        && table.bodies.len() <= 1
        && table
            .col_specs
            .iter()
            .all(|col| col.width == ColWidth::ColWidthDefault)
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
            .all(|row| {
                row.attr.is_empty()
                    && row.cells.iter().all(|cell| {
                        cell.attr.is_empty()
                            && cell.row_span == 1
                            && cell.col_span == 1
                            && matches!(
                                cell.content.as_slice(),
                                [] | [Block::Plain(_)] | [Block::Para(_)]
                            )
                    })
            })
}

pub(super) fn relative_width(fraction: f64, columns: usize) -> usize {
    if !fraction.is_finite() || fraction <= 0.0 {
        return 1;
    }
    ((fraction * columns as f64)
        .floor()
        .clamp(1.0, columns as f64) as usize)
        .saturating_sub(3)
        .max(1)
}

use std::path::Path;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::SliceExt as _;

use crate::CrateResult as Result;
use weavon_ast::source::NodeKind;
use weavon_ast::{Alignment, Block, Cell, ColSpec, ColWidth, Inline, Row, Table, TableBody};

use super::blocks::lines::interrupt;
use super::{
    State, attrs,
    blocks::Sections,
    inlines::{block_cost, monospace},
};
use crate::limit;
use weavon_core::CompatMode;

#[derive(Default)]
struct Column {
    align: Option<Alignment>,
    weight: Option<f64>,
    style: Option<char>,
}

struct ParsedCell {
    mode: Option<char>,
    index: usize,
    cost: Option<u64>,
    has_headings: bool,
}

struct Entry<'a> {
    spec: &'a str,
    value: &'a str,
    row: usize,
    col: usize,
    copies: usize,
}

impl State<'_> {
    #[inline(never)]
    pub(super) fn table(
        &mut self,
        lines: &[&str],
        fence: &str,
        attributes: &attrs::Attributes<'_>,
        path: &Path,
        depth: usize,
    ) -> Result<Block> {
        self.depth(depth)?;
        let cap = self.context.limits.max_table_cells;
        let mut generated = cap;
        let mut columns = column_specs(attributes, &mut generated)?;
        let body = lines.join("\n");
        let (entries, first_columns) = cell_entries(
            lines,
            &body,
            fence,
            attributes,
            columns.is_empty(),
            cap,
            generated,
        )?;
        if columns.is_empty() {
            columns.resize_with(first_columns, Column::default);
        }
        let weights = columns.iter().any(|column| column.weight.is_some());
        let sum: f64 = columns
            .iter()
            .map(|column| column.weight.unwrap_or(1.0))
            .sum();
        let specs = columns
            .iter()
            .map(|column| ColSpec {
                align: column.align.unwrap_or(Alignment::AlignDefault),
                width: if weights && sum > 0.0 {
                    ColWidth::ColWidth(column.weight.unwrap_or(1.0) / sum)
                } else {
                    ColWidth::ColWidthDefault
                },
            })
            .collect();
        // The copies of a cell have no text of their own.
        let copied = entries.iter().any(|entry| entry.copies > 1);
        let trace = self.trace.take_if(|_| copied);
        self.join(&body, lines);
        let rows = self.place_cells(entries, &columns, &mut generated, path, depth)?;
        self.unjoin();
        if copied {
            self.trace = trace;
        }
        self.assemble_table(lines, attributes, specs, rows, depth)
    }

    #[inline(never)]
    fn place_cells(
        &mut self,
        entries: Vec<Entry<'_>>,
        columns: &[Column],
        generated: &mut usize,
        path: &Path,
        depth: usize,
    ) -> Result<Vec<Row>> {
        let width = columns.len();
        // Pandoc makes the text of all cells paragraphs when one cell holds
        // a block or a blank line.
        let default = columns.iter().find_map(|column| column.style);
        let loose = entries.iter().any(|entry| {
            let value = entry.value.trim();
            let first = value.lines().next();
            value.contains("\n\n")
                || match column_style(entry.spec).or(default) {
                    Some('l') => first.is_some(),
                    Some('a') => {
                        first.is_some_and(|line| interrupt(line, Some(true), CompatMode::Native))
                    }
                    _ => false,
                }
        });
        let mut rows = Vec::new();
        let mut row = Row::default();
        let mut col = 0;
        let mut occupied = vec![0_usize; width];
        for item in entries {
            while col == width || occupied.copy_at(col) > rows.len() {
                if col == width {
                    if row.cells.is_empty() {
                        charge_cells(generated, width)?;
                    }
                    rows.push(std::mem::take(&mut row));
                    col = 0;
                } else {
                    col += 1;
                }
            }

            charge_cells(generated, item.row.saturating_mul(item.col) - 1)?;
            let count = item.copies.min(width - col);
            let mut parsed: Vec<ParsedCell> = Vec::new();
            let mut styles = Vec::new();
            for copy in 0..count {
                while col < width && occupied.copy_at(col) > rows.len() {
                    col += 1;
                }
                if col == width {
                    break;
                }
                let span = occupied
                    .get(col..)
                    .unwrap_or_default()
                    .iter()
                    .take(item.col)
                    .take_while(|until| **until <= rows.len())
                    .count();
                occupied
                    .get_mut(col..col + span)
                    .unwrap_or_default()
                    .fill(rows.len().saturating_add(item.row));
                let style = column_style(item.spec).or(columns.at(col).style);
                // Each parsing mode reads the input once. Inline styles apply after parsing.
                let mode = style.filter(|style| matches!(style, 'a' | 'l'));
                if copy != 0 {
                    charge_cells(generated, 1)?;
                }
                let mut content =
                    if let Some(parsed) = parsed.iter_mut().find(|parsed| parsed.mode == mode) {
                        let content = &row.cells[parsed.index].content;
                        let cost = parsed.cost.get_or_insert_with(|| block_cost(content));
                        self.charge(*cost)?;
                        let mut copy = content.clone();
                        if parsed.has_headings {
                            self.copy_cell_headings(&mut copy);
                        }
                        copy
                    } else {
                        let before = self.headings.len();
                        let content = self.table_cell(item.value, style, loose, path, depth)?;
                        if copy != 0 {
                            self.charge(block_cost(&content))?;
                        }
                        if copy + 1 < count {
                            parsed.push(ParsedCell {
                                mode,
                                index: row.cells.len(),
                                cost: None,
                                has_headings: self.headings.len() != before,
                            });
                        }
                        content
                    };
                if let Some(style @ ('m' | 'e' | 's')) = style {
                    if count == 1 {
                        style_cell(&mut content, style);
                    } else {
                        styles.push((row.cells.len(), style));
                    }
                }
                row.cells.push(Cell {
                    align: alignment(item.spec).unwrap_or(Alignment::AlignDefault),
                    row_span: item.row as i64,
                    col_span: span as i64,
                    content,
                    ..Cell::default()
                });
                col += span;
            }
            for (index, style) in styles {
                style_cell(&mut row.cells[index].content, style);
            }
        }
        if !row.cells.is_empty() {
            rows.push(row);
        }
        Ok(rows)
    }

    #[inline(never)]
    fn assemble_table(
        &mut self,
        lines: &[&str],
        attributes: &attrs::Attributes<'_>,
        specs: Vec<ColSpec>,
        mut rows: Vec<Row>,
        depth: usize,
    ) -> Result<Block> {
        let implicit = lines.first().is_some_and(|first| !first.trim().is_empty())
            && lines.get(1).is_some_and(|second| second.trim().is_empty());
        let header = !attributes.option("noheader")
            && (attributes.option("header") && attributes.options.len() == 1 || implicit);
        let footer = attributes.option("footer") && !attributes.option("header");
        let mut table = Table {
            col_specs: specs,
            ..Table::default()
        };
        table.caption = self.caption(attributes.title, depth)?;
        table.attr = attributes.attr.clone();
        table.attr.attributes.retain(|(key, _)| {
            !weavon_ast::is_name!(key.as_str(), "cols" | "format" | "separator")
        });
        table.attr.attributes.sort_cold();
        if footer
            && !rows.is_empty()
            && let Some(row) = rows.pop()
        {
            table.foot.rows.push(row);
        }
        let mut rows = rows.into_iter();
        if header && let Some(row) = rows.next() {
            table.head.rows.push(row);
        }
        table.bodies.push(TableBody {
            body: rows.collect(),
            ..TableBody::default()
        });
        Ok(Block::Table(Box::new(table)))
    }

    fn copy_cell_headings(&mut self, blocks: &mut Vec<Block>) {
        weavon_ast::walk::walk_blocks_mut(blocks, |block| {
            if let Block::Header(b) = block
                && let Some(index) = b.1.id.strip_prefix('\0').and_then(weavon_data::parse_usize)
                && let Some(heading) = self.headings.get(index).cloned()
            {
                b.1.id = weavon_core::shared::text_owned(weavon_data::prefix_u64(
                    "\0",
                    (self.headings.len()) as u64,
                ));
                self.headings.push(heading);
            }
        });
    }

    #[inline(never)]
    fn table_cell(
        &mut self,
        raw: &str,
        style: Option<char>,
        loose: bool,
        path: &Path,
        depth: usize,
    ) -> Result<Vec<Block>> {
        let value = raw.trim();
        let content = match style {
            Some('a') => self.blocks(
                &value.lines().collect::<Vec<_>>(),
                path,
                depth + 1,
                Sections::Cell { loose },
            )?,
            Some('l') => {
                self.mark(NodeKind::CodeBlock, value);
                vec![Block::code_block(
                    Default::default(),
                    weavon_core::shared::text_from(raw.trim_start()),
                )]
            }
            _ if value.is_empty() => Vec::new(),
            _ => {
                let mut contents = Vec::new();

                for text in value.split("\n\n") {
                    let comment =
                        |line: &str| line.trim_start().starts_with("//") && line.trim() != "//";
                    let trailing_comment = text.lines().last().is_some_and(comment);
                    let lines = text
                        .lines()
                        .filter(|line| {
                            !comment(line) && !(line.starts_with('[') && line.ends_with(']'))
                        })
                        .collect::<Vec<_>>();
                    let text = lines.join("\n");
                    self.join(&text, &lines);
                    let mono = (style == Some('m')).then(|| self.start_mono());
                    let mut inline = self.inlines(&text, depth + 1)?;
                    if let Some(mono) = mono {
                        self.end_mono(mono, None);
                    }
                    if !inline.is_empty() {
                        let kind = if loose {
                            NodeKind::Para
                        } else {
                            NodeKind::Plain
                        };
                        self.mark(kind, &text);
                        match style {
                            Some('e') => self.mark_nested(NodeKind::Emph, &text),
                            Some('s') => self.mark_nested(NodeKind::Strong, &text),
                            _ => {}
                        }
                    }
                    self.unjoin();
                    if trailing_comment && !inline.is_empty() {
                        inline.push(Inline::SoftBreak);
                    }
                    if inline.is_empty() {
                        continue;
                    }
                    contents.push(if loose {
                        Block::Para(inline)
                    } else {
                        Block::Plain(inline)
                    });
                }
                contents
            }
        };
        Ok(content)
    }
}

fn column_specs(attributes: &attrs::Attributes<'_>, generated: &mut usize) -> Result<Vec<Column>> {
    let mut columns = Vec::new();
    if let Some(specs) = attributes.attr.get("cols") {
        for spec in specs.split(',') {
            let (repeat, spec) = match spec.split_once('*') {
                Some((count, spec)) => (number(count)?, spec),
                None => (1, spec),
            };
            charge_cells(generated, repeat - 1)?;
            for _ in 0..repeat {
                columns.push(Column {
                    align: alignment(spec),
                    weight: weavon_data::parse_f64(
                        spec.trim_matches(|ch: char| !ch.is_ascii_digit() && ch != '.'),
                    ),
                    style: column_style(spec),
                });
            }
        }
    }
    Ok(columns)
}

#[inline(never)]
fn cell_entries<'a>(
    lines: &[&'a str],
    body: &'a str,
    fence: &str,
    attributes: &attrs::Attributes<'_>,
    infer: bool,
    cap: usize,
    generated: usize,
) -> Result<(Vec<Entry<'a>>, usize)> {
    let default_prefix = fence.as_bytes().first().copied().unwrap_or(0) as char;
    let format = attributes
        .attr
        .get("format")
        .unwrap_or(match default_prefix {
            ',' => "csv",
            ':' => "dsv",
            _ => "psv",
        });
    let mut entries = Vec::new();
    let mut first_columns = 0_usize;
    let mut inferred_extra = 0_usize;
    let custom_separator = attributes
        .attr
        .get("separator")
        .and_then(|value| value.chars().next());
    if matches!(format, "csv" | "dsv") {
        let separator = custom_separator.unwrap_or(if format == "csv" { ',' } else { ':' });
        for (index, line) in lines
            .iter()
            .filter(|line| !line.trim().is_empty())
            .enumerate()
        {
            let mut quoted = false;
            let values = line.split(|ch| {
                if format == "csv" && ch == '"' {
                    quoted = !quoted;
                }
                ch == separator && !quoted
            });
            for value in values {
                if index == 0 {
                    first_columns += 1;
                }
                entries.push(Entry {
                    spec: "",
                    value: attrs::unquote(value.trim()),
                    row: 1,
                    col: 1,
                    copies: 1,
                });
            }
        }
    } else {
        let separator = custom_separator.unwrap_or(default_prefix);
        let mut previous: Option<(usize, &str)> = None;
        let mut first_line = None;
        let mut line = 0;
        let mut token = 0;
        let mut escaped = false;
        for (index, ch) in body.char_indices() {
            if ch == separator && !escaped {
                let candidate = body.get(token..index).unwrap_or_default();
                let spec = if valid_spec(candidate) { candidate } else { "" };
                let start = index - spec.len();
                if let Some((start_value, previous_spec)) = previous {
                    entries.push(entry(
                        previous_spec,
                        body.get(start_value..start).unwrap_or_default(),
                        cap,
                    )?);
                }
                previous = Some((index + ch.len_utf8(), spec));
                if infer && *first_line.get_or_insert(line) == line {
                    let cell = entry(spec, "", cap)?;
                    let slots = cell.col.saturating_mul(cell.copies);
                    first_columns = first_columns.saturating_add(slots);
                    inferred_extra = inferred_extra.saturating_add(slots - 1);
                    if inferred_extra > generated {
                        return Err(limit("table cells"));
                    }
                }
                token = index + ch.len_utf8();
            } else if ch.is_ascii_whitespace() {
                token = index + ch.len_utf8();
                if ch == '\n' {
                    line += 1;
                }
            }
            escaped = ch == '\\' && !escaped;
        }
        if let Some((start, spec)) = previous {
            entries.push(entry(spec, body.get(start..).unwrap_or_default(), cap)?);
        }
    }
    Ok((entries, first_columns))
}

fn charge_cells(remaining: &mut usize, count: usize) -> Result<()> {
    *remaining = remaining
        .checked_sub(count)
        .ok_or_else(|| limit("table cells"))?;
    Ok(())
}

fn style_cell(content: &mut [Block], style: char) {
    for block in content {
        if let Block::Plain(inlines) | Block::Para(inlines) = block {
            let body = std::mem::take(inlines);
            *inlines = match style {
                'm' => monospace(body),
                'e' => vec![Inline::Emph(body)],
                _ => vec![Inline::Strong(body)],
            };
        }
    }
}

fn valid_spec(spec: &str) -> bool {
    spec.bytes().all(|ch| {
        matches!(
            ch,
            b'0'..=b'9'
                | b'+'
                | b'*'
                | b'.'
                | b'<'
                | b'>'
                | b'^'
                | b'a'
                | b'd'
                | b'e'
                | b'h'
                | b'l'
                | b'm'
                | b's'
                | b'v'
        )
    })
}

fn number(value: &str) -> Result<usize> {
    if value.is_empty() {
        return Ok(1);
    }
    let number = weavon_data::parse_usize(value).ok_or_else(|| limit("table cells"))?;
    Ok(number.max(1))
}

fn entry<'a>(spec: &'a str, value: &'a str, cap: usize) -> Result<Entry<'a>> {
    let (mut row, mut col, mut copies) = (1, 1, 1);
    if let Some((span, _)) = spec.split_once('+') {
        let (horizontal, vertical) = span.split_once('.').unwrap_or((span, ""));
        col = number(horizontal)?;
        row = number(vertical)?;
        if row.saturating_mul(col) - 1 > cap || row > i64::MAX as usize {
            return Err(limit("table cells"));
        }
    } else if let Some((count, _)) = spec.split_once('*') {
        copies = number(count)?;
    }
    Ok(Entry {
        spec,
        value,
        row,
        col,
        copies,
    })
}

fn column_style(spec: &str) -> Option<char> {
    spec.chars()
        .last()
        .filter(|ch| matches!(ch, 'a' | 'd' | 'e' | 'h' | 'l' | 'm' | 's' | 'v'))
}

fn alignment(spec: &str) -> Option<Alignment> {
    if spec.is_empty() {
        return None;
    }
    let bytes = spec.as_bytes();
    let start = bytes
        .iter()
        .rposition(|&b| b == b'+' || b == b'*')
        .map_or(0, |pos| pos + 1);
    for &b in &bytes[start..] {
        match b {
            b'.' => break,
            b'<' => return Some(Alignment::AlignLeft),
            b'>' => return Some(Alignment::AlignRight),
            b'^' => return Some(Alignment::AlignCenter),
            _ => {}
        }
    }
    None
}

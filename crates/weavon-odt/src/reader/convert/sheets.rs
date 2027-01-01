use std::collections::HashMap;
use std::ops::Range;

use crate::CrateResult as Result;
use weavon_archive::gather::{Gather as _, Put as _, one};
use weavon_archive::xml::XmlElement;
use weavon_ast::{Attr, Block, Cell, ColSpec, Inline, Row, Table, TableBody, TableHead};
use weavon_core::shared::{text_from, words_to_inlines};

use super::inlines::apply_text_props;
use super::{Converter, merge_raw_blocks};
use crate::ns::{DRAW, TABLE, TEXT, is_el};
use crate::ods::{CELLS, COLUMNS, ROWS, cell_text, placed};
use crate::reader::styles::TextProps;

struct UsedArea {
    rows: Range<u32>,
    cols: Range<u32>,
}

impl UsedArea {
    fn include(&mut self, rows: &Range<u32>, cols: &Range<u32>) {
        let join = |old: &Range<u32>, new: &Range<u32>| {
            if old.is_empty() {
                new.clone()
            } else {
                old.start.min(new.start)..old.end.max(new.end)
            }
        };
        self.rows = join(&self.rows, rows);
        self.cols = join(&self.cols, cols);
    }
}

impl Converter<'_, '_> {
    #[inline(never)]
    pub(super) fn convert_spreadsheet(&mut self, spreadsheet: &XmlElement) -> Result<Vec<Block>> {
        let sheets: Vec<(String, &XmlElement)> = (1..)
            .zip(spreadsheet.children_ns(TABLE, "table"))
            .map(|(number, sheet)| (weavon_data::prefix_u64("sheet-", number), sheet))
            .gather();
        for (id, sheet) in &sheets {
            if let Some(name) = sheet.attr(TABLE, "name") {
                self.bookmark_ids
                    .entry(name.to_owned())
                    .or_insert_with(|| id.clone());
            }
        }
        let mut blocks = Vec::new();
        for (id, sheet) in sheets {
            let name = sheet.attr(TABLE, "name").unwrap_or(&id);
            let name = words_to_inlines(name);
            blocks.push(Block::header(2, Attr::new(id, vec![], vec![]), name));
            let mut drawings = Vec::new();
            if let Some(table) = self.convert_sheet(sheet, &mut drawings)? {
                blocks.push(Block::Table(Box::new(table)));
            }
            let shapes = sheet.children_ns(TABLE, "shapes");
            for shape in drawings
                .into_iter()
                .chain(shapes.flat_map(XmlElement::elements))
            {
                self.convert_shape(shape, 1, &mut blocks)?;
            }
        }
        Ok(blocks)
    }

    fn convert_sheet<'e>(
        &mut self,
        sheet: &'e XmlElement,
        drawings: &mut Vec<&'e XmlElement>,
    ) -> Result<Option<Table>> {
        let mut area = UsedArea {
            rows: 0..0,
            cols: 0..0,
        };
        let mut stored = 0usize;
        for (rows, row) in placed(sheet, &ROWS) {
            self.context.check_deadline()?;
            for (cols, cell) in placed(row, &CELLS) {
                drawings.extend(
                    cell.elements()
                        .filter(|e| e.name.ns.as_deref() == Some(DRAW)),
                );
                if is_el(cell, TABLE, "table-cell")
                    && !rows.is_empty()
                    && !cols.is_empty()
                    && (!cell_text(cell).is_empty() || has_frame_in_text(cell))
                {
                    area.include(&rows, &cols);
                    stored += 1;
                }
            }
        }
        if stored == 0 {
            return Ok(None);
        }
        let size = area.rows.len().saturating_mul(area.cols.len());
        self.charge_table_cells(size.saturating_sub(stored))?;

        let columns: Vec<(Range<u32>, &str)> = placed(sheet, &COLUMNS)
            .filter_map(|(cols, column)| Some((cols, default_style(column)?)))
            .gather();
        let mut styles = HashMap::new();
        let mut covered_until = vec![0u32; area.cols.len()];
        let mut out = Vec::with_capacity(area.rows.len());
        for (rows, row) in placed(sheet, &ROWS) {
            self.context.check_deadline()?;
            let rows = clip(&rows, &area.rows);
            if rows.is_empty() {
                continue;
            }
            let mut cells = Vec::new();
            for (cols, cell) in placed(row, &CELLS) {
                let cols = clip(&cols, &area.cols);
                if cols.is_empty() {
                    continue;
                }
                let style = cell
                    .attr(TABLE, "style-name")
                    .or_else(|| default_style(row))
                    .or_else(|| column_style(&columns, cols.start));
                let props = style.map_or_else(TextProps::default, |name| {
                    *styles
                        .entry(name)
                        .or_insert_with(|| self.styles.direct_text_props(name))
                });
                let copies = rows.len().saturating_mul(cols.len());
                let content =
                    self.with_repeat(copies, |conv| conv.convert_sheet_cell(cell, props))?;
                cells.put((cols, content));
            }
            let last_row = rows.end - 1;
            for row in rows {
                let is_last = row == last_row;
                out.push(place_row(
                    row,
                    is_last,
                    &mut cells,
                    &area,
                    &mut covered_until,
                ));
            }
        }
        let mut table = Table {
            col_specs: vec![ColSpec::default(); area.cols.len()].into(),
            bodies: one(TableBody {
                body: out,
                ..TableBody::default()
            }),
            ..Table::default()
        };
        use_first_row_as_header(&mut table);
        Ok(Some(table))
    }

    #[inline(never)]
    fn convert_sheet_cell(&mut self, cell: &XmlElement, props: TextProps) -> Result<Cell> {
        if !is_el(cell, TABLE, "table-cell") {
            return Ok(Cell::default());
        }
        let mut raw = Vec::new();
        for text in cell
            .elements()
            .filter(|element| element.name.ns.as_deref() == Some(TEXT))
        {
            self.convert_block_element(text, 2, &mut raw)?;
        }
        let mut inlines: Vec<Inline> = Vec::new();
        let mut other = Vec::new();
        for block in merge_raw_blocks(raw) {
            match block {
                Block::Para(line) => {
                    if !inlines.is_empty() {
                        inlines.push(Inline::LineBreak);
                    }
                    inlines.extend(line);
                }
                block => other.push(block),
            }
        }
        if inlines.is_empty() && other.is_empty() {
            let value = cell_text(cell);
            self.charge_repeated_bytes(value.len())?;
            inlines = words_to_inlines(&value);
        }
        let mut content = Vec::new();
        if !inlines.is_empty() {
            content.push(Block::Plain(apply_text_props(inlines, props)));
        }
        content.extend(other);
        let mut attr = Attr::default();
        if let Some(formula) = cell.attr(TABLE, "formula") {
            self.charge_repeated_bytes(formula.len())?;
            // A prefix such as `of:` names the syntax of the formula.
            let start = formula.find('=').unwrap_or_default();
            let formula = formula.get(start..).unwrap_or(formula);
            attr.attributes
                .push((text_from("formula"), text_from(formula)));
        }
        Ok(Cell {
            attr,
            row_span: span(cell, "number-rows-spanned"),
            col_span: span(cell, "number-columns-spanned"),
            content,
            ..Cell::default()
        })
    }
}

#[inline(never)]
fn place_row(
    row: u32,
    is_last: bool,
    cells: &mut [(Range<u32>, Cell)],
    area: &UsedArea,
    covered_until: &mut [u32],
) -> Row {
    let mut out = Row::default();
    let mut cells = cells.iter_mut().peekable();
    let mut index = 0;
    while index < covered_until.len() {
        if covered_until[index] > row {
            index += 1;
            continue;
        }
        let col = area.cols.start + index as u32;
        while cells.next_if(|(cols, _)| cols.end <= col).is_some() {}
        let mut cell = match cells.peek_mut() {
            Some((cols, cell)) if cols.contains(&col) => {
                if is_last && col + 1 == cols.end {
                    std::mem::take(cell)
                } else {
                    cell.clone()
                }
            }
            _ => Cell::default(),
        };
        cell.row_span = cell.row_span.clamp(1, i64::from(area.rows.end - row));
        let end_row = row + cell.row_span as u32;
        let wanted = usize::try_from(cell.col_span).unwrap_or(1);
        let mut width = 0;
        for end in covered_until
            .iter_mut()
            .skip(index)
            .take(wanted)
            .take_while(|end| **end <= row)
        {
            *end = end_row;
            width += 1;
        }
        cell.col_span = width as i64;
        index += width;
        out.cells.push(cell);
    }
    out
}

pub(super) fn use_first_row_as_header(table: &mut Table) {
    let Some(body) = table.bodies.first_mut() else {
        return;
    };
    if !table.head.rows.is_empty() || body.body.is_empty() {
        return;
    }
    let mut head = 1;
    let mut row = 0;
    while row < head {
        let spans = body.body.get(row).into_iter().flat_map(|row| &row.cells);
        let reach = spans.map(|cell| cell.row_span).max().unwrap_or(1);
        head = head.max(row + usize::try_from(reach).unwrap_or(1));
        row += 1;
    }
    if head == 1 || head < body.body.len() {
        table.head = TableHead {
            rows: body.body.drain(..head).collect(),
            ..TableHead::default()
        };
    }
}

fn has_frame_in_text(cell: &XmlElement) -> bool {
    let is_text = |element: &&XmlElement| element.name.ns.as_deref() == Some(TEXT);
    let mut open: Vec<&XmlElement> = cell.elements().filter(is_text).gather();
    while let Some(element) = open.pop() {
        if is_el(element, DRAW, "frame") {
            return true;
        }
        open.extend(element.elements());
    }
    false
}

fn clip(places: &Range<u32>, area: &Range<u32>) -> Range<u32> {
    places.start.max(area.start)..places.end.min(area.end)
}

fn span(cell: &XmlElement, name: &str) -> i64 {
    cell.attr(TABLE, name)
        .and_then(|count| weavon_data::parse_u32(count.trim()))
        .map_or(1, |count| i64::from(count.max(1)))
}

fn default_style(element: &XmlElement) -> Option<&str> {
    element.attr(TABLE, "default-cell-style-name")
}

fn column_style<'e>(columns: &[(Range<u32>, &'e str)], col: u32) -> Option<&'e str> {
    let index = columns.partition_point(|(cols, _)| cols.end <= col);
    columns
        .get(index)
        .filter(|(cols, _)| cols.contains(&col))
        .map(|&(_, style)| style)
}

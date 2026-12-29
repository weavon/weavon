use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Alignment, Attr, Block, Cell, ColWidth, Row, Table};

use crate::table::align_name;

use super::{Dialect, Write, blocks_to_inlines, is_order_independent};

struct RowSpanGroup<'a> {
    table: &'a Table,
    free_from_row: Vec<usize>,
    row: usize,
    rows: usize,
    header_rows: usize,
    head_columns: usize,
    level: usize,
}

impl Write<'_> {
    pub(super) fn table(&mut self, table: &Table, level: usize) -> Result<()> {
        if self.fb() {
            return self.fb2_table(table, level);
        }
        let db = self.dialect.docbook();
        let jats = self.dialect.jats();
        let mut attrs = if jats {
            self.table_attributes(&table.attr, |key| {
                weavon_ast::is_name!(
                    key,
                    "border"
                        | "cellpadding"
                        | "cellspacing"
                        | "content-type"
                        | "frame"
                        | "rules"
                        | "specific-use"
                        | "style"
                        | "summary"
                        | "width"
                )
            })
        } else {
            String::new()
        };
        if db && !self.compat {
            if !table.attr.classes.is_empty() {
                self.push_attr(&mut attrs, "class", &table.attr.classes.join(" "));
            }
            for (key, field) in [("role", "role"), ("custom-style", "tabstyle")] {
                if let Some(value) = table.attr.get(key) {
                    self.push_attr(&mut attrs, field, value);
                }
            }
        }
        if !db && !jats {
            return container!(self, "table", &attrs, self.table_parts(table, level));
        }
        let long = &table.caption.long;
        let captioned = if db {
            !blocks_to_inlines(long, self.depth).is_some_and(|text| text.is_empty())
        } else {
            !long.is_empty()
        };
        let (outer, outer_attrs) = match (jats, captioned) {
            (true, _) => ("table-wrap", ""),
            (false, true) => ("table", attrs.as_str()),
            (false, false) => ("informaltable", attrs.as_str()),
        };
        self.open_container(outer, outer_attrs);
        // Pandoc numbers the notes of the caption after the notes of the cells.
        let mut parts = None;
        if captioned {
            if !long.iter().all(
                |block| matches!(block, Block::Plain(text) | Block::Para(text) if is_order_independent(text)),
            ) {
                self.out.begin();
                self.table_parts(table, level)?;
                parts = Some(self.out.end());
            }
            if db {
                self.open("title", "");
                self.caption(long)?;
                self.close("title");
            } else {
                container!(
                    self,
                    "caption",
                    "",
                    self.jats_blocks(long, level, super::jats::is_paragraph)
                )?;
            }
            self.out.cr();
        }
        let inner = if db {
            let columns = weavon_data::usize_str(table.col_specs.len());
            self.open_container("tgroup", &self.attr("cols", &columns));
            "tgroup"
        } else {
            self.open_container("table", &attrs);
            "table"
        };
        if let Some(parts) = parts {
            self.out.append(&parts);
            self.out.recycle(parts);
        } else {
            self.table_parts(table, level)?;
        }
        self.close_container(inner);
        self.close_container(outer);
        Ok(())
    }

    pub(super) fn table_parts(&mut self, table: &Table, level: usize) -> Result<()> {
        let db = self.dialect.docbook();
        let jats = self.dialect.jats();
        // Pandoc writes these tables with one header row and one body, and with
        // the alignment of the columns.
        let simple = self.compat && !jats;
        let cols = table.col_specs.len();
        let has_width = table
            .col_specs
            .iter()
            .any(|col| matches!(col.width, ColWidth::ColWidth(_)));
        if db || jats && has_width {
            if jats {
                self.open_container("colgroup", "");
            }
            for col in &table.col_specs {
                let mut attrs = String::new();
                if let ColWidth::ColWidth(width) = col.width {
                    let width = if db {
                        weavon_ast::join_text!((100.0 * width).trunc(), "*")
                    } else {
                        pct_width(100.0 * width)
                    };
                    self.push_attr(&mut attrs, if db { "colwidth" } else { "width" }, &width);
                }
                if db {
                    self.push_attr(&mut attrs, "align", alignment_or_left(col.align));
                }
                self.empty(if db { "colspec" } else { "col" }, &attrs);
                self.out.cr();
            }
            if jats {
                self.close_container("colgroup");
                self.out.cr();
            }
        }
        let head = &table.head.rows;
        let foot = &table.foot.rows;
        let mut grid = RowSpanGroup::new(table, head.len(), level);
        grid.header_rows = if simple { 1 } else { head.len() };
        if simple {
            if let Some((first, rest)) = head.split_first() {
                if cols > 0 && (!db || has_content(first)) {
                    if db {
                        self.open_container("thead", "");
                    }
                    self.row(&mut grid, first)?;
                    if db {
                        self.close_container("thead");
                    }
                    self.end_line();
                } else {
                    grid.skip(first);
                }
                if db {
                    self.open_container("tbody", "");
                }
                self.rows(&mut grid, rest)?;
            } else if db {
                self.open_container("tbody", "");
            }
            for body in &table.bodies {
                let mut grid = RowSpanGroup::new(table, body.head.len() + body.body.len(), level);
                self.rows(&mut grid, &body.head)?;
                self.rows(&mut grid, &body.body)?;
            }
            self.rows(&mut RowSpanGroup::new(table, foot.len(), level), foot)?;
            if db {
                self.close_container("tbody");
            }
            return Ok(());
        }
        if !head.is_empty() && (!jats || cols > 0 && has_cells(head)) {
            self.row_group("thead", &mut grid, head, &[])?;
        }
        if jats && has_cells(foot) {
            let mut grid = RowSpanGroup::new(table, foot.len(), level);
            self.row_group("tfoot", &mut grid, foot, &[])?;
        }
        for body in &table.bodies {
            let mut grid = RowSpanGroup::new(table, body.head.len() + body.body.len(), level);
            grid.header_rows = body.head.len();
            grid.head_columns = usize::try_from(body.row_head_columns).unwrap_or_default();
            self.row_group("tbody", &mut grid, &body.head, &body.body)?;
        }
        if !jats && !foot.is_empty() {
            let mut grid = RowSpanGroup::new(table, foot.len(), level);
            self.row_group("tfoot", &mut grid, foot, &[])?;
        }
        Ok(())
    }

    /// Pandoc writes these attributes only in JATS.
    pub(super) fn table_attributes(&self, attr: &Attr, known: fn(&str) -> bool) -> String {
        if !self.dialect.jats() {
            return if self.compat {
                String::new()
            } else {
                self.id(&attr.id)
            };
        }
        let mut attrs = self.id(&attr.id);
        for (key, value) in &attr.attributes {
            if known(key) {
                self.push_attr(&mut attrs, key, value);
            }
        }
        attrs
    }

    fn row_group(
        &mut self,
        tag: &str,
        grid: &mut RowSpanGroup<'_>,
        head: &[Row],
        body: &[Row],
    ) -> Result<()> {
        let wrap = self.dialect.docbook() || self.dialect.jats();
        if wrap {
            self.open_container(tag, "");
        }
        self.rows(grid, head)?;
        self.rows(grid, body)?;
        if wrap {
            self.close_container(tag);
            self.out.cr();
        }
        Ok(())
    }

    fn end_line(&mut self) {
        if !self.fb() {
            self.out.cr();
        }
    }

    fn rows(&mut self, grid: &mut RowSpanGroup<'_>, rows: &[Row]) -> Result<()> {
        for row in rows {
            self.row(grid, row)?;
            self.end_line();
        }
        Ok(())
    }

    fn row(&mut self, grid: &mut RowSpanGroup<'_>, row: &Row) -> Result<()> {
        let jats = self.dialect.jats();
        let header = grid.row < grid.header_rows;
        let mut attrs = self.table_attributes(&row.attr, |key| {
            weavon_ast::is_name!(
                key,
                "align" | "char" | "charoff" | "content-type" | "style" | "valign"
            )
        });
        if self.dialect == Dialect::Tei && header {
            attrs.insert_str(0, " role=\"label\"");
        }
        let tag = if self.dialect.docbook() || self.dialect == Dialect::Tei {
            "row"
        } else {
            "tr"
        };
        let columns = &grid.table.col_specs;
        let cols = columns.len();
        if !self.fb() {
            self.open_container(tag, &attrs);
        } else if cols == 0 {
            self.empty(tag, &attrs);
            grid.row += 1;
            return Ok(());
        } else {
            self.open(tag, &attrs);
        }
        let empty = Cell::default();
        let mut cells = row.cells.iter();
        let mut col = 0;
        while col < cols {
            let covered = grid.free_from_row.copy_at(col) > grid.row;
            let (cell, span) = if covered {
                (&empty, 1)
            } else {
                grid.place(col, cells.next().unwrap_or(&empty))
            };
            for offset in 0..span {
                if jats && (offset > 0 || covered) {
                    break;
                }
                // Pandoc writes no line break after the last head cell of a row.
                let joined = jats && !header && grid.head_columns > 0 && col == grid.head_columns;
                if !joined {
                    self.end_line();
                }
                let head = header || !covered && offset == 0 && col < grid.head_columns;
                let cell = if offset == 0 { cell } else { &empty };
                self.cell(cell, columns.at(col + offset).align, head, grid.level)?;
            }
            col += span;
        }
        if self.fb() {
            self.close(tag);
        } else {
            self.close_container(tag);
        }
        grid.row += 1;
        Ok(())
    }

    fn cell(&mut self, cell: &Cell, column: Alignment, head: bool, level: usize) -> Result<()> {
        let db = self.dialect.docbook();
        let jats = self.dialect.jats();
        let fb = self.fb();
        let mut attrs = String::new();
        let align = if cell.align == Alignment::AlignDefault || self.compat && !jats {
            column
        } else {
            cell.align
        };
        if jats && align != Alignment::AlignDefault {
            self.push_attr(&mut attrs, "align", align_name(align));
        } else if fb {
            self.push_attr(&mut attrs, "align", alignment_or_left(align));
        }
        if jats {
            for (key, span) in [("rowspan", cell.row_span), ("colspan", cell.col_span)] {
                if span > 1 {
                    self.push_attr(&mut attrs, key, &weavon_data::i64_str(span));
                }
            }
        }
        attrs.push_str(&self.table_attributes(&cell.attr, |key| {
            weavon_ast::is_name!(
                key,
                "abbr"
                    | "align"
                    | "axis"
                    | "char"
                    | "charoff"
                    | "content-type"
                    | "headers"
                    | "scope"
                    | "style"
                    | "valign"
            )
        }));
        let tag = if db {
            "entry"
        } else if !fb && !jats {
            "cell"
        } else if head {
            "th"
        } else {
            "td"
        };
        if fb {
            return compact!(self, tag, &attrs, self.blocks(&cell.content, level));
        }
        if db {
            self.open_container(tag, &attrs);
        } else {
            self.open(tag, &attrs);
        }
        if !db && !jats {
            self.blocks(&cell.content, level)?;
        } else if let [Block::Plain(lines)] = cell.content.as_slice() {
            self.inlines_with_breaks(lines, true)?;
        } else if jats {
            self.jats_blocks(&cell.content, level, |block| {
                matches!(
                    block,
                    Block::Plain(_)
                        | Block::Para(_)
                        | Block::BulletList(_)
                        | Block::OrderedList(..)
                        | Block::DefinitionList(_)
                        | Block::CodeBlock(_)
                        | Block::RawBlock(_)
                        | Block::HorizontalRule
                )
            })?;
        } else {
            self.blocks(&cell.content, level)?;
        }
        if db {
            self.close_container(tag);
        } else {
            self.close(tag);
        }
        Ok(())
    }
}

impl<'a> RowSpanGroup<'a> {
    fn new(table: &'a Table, rows: usize, level: usize) -> Self {
        Self {
            table,
            free_from_row: vec![0; table.col_specs.len()],
            row: 0,
            rows,
            header_rows: 0,
            head_columns: 0,
            level,
        }
    }

    fn place<'c>(&mut self, col: usize, cell: &'c Cell) -> (&'c Cell, usize) {
        let span = usize::try_from(cell.col_span.max(1))
            .unwrap_or(usize::MAX)
            .min(self.free_from_row.len() - col);
        let height = usize::try_from(cell.row_span.max(1))
            .unwrap_or(usize::MAX)
            .min(self.rows - self.row);
        self.free_from_row
            .get_mut(col..col + span)
            .unwrap_or_default()
            .fill(self.row + height);
        (cell, span)
    }

    fn skip(&mut self, row: &Row) {
        let empty = Cell::default();
        let mut cells = row.cells.iter();
        let mut col = 0;
        while col < self.free_from_row.len() {
            col += self.place(col, cells.next().unwrap_or(&empty)).1;
        }
        self.row += 1;
    }
}

fn has_cells(rows: &[Row]) -> bool {
    rows.iter().any(|row| !row.cells.is_empty())
}

fn has_content(row: &Row) -> bool {
    row.cells.iter().any(|cell| !cell.content.is_empty())
}

fn alignment_or_left(alignment: Alignment) -> &'static str {
    if alignment == Alignment::AlignDefault {
        "left"
    } else {
        align_name(alignment)
    }
}

fn pct_width(value: f64) -> String {
    if !value.is_finite() {
        return weavon_ast::join_text!(value, "%");
    }
    let rounded = value.round_ties_even();
    if rounded.is_sign_negative() && rounded == 0.0 {
        return "-0%".to_owned();
    }
    if rounded.abs() < 1e18 {
        return weavon_data::wrap_i64("", rounded as i64, "%");
    }
    weavon_ast::join_text!(rounded, "%")
}

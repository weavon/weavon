use weavon_ast::SortCold as _;
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Row, Table, TableBody, TableFoot,
    TableHead,
};
use weavon_core::{Error, Result};

use super::parts::PartRels;
use super::{BodyItem, Converter};
use crate::ns::DocxNs;
use crate::xml::ElemRef;

impl<'a, 'b> Converter<'a, 'b> {
    pub(super) fn parse_table(
        &mut self,
        tbl: ElemRef<'_>,
        ns: &DocxNs,
        part_path: &str,
        rels: PartRels<'_>,
    ) -> Result<(Box<Table>, Option<i64>)> {
        // A list in a cell resets deeper lists in the enclosing document.
        // The cell keeps its own item counts.
        let mut list_level = None;
        let tbl_pr = ns.w_child(tbl, "tblPr");
        let native = self.context.compat_mode().is_native();
        let tbl_look_first_row =
            tbl_pr
                .and_then(|p| ns.w_child(p, "tblLook"))
                .is_some_and(|look| {
                    crate::xml::look_first_row(
                        ns.w_attr(look, "firstRow"),
                        ns.w_attr(look, "val"),
                        native,
                    )
                });

        // A grid column width that is not an integer makes all the widths
        // default; a zero width makes only its column default.
        let mut grid_widths: Vec<f64> = Vec::new();
        let mut grid_widths_valid = true;
        if let Some(grid) = ns.w_child(tbl, "tblGrid") {
            let max_cells = self.context.limits.max_table_cells;
            for col in ns.w_children(grid, "gridCol") {
                if grid_widths.len() >= max_cells {
                    return Err(Error::Parse(
                        format!("DOCX table column count exceeded limit of {max_cells}").into(),
                    ));
                }
                let w = ns.w_attr(col, "w").and_then(parse_grid_width);
                grid_widths_valid &= w.is_some();
                grid_widths.push(w.unwrap_or(0.0));
            }
        }

        struct RawCell {
            blocks: Vec<Block>,
            col_span: usize,
            v_merge: VMerge,
            align: Alignment,
        }
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum VMerge {
            None,
            Restart,
            Continue,
        }
        struct RawRow {
            is_header: bool,
            cells: Vec<RawCell>,
        }

        let mut raw_rows: Vec<RawRow> = Vec::new();
        let mut table_explicit_cells = 0usize;

        let tr_elems = collect_table_children(tbl, ns, "tr");
        for tr in tr_elems {
            let tr_pr = ns.w_child(tr, "trPr");
            let explicit_hdr = tr_pr
                .and_then(|p| ns.w_child(p, "tblHeader"))
                .is_some_and(|h| ns.toggle_val(h));
            let grid_before = tr_pr
                .and_then(|p| ns.w_child(p, "gridBefore"))
                .and_then(|g| ns.w_attr(g, "val"))
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let grid_after = tr_pr
                .and_then(|p| ns.w_child(p, "gridAfter"))
                .and_then(|g| ns.w_attr(g, "val"))
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);

            let mut cells = Vec::new();

            if grid_before > 0 {
                self.charge_table_cells(grid_before)?;
                table_explicit_cells = table_explicit_cells.saturating_add(grid_before);
                for _ in 0..grid_before {
                    cells.push(RawCell {
                        blocks: Vec::new(),
                        col_span: 1,
                        v_merge: VMerge::None,
                        align: Alignment::AlignDefault,
                    });
                }
            }

            let tc_elems = collect_table_children(tr, ns, "tc");
            for tc in tc_elems {
                let tc_pr = ns.w_child(tc, "tcPr");
                let col_span = tc_pr
                    .and_then(|p| ns.w_child(p, "gridSpan"))
                    .and_then(|g| ns.w_attr(g, "val"))
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);

                self.charge_table_cells(col_span)?;
                table_explicit_cells = table_explicit_cells.saturating_add(col_span);

                let v_merge = tc_pr
                    .and_then(|p| ns.w_child(p, "vMerge"))
                    .map(|vm| match ns.w_attr(vm, "val") {
                        Some("restart") => VMerge::Restart,
                        _ => VMerge::Continue,
                    })
                    .unwrap_or(VMerge::None);

                let items = self.parse_body_children(tc, ns, part_path, rels)?;
                let cell_list_level = items
                    .iter()
                    .filter_map(|item| match item {
                        BodyItem::Para(para) => {
                            self.para_list_info(para).map(|(_, level, _)| level)
                        }
                        BodyItem::Table(_, level) => *level,
                    })
                    .min();
                list_level = list_level.into_iter().chain(cell_list_level).min();
                let cell_align = infer_cell_alignment(&items);
                let blocks = self.build_blocks(items, false, true)?;

                cells.push(RawCell {
                    blocks,
                    col_span,
                    v_merge,
                    align: cell_align,
                });
            }

            if grid_after > 0 {
                self.charge_table_cells(grid_after)?;
                table_explicit_cells = table_explicit_cells.saturating_add(grid_after);
                for _ in 0..grid_after {
                    cells.push(RawCell {
                        blocks: Vec::new(),
                        col_span: 1,
                        v_merge: VMerge::None,
                        align: Alignment::AlignDefault,
                    });
                }
            }

            raw_rows.push(RawRow {
                is_header: explicit_hdr,
                cells,
            });
        }

        if tbl_look_first_row && let Some(first) = raw_rows.first_mut() {
            first.is_header = true;
        }
        // Pandoc puts in the head the rows before the first header row, then
        // each header row. The body keeps the other rows, in order.
        let first_header = raw_rows.iter().position(|r| r.is_header).unwrap_or(0);
        for row in &mut raw_rows[..first_header] {
            row.is_header = true;
        }
        // A row that continues a vertical merge stays with the header row
        // before it in the document.
        let mut previous_is_header = false;
        for row in &mut raw_rows {
            row.is_header |=
                previous_is_header && row.cells.iter().any(|c| c.v_merge == VMerge::Continue);
            previous_is_header = row.is_header;
        }
        raw_rows.sort_cold_by_key(|row| !row.is_header);
        let num_rows = raw_rows.len();
        let header_count = raw_rows.iter().take_while(|r| r.is_header).count();

        // Pandoc gives the table the columns of the first body row (else of
        // the first row), at most as many as the grid has. It pads or cuts
        // each row to that width.
        let row_width = raw_rows
            .get(header_count)
            .or_else(|| raw_rows.first())
            .map_or(0, |row| {
                row.cells
                    .iter()
                    .fold(0usize, |width, cell| width.saturating_add(cell.col_span))
            });
        let max_cols = if grid_widths.is_empty() {
            row_width
        } else {
            row_width.min(grid_widths.len())
        };
        let grid_slots = num_rows.saturating_mul(max_cols);
        let implicit_grid_cells = grid_slots.saturating_sub(table_explicit_cells);
        if implicit_grid_cells > 0 {
            self.charge_table_cells(implicit_grid_cells)?;
        }
        for row in &mut raw_rows {
            let mut width = 0usize;
            row.cells.retain_mut(|cell| {
                let room = max_cols.saturating_sub(width);
                cell.col_span = cell.col_span.min(room);
                width += cell.col_span;
                room > 0
            });
            for _ in width..max_cols {
                row.cells.push(RawCell {
                    blocks: Vec::new(),
                    col_span: 1,
                    v_merge: VMerge::None,
                    align: Alignment::AlignDefault,
                });
            }
        }

        // Convert single-Para cells to Plain ONLY when every cell that the
        // table keeps has at most one simple paragraph (oracle-verified).
        let all_simple_cells = raw_rows.iter().all(|r| {
            r.cells.iter().all(|c| {
                c.blocks.is_empty()
                    || (c.blocks.len() == 1
                        && matches!(c.blocks[0], Block::Para(_) | Block::Plain(_)))
            })
        });
        if all_simple_cells {
            for row in &mut raw_rows {
                for cell in &mut row.cells {
                    if let Some(Block::Para(inlines)) = cell.blocks.first_mut() {
                        let taken = std::mem::take(inlines);
                        cell.blocks[0] = Block::Plain(taken);
                    }
                }
            }
        }
        let mut grid_map: Vec<Vec<Option<usize>>> = vec![vec![None; max_cols]; num_rows];
        let mut row_spans: Vec<Vec<usize>> = raw_rows
            .iter()
            .map(|r| vec![1usize; r.cells.len()])
            .collect();
        let mut skip_cell: Vec<Vec<bool>> = raw_rows
            .iter()
            .map(|r| vec![false; r.cells.len()])
            .collect();

        for (r_idx, row) in raw_rows.iter().enumerate() {
            let mut col = 0usize;
            for (c_idx, cell) in row.cells.iter().enumerate() {
                for offset in 0..cell.col_span {
                    if col + offset < max_cols {
                        grid_map[r_idx][col + offset] = Some(c_idx);
                    }
                }
                col += cell.col_span;
            }
        }

        let compat_sections = [(0usize, header_count), (header_count, num_rows)];
        let native_sections = [(0, num_rows)];
        let sections: &[_] = if self.shadow.is_some() {
            &native_sections
        } else {
            &compat_sections
        };
        for &(start_r, end_r) in sections {
            for c_pos in 0..max_cols {
                let mut anchor: Option<(usize, usize)> = None;
                for r_idx in start_r..end_r {
                    let Some(c_idx) = grid_map[r_idx][c_pos] else {
                        anchor = None;
                        continue;
                    };
                    if c_pos > 0 && grid_map[r_idx][c_pos - 1] == Some(c_idx) {
                        // A cell that spans this column from the left ends
                        // the merge in this column.
                        anchor = None;
                        continue;
                    }
                    // A continuation joins the cell above it, whatever the
                    // merge value of that cell.
                    match raw_rows[r_idx].cells[c_idx].v_merge {
                        VMerge::Restart | VMerge::None => {
                            anchor = Some((r_idx, c_idx));
                        }
                        VMerge::Continue => {
                            if let Some((ar, ac)) = anchor {
                                row_spans[ar][ac] += 1;
                                skip_cell[r_idx][c_idx] = true;
                            }
                        }
                    }
                }
            }
        }

        // Column alignments come from the first body row, else from the
        // first row; each Cell keeps its own alignment.
        let mut col_aligns = vec![Alignment::AlignDefault; max_cols];
        let align_row = if header_count < num_rows {
            header_count
        } else {
            0
        };
        if align_row < num_rows {
            for (c_pos, slot) in col_aligns.iter_mut().enumerate() {
                if let Some(c_idx) = grid_map[align_row][c_pos] {
                    *slot = raw_rows[align_row].cells[c_idx].align;
                }
            }
        }

        // Exact <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> ColWidth formula, over the whole grid:
        // fracs = [w / (page_width - 10*(n-1))], normalized by sum(fracs) if sum(fracs) > 1.0.
        // The table keeps the first `max_cols` of them; a zero width is the default.
        let col_widths: Vec<ColWidth> = if !grid_widths.is_empty() && grid_widths_valid {
            let columns = grid_widths.len();
            let base = if self.shadow.is_some() {
                self.page_width
            } else {
                (self.page_width - 10.0 * ((columns.saturating_sub(1)) as f64)).max(1.0)
            };
            let mut fracs: Vec<f64> = grid_widths.iter().map(|&w| w / base).collect();
            let total: f64 = fracs.iter().sum();
            if total > 1.0 {
                for f in &mut fracs {
                    *f /= total;
                }
            }
            fracs.truncate(max_cols);
            fracs
                .into_iter()
                .map(|f| {
                    if f == 0.0 {
                        ColWidth::ColWidthDefault
                    } else {
                        ColWidth::ColWidth(f)
                    }
                })
                .collect()
        } else {
            vec![ColWidth::ColWidthDefault; max_cols]
        };

        let col_specs: Vec<ColSpec> = col_aligns
            .into_iter()
            .zip(col_widths)
            .map(|(align, width)| ColSpec { align, width })
            .collect();

        // Check if any cell in the table has a list; in that case Pandoc keeps Para in cells.
        let mut head_rows = Vec::new();
        let mut body_rows = Vec::new();
        for (r_idx, row) in raw_rows.into_iter().enumerate() {
            let mut out_cells = Vec::new();
            for (c_idx, cell) in row.cells.into_iter().enumerate() {
                if skip_cell[r_idx][c_idx] {
                    continue;
                }
                out_cells.push(Cell {
                    attr: Attr::default(),
                    align: cell.align,
                    row_span: row_spans[r_idx][c_idx] as i64,
                    col_span: cell.col_span as i64,
                    content: cell.blocks,
                });
            }
            let ast_row = Row {
                attr: Attr::default(),
                cells: out_cells,
            };
            if r_idx < header_count {
                head_rows.push(ast_row);
            } else {
                body_rows.push(ast_row);
            }
        }

        let head = TableHead {
            attr: Attr::default(),
            rows: head_rows,
        };
        let bodies = vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: Vec::new(),
            body: body_rows,
        }];

        // With `+styles`, Pandoc keeps the table style ID (not its name).
        let attr = tbl_pr
            .and_then(|p| ns.w_child(p, "tblStyle"))
            .and_then(|style| ns.w_attr(style, "val"))
            .filter(|_| self.keep_styles())
            .map_or_else(Attr::default, |style| {
                Attr::new("", vec![], vec![("custom-style".into(), style.into())])
            });
        let table = Box::new(Table {
            attr,
            caption: Caption::default(),
            col_specs,
            head,
            bodies,
            foot: TableFoot::default(),
        });
        Ok((table, list_level))
    }

    fn charge_table_cells(&mut self, count: usize) -> Result<()> {
        self.table_cells_used = self.table_cells_used.saturating_add(count);
        if self.table_cells_used > self.context.limits.max_table_cells {
            return Err(Error::Parse(
                format!(
                    "DOCX table cell count exceeded limit of {}",
                    self.context.limits.max_table_cells
                )
                .into(),
            ));
        }
        Ok(())
    }
}

/// Reads a `w:gridCol/@w:w` value as Pandoc does: an optional minus sign and
/// decimal digits, with optional surrounding white space.
fn parse_grid_width(value: &str) -> Option<f64> {
    let value = value.trim();
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<f64>().ok()
}

fn collect_table_children<'a>(parent: ElemRef<'a>, ns: &DocxNs, local: &str) -> Vec<ElemRef<'a>> {
    let mut out = Vec::new();
    for child in parent.elements() {
        if ns.is_w(child, local) {
            out.push(child);
        } else if ns.is_w(child, "sdt") {
            if let Some(content) = ns.w_child(child, "sdtContent") {
                out.extend(collect_table_children(content, ns, local));
            }
        } else if ns.is_w(child, "customXml") || ns.is_w(child, "smartTag") {
            out.extend(collect_table_children(child, ns, local));
        }
    }
    out
}

/// The alignment of a cell: the direct `w:jc` of its first paragraph. A
/// cell that starts with a table has the default alignment.
fn infer_cell_alignment(items: &[BodyItem]) -> Alignment {
    match items.first() {
        Some(BodyItem::Para(p)) => p.props.direct_jc.unwrap_or(Alignment::AlignDefault),
        _ => Alignment::AlignDefault,
    }
}

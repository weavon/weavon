use weavon_ast::{Alignment, Cell, ColWidth, Row};
use weavon_core::Error;

use super::runs::escape_content;
use super::*;

const TABLE_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";

impl<'a, 'b, 'c> Builder<'a, 'b, 'c> {
    pub(super) fn table(
        &mut self,
        xml: &mut String,
        table: &'c Table,
        depth: usize,
        area: Bounds,
        slot: usize,
    ) -> Result<()> {
        check_depth(depth, self.state.context.limits.max_nesting_depth)?;
        let (rows, width, real_cells) = table_extent(table)?;
        let height = rows.len();
        if width == 0 || height == 0 {
            return Ok(());
        }
        let area_cells = height.checked_mul(width).ok_or_else(table_limit)?;
        let remaining = self.state.context.limits.max_table_cells - self.state.table_cells;
        if area_cells.saturating_sub(real_cells) > remaining {
            return Err(crate::BoxError::from(table_limit()));
        }
        let native = self.reference.native;
        let imported = self.reference.imported && !native;
        let start = xml.len();
        let (area, frame) = self.table_open_xml(xml, table, area, slot, width, imported);
        let row_height = if imported {
            0
        } else {
            (frame.h / height as i64).clamp(1, 381_000)
        };
        let mut grid = TableGrid {
            table,
            depth,
            width,
            rows: &rows,
            native,
            imported,
            row_height,
            covering: vec![Merge::default(); width],
            start,
        };
        for (row_index, &(row, section_end)) in rows.iter().enumerate() {
            self.table_row(&mut grid, xml, row_index, section_end, row)?;
        }
        xml.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
        self.wrap_math(xml, start);
        if has_caption(table) {
            let bounds = Bounds {
                y: area.y + frame.h,
                h: (area.h - frame.h).max(1),
                ..area
            };
            self.table_caption(xml, table, depth, bounds, slot, imported)?;
        }
        Ok(())
    }

    fn table_open_xml(
        &mut self,
        xml: &mut String,
        table: &Table,
        area: Bounds,
        slot: usize,
        width: usize,
        imported: bool,
    ) -> (Bounds, Bounds) {
        const EMU_PER_POINT: i64 = 12_700;
        const CAPTION_HEIGHT: i64 = 40 * EMU_PER_POINT;
        let area = if imported {
            let whole_points = |value| (value / EMU_PER_POINT) * EMU_PER_POINT;
            Bounds {
                x: whole_points(area.x),
                y: whole_points(area.y),
                w: whole_points(area.w).max(1),
                h: whole_points(area.h).max(1),
            }
        } else {
            area
        };
        let has_caption = has_caption(table);
        let frame = if imported && has_caption {
            Bounds {
                h: (area.h - CAPTION_HEIGHT).max(1),
                ..area
            }
        } else if has_caption {
            Bounds {
                h: (area.h * 4 / 5).max(1),
                ..area
            }
        } else {
            area
        };
        let id = self.shape_id();
        let position = frame.transform("p");
        let first = usize::from(!table.head.rows.is_empty());
        let frame_properties = if imported {
            // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> uses ID 6 for each table frame.
            r#"<p:cNvPr id="6" name="Content Placeholder 5" /><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1" /></p:cNvGraphicFramePr>"#.to_owned()
        } else {
            weavon_data::concat5(
                "<p:cNvPr id=\"",
                &weavon_data::usize_str(id),
                "\" name=\"Table ",
                &weavon_data::usize_str(id),
                "\" /><p:cNvGraphicFramePr />",
            )
        };
        weavon_data::push_slices(
            xml,
            &[
                "<p:graphicFrame><p:nvGraphicFramePr>",
                &frame_properties,
                "<p:nvPr><p:ph idx=\"",
                &weavon_data::usize_str(slot),
                "\" /></p:nvPr></p:nvGraphicFramePr>",
                &position,
                "<a:graphic><a:graphicData uri=\"",
                TABLE_URI,
                "\"><a:tbl>",
                "<a:tblPr firstRow=\"",
                &weavon_data::usize_str(first),
                "\" bandRow=\"1\"><a:tableStyleId>",
            ],
        );
        escape_content(&self.reference.table_style, xml);
        xml.push_str("</a:tableStyleId></a:tblPr><a:tblGrid>");
        let equal = (area.w / width as i64).max(1);
        let custom = table.col_specs.len() == width && table.col_specs.iter().all(|spec| matches!(spec.width, ColWidth::ColWidth(frac) if frac.is_finite() && frac > 0.0 && frac <= 1.0));
        for col in 0..width {
            let width = match table.col_specs.get(col).map(|spec| spec.width) {
                Some(ColWidth::ColWidth(fraction)) if custom => {
                    ((area.w as f64 * fraction) as i64).max(1)
                }
                _ => equal,
            };
            weavon_data::push_wrap_i64(xml, "<a:gridCol w=\"", width, "\" />");
        }
        xml.push_str("</a:tblGrid>");
        (area, frame)
    }

    fn table_row(
        &mut self,
        grid: &mut TableGrid<'_, 'c>,
        xml: &mut String,
        row_index: usize,
        section_end: usize,
        row: &'c Row,
    ) -> Result<()> {
        weavon_data::push_wrap_i64(xml, "<a:tr h=\"", grid.row_height, "\">");
        let mut col = 0;
        for cell in &row.cells {
            while col < grid.width && grid.covering.at(col).end > row_index {
                self.merge_cell(xml, grid.covering.copy_at(col), true, grid.native)?;
                col += 1;
            }
            if col == grid.width {
                break;
            }
            col += self.table_cell(grid, xml, row_index, section_end, col, cell)?;
        }
        for &merge in grid.covering.get(col..).unwrap_or_default() {
            if grid.native && merge.end > row_index {
                self.merge_cell(xml, merge, true, true)?;
            } else {
                self.padding(xml, 1)?;
            }
        }
        xml.push_str("</a:tr>");
        if (xml.len() - grid.start) as u64 > super::super::output_limit(self.state.context) {
            return Err(crate::BoxError::from(crate::app_err(
                "PPTX exceeds the output limit",
            )));
        }
        Ok(())
    }

    fn table_cell(
        &mut self,
        grid: &mut TableGrid<'_, 'c>,
        xml: &mut String,
        row_index: usize,
        section_end: usize,
        col: usize,
        cell: &'c Cell,
    ) -> Result<usize> {
        let span = (cell.col_span.max(1) as usize).min(grid.width - col);
        let max_rows = allowed_row_span(
            grid.native,
            row_index,
            section_end,
            grid.rows,
            &grid.covering,
            span,
            cell.row_span,
        );
        let rowspan = (cell.row_span.max(1) as usize).min(max_rows);
        for (offset, merge) in grid
            .covering
            .get_mut(col..col + span)
            .unwrap_or_default()
            .iter_mut()
            .enumerate()
        {
            *merge = Merge {
                end: row_index + rowspan,
                cols: span,
                rows: rowspan,
                right: offset != 0,
            };
        }
        let alignment = match cell.align {
            Alignment::AlignDefault => grid
                .table
                .col_specs
                .get(col)
                .map_or(Alignment::AlignDefault, |column| column.align),
            align => align,
        };
        let alignment = match alignment {
            Alignment::AlignLeft => "l",
            Alignment::AlignRight => "r",
            Alignment::AlignCenter => "ctr",
            Alignment::AlignDefault => "",
        };
        xml.push_str("<a:tc");
        if grid.native {
            grid.covering.at(col).attributes(xml, false);
        }
        xml.push_str("><a:txBody><a:bodyPr /><a:lstStyle />");
        let mut notes = Vec::new();
        let paragraphs = flatten_from(
            cell.content.iter(),
            grid.depth,
            false,
            self.state.context.limits.max_nesting_depth,
            &mut notes,
        )?;
        let mut written = false;
        for item in paragraphs {
            if let Item::Paragraph(para) = item {
                self.paragraph(xml, para, alignment, 1600)?;
                written = true;
            }
        }
        if !written {
            xml.push_str("<a:p />");
        }
        xml.push_str("</a:txBody>");
        if !grid.imported || row_index < grid.table.head.rows.len() {
            xml.push_str("<a:tcPr />");
        }
        xml.push_str("</a:tc>");
        for &merge in grid.covering.get(col + 1..col + span).unwrap_or_default() {
            self.merge_cell(xml, merge, false, grid.native)?;
        }
        Ok(span)
    }

    fn table_caption(
        &mut self,
        xml: &mut String,
        table: &'c Table,
        depth: usize,
        bounds: Bounds,
        slot: usize,
        imported: bool,
    ) -> Result<()> {
        let mut notes = Vec::new();
        let paragraphs: Vec<Paragraph<'c>> = if let Some(short) = &table.caption.short {
            vec![Paragraph::new(short, depth + 1)]
        } else {
            flatten_from(
                table.caption.long.iter(),
                depth + 1,
                false,
                self.state.context.limits.max_nesting_depth,
                &mut notes,
            )?
            .into_iter()
            .filter_map(|item| match item {
                Item::Paragraph(para) => Some(para),
                _ => None,
            })
            .collect()
        };
        let cap_start = xml.len();
        if imported {
            // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> uses the group ID 1 for each table caption.
            let position = bounds.transform("a");
            weavon_data::push_wrap_u64(
                xml,
                "<p:sp><p:nvSpPr><p:cNvPr id=\"1\" name=\"TextBox 3\" /><p:cNvSpPr txBox=\"1\" /><p:nvPr><p:ph idx=\"",
                slot as u64,
                "\" /></p:nvPr></p:nvSpPr><p:spPr>",
            );
            xml.push_str(&position);
            xml.push_str("<a:prstGeom prst=\"rect\"><a:avLst /></a:prstGeom><a:noFill /></p:spPr><p:txBody><a:bodyPr /><a:lstStyle />");
            let style = Style {
                compact: true,
                ..Style::default()
            };
            if paragraphs.is_empty() {
                xml.push_str("<a:p><a:pPr lvl=\"0\" indent=\"0\" marL=\"0\" algn=\"ctr\"><a:buNone /></a:pPr></a:p>");
            } else {
                for para in paragraphs {
                    xml.push_str("<a:p><a:pPr lvl=\"0\" indent=\"0\" marL=\"0\" algn=\"ctr\"><a:buNone /></a:pPr>");
                    self.runs(xml, para.inlines, para.depth, style, "")?;
                    xml.push_str("</a:p>");
                }
            }
            xml.push_str("</p:txBody></p:sp>");
        } else {
            let shape = self.open_text_shape(xml, None, 0, Some(bounds));
            if paragraphs.is_empty() {
                self.plain_paragraph(xml, "", "ctr", 1400, false);
            } else {
                for para in paragraphs {
                    self.paragraph(xml, para, "ctr", 1400)?;
                }
            }
            self.close_shape(xml, shape, &[]);
        }
        self.wrap_math(xml, cap_start);
        Ok(())
    }

    fn merge_cell(
        &mut self,
        xml: &mut String,
        merge: Merge,
        below: bool,
        native: bool,
    ) -> Result<()> {
        if !native {
            return self.padding(xml, 1);
        }
        self.charge_cells(1)?;
        xml.push_str("<a:tc");
        merge.attributes(xml, below);
        xml.push_str("><a:txBody><a:bodyPr /><a:lstStyle /><a:p /></a:txBody><a:tcPr /></a:tc>");
        Ok(())
    }

    fn charge_cells(&mut self, count: usize) -> Result<()> {
        self.state.table_cells = self
            .state
            .table_cells
            .checked_add(count)
            .filter(|total| *total <= self.state.context.limits.max_table_cells)
            .ok_or_else(table_limit)?;
        Ok(())
    }

    fn padding(&mut self, xml: &mut String, count: usize) -> Result<()> {
        self.charge_cells(count)?;
        for _ in 0..count {
            xml.push_str(
                "<a:tc><a:txBody><a:bodyPr /><a:lstStyle /><a:p /></a:txBody><a:tcPr /></a:tc>",
            );
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
struct Merge {
    end: usize,
    cols: usize,
    rows: usize,
    right: bool,
}

impl Merge {
    fn attributes(self, xml: &mut String, below: bool) {
        if self.cols > 1 && !self.right {
            weavon_data::push_wrap_u64(xml, " gridSpan=\"", (self.cols) as u64, "\"");
        }
        if self.rows > 1 && !below {
            weavon_data::push_wrap_u64(xml, " rowSpan=\"", (self.rows) as u64, "\"");
        }
        if self.right {
            xml.push_str(r#" hMerge="1""#);
        }
        if below {
            xml.push_str(r#" vMerge="1""#);
        }
    }
}

type SectionRow<'a> = (&'a Row, usize);
type TableExtent<'a> = (Vec<SectionRow<'a>>, usize, usize);

fn table_extent(table: &Table) -> Result<TableExtent<'_>> {
    let mut rows: Vec<SectionRow<'_>> = Vec::new();
    for section in std::iter::once(table.head.rows.as_slice())
        .chain(
            table
                .bodies
                .iter()
                .flat_map(|body| [body.head.as_slice(), body.body.as_slice()]),
        )
        .chain(std::iter::once(table.foot.rows.as_slice()))
    {
        let section_end = rows.len() + section.len();
        for row in section {
            rows.push((row, section_end));
        }
    }
    let mut width = table.col_specs.len();
    let mut real_cells = 0usize;
    for &(row, _) in &rows {
        real_cells += row.cells.len();
        let mut row_w = 0usize;
        for cell in &row.cells {
            let span = usize::try_from(cell.col_span.max(1))
                .ok()
                .and_then(|s| row_w.checked_add(s))
                .ok_or_else(|| crate::app_err("Table exceeds the cell limit"))?;
            row_w = span;
        }
        width = width.max(row_w);
    }
    Ok((rows, width, real_cells))
}

fn allowed_row_span(
    native: bool,
    row_index: usize,
    section_end: usize,
    rows: &[(&Row, usize)],
    covering: &[Merge],
    col_span: usize,
    requested: i64,
) -> usize {
    let section_left = section_end - row_index;
    let wanted = usize::try_from(requested.max(1))
        .unwrap_or(usize::MAX)
        .min(rows.len() - row_index);
    if !native || wanted <= section_left {
        return section_left;
    }
    let table_cols = covering.len();
    let mut allowed = section_left;
    for (target, &(row, _)) in rows
        .iter()
        .enumerate()
        .take(row_index + wanted)
        .skip(section_end)
    {
        let already_covered = covering.iter().filter(|m| m.end > target).count();
        let explicit_cols = row.cells.iter().fold(0usize, |acc, c| {
            acc.saturating_add(usize::try_from(c.col_span.max(1)).unwrap_or(table_cols))
        });
        if already_covered
            .saturating_add(col_span)
            .saturating_add(explicit_cols)
            > table_cols
        {
            break;
        }
        allowed += 1;
    }
    allowed
}

struct TableGrid<'g, 'c> {
    table: &'c Table,
    depth: usize,
    width: usize,
    rows: &'g [(&'c Row, usize)],
    native: bool,
    imported: bool,
    row_height: i64,
    covering: Vec<Merge>,
    start: usize,
}

fn has_caption(table: &Table) -> bool {
    !table.caption.long.is_empty() || table.caption.short.is_some()
}

fn table_limit() -> Error {
    crate::app_err("Table exceeds the cell limit")
}

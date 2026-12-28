use std::iter::Peekable;
use std::ops::Range;

use weavon_ast::SortCold as _;
use weavon_core::Context;
use weavon_scene::{
    Bands, CellRange, GridIndex, RowIx, SceneDoc, SheetCell, SheetSection, SheetStyle, SheetStyleId,
};

use super::contents::{Contents, MergesByRow, by_row, in_cols, indexes_of};
use super::style;
use super::work::Work;
use crate::PdfResult as Result;

#[derive(Clone, Copy)]
pub(super) enum MergeStyle {
    OfFirstCell,
    OwnOrFirstCell,
}

pub(super) struct Part<'a> {
    pub(super) cols: Range<u32>,
    pub(super) style: Option<&'a SheetStyle>,
    pub(super) merge: Option<&'a CellRange>,
    pub(super) cell: Option<&'a SheetCell>,
}

/// Equal rows side by side, so that empty rows and columns need no work.
pub(super) struct Strips<'a> {
    cuts: Peekable<std::vec::IntoIter<u32>>,
    cells: Peekable<std::vec::IntoIter<&'a [SheetCell]>>,
    merges: MergesByRow<'a>,
    merge_style: MergeStyle,
    cols: Range<u32>,
    row: Row<'a>,
}

impl<'a> Strips<'a> {
    pub(super) fn new(
        context: &Context,
        scene: &'a SceneDoc,
        contents: &Contents<'a>,
        (rows, cols): (Range<u32>, Range<u32>),
        merge_style: MergeStyle,
        work: &mut Work,
    ) -> Result<Self> {
        let sheet = contents.sheet;
        let cells = by_row(sheet.grid.cells(), rows.clone());
        let cells = cells.map(|(_, row)| in_cols(row, &cols));
        let cells: Vec<_> = cells.filter(|row| !row.is_empty()).collect();
        let cell_rows = cells.iter().filter_map(|row| row.first());
        let cell_rows = cell_rows.map(|cell| indexes_of(CellRange::new(cell.pos, cell.pos).rows));
        let merges = contents.merges_in(rows.clone());
        let mut cuts: Vec<u32> = merges
            .map(|merge| indexes_of(merge.rows))
            .chain(cell_rows)
            .chain(styled(&sheet.rows, &rows).map(|(rows, _)| rows))
            .flat_map(|rows| [rows.start, rows.end])
            .filter(|cut| rows.contains(cut))
            .chain([rows.start, rows.end])
            .collect();
        let col_styles: Vec<_> = styled(&sheet.columns, &cols).collect();
        let found = cuts.len() + col_styles.len() + contents.merge_work(&rows);
        work.charge(context, found)?;
        cuts.sort_cold();
        cuts.dedup();
        Ok(Self {
            cuts: cuts.into_iter().peekable(),
            cells: cells.into_iter().peekable(),
            merges: contents.merges_by_row(rows),
            merge_style,
            cols,
            row: Row {
                scene,
                sheet,
                col_styles,
                style: None,
                parts: Vec::new(),
            },
        })
    }

    pub(super) fn next(
        &mut self,
        context: &Context,
        work: &mut Work,
    ) -> Result<Option<(Range<u32>, &[Part<'a>])>> {
        let (Some(start), Some(&end)) = (self.cuts.next(), self.cuts.peek()) else {
            return Ok(None);
        };
        self.merges.go_to(start);
        let starts_here = |row: &&[SheetCell]| {
            let cell = row.first();
            cell.is_some_and(|cell| cell.pos.row.get() == start)
        };
        let cells = self.cells.next_if(starts_here).unwrap_or_default();
        let row = &mut self.row;
        row.parts.clear();
        let band = RowIx::new(start).and_then(|start| row.sheet.rows.at(start));
        row.style = band.and_then(|band| band.style);
        let mut at = self.cols.start;
        for (cols, merge) in self.merges.in_cols(self.cols.clone()) {
            row.add(cells, at..cols.start, None);
            at = cols.end;
            let cell = row.sheet.grid.cell(merge.first());
            match self.merge_style {
                MergeStyle::OwnOrFirstCell => row.add(cells, cols, Some((merge, cell))),
                MergeStyle::OfFirstCell => row.parts.push(Part {
                    cols,
                    style: style::at(row.scene, row.sheet, merge.first(), cell),
                    merge: Some(merge),
                    cell,
                }),
            }
        }
        row.add(cells, at..self.cols.end, None);
        work.charge(context, 1 + row.parts.len())?;
        Ok(Some((start..end, &row.parts)))
    }
}

struct Row<'a> {
    scene: &'a SceneDoc,
    sheet: &'a SheetSection,
    col_styles: Vec<(Range<u32>, SheetStyleId)>,
    style: Option<SheetStyleId>,
    parts: Vec<Part<'a>>,
}

impl<'a> Row<'a> {
    fn add(
        &mut self,
        cells: &'a [SheetCell],
        cols: Range<u32>,
        merge: Option<(&'a CellRange, Option<&'a SheetCell>)>,
    ) {
        let (merge, first) = merge.unzip();
        let first = first.flatten();
        let mut at = cols.start;
        for cell in in_cols(cells, &cols) {
            let col = cell.pos.col.get();
            self.add_by_column_style(at..col, merge, first);
            at = col + 1;
            self.add_by_column_style(col..at, merge, Some(cell));
        }
        self.add_by_column_style(at..cols.end, merge, first);
    }

    fn add_by_column_style(
        &mut self,
        cols: Range<u32>,
        merge: Option<&'a CellRange>,
        cell: Option<&'a SheetCell>,
    ) {
        if cols.is_empty() {
            return;
        }
        let scene = self.scene;
        let mut part = |cols: Range<u32>, style: Option<SheetStyleId>| {
            self.parts.push(Part {
                cols,
                style: style.map(|style| scene.sheet_style(style)),
                merge,
                cell,
            });
        };
        let own = cell.and_then(style::of_cell).or(self.style);
        if own.is_some() {
            return part(cols, own);
        }
        let from = self
            .col_styles
            .partition_point(|(styled, _)| styled.end <= cols.start);
        let styled = self.col_styles.iter().skip(from);
        let mut styled = styled
            .take_while(|(styled, _)| styled.start < cols.end)
            .peekable();
        if styled.peek().is_none() && cell.is_some() {
            return part(cols, None);
        }
        for (styled, style) in styled {
            let styled = styled.start.max(cols.start)..styled.end.min(cols.end);
            part(styled, Some(*style));
        }
    }
}

fn styled<'a, I: GridIndex, S>(
    bands: &'a Bands<I, S>,
    range: &Range<u32>,
) -> impl Iterator<Item = (Range<u32>, SheetStyleId)> + use<'a, I, S> {
    let bands = bands.get();
    let from = bands.partition_point(|band| band.span.last().get() < range.start);
    let to = bands.partition_point(|band| band.span.first().get() < range.end);
    let (start, end) = (range.start, range.end);
    let bands = bands.get(from..to).unwrap_or_default().iter();
    bands.filter_map(move |band| {
        let own = indexes_of(band.span);
        Some((own.start.max(start)..own.end.min(end), band.style?))
    })
}

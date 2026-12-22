use weavon_scene::{Cell, Shading};

use super::props::{ParaProps, RunProps, decimal, truthy};
use super::table::{
    BOTTOM, END, INSIDE_H, INSIDE_V, START, Side, Sides, TOP, TableProps, over_sides, shading,
    sides,
};
use crate::ns::DocxNs;
use crate::xml::ElemRef;

/// A part of a table with its own format, in the order in which Word applies
/// the formats (ECMA-376 17.7.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Region {
    WholeTable,
    OddColumns,
    EvenColumns,
    OddRows,
    EvenRows,
    FirstRow,
    LastRow,
    FirstColumn,
    LastColumn,
    TopStart,
    TopEnd,
    BottomStart,
    BottomEnd,
}

impl Region {
    fn named(name: &str) -> Option<Self> {
        Some(weavon_ast::match_name! { name,
            "wholeTable" => Self::WholeTable,
            "band1Vert" => Self::OddColumns,
            "band2Vert" => Self::EvenColumns,
            "band1Horz" => Self::OddRows,
            "band2Horz" => Self::EvenRows,
            "firstRow" => Self::FirstRow,
            "lastRow" => Self::LastRow,
            "firstCol" => Self::FirstColumn,
            "lastCol" => Self::LastColumn,
            "nwCell" => Self::TopStart,
            "neCell" => Self::TopEnd,
            "swCell" => Self::BottomStart,
            "seCell" => Self::BottomEnd,
            _ => return None,
        })
    }
}

/// The format of one region (`w:tblStylePr`).
#[derive(Debug, Clone)]
struct RegionFormat {
    region: Region,
    para: ParaProps,
    run: RunProps,
    borders: Sides,
    shading: Option<Option<Shading>>,
}

/// The properties that a table style gives to a table and to its cells.
#[derive(Debug, Clone, Default)]
pub(super) struct TableStyle {
    pub(super) table: TableProps,
    /// The number of rows and of columns in a band.
    bands: [Option<u32>; 2],
    /// One format for each region, with the lowest region first.
    regions: Vec<RegionFormat>,
}

impl TableStyle {
    pub(super) fn read(ns: &DocxNs, style: ElemRef<'_>) -> Self {
        let mut out = Self::default();
        if let Some(pr) = ns.w_child(style, "tblPr") {
            out.table = TableProps::read(ns, pr);
            out.bands = ["tblStyleRowBandSize", "tblStyleColBandSize"]
                .map(|name| decimal(ns.w_attr_val(ns.w_child(pr, name)?)).filter(|size| *size > 0));
        }
        out.add(&RegionFormat::read(ns, style, Region::WholeTable));
        for part in ns.w_children(style, "tblStylePr") {
            if let Some(region) = ns.w_attr(part, "type").and_then(Region::named) {
                out.add(&RegionFormat::read(ns, part, region));
            }
        }
        out
    }

    pub(super) fn over(&mut self, top: &Self) {
        self.table.over(&top.table);
        for (size, top) in self.bands.iter_mut().zip(top.bands) {
            *size = top.or(*size);
        }
        for format in &top.regions {
            self.add(format);
        }
    }

    fn add(&mut self, top: &RegionFormat) {
        match self
            .regions
            .binary_search_by_key(&top.region, |format| format.region)
        {
            Ok(at) => self.regions[at].over(top),
            Err(at) => self.regions.insert(at, top.clone()),
        }
    }

    /// Puts the text properties of `regions` on `para` and `run`.
    pub(super) fn text(&self, regions: Regions, para: &mut ParaProps, run: &mut RunProps) {
        for format in self.regions.iter().filter(|f| regions.has(f.region)) {
            para.over(&format.para);
            run.over(&format.run);
        }
    }
}

impl RegionFormat {
    fn read(ns: &DocxNs, el: ElemRef<'_>, region: Region) -> Self {
        let tc_pr = ns.w_child(el, "tcPr");
        let cell = |name| tc_pr.and_then(|pr| ns.w_child(pr, name));
        Self {
            region,
            para: ns
                .w_child(el, "pPr")
                .map(|pr| ParaProps::read(ns, pr))
                .unwrap_or_default(),
            run: ns
                .w_child(el, "rPr")
                .map(|pr| RunProps::read(ns, pr))
                .unwrap_or_default(),
            borders: cell("tcBorders")
                .map(|borders| sides(ns, borders))
                .unwrap_or_default(),
            shading: cell("shd").map(|shd| shading(ns, shd)),
        }
    }

    fn over(&mut self, top: &Self) {
        self.para.over(&top.para);
        self.run.over(&top.run);
        over_sides(&mut self.borders, &top.borders);
        self.shading = top.shading.or(self.shading);
    }
}

/// The regions of one cell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Regions(u16);

impl Regions {
    fn add(&mut self, region: Region) {
        self.0 |= 1 << region as u16;
    }

    fn has(self, region: Region) -> bool {
        self.0 & (1 << region as u16) != 0
    }
}

/// The regions that a table uses (`w:tblLook`).
#[derive(Debug, Clone, Copy, Default)]
struct Look {
    first_row: bool,
    last_row: bool,
    first_column: bool,
    last_column: bool,
    row_bands: bool,
    column_bands: bool,
}

impl Look {
    fn read(ns: &DocxNs, look: Option<ElemRef<'_>>) -> Self {
        let bits = look
            .and_then(|look| u32::from_str_radix(ns.w_attr(look, "val")?, 16).ok())
            .unwrap_or(0);
        let flag = |name: &str, bit: u32| {
            let named = look.and_then(|look| ns.w_attr(look, name));
            named.map_or(bits & bit != 0, truthy)
        };
        Self {
            first_row: flag("firstRow", 0x20),
            last_row: flag("lastRow", 0x40),
            first_column: flag("firstColumn", 0x80),
            last_column: flag("lastColumn", 0x100),
            row_bands: !flag("noHBand", 0x200),
            column_bands: !flag("noVBand", 0x400),
        }
    }

    /// The rows and the columns of `region` that contain the cell at `rows`
    /// and `columns`, or `None` when the cell is not in the region.
    fn area(self, region: Region, rows: Axis, columns: Axis) -> Option<[Lines; 2]> {
        let (row, column) = match region {
            Region::WholeTable => (rows.all(), columns.all()),
            Region::OddColumns => (rows.all(), columns.band(0).filter(|_| self.column_bands)),
            Region::EvenColumns => (rows.all(), columns.band(1).filter(|_| self.column_bands)),
            Region::OddRows => (rows.band(0).filter(|_| self.row_bands), columns.all()),
            Region::EvenRows => (rows.band(1).filter(|_| self.row_bands), columns.all()),
            Region::FirstRow => (rows.first(), columns.all()),
            Region::LastRow => (rows.last(), columns.all()),
            Region::FirstColumn => (rows.all(), columns.first()),
            Region::LastColumn => (rows.all(), columns.last()),
            Region::TopStart => (rows.first(), columns.first()),
            Region::TopEnd => (rows.first(), columns.last()),
            Region::BottomStart => (rows.last(), columns.first()),
            Region::BottomEnd => (rows.last(), columns.last()),
        };
        Some([row?, column?])
    }
}

/// The first line and the line after the last one of an area, for its rows
/// or its columns.
type Lines = [u32; 2];

/// A table with the size and the look that select the regions of its cells.
pub(super) struct StyledTable<'a> {
    style: &'a TableStyle,
    look: Look,
    rows: u32,
    columns: u32,
}

impl<'a> StyledTable<'a> {
    pub(super) fn new(
        ns: &DocxNs,
        tbl_pr: Option<ElemRef<'_>>,
        style: &'a TableStyle,
        [rows, columns]: [u32; 2],
    ) -> Self {
        let look = tbl_pr.and_then(|pr| ns.w_child(pr, "tblLook"));
        Self {
            style,
            look: Look::read(ns, look),
            rows,
            columns,
        }
    }

    /// Finds the regions of a cell, and the borders and the shading that the
    /// table style gives to the cell.
    pub(super) fn cell(&self, cell: &Cell) -> (Regions, [Side; 4], Option<Shading>) {
        let mut regions = Regions::default();
        let mut borders = edges(
            &self.style.table.borders,
            cell,
            [[0, self.rows], [0, self.columns]],
        );
        let mut shading = None;
        let rows = Axis {
            at: cell.row,
            end: cell.row + cell.rows.get(),
            count: self.rows,
            has_first: self.look.first_row,
            has_last: self.look.last_row,
            band: self.style.bands[0].unwrap_or(1),
        };
        let columns = Axis {
            at: cell.col,
            end: cell.col + cell.cols.get(),
            count: self.columns,
            has_first: self.look.first_column,
            has_last: self.look.last_column,
            band: self.style.bands[1].unwrap_or(1),
        };
        for format in &self.style.regions {
            let Some(area) = self.look.area(format.region, rows, columns) else {
                continue;
            };
            regions.add(format.region);
            for (side, top) in borders.iter_mut().zip(edges(&format.borders, cell, area)) {
                *side = top.or(*side);
            }
            shading = format.shading.unwrap_or(shading);
        }
        (regions, borders, shading)
    }
}

/// The rows or the columns of a table, and the ones of one cell.
#[derive(Clone, Copy)]
struct Axis {
    at: u32,
    end: u32,
    count: u32,
    has_first: bool,
    has_last: bool,
    band: u32,
}

impl Axis {
    fn all(self) -> Option<Lines> {
        Some([0, self.count])
    }

    fn first(self) -> Option<Lines> {
        (self.has_first && self.at == 0).then_some([0, 1])
    }

    fn last(self) -> Option<Lines> {
        (self.has_last && self.end == self.count).then_some([self.count - 1, self.count])
    }

    /// The band of the cell, when its number is odd (0) or even (1). The
    /// first band starts after the first row or column.
    fn band(self, parity: u32) -> Option<Lines> {
        let start = u32::from(self.has_first);
        let end = self.count - u32::from(self.has_last);
        let number = self.at.checked_sub(start)? / self.band;
        let first = start + number * self.band;
        (self.at < end && number % 2 == parity)
            .then_some([first, first.saturating_add(self.band).min(end)])
    }
}

/// The borders that `borders` of an area gives to the four sides of a cell.
pub(super) fn edges(borders: &Sides, cell: &Cell, [rows, columns]: [Lines; 2]) -> [Side; 4] {
    let pick = |is_outer: bool, outer: usize, inside: usize| {
        borders[if is_outer { outer } else { inside }]
    };
    let mut out = [None; 4];
    out[TOP] = pick(cell.row <= rows[0], TOP, INSIDE_H);
    out[START] = pick(cell.col <= columns[0], START, INSIDE_V);
    out[BOTTOM] = pick(cell.row + cell.rows.get() >= rows[1], BOTTOM, INSIDE_H);
    out[END] = pick(cell.col + cell.cols.get() >= columns[1], END, INSIDE_V);
    out
}

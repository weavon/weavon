//! Writes tables.

use super::package::PartWriter;
use super::story::{Emitter, Place};
use super::{EmitError, format};
use crate::model::{Cell, CellProps, Fill, Grid, RowHeight, Table};
use crate::units::Twips;
use crate::xml_write::{Attr, XmlWriter};

/// The space between the edges of a cell and its text in the default table style.
const CELL_SIDES: u32 = 216;

impl<'a> Emitter<'a> {
    /// Writes a table. Returns `false` for a table with no rows or columns, which
    /// Word does not open and which has no text.
    #[inline(never)]
    pub(super) fn table(
        &mut self,
        part: &mut PartWriter,
        table: &'a Table,
        place: Place,
    ) -> Result<bool, EmitError> {
        let rows = table
            .layout()
            .map_err(|columns| EmitError::TableTooWide { columns })?;
        let columns = rows.first().and_then(|slots| slots.last());
        let columns = columns.map_or(0, |slot| slot.column + slot.columns);
        if columns == 0 {
            return Ok(false);
        }
        let widths = widths(&table.grid, columns, place.width);
        part.xml.start("w:tbl", &[]);
        properties(&mut part.xml, table, &widths, self);
        part.xml.start("w:tblGrid", &[]);
        for width in &widths {
            part.xml
                .empty("w:gridCol", &[("w:w", Attr::Uint(u64::from(width.get())))]);
        }
        part.xml.end();
        for (row, slots) in table.rows.iter().zip(rows) {
            part.xml.start("w:tr", &[]);
            part.xml.group("w:trPr", |xml| {
                if row.keep_whole {
                    xml.empty("w:cantSplit", &[]);
                }
                match row.height {
                    RowHeight::Auto => {}
                    RowHeight::AtLeast(height) => {
                        xml.empty(
                            "w:trHeight",
                            &[
                                ("w:val", Attr::Uint(u64::from(height.get()))),
                                ("w:hRule", Attr::Str("atLeast")),
                            ],
                        );
                    }
                    RowHeight::Exact(height) => {
                        xml.empty(
                            "w:trHeight",
                            &[
                                ("w:val", Attr::Uint(u64::from(height.get()))),
                                ("w:hRule", Attr::Str("exact")),
                            ],
                        );
                    }
                }
                if row.header {
                    xml.empty("w:tblHeader", &[]);
                }
            });
            for slot in slots {
                let covered = widths.iter().skip(slot.column).take(slot.columns);
                let width = Twips::new(covered.map(|width| width.get()).sum());
                self.cell(part, slot.fill, slot.columns, width, place)?;
            }
            part.xml.end();
        }
        part.xml.end();
        Ok(true)
    }

    fn cell(
        &mut self,
        part: &mut PartWriter,
        fill: Fill<'a>,
        columns: usize,
        width: Twips,
        place: Place,
    ) -> Result<(), EmitError> {
        let plain = CellProps::default();
        let (props, merge, content): (_, _, Option<&'a Cell>) = match fill {
            Fill::Cell { cell, merged } => (&cell.props, merged.then_some("restart"), Some(cell)),
            Fill::Covered(cell) => (&cell.props, Some("continue"), None),
            Fill::Empty => (&plain, None, None),
        };
        part.xml.start("w:tc", &[]);
        part.xml.start("w:tcPr", &[]);
        part.xml.empty(
            "w:tcW",
            &[
                ("w:w", Attr::Uint(u64::from(width.get()))),
                ("w:type", Attr::Str("dxa")),
            ],
        );
        if columns > 1 {
            part.xml.value("w:gridSpan", Attr::Uint(columns as u64));
        }
        if let Some(merge) = merge {
            part.xml.value("w:vMerge", Attr::Str(merge));
        }
        format::cell(&mut part.xml, props);
        part.xml.end();
        let blocks = content.map_or(&[][..], |cell| &cell.blocks);
        let inner = Place {
            width: Twips::new(width.get().saturating_sub(CELL_SIDES).max(1)),
            ..place.deeper()?
        };
        self.blocks(part, blocks, inner, None)?;
        part.xml.end();
        Ok(())
    }
}

/// The width of each column. A column that the grid does not have gets the mean
/// width of the others.
fn widths(grid: &Grid, columns: usize, available: Twips) -> Vec<Twips> {
    let count = u32::try_from(columns).unwrap_or(u32::MAX).max(1);
    match grid {
        Grid::Widths(widths) if !widths.is_empty() => {
            let known = u32::try_from(widths.len()).unwrap_or(u32::MAX);
            let sum: u32 = widths.iter().map(|width| width.get()).sum();
            let mean = sum / known;
            let mut widths: Vec<_> = widths
                .iter()
                .map(|w| w.get())
                .chain(std::iter::repeat(mean))
                .take(columns)
                .map(|w| Twips::new(w.max(1)))
                .collect();
            let sum: u32 = widths.iter().map(|w| w.get()).sum();
            if sum > Twips::MAX.get() {
                let mut consumed = 0;
                let mut previous = 0;
                for width in &mut widths {
                    consumed += width.get() - 1;
                    let edge = u64::from(consumed) * u64::from(Twips::MAX.get() - count)
                        / u64::from(sum - count);
                    *width = Twips::new(1 + (edge - previous) as u32);
                    previous = edge;
                }
            }
            widths
        }
        Grid::Widths(_) | Grid::Equal(_) => {
            let edge = |column: u32| column * available.get().max(count) / count;
            (0..count)
                .map(|column| Twips::new(edge(column + 1) - edge(column)))
                .collect()
        }
    }
}

fn properties(xml: &mut XmlWriter, table: &Table, widths: &[Twips], emitter: &Emitter<'_>) {
    let sheet = &emitter.scene.styles;
    xml.start("w:tblPr", &[]);
    let is_table = |id: &&_| {
        sheet
            .get(id)
            .is_some_and(|style| matches!(style.kind, crate::model::StyleKind::Table(_)))
    };
    let own = table.style.as_ref().filter(is_table);
    if let Some(style) = own.or(sheet.table.as_ref().filter(is_table)) {
        xml.value("w:tblStyle", Attr::Str(style.as_str()));
    }
    let sum = widths
        .iter()
        .fold(0_u32, |sum, width| sum.saturating_add(width.get()));
    xml.empty(
        "w:tblW",
        &[
            ("w:w", Attr::Uint(u64::from(sum))),
            ("w:type", Attr::Str("dxa")),
        ],
    );
    let fixed = matches!(table.grid, Grid::Widths(_)).then_some("fixed");
    format::table(xml, &table.props, fixed);
    let first_row = table.rows.first().is_some_and(|row| row.header);
    let bits = 0x0400 | (u16::from(first_row) * 0x20) | (u16::from(table.header_column) * 0x80);
    xml.empty(
        "w:tblLook",
        &[
            ("w:val", Attr::Hex4(bits)),
            ("w:firstRow", Attr::Uint(u64::from(first_row))),
            ("w:lastRow", Attr::Uint(0)),
            ("w:firstColumn", Attr::Uint(u64::from(table.header_column))),
            ("w:lastColumn", Attr::Uint(0)),
            ("w:noHBand", Attr::Uint(0)),
            ("w:noVBand", Attr::Uint(1)),
        ],
    );
    if let Some(description) = &table.description {
        xml.value("w:tblDescription", Attr::Str(description));
    }
    xml.end();
}

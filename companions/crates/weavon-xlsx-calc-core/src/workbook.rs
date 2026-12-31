use std::collections::HashMap;

use crate::address::{Area, CellPos, SheetId};
use crate::refusal::{Budget, CalcRefusal};
use crate::value::Value;

/// The day that serial number 0 or 1 stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateSystem {
    /// Day 1 is 1 January 1900, and 29 February 1900 exists, as in Lotus 1-2-3.
    #[default]
    Excel1900,
    /// Day 0 is 1 January 1904.
    Excel1904,
}

/// What hides a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenBy {
    /// The author hid the row. `SUBTOTAL` skips it from function 101 on.
    User,
    /// A filter hides the row. `SUBTOTAL` always skips it.
    Filter,
}

/// A formula of a [`Workbook`], to share with other cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FormulaId(pub(crate) u32);

/// The text of a formula and the cell that its relative references start from.
#[derive(Clone, Debug)]
pub(crate) struct Definition {
    pub(crate) text: Box<str>,
    pub(crate) sheet: Option<u32>,
    pub(crate) base: CellPos,
}

/// How an array formula fills its cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrayKind {
    /// The range is fixed. A result that is too large is cut, and a result that
    /// is too small leaves `#N/A`.
    Fixed,
    /// The range is the size that the result had when Excel saved the file. The
    /// engine refuses the formula when its result has a different size.
    Dynamic,
}

/// A cell that holds a formula.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FormulaCell {
    pub(crate) sheet: u32,
    pub(crate) pos: CellPos,
    pub(crate) definition: u32,
    /// The cells that an array formula fills.
    pub(crate) spill: Option<(Area, ArrayKind)>,
}

impl FormulaCell {
    pub(crate) fn area(&self) -> Area {
        self.spill
            .map_or(Area::cell(self.sheet, self.pos), |(area, _)| area)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Slot {
    Value(Value),
    /// An index in [`Workbook::formulas`].
    Formula(u32),
    /// A cell that the array formula with this index fills.
    Spill(u32),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Column {
    rows: Vec<u32>,
    slots: Vec<Slot>,
}

impl Column {
    /// Sorts the cells by row and keeps the last one that was set for each row.
    fn sort(&mut self) {
        if self.rows.is_sorted_by(|a, b| a < b) {
            return;
        }
        let rows = std::mem::take(&mut self.rows);
        let mut cells: Vec<_> = rows
            .into_iter()
            .zip(std::mem::take(&mut self.slots))
            .collect();
        cells.sort_by_key(|cell| cell.0);
        for (row, slot) in cells {
            if self.rows.last() == Some(&row) {
                self.slots.pop();
            } else {
                self.rows.push(row);
            }
            self.slots.push(slot);
        }
    }

    pub(crate) fn get(&self, row: u32) -> Option<&Slot> {
        let guess = row.wrapping_sub(*self.rows.first()?) as usize;
        let index = if self.rows.get(guess) == Some(&row) {
            guess
        } else {
            self.rows.binary_search(&row).ok()?
        };
        self.slots.get(index)
    }

    /// The used cells between two rows, with both rows included.
    pub(crate) fn between(&self, first: u32, last: u32) -> (&[u32], &[Slot]) {
        let start = self.rows.partition_point(|row| *row < first);
        let end = self.rows.partition_point(|row| *row <= last).max(start);
        (
            self.rows.get(start..end).unwrap_or(&[]),
            self.slots.get(start..end).unwrap_or(&[]),
        )
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Sheet {
    pub(crate) name: String,
    pub(crate) columns: Vec<Column>,
    pub(crate) hidden: HashMap<u32, HiddenBy>,
}

impl Sheet {
    /// The number of formula cells in each column.
    pub(crate) fn formula_counts(&self) -> Vec<u32> {
        let formulas = |column: &Column| {
            let slots = column.slots.iter();
            slots.filter(|slot| !matches!(slot, Slot::Value(_))).count() as u32
        };
        self.columns.iter().map(formulas).collect()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DefinedName {
    pub(crate) name: String,
    pub(crate) scope: Option<u32>,
    pub(crate) definition: u32,
}

/// The cells, formulas and names that an [`Engine`](crate::Engine) calculates.
///
/// A workbook has no place for the value that a file caches for a formula, so
/// the engine cannot return one.
#[derive(Clone, Debug, Default)]
pub struct Workbook {
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) definitions: Vec<Definition>,
    pub(crate) formulas: Vec<FormulaCell>,
    pub(crate) names: Vec<DefinedName>,
    pub(crate) dates: DateSystem,
    array_cells: u64,
}

const MAX_ARRAY_CELLS: u64 = 4_000_000;

impl Workbook {
    /// Makes a workbook with no sheets.
    pub fn new() -> Self {
        Self::default()
    }

    /// Selects the date system of the workbook.
    pub fn set_date_system(&mut self, dates: DateSystem) {
        self.dates = dates;
    }

    /// Adds a sheet after the last one.
    pub fn add_sheet(&mut self, name: &str) -> SheetId {
        self.sheets.push(Sheet {
            name: name.to_owned(),
            columns: Vec::new(),
            hidden: HashMap::new(),
        });
        SheetId(self.sheets.len() as u32 - 1)
    }

    /// Returns the sheet at an index, where the first sheet is 0.
    pub fn sheet_id(&self, index: usize) -> Option<SheetId> {
        (index < self.sheets.len()).then_some(SheetId(index as u32))
    }

    fn set_slot(&mut self, sheet: u32, pos: CellPos, slot: Slot) {
        let sheet = self.sheets.get_mut(sheet as usize);
        if let Some(sheet) = sheet.filter(|_| pos.in_sheet()) {
            let col = pos.col as usize;
            if sheet.columns.len() <= col {
                sheet.columns.resize_with(col + 1, Column::default);
            }
            sheet.columns[col].rows.push(pos.row);
            sheet.columns[col].slots.push(slot);
        }
    }

    /// Sets the constant of a cell. A cell outside the sheet is ignored.
    pub fn set_value(&mut self, sheet: SheetId, cell: CellPos, value: impl Into<Value>) {
        let value = match value.into() {
            Value::Number(number) if !number.is_finite() => Value::Error(crate::ExcelError::Num),
            Value::Array(_) => Value::Error(crate::ExcelError::Value),
            value => value,
        };
        self.set_slot(sheet.0, cell, Slot::Value(value));
    }

    fn define(&mut self, sheet: Option<u32>, base: CellPos, text: &str) -> u32 {
        self.definitions.push(Definition {
            text: text.into(),
            sheet,
            base,
        });
        self.definitions.len() as u32 - 1
    }

    fn place(
        &mut self,
        sheet: SheetId,
        pos: CellPos,
        definition: u32,
        spill: Option<(Area, ArrayKind)>,
    ) {
        let index = self.formulas.len() as u32;
        self.formulas.push(FormulaCell {
            sheet: sheet.0,
            pos,
            definition,
            spill,
        });
        self.set_slot(sheet.0, pos, Slot::Formula(index));
    }

    /// Sets the formula of a cell. The text is the one that a file stores, with
    /// or without a leading `=`.
    pub fn set_formula(&mut self, sheet: SheetId, cell: CellPos, text: &str) -> FormulaId {
        let definition = self.define(Some(sheet.0), cell, text);
        self.place(sheet, cell, definition, None);
        FormulaId(definition)
    }

    /// Gives a cell the formula of a different cell. The relative references
    /// move by the distance between the two cells.
    pub fn share_formula(&mut self, sheet: SheetId, cell: CellPos, formula: FormulaId) {
        self.place(sheet, cell, formula.0, None);
    }

    /// Sets an array formula that fills the cells from `first` to `last`. The
    /// formula owns these cells, so a value that is set for one of them has no
    /// effect.
    ///
    /// # Errors
    ///
    /// Returns [`Budget::ArrayCells`] when all array formulas together fill more
    /// than 4,000,000 cells, and [`CalcRefusal::Malformed`] when a corner is
    /// outside the sheet.
    pub fn set_array_formula(
        &mut self,
        sheet: SheetId,
        first: CellPos,
        last: CellPos,
        text: &str,
        kind: ArrayKind,
    ) -> Result<FormulaId, CalcRefusal> {
        if !first.in_sheet() || !last.in_sheet() {
            return Err(CalcRefusal::Malformed { offset: 0 });
        }
        let area = Area::span(sheet.0, first, last);
        let cells = u64::from(area.rows()) * u64::from(area.cols());
        if self.array_cells + cells > MAX_ARRAY_CELLS {
            return Err(CalcRefusal::BudgetExhausted(Budget::ArrayCells));
        }
        self.array_cells += cells;
        let definition = self.define(Some(sheet.0), area.first, text);
        self.place(sheet, area.first, definition, Some((area, kind)));
        Ok(FormulaId(definition))
    }

    /// Defines a name for the whole workbook, or for one sheet.
    pub fn define_name(&mut self, name: &str, scope: Option<SheetId>, text: &str) {
        let scope = scope.map(|sheet| sheet.0);
        let definition = self.define(scope, CellPos::new(0, 0), text);
        self.names.push(DefinedName {
            name: name.to_owned(),
            scope,
            definition,
        });
    }

    /// Records that a row is hidden.
    pub fn hide_row(&mut self, sheet: SheetId, row: u32, by: HiddenBy) {
        if let Some(sheet) = self.sheets.get_mut(sheet.0 as usize) {
            sheet.hidden.insert(row, by);
        }
    }

    /// Puts the cells in order and gives each array formula its cells.
    pub(crate) fn settle_layout(&mut self) {
        let arrays = self.formulas.iter().zip(0..);
        let spills: Vec<_> = arrays
            .filter_map(|(formula, index)| Some((formula.spill?.0, index)))
            .collect();
        for (area, index) in spills {
            for col in area.first.col..=area.last.col {
                for row in area.first.row..=area.last.row {
                    self.set_slot(area.sheet, CellPos::new(row, col), Slot::Spill(index));
                }
            }
            self.set_slot(area.sheet, area.first, Slot::Formula(index));
        }
        for column in self.sheets.iter_mut().flat_map(|sheet| &mut sheet.columns) {
            column.sort();
        }
    }

    pub(crate) fn column(&self, sheet: u32, col: u32) -> Option<&Column> {
        self.sheets.get(sheet as usize)?.columns.get(col as usize)
    }

    pub(crate) fn slot(&self, sheet: u32, pos: CellPos) -> Option<&Slot> {
        self.column(sheet, pos.col)?.get(pos.row)
    }
}

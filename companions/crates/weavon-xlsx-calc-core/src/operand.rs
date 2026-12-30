use std::borrow::Cow;
use std::rc::Rc;

use crate::address::{Area, CellPos};
use crate::coerce::{to_bool, to_number, to_text};
use crate::eval::{Env, Eval, Stop};
use crate::grid::Grid;
use crate::value::{ExcelError, Value};
use crate::workbook::{Column, Slot};

/// What a part of a formula gives before its place decides how to read it.
#[derive(Clone, Debug)]
pub(crate) enum Operand {
    /// One value. The value is never a [`Value::Array`].
    Value(Value),
    Area(Area),
    /// Several areas, as in `(A1:A3,C1:C3)`.
    Union(Rc<[Area]>),
    Grid(Rc<Grid>),
    /// An argument with no text.
    Missing,
}

impl From<f64> for Operand {
    fn from(number: f64) -> Self {
        Self::Value(Value::Number(number))
    }
}

impl From<bool> for Operand {
    fn from(flag: bool) -> Self {
        Self::Value(Value::Bool(flag))
    }
}

impl From<Value> for Operand {
    fn from(value: Value) -> Self {
        Self::Value(value)
    }
}

impl From<Grid> for Operand {
    fn from(grid: Grid) -> Self {
        Self::Grid(Rc::new(grid))
    }
}

impl Operand {
    pub(crate) fn into_value(self) -> Value {
        match self {
            Self::Value(value) => value,
            other => other.as_value().clone(),
        }
    }

    /// The value of an operand that is already reduced to one value.
    pub(crate) fn as_value(&self) -> &Value {
        match self {
            Self::Value(value) => value,
            Self::Grid(grid) => grid.at(0, 0),
            _ => &Value::Empty,
        }
    }

    pub(crate) fn is_missing(&self) -> bool {
        matches!(self, Self::Missing)
    }

    /// The areas of a reference. Another operand is a `#VALUE!` error.
    pub(crate) fn areas(&self) -> Eval<&[Area]> {
        match self {
            Self::Area(area) => Ok(std::slice::from_ref(area)),
            Self::Union(areas) => Ok(areas),
            Self::Value(Value::Error(error)) => Err(Stop::Error(*error)),
            _ => Err(Stop::Error(ExcelError::Value)),
        }
    }

    /// The area of a reference to one rectangle.
    pub(crate) fn area(&self) -> Eval<Area> {
        match self.areas()? {
            [area] => Ok(*area),
            _ => Err(Stop::Error(ExcelError::Value)),
        }
    }
}

/// Random access to the cells of a range or to the elements of an array.
pub(crate) enum View<'v> {
    Area {
        env: &'v Env<'v>,
        area: Area,
        columns: Vec<Option<&'v Column>>,
        stored: u32,
    },
    Grid(Rc<Grid>),
}

impl View<'_> {
    pub(crate) fn rows(&self) -> u32 {
        match self {
            Self::Area { area, .. } => area.rows(),
            Self::Grid(grid) => grid.rows(),
        }
    }

    pub(crate) fn cols(&self) -> u32 {
        match self {
            Self::Area { area, .. } => area.cols(),
            Self::Grid(grid) => grid.cols(),
        }
    }

    /// The rows before the last used one. All later rows have equal values.
    pub(crate) fn stored_rows(&self) -> u32 {
        match self {
            Self::Area { stored, .. } => *stored,
            Self::Grid(grid) => grid.stored_rows(),
        }
    }

    pub(crate) fn at(&self, row: u32, col: u32) -> Eval<&Value> {
        match self {
            Self::Grid(grid) => Ok(grid.at(row, col)),
            Self::Area {
                env, area, columns, ..
            } => {
                let pos = CellPos::new(area.first.row + row, area.first.col + col);
                let column = columns.get(col as usize).copied().flatten();
                match column.and_then(|column| column.get(pos.row)) {
                    Some(slot) => env.slot_value(slot, pos),
                    None => Ok(&Value::Empty),
                }
            }
        }
    }

    /// The number of elements when the view is one row or one column.
    pub(crate) fn vector(&self) -> Option<Vector<'_>> {
        let vertical = self.cols() == 1;
        (vertical || self.rows() == 1).then_some(Vector {
            view: self,
            vertical,
        })
    }
}

/// A view of one row or one column.
#[derive(Clone, Copy)]
pub(crate) struct Vector<'v> {
    view: &'v View<'v>,
    vertical: bool,
}

impl<'v> Vector<'v> {
    /// The first row, or the first column with `vertical`, of a table.
    pub(crate) fn edge(view: &'v View<'v>, vertical: bool) -> Self {
        Self { view, vertical }
    }

    pub(crate) fn is_vertical(self) -> bool {
        self.vertical
    }

    pub(crate) fn len(self) -> u32 {
        if self.vertical {
            self.view.rows()
        } else {
            self.view.cols()
        }
    }

    /// The elements to visit one by one. All later elements are equal.
    pub(crate) fn stored(self) -> u32 {
        if self.vertical {
            self.view.stored_rows()
        } else {
            self.view.cols()
        }
    }

    pub(crate) fn at(self, index: u32) -> Eval<&'v Value> {
        if self.vertical {
            self.view.at(index, 0)
        } else {
            self.view.at(0, index)
        }
    }
}

/// Receives a value and the number of times that it occurs in sequence.
pub(crate) type Visit<'f> = &'f mut dyn FnMut(&Value, u32) -> Eval<()>;

impl<'e> Env<'e> {
    pub(crate) fn view<'v>(&'v self, operand: &Operand) -> Eval<View<'v>>
    where
        'e: 'v,
    {
        let area = match operand {
            Operand::Area(area) if area.sheet == area.last_sheet => *area,
            Operand::Area(_) | Operand::Union(_) => return Err(Stop::Error(ExcelError::Value)),
            Operand::Grid(grid) => return Ok(View::Grid(grid.clone())),
            other => {
                let value = other.as_value().clone();
                return Ok(View::Grid(Rc::new(Grid::column(vec![value]))));
            }
        };
        self.require(&area)?;
        self.spend(u64::from(area.cols()))?;
        let columns: Vec<_> = (area.first.col..=area.last.col)
            .map(|col| self.engine.book.column(area.sheet, col))
            .collect();
        let last = |column: &&Column| {
            let (rows, _) = column.between(area.first.row, area.last.row);
            rows.last().copied()
        };
        let last = columns.iter().flatten().filter_map(last).max();
        Ok(View::Area {
            env: self,
            area,
            columns,
            stored: last.map_or(0, |row| row - area.first.row + 1),
        })
    }

    /// Copies an operand into an array.
    pub(crate) fn grid(&self, operand: &Operand) -> Eval<Rc<Grid>> {
        let view = self.view(operand)?;
        if let View::Grid(grid) = view {
            return Ok(grid);
        }
        let (rows, cols) = (view.stored_rows(), view.cols());
        let cells = self.collect_cells(rows, cols, |row, col| Ok(view.at(row, col)?.clone()))?;
        Ok(Rc::new(Grid::new(view.rows(), cols, cells, Vec::new())))
    }

    /// Visits the values of an operand row by row. Blank cells of a range are
    /// left out.
    pub(crate) fn each(&self, operand: &Operand, visit: Visit<'_>) -> Eval<()> {
        match operand {
            Operand::Value(value) => visit(value, 1),
            Operand::Missing => visit(&Value::Empty, 1),
            Operand::Grid(grid) => {
                self.spend(u64::from(grid.stored_rows()) * u64::from(grid.cols()))?;
                for row in 0..grid.stored_rows() {
                    for col in 0..grid.cols() {
                        visit(grid.at(row, col), 1)?;
                    }
                }
                let repeated = grid.rows() - grid.stored_rows();
                if repeated > 0 {
                    for col in 0..grid.cols() {
                        visit(grid.at(grid.stored_rows(), col), repeated)?;
                    }
                }
                Ok(())
            }
            Operand::Area(area) => self.each_cell(area, &mut |_, pos, slot| {
                visit(self.slot_value(slot, pos)?, 1)
            }),
            Operand::Union(areas) => {
                for area in areas.iter() {
                    self.each(&Operand::Area(*area), visit)?;
                }
                Ok(())
            }
        }
    }

    /// Visits the used cells of an area row by row, with their sheet and slot.
    pub(crate) fn each_cell(
        &self,
        area: &Area,
        visit: &mut dyn FnMut(u32, CellPos, &'e Slot) -> Eval<()>,
    ) -> Eval<()> {
        self.require(area)?;
        for sheet in area.sheet..=area.last_sheet {
            let mut cursors = Vec::new();
            for col in area.first.col..=area.last.col {
                let Some(column) = self.engine.book.column(sheet, col) else {
                    break;
                };
                let (rows, slots) = column.between(area.first.row, area.last.row);
                if !rows.is_empty() {
                    cursors.push((col, rows, slots));
                }
            }
            while let Some(row) = cursors.iter().filter_map(|cursor| cursor.1.first()).min() {
                let row = *row;
                self.spend(cursors.len() as u64)?;
                for (col, rows, slots) in &mut cursors {
                    if let ([first, later_rows @ ..], [slot, later_slots @ ..]) = (*rows, *slots)
                        && *first == row
                    {
                        *rows = later_rows;
                        *slots = later_slots;
                        let pos = CellPos::new(row, *col);
                        visit(sheet, pos, slot)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// The arguments of one function call.
pub(crate) struct Args<'a, 'e> {
    pub(crate) env: &'a Env<'e>,
    pub(crate) list: &'a [Operand],
}

impl<'a> Args<'a, '_> {
    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }

    /// Whether the call has the argument, and the argument has a text.
    pub(crate) fn given(&self, index: usize) -> bool {
        self.list
            .get(index)
            .is_some_and(|operand| !operand.is_missing())
    }

    pub(crate) fn operand(&self, index: usize) -> &'a Operand {
        self.list.get(index).unwrap_or(&Operand::Missing)
    }

    pub(crate) fn value(&self, index: usize) -> &'a Value {
        self.operand(index).as_value()
    }

    pub(crate) fn num(&self, index: usize) -> Eval<f64> {
        Ok(to_number(self.value(index), self.env.dates())?)
    }

    /// The number of an argument, or `default` when the call leaves it out. An
    /// argument with no text between its commas is 0, as in Excel.
    pub(crate) fn num_or(&self, index: usize, default: f64) -> Eval<f64> {
        if index < self.len() {
            self.num(index)
        } else {
            Ok(default)
        }
    }

    /// The whole part of a number, toward 0.
    pub(crate) fn int(&self, index: usize) -> Eval<i64> {
        Ok(self.num(index)?.trunc() as i64)
    }

    pub(crate) fn int_or(&self, index: usize, default: i64) -> Eval<i64> {
        if index < self.len() {
            self.int(index)
        } else {
            Ok(default)
        }
    }

    pub(crate) fn flag_or(&self, index: usize, default: bool) -> Eval<bool> {
        if index < self.len() {
            Ok(to_bool(self.value(index))?)
        } else {
            Ok(default)
        }
    }

    pub(crate) fn text(&self, index: usize) -> Eval<Cow<'a, str>> {
        Ok(to_text(self.value(index))?)
    }

    pub(crate) fn view(&self, index: usize) -> Eval<View<'_>> {
        match self.operand(index) {
            Operand::Value(Value::Error(error)) => Err(Stop::Error(*error)),
            other => self.env.view(other),
        }
    }
}

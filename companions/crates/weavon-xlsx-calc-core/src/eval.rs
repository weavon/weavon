use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;

use crate::address::{Area, CellPos, SheetId};
use crate::ast::{Ast, Binary, Node, NodeId, Unary};
use crate::coerce::{compare, to_number, to_text};
use crate::engine::{Engine, State};
use crate::grid::Grid;
use crate::operand::{Args, Operand};
use crate::refusal::{Budget, CalcRefusal};
use crate::registry::{self, Body};
use crate::value::{ExcelError, Value};
use crate::workbook::{ArrayKind, DateSystem, Slot};

/// The longest text that a cell can hold.
pub(crate) const MAX_TEXT: usize = 32_767;

/// Why an evaluation has no result.
#[derive(Clone, Debug)]
pub(crate) enum Stop {
    /// The result is an Excel error. `IFERROR` and `ISERROR` can catch it.
    Error(ExcelError),
    Refuse(Rc<CalcRefusal>),
    /// The formulas in [`Env::needed`] must be evaluated first.
    Need,
}

impl From<ExcelError> for Stop {
    fn from(error: ExcelError) -> Self {
        Self::Error(error)
    }
}

impl From<CalcRefusal> for Stop {
    fn from(refusal: CalcRefusal) -> Self {
        Self::Refuse(Rc::new(refusal))
    }
}

pub(crate) type Eval<T> = Result<T, Stop>;

/// Turns an Excel error into a value, so that an operand can hold it.
pub(crate) fn settle_error(result: Eval<Operand>) -> Eval<Operand> {
    match result {
        Err(Stop::Error(error)) => Ok(Operand::Value(Value::Error(error))),
        other => other,
    }
}

/// One evaluation of one formula.
pub(crate) struct Env<'e> {
    pub(crate) engine: &'e Engine,
    pub(crate) sheet: u32,
    pub(crate) pos: CellPos,
    steps: Cell<u64>,
    depth: Cell<u32>,
    needed: RefCell<Vec<u32>>,
    active_names: RefCell<Vec<u32>>,
}

impl<'e> Env<'e> {
    pub(crate) fn new(engine: &'e Engine, sheet: u32, pos: CellPos, steps: u64) -> Self {
        Self {
            engine,
            sheet,
            pos,
            steps: Cell::new(steps),
            depth: Cell::new(0),
            needed: RefCell::new(Vec::new()),
            active_names: RefCell::new(Vec::new()),
        }
    }

    pub(crate) fn into_pending(self) -> (Vec<u32>, u64) {
        (self.needed.into_inner(), self.steps.get())
    }

    pub(crate) fn dates(&self) -> DateSystem {
        self.engine.dates()
    }

    /// Takes steps from the budgets.
    pub(crate) fn spend(&self, steps: u64) -> Eval<()> {
        let left = self.steps.get();
        self.steps.set(left.saturating_sub(steps));
        let budget = if left < steps {
            Budget::FormulaSteps
        } else if !self.engine.spend(steps) {
            Budget::TotalSteps
        } else {
            return Ok(());
        };
        Err(CalcRefusal::BudgetExhausted(budget).into())
    }

    /// Checks that an array of this size is permitted.
    pub(crate) fn reserve(&self, rows: u32, cols: u32) -> Eval<()> {
        let cells = u64::from(rows) * u64::from(cols);
        if cells > self.engine.limits.array_cells {
            return Err(CalcRefusal::BudgetExhausted(Budget::ArrayCells).into());
        }
        self.spend(cells)
    }

    /// Checks the size before copying a range or expanding repeated rows.
    pub(crate) fn collect_cells(
        &self,
        rows: u32,
        cols: u32,
        mut element: impl FnMut(u32, u32) -> Eval<Value>,
    ) -> Eval<Vec<Value>> {
        self.reserve(rows, cols)?;
        let mut left = self.engine.limits.text_bytes;
        let mut cells = Vec::with_capacity(rows as usize * cols as usize);
        for row in 0..rows {
            for col in 0..cols {
                let value = element(row, col)?;
                debit_text(&mut left, &value)?;
                cells.push(value);
            }
        }
        Ok(cells)
    }

    /// Evaluates a formula of the workbook by the rules of its kind.
    pub(crate) fn stored_result(
        &self,
        ast: &Rc<Ast>,
        spill: Option<(Area, ArrayKind)>,
    ) -> Eval<Value> {
        match spill {
            Some((area, kind)) => self.array_result(ast, area, kind),
            None => self.cell_result(ast),
        }
    }

    /// Evaluates a formula for its own cell. A range gives the cell that is in
    /// the row or the column of the formula.
    fn cell_result(&self, ast: &Rc<Ast>) -> Eval<Value> {
        let operand = self.eval(ast, ast.root, false)?;
        let value = match self.scalar(operand, false)? {
            Operand::Grid(grid) => grid.at(0, 0).clone(),
            other => other.into_value(),
        };
        finished(value)
    }

    /// Evaluates a formula that no cell holds. An array stays an array.
    pub(crate) fn free_result(&self, ast: &Rc<Ast>) -> Eval<Value> {
        let operand = self.eval(ast, ast.root, true)?;
        match self.scalar(operand, true)? {
            Operand::Grid(grid) => self.materialize(&grid, grid.rows(), grid.cols()),
            other => {
                let value = finished(other.into_value())?;
                let mut left = self.engine.limits.text_bytes;
                debit_text(&mut left, &value)?;
                Ok(value)
            }
        }
    }

    /// Evaluates an array formula and fits its result into the cells it fills.
    fn array_result(&self, ast: &Rc<Ast>, area: Area, kind: ArrayKind) -> Eval<Value> {
        let operand = settle_error(self.eval(ast, ast.root, true))?;
        let grid = self.grid(&operand)?;
        let same_size = (grid.rows(), grid.cols()) == (area.rows(), area.cols());
        if kind == ArrayKind::Dynamic && !same_size {
            return Err(CalcRefusal::ArraySize.into());
        }
        self.materialize(&grid, area.rows(), area.cols())
    }

    fn materialize(&self, grid: &Grid, rows: u32, cols: u32) -> Eval<Value> {
        self.reserve(rows, cols)?;
        let mut left = self.engine.limits.text_bytes;
        let mut result = Vec::with_capacity(rows as usize);
        for row in 0..rows {
            let mut line = Vec::with_capacity(cols as usize);
            for col in 0..cols {
                let value = grid.broadcast(row, col);
                debit_text(&mut left, value)?;
                line.push(if *value == Value::Empty {
                    Value::Number(0.0)
                } else {
                    value.clone()
                });
            }
            result.push(line);
        }
        Ok(Value::Array(result))
    }

    /// Reads a cell. A formula with no value yet stops the evaluation.
    pub(crate) fn read(&self, sheet: u32, pos: CellPos) -> Eval<&'e Value> {
        match self.engine.book.slot(sheet, pos) {
            Some(slot) => self.slot_value(slot, pos),
            None => Ok(&Value::Empty),
        }
    }

    pub(crate) fn slot_value(&self, slot: &'e Slot, pos: CellPos) -> Eval<&'e Value> {
        let formula = match slot {
            Slot::Value(value) => return Ok(value),
            Slot::Formula(formula) | Slot::Spill(formula) => *formula,
        };
        match self.engine.state(formula) {
            State::Done(value) => Ok(self.engine.element(formula, value, pos)),
            State::Refused(refusal) => Err(self.precedent(formula, refusal)),
            State::Pending | State::Active { .. } => {
                self.needed.borrow_mut().push(formula);
                Err(Stop::Need)
            }
        }
    }

    fn precedent(&self, formula: u32, refusal: &Rc<CalcRefusal>) -> Stop {
        let origin = self.engine.formula(formula);
        match (&**refusal, origin) {
            (CalcRefusal::Precedent { .. }, _) | (_, None) => Stop::Refuse(refusal.clone()),
            (cause, Some(origin)) => CalcRefusal::Precedent {
                sheet: SheetId(origin.sheet),
                cell: origin.pos,
                cause: Box::new(cause.clone()),
            }
            .into(),
        }
    }

    /// Makes sure that each formula in an area has a value or a refusal. All
    /// missing ones are recorded together, so the evaluation stops only once.
    pub(crate) fn require(&self, area: &Area) -> Eval<()> {
        let mut needed = Vec::new();
        for sheet in area.sheet..=area.last_sheet {
            for col in area.first.col..=area.last.col {
                let Some(column) = self.engine.book.column(sheet, col) else {
                    break;
                };
                if !self.engine.has_unsettled(sheet, col) {
                    continue;
                }
                let (rows, slots) = column.between(area.first.row, area.last.row);
                self.spend(rows.len() as u64)?;
                for (row, slot) in rows.iter().zip(slots) {
                    if let Slot::Formula(formula) | Slot::Spill(formula) = slot {
                        let state = self.engine.state(*formula);
                        if matches!(state, State::Pending | State::Active { .. }) {
                            needed.push((*row, *formula));
                        }
                    }
                }
            }
        }
        if needed.is_empty() {
            return Ok(());
        }
        needed.sort_by_key(|entry| entry.0);
        self.needed
            .borrow_mut()
            .extend(needed.iter().map(|entry| entry.1));
        Err(Stop::Need)
    }

    /// Evaluates a node. With `array` set, a range where one value is expected
    /// gives all its cells, as in an array formula.
    pub(crate) fn eval(&self, ast: &Rc<Ast>, id: NodeId, array: bool) -> Eval<Operand> {
        self.spend(1)?;
        let depth = self.depth.get();
        if depth >= self.engine.limits.depth {
            return Err(CalcRefusal::BudgetExhausted(Budget::Depth).into());
        }
        self.depth.set(depth + 1);
        let result = self.eval_node(ast, id, array);
        self.depth.set(depth);
        result
    }

    fn eval_node(&self, ast: &Rc<Ast>, id: NodeId, array: bool) -> Eval<Operand> {
        match ast.node(id) {
            Node::Number(number) => Ok(Operand::from(*number)),
            Node::Text(text) => Ok(Operand::Value(Value::Text(text.to_string()))),
            Node::Bool(flag) => Ok(Operand::from(*flag)),
            Node::Error(error) => Ok(Operand::Value(Value::Error(*error))),
            Node::Missing => Ok(Operand::Missing),
            Node::Array(grid) => {
                self.reserve(grid.rows(), grid.cols())?;
                Ok(Operand::Grid(grid.clone()))
            }
            Node::Reference(reference) => {
                Ok(Operand::Area(reference.resolve(self.sheet, self.pos)))
            }
            Node::Name(None) => Ok(Operand::Value(Value::Error(ExcelError::Name))),
            Node::Name(Some(definition)) => {
                if self.active_names.borrow().contains(definition) {
                    return Err(CalcRefusal::Cycle.into());
                }
                let named = self.engine.ast(*definition).map_err(Stop::Refuse)?;
                self.active_names.borrow_mut().push(*definition);
                let result = self.eval(&named, named.root, array);
                self.active_names.borrow_mut().pop();
                settle_error(result)
            }
            Node::Unary(operator, child) => {
                let operand = self.eval(ast, *child, array)?;
                settle_error(self.unary(*operator, operand, array))
            }
            Node::Binary(..) => self.chain(ast, id, array),
            Node::Call {
                function,
                first,
                count,
            } => {
                let arguments = ast.call_arguments(*first, *count);
                settle_error(self.call(ast, *function, arguments, array))
            }
            Node::Refused(refusal) => Err(Stop::Refuse(refusal.clone())),
        }
    }

    /// Evaluates a chain such as `A1+A2+A3` in a loop. A formula can have
    /// thousands of operators, and each one would take a stack frame.
    fn chain(&self, ast: &Rc<Ast>, id: NodeId, array: bool) -> Eval<Operand> {
        let mut pending = Vec::new();
        let mut leftmost = id;
        while let Node::Binary(operator, left, right) = ast.node(leftmost) {
            pending.push((*operator, *right));
            leftmost = *left;
        }
        self.spend(pending.len() as u64)?;
        let mut result = self.eval(ast, leftmost, array)?;
        while let Some((operator, right)) = pending.pop() {
            let right = self.eval(ast, right, array)?;
            let snap = ast.snaps && pending.is_empty();
            result = settle_error(self.binary(operator, result, right, array, snap))?;
        }
        Ok(result)
    }

    fn unary(&self, operator: Unary, operand: Operand, array: bool) -> Eval<Operand> {
        let operand = self.scalar(operand, array)?;
        self.broadcast(&[operand], &|_| true, &|operands| {
            let value = operands[0].as_value();
            Ok(match operator {
                Unary::Plus if matches!(value, Value::Text(_)) => {
                    return Err(CalcRefusal::UnaryPlusOnText.into());
                }
                Unary::Plus => Operand::Value(value.clone()),
                Unary::Minus => number(-to_number(value, self.dates())?)?,
                Unary::Percent => number(to_number(value, self.dates())? / 100.0)?,
            })
        })
    }

    fn binary(
        &self,
        operator: Binary,
        left: Operand,
        right: Operand,
        array: bool,
        snap: bool,
    ) -> Eval<Operand> {
        if matches!(operator, Binary::Range | Binary::Intersect | Binary::Union) {
            return self.join(operator, &left, &right);
        }
        let operands = [self.scalar(left, array)?, self.scalar(right, array)?];
        if let [Operand::Value(left), Operand::Value(right)] = &operands {
            return self.operate(operator, left, right, snap);
        }
        self.broadcast(&operands, &|_| true, &|pair| {
            self.operate(operator, pair[0].as_value(), pair[1].as_value(), snap)
        })
    }

    fn operate(&self, operator: Binary, left: &Value, right: &Value, snap: bool) -> Eval<Operand> {
        let holds = |test: fn(Ordering) -> bool| {
            for operand in [left, right] {
                if let Value::Error(error) = operand {
                    return Err(Stop::Error(*error));
                }
            }
            Ok(Operand::from(test(compare(left, right))))
        };
        match operator {
            Binary::Equal => return holds(Ordering::is_eq),
            Binary::NotEqual => return holds(Ordering::is_ne),
            Binary::Less => return holds(Ordering::is_lt),
            Binary::LessEqual => return holds(Ordering::is_le),
            Binary::Greater => return holds(Ordering::is_gt),
            Binary::GreaterEqual => return holds(Ordering::is_ge),
            Binary::Concat => {
                let mut text = to_text(left)?.into_owned();
                text.push_str(&to_text(right)?);
                return self.text(text);
            }
            _ => {}
        }
        let (a, b) = (
            to_number(left, self.dates())?,
            to_number(right, self.dates())?,
        );
        number(match operator {
            Binary::Add if snap => snap_to_zero(a + b, a, b),
            Binary::Subtract if snap => snap_to_zero(a - b, a, b),
            Binary::Add => a + b,
            Binary::Subtract => a - b,
            Binary::Multiply => a * b,
            Binary::Divide if b == 0.0 => return Err(Stop::Error(ExcelError::Div0)),
            Binary::Divide => a / b,
            _ => power(a, b)?,
        })
    }

    /// Makes a reference from two references.
    fn join(&self, operator: Binary, left: &Operand, right: &Operand) -> Eval<Operand> {
        let left = left.areas()?;
        let right = right.areas()?;
        let mut joined = Vec::new();
        match operator {
            Binary::Union => joined.extend(left.iter().chain(right)),
            Binary::Range => {
                let (Some(first), Some(last)) = (left.first(), right.first()) else {
                    return Err(Stop::Error(ExcelError::Ref));
                };
                if first.sheet != last.sheet {
                    return Err(Stop::Error(ExcelError::Value));
                }
                let area = Area::span(first.sheet, first.first, first.last);
                let corner = |pick: fn(u32, u32) -> u32, a: CellPos, b: CellPos| {
                    CellPos::new(pick(a.row, b.row), pick(a.col, b.col))
                };
                joined.push(Area {
                    first: corner(u32::min, area.first, last.first),
                    last: corner(u32::max, area.last, last.last),
                    ..area
                });
            }
            _ => {
                self.spend(left.len() as u64 * right.len() as u64)?;
                let pairs = left
                    .iter()
                    .flat_map(|a| right.iter().map(move |b| a.intersect(b)));
                joined.extend(pairs.flatten());
                if joined.is_empty() {
                    return Err(Stop::Error(ExcelError::Null));
                }
            }
        }
        self.spend(joined.len() as u64)?;
        Ok(match joined.as_slice() {
            [area] => Operand::Area(*area),
            _ => Operand::Union(joined.into()),
        })
    }

    /// Reads the one value that a place for a value takes from an operand. With
    /// `array` set, a range gives an array instead.
    pub(crate) fn scalar(&self, operand: Operand, array: bool) -> Eval<Operand> {
        let area = match operand {
            Operand::Area(area) => area,
            Operand::Union(_) => return Err(Stop::Error(ExcelError::Value)),
            other => return Ok(other),
        };
        if area.is_cell() {
            return Ok(Operand::Value(self.read(area.sheet, area.first)?.clone()));
        }
        if area.sheet != area.last_sheet {
            return Err(Stop::Error(ExcelError::Value));
        }
        if array {
            return self.grid(&Operand::Area(area)).map(Operand::Grid);
        }
        let CellPos { row, col } = self.pos;
        let in_rows = (area.first.row..=area.last.row).contains(&row);
        let in_cols = (area.first.col..=area.last.col).contains(&col);
        let pos = if area.cols() == 1 && in_rows {
            CellPos::new(row, area.first.col)
        } else if area.rows() == 1 && in_cols {
            CellPos::new(area.first.row, col)
        } else {
            return Err(Stop::Error(ExcelError::Value));
        };
        Ok(Operand::Value(self.read(area.sheet, pos)?.clone()))
    }

    fn call(
        &self,
        ast: &Rc<Ast>,
        function: u16,
        arguments: &[NodeId],
        array: bool,
    ) -> Eval<Operand> {
        let Some(definition) = registry::get(function) else {
            return Err(Stop::Error(ExcelError::Name));
        };
        let (parameters, run) = match definition.body {
            Body::Volatile => {
                let name = definition.name.to_owned();
                return Err(CalcRefusal::Volatile { name }.into());
            }
            Body::Lazy(run) => {
                return run(&Lazy {
                    env: self,
                    ast,
                    arguments,
                    array,
                });
            }
            Body::Eager(parameters, run) => (parameters, run),
        };
        let mut operands = Vec::with_capacity(arguments.len());
        let mut lifts = false;
        for (index, id) in arguments.iter().enumerate() {
            let class = registry::class(parameters, index);
            let array = array || class == b'a';
            let mut operand = self.eval(ast, *id, array)?;
            if let (b'a', Operand::Value(Value::Error(error))) = (class, &operand) {
                return Err(Stop::Error(*error));
            }
            if matches!(class, b'v' | b'e') {
                operand = settle_error(self.scalar(operand, array))?;
                if let (b'v', Operand::Value(Value::Error(error))) = (class, &operand) {
                    return Err(Stop::Error(*error));
                }
                lifts |= matches!(operand, Operand::Grid(_));
            }
            operands.push(operand);
        }
        let run = |list: &[Operand]| run(&Args { env: self, list });
        if !lifts {
            return run(&operands);
        }
        let scalar = |index| matches!(registry::class(parameters, index), b'v' | b'e');
        self.broadcast(&operands, &scalar, &|list| {
            for (index, operand) in list.iter().enumerate() {
                if let Operand::Value(Value::Error(error)) = operand
                    && registry::class(parameters, index) == b'v'
                {
                    return Err(Stop::Error(*error));
                }
            }
            run(list)
        })
    }

    /// Calls `run` for each element of the arrays among the operands that
    /// `scalar` selects, and collects the results in an array.
    pub(crate) fn broadcast(
        &self,
        operands: &[Operand],
        scalar: &dyn Fn(usize) -> bool,
        run: &dyn Fn(&[Operand]) -> Eval<Operand>,
    ) -> Eval<Operand> {
        let (mut rows, mut cols, mut found) = (1, 1, false);
        let grid = |index: usize| match operands.get(index) {
            Some(Operand::Grid(grid)) if scalar(index) => Some(grid),
            _ => None,
        };
        for grid in (0..operands.len()).filter_map(grid) {
            rows = rows.max(grid.rows());
            cols = cols.max(grid.cols());
            found = true;
        }
        if !found {
            return run(operands);
        }
        let mut stored = 1;
        for grid in (0..operands.len()).filter_map(grid) {
            stored = stored.max(match grid.rows() {
                1 => 1,
                height if height < rows => height,
                _ => grid.stored_rows(),
            });
        }
        let mut list = operands.to_vec();
        let mut element = |row, col| -> Eval<Value> {
            for (index, operand) in list.iter_mut().enumerate() {
                if let Some(grid) = grid(index) {
                    *operand = Operand::Value(grid.broadcast(row, col).clone());
                }
            }
            match settle_error(run(&list))? {
                Operand::Grid(grid) => Ok(grid.at(0, 0).clone()),
                other => match settle_error(self.scalar(other, false))? {
                    Operand::Value(value) => Ok(value),
                    _ => Ok(Value::Empty),
                },
            }
        };
        let cells = self.collect_cells(stored, cols, &mut element)?;
        let tail = if stored < rows {
            self.collect_cells(1, cols, |_, col| element(stored, col))?
        } else {
            Vec::new()
        };
        Ok(Operand::Grid(Rc::new(Grid::new(rows, cols, cells, tail))))
    }

    /// Checks the length of a text that a formula made.
    pub(crate) fn text(&self, text: String) -> Eval<Operand> {
        self.spend(text.len() as u64 / 16)?;
        let long = text.len() > MAX_TEXT && text.encode_utf16().count() > MAX_TEXT;
        if long {
            return Err(Stop::Error(ExcelError::Value));
        }
        Ok(Operand::Value(Value::Text(text)))
    }
}

/// The arguments of a function that decides which of them to evaluate.
pub(crate) struct Lazy<'a, 'e> {
    pub(crate) env: &'a Env<'e>,
    ast: &'a Rc<Ast>,
    arguments: &'a [NodeId],
    array: bool,
}

impl Lazy<'_, '_> {
    pub(crate) fn len(&self) -> usize {
        self.arguments.len()
    }

    /// Evaluates an argument that can be a reference. An argument that is not
    /// there is [`Operand::Missing`].
    pub(crate) fn operand(&self, index: usize) -> Eval<Operand> {
        match self.arguments.get(index) {
            Some(id) => self.env.eval(self.ast, *id, self.array),
            None => Ok(Operand::Missing),
        }
    }

    /// Evaluates an argument where one value is expected.
    pub(crate) fn scalar(&self, index: usize) -> Eval<Operand> {
        settle_error(self.env.scalar(self.operand(index)?, self.array))
    }
}

fn debit_text(left: &mut u64, value: &Value) -> Eval<()> {
    if let Value::Text(text) = value {
        *left = left
            .checked_sub(text.len() as u64)
            .ok_or(CalcRefusal::BudgetExhausted(Budget::TextBytes))?;
    }
    Ok(())
}

/// Makes a value that a cell can hold. A blank becomes 0.
fn finished(value: Value) -> Eval<Value> {
    Ok(match value {
        Value::Empty => Value::Number(0.0),
        Value::Error(error) => return Err(Stop::Error(error)),
        other => other,
    })
}

/// Makes a number operand, or `#NUM!` when the number is not finite.
pub(crate) fn number(number: f64) -> Eval<Operand> {
    if number.is_finite() {
        // Excel has no negative zero.
        Ok(Operand::from(number + 0.0))
    } else {
        Err(Stop::Error(ExcelError::Num))
    }
}

pub(crate) fn power(base: f64, exponent: f64) -> Result<f64, ExcelError> {
    if base == 0.0 && exponent == 0.0 {
        return Err(ExcelError::Num);
    }
    if base == 0.0 && exponent < 0.0 {
        return Err(ExcelError::Div0);
    }
    Ok(base.powf(exponent))
}

/// Excel shows 0 when the last operation of a formula is a sum or a difference
/// whose result is only the rounding error of its operands.
fn snap_to_zero(result: f64, a: f64, b: f64) -> f64 {
    const NEGLIGIBLE: f64 = 1.0 / (1_u64 << 49) as f64;
    if result.abs() < a.abs().max(b.abs()) * NEGLIGIBLE {
        0.0
    } else {
        result
    }
}

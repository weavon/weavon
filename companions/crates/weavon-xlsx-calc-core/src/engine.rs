use std::cell::{Cell, OnceCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::address::{CellPos, SheetId};
use crate::ast::Ast;
use crate::eval::{Env, Eval, Stop};
use crate::parser::{Names, parse};
use crate::refusal::{Budget, CalcRefusal, Limits};
use crate::value::Value;
use crate::workbook::{DateSystem, FormulaCell, Sheet, Slot, Workbook};

const NONE: u32 = u32::MAX;

#[derive(Clone, Debug)]
pub(crate) enum State {
    /// No evaluation of the formula has started.
    Pending,
    /// An evaluation stopped because it needs the cells above it on the stack.
    Active {
        steps_left: u64,
    },
    Done(Value),
    Refused(Rc<CalcRefusal>),
}

/// The neighbours of a formula on the stack of formulas to evaluate.
#[derive(Clone, Copy, Debug)]
struct Link {
    below: u32,
    above: u32,
    queued: bool,
}

/// The formulas that wait for a value. A formula is on the stack at most one
/// time, so the stack never holds more entries than the workbook has formulas.
#[derive(Debug)]
struct Stack {
    links: Vec<Link>,
    top: u32,
}

impl Stack {
    fn new(formulas: usize) -> Self {
        let link = Link {
            below: NONE,
            above: NONE,
            queued: false,
        };
        Self {
            links: vec![link; formulas],
            top: NONE,
        }
    }

    fn remove(&mut self, formula: u32) {
        let link = self.links[formula as usize];
        if !link.queued {
            return;
        }
        if link.below != NONE {
            self.links[link.below as usize].above = link.above;
        }
        if link.above == NONE {
            self.top = link.below;
        } else {
            self.links[link.above as usize].below = link.below;
        }
        self.links[formula as usize].queued = false;
    }

    /// Puts a formula on top, and takes it away from a lower place.
    fn raise(&mut self, formula: u32) {
        self.remove(formula);
        if self.top != NONE {
            self.links[self.top as usize].above = formula;
        }
        self.links[formula as usize] = Link {
            below: self.top,
            above: NONE,
            queued: true,
        };
        self.top = formula;
    }

    fn below(&self, formula: u32) -> u32 {
        self.links[formula as usize].below
    }
}

type Parsed = OnceCell<Result<Rc<Ast>, Rc<CalcRefusal>>>;

/// Calculates the formulas of a [`Workbook`].
///
/// The engine evaluates a formula when something asks for its value. The
/// formulas that it reads are evaluated first, in the order that the formula
/// reads them, on a stack that does not use the stack of the thread.
#[derive(Debug)]
pub struct Engine {
    pub(crate) book: Workbook,
    pub(crate) limits: Limits,
    sheets: HashMap<String, u32>,
    names: HashMap<(Option<u32>, String), u32>,
    parsed: Vec<Parsed>,
    states: Vec<State>,
    /// The formula cells with no state yet, for each column of each sheet.
    unsettled: Vec<Vec<u32>>,
    stack: Stack,
    steps_left: Cell<u64>,
    text_left: u64,
}

impl Names for Engine {
    fn sheet(&self, name: &str) -> Option<u32> {
        self.sheets.get(&name.to_lowercase()).copied()
    }

    fn defined(&self, scope: Option<u32>, name: &str) -> Option<u32> {
        let name = name.to_lowercase();
        let local = scope.and_then(|sheet| self.names.get(&(Some(sheet), name.clone())));
        local
            .or_else(|| self.names.get(&(None, name.clone())))
            .copied()
    }
}

impl Engine {
    /// Makes an engine with the default [`Limits`].
    pub fn new(book: Workbook) -> Self {
        Self::with_limits(book, Limits::default())
    }

    /// Makes an engine with the given limits.
    pub fn with_limits(mut book: Workbook, limits: Limits) -> Self {
        let limits = Limits {
            depth: limits.depth.min(96),
            ..limits
        };
        book.settle_layout();
        let sheets = (0..).zip(&book.sheets).collect::<Vec<_>>();
        let names = book.names.iter().rev();
        Self {
            limits,
            sheets: sheets
                .into_iter()
                .rev()
                .map(|(id, sheet)| (sheet.name.to_lowercase(), id))
                .collect(),
            names: names
                .map(|name| ((name.scope, name.name.to_lowercase()), name.definition))
                .collect(),
            parsed: vec![OnceCell::new(); book.definitions.len()],
            states: vec![State::Pending; book.formulas.len()],
            unsettled: book.sheets.iter().map(Sheet::formula_counts).collect(),
            stack: Stack::new(book.formulas.len()),
            steps_left: Cell::new(limits.total_steps),
            text_left: limits.text_bytes,
            book,
        }
    }

    pub(crate) fn dates(&self) -> DateSystem {
        self.book.dates
    }

    /// Returns the value of a cell. A formula, and each formula that it needs,
    /// is evaluated one time.
    ///
    /// # Errors
    ///
    /// Returns the reason when the cell holds a formula that has no value. An
    /// Excel error such as `#N/A` is a value, not a refusal.
    pub fn value(&mut self, sheet: SheetId, cell: CellPos) -> Result<Value, CalcRefusal> {
        let (Some(Slot::Formula(formula)) | Some(Slot::Spill(formula))) =
            self.book.slot(sheet.0, cell)
        else {
            return Ok(match self.book.slot(sheet.0, cell) {
                Some(Slot::Value(value)) => value.clone(),
                _ => Value::Empty,
            });
        };
        let formula = *formula;
        self.settle(formula);
        match &self.states[formula as usize] {
            State::Done(value) => Ok(self.element(formula, value, cell).clone()),
            State::Refused(refusal) => Err((**refusal).clone()),
            State::Pending | State::Active { .. } => Err(CalcRefusal::Cycle),
        }
    }

    /// Evaluates a formula that is not in the workbook, as if a user typed it in
    /// `cell` in a version of Excel with dynamic arrays. An array result comes
    /// back complete.
    ///
    /// # Errors
    ///
    /// Returns the reason when the formula has no value.
    pub fn evaluate(
        &mut self,
        sheet: SheetId,
        cell: CellPos,
        text: &str,
    ) -> Result<Value, CalcRefusal> {
        let ast = Rc::new(parse(text, cell, Some(sheet.0), self, self.limits.depth)?);
        self.retry(sheet.0, cell, |env| env.free_result(&ast))
    }

    /// Evaluates the formula of a cell again from the values that the cells it
    /// reads have now, and does not keep the result. Returns `None` when the
    /// cell has no formula of its own.
    pub fn evaluate_again(
        &mut self,
        sheet: SheetId,
        cell: CellPos,
    ) -> Option<Result<Value, CalcRefusal>> {
        let Some(Slot::Formula(formula)) = self.book.slot(sheet.0, cell) else {
            return None;
        };
        let formula = self.book.formulas[*formula as usize];
        Some(match self.ast(formula.definition) {
            Ok(ast) => self.retry(sheet.0, cell, |env| env.stored_result(&ast, formula.spill)),
            Err(refusal) => Err((*refusal).clone()),
        })
    }

    /// Runs an evaluation again after each stop for a formula with no value yet.
    fn retry(
        &mut self,
        sheet: u32,
        cell: CellPos,
        run: impl Fn(&Env<'_>) -> Eval<Value>,
    ) -> Result<Value, CalcRefusal> {
        let mut steps = self.limits.formula_steps;
        loop {
            let env = Env::new(self, sheet, cell, steps);
            let result = run(&env);
            let (needed, left) = env.into_pending();
            steps = left;
            match result {
                Ok(value) => return Ok(value),
                Err(Stop::Error(error)) => return Ok(Value::Error(error)),
                Err(Stop::Refuse(refusal)) => return Err((*refusal).clone()),
                Err(Stop::Need) => needed.into_iter().for_each(|formula| self.settle(formula)),
            }
        }
    }

    /// Evaluates a formula and all formulas that it needs.
    fn settle(&mut self, formula: u32) {
        if matches!(self.states[formula as usize], State::Pending) {
            self.stack.raise(formula);
        }
        while self.stack.top != NONE {
            let top = self.stack.top;
            let steps = match self.states[top as usize] {
                State::Active { steps_left } => steps_left,
                _ => self.limits.formula_steps,
            };
            let cell = self.book.formulas[top as usize];
            let (result, needed, steps_left) = self.attempt(&cell, steps);
            match result {
                Err(Stop::Need) => {
                    self.states[top as usize] = State::Active { steps_left };
                    let active =
                        |id: &u32| matches!(self.states[*id as usize], State::Active { .. });
                    if let Some(repeated) = needed.iter().copied().find(active) {
                        self.refuse_cycle(repeated);
                    } else {
                        // The first needed cell goes on top, so it is evaluated first.
                        needed.iter().rev().for_each(|id| self.stack.raise(*id));
                    }
                }
                Err(Stop::Refuse(refusal)) => self.finish(top, State::Refused(refusal)),
                Err(Stop::Error(error)) => self.finish(top, State::Done(Value::Error(error))),
                Ok(value) => {
                    let state = self.charge_text(value);
                    self.finish(top, state);
                }
            }
        }
    }

    fn attempt(&self, cell: &FormulaCell, steps: u64) -> (Result<Value, Stop>, Vec<u32>, u64) {
        let ast = match self.ast(cell.definition) {
            Ok(ast) => ast,
            Err(refusal) => return (Err(Stop::Refuse(refusal)), Vec::new(), steps),
        };
        let env = Env::new(self, cell.sheet, cell.pos, steps);
        let result = env.stored_result(&ast, cell.spill);
        let (needed, left) = env.into_pending();
        (result, needed, left)
    }

    /// Refuses the formulas from the top of the stack down to `last`, where each
    /// one waits for the one above it.
    fn refuse_cycle(&mut self, last: u32) {
        let mut at = self.stack.top;
        while at != NONE {
            let below = self.stack.below(at);
            if matches!(self.states[at as usize], State::Active { .. }) {
                self.finish(at, State::Refused(Rc::new(CalcRefusal::Cycle)));
            }
            if at == last {
                break;
            }
            at = below;
        }
    }

    fn charge_text(&mut self, value: Value) -> State {
        let length = |value: &Value| match value {
            Value::Text(text) => text.len() as u64,
            _ => 0,
        };
        let bytes = match &value {
            Value::Array(rows) => rows.iter().flatten().map(length).sum(),
            other => length(other),
        };
        match self.text_left.checked_sub(bytes) {
            Some(left) => {
                self.text_left = left;
                State::Done(value)
            }
            None => State::Refused(Rc::new(CalcRefusal::BudgetExhausted(Budget::TextBytes))),
        }
    }

    fn finish(&mut self, formula: u32, state: State) {
        self.stack.remove(formula);
        let settled = |state: &State| matches!(state, State::Done(_) | State::Refused(_));
        if !settled(&self.states[formula as usize]) {
            let cell = self.book.formulas[formula as usize];
            let area = cell.area();
            if let Some(columns) = self.unsettled.get_mut(cell.sheet as usize) {
                let filled = columns.iter_mut().take(area.last.col as usize + 1);
                for count in filled.skip(area.first.col as usize) {
                    *count = count.saturating_sub(area.rows());
                }
            }
        }
        self.states[formula as usize] = state;
    }

    pub(crate) fn ast(&self, definition: u32) -> Result<Rc<Ast>, Rc<CalcRefusal>> {
        let (Some(slot), Some(source)) = (
            self.parsed.get(definition as usize),
            self.book.definitions.get(definition as usize),
        ) else {
            return Err(Rc::new(CalcRefusal::Malformed { offset: 0 }));
        };
        let read = || {
            parse(
                &source.text,
                source.base,
                source.sheet,
                self,
                self.limits.depth,
            )
            .map(Rc::new)
            .map_err(Rc::new)
        };
        slot.get_or_init(read).clone()
    }

    pub(crate) fn state(&self, formula: u32) -> &State {
        self.states.get(formula as usize).unwrap_or(&State::Pending)
    }

    pub(crate) fn formula(&self, formula: u32) -> Option<&FormulaCell> {
        self.book.formulas.get(formula as usize)
    }

    /// Whether the column has a formula cell with no value and no refusal.
    pub(crate) fn has_unsettled(&self, sheet: u32, col: u32) -> bool {
        let column = self
            .unsettled
            .get(sheet as usize)
            .and_then(|columns| columns.get(col as usize));
        column.is_some_and(|count| *count > 0)
    }

    /// Returns the part of a formula's value that stands in `cell`.
    pub(crate) fn element<'v>(&self, formula: u32, value: &'v Value, cell: CellPos) -> &'v Value {
        let Value::Array(rows) = value else {
            return value;
        };
        let first = self.formula(formula).map_or(cell, |formula| formula.pos);
        let row = cell.row.saturating_sub(first.row) as usize;
        let col = cell.col.saturating_sub(first.col) as usize;
        rows.get(row)
            .and_then(|row| row.get(col))
            .unwrap_or(&Value::Empty)
    }

    /// Returns the number of steps charged to this engine, including retries.
    pub fn steps_used(&self) -> u64 {
        self.limits.total_steps - self.steps_left.get()
    }

    /// Takes steps from the budget of the engine.
    pub(crate) fn spend(&self, steps: u64) -> bool {
        let left = self.steps_left.get();
        self.steps_left.set(left.saturating_sub(steps));
        left >= steps
    }
}

/// Checks individual formulas against supplied inputs. A probe cannot supply
/// cached results to [`Engine::value`].
pub struct FormulaProbe(Engine);

impl FormulaProbe {
    /// Creates a separate engine for the comparison.
    pub fn new(book: Workbook) -> Self {
        Self(Engine::new(book))
    }

    /// Supplies the value of a precedent for this comparison only.
    pub fn assume(&mut self, sheet: SheetId, cell: CellPos, value: Value) {
        if let Some(Slot::Formula(formula)) = self.0.book.slot(sheet.0, cell) {
            self.0.finish(*formula, State::Done(value));
        }
    }

    /// Computes the formula itself, even if the caller supplied its saved value.
    /// Returns `None` when the cell has no formula.
    pub fn evaluate_again(
        &mut self,
        sheet: SheetId,
        cell: CellPos,
    ) -> Option<Result<Value, CalcRefusal>> {
        self.0.evaluate_again(sheet, cell)
    }
}

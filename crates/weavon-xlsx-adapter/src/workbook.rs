//! The cells of a workbook, and the step that applies the report of an engine.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use crate::cell::{Cell, CellContent, CellValue, FormulaState};
use crate::classify::{Precedents, classify};
use crate::dependents::{Area, Node, refusal_origins};
use crate::position::{CellAddress, CellPos, Reference};
use crate::refusal::{Refusal, RefusalReason, UnevaluatedCause};

/// The cells of a sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    name: String,
    /// The cells, in row order.
    pub cells: BTreeMap<CellPos, Cell>,
}

impl Sheet {
    /// Returns a sheet with no cells.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            cells: BTreeMap::new(),
        }
    }

    /// Returns the name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// The sheets of a workbook.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Workbook {
    sheets: Vec<Sheet>,
    calculation: Calculation,
}

type CellKey = (usize, CellPos);

#[derive(Debug, Clone, PartialEq, Default)]
enum Calculation {
    #[default]
    Loaded,
    Dirty,
    Settled(Vec<(CellKey, RefusalReason)>),
}

fn map_get<V>(entries: &[(CellKey, V)], key: CellKey) -> Option<&V> {
    let idx = entries.binary_search_by_key(&key, |(k, _)| *k).ok()?;
    entries.get(idx).map(|(_, value)| value)
}

fn normalize_latest<V>(entries: &mut Vec<(CellKey, V)>) {
    entries.sort_by_key(|(k, _)| *k);
    let mut write = 0usize;
    for read in 0..entries.len() {
        if write > 0 && entries[write - 1].0 == entries[read].0 {
            entries.swap(write - 1, read);
        } else {
            if write != read {
                entries.swap(write, read);
            }
            write += 1;
        }
    }
    entries.truncate(write);
}

/// An editor for the cells of a sheet. The workbook owns the sheet name.
pub struct SheetMut<'a> {
    /// Edits invalidate formula results on all sheets.
    pub cells: CellsMut<'a>,
}

impl SheetMut<'_> {
    /// Returns the sheet name with its original case.
    pub fn name(&self) -> &str {
        self.cells.book.sheets[self.cells.index].name()
    }
}

/// Cell edits on a sheet in a workbook.
pub struct CellsMut<'a> {
    book: &'a mut Workbook,
    index: usize,
}

impl CellsMut<'_> {
    /// Sets a cell and returns the previous cell. Formulas need a new calculation.
    pub fn insert(&mut self, pos: CellPos, mut cell: Cell) -> Option<Cell> {
        invalidate_cell(&mut cell);
        let old = self.book.sheets[self.index].cells.insert(pos, cell);
        self.book.invalidate();
        old
    }

    /// Removes a cell and returns it if it exists.
    pub fn remove(&mut self, pos: &CellPos) -> Option<Cell> {
        let old = self.book.sheets[self.index].cells.remove(pos)?;
        self.book.invalidate();
        Some(old)
    }
}

fn invalidate_cell(cell: &mut Cell) {
    if let Some(CellContent::Formula { state, .. }) = &mut cell.content {
        *state = FormulaState::StaleUncomputed;
    }
}

/// The workbook already has a sheet with this name, in any case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateSheet(pub String);

impl fmt::Display for DuplicateSheet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "The workbook already has a sheet with the name {}",
            self.0
        )
    }
}

impl std::error::Error for DuplicateSheet {}

/// What an engine reports about one full calculation.
///
/// A formula can be in more than one field. A failure then takes priority over
/// a value. A formula in no field is refused too, so a gap in the report cannot
/// keep a cached value.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Evaluation {
    /// The computed values. A value for a cell with no formula is ignored.
    pub values: HashMap<CellAddress, CellValue>,
    /// The formulas that the engine did not evaluate.
    pub unevaluated: Vec<(CellAddress, UnevaluatedCause)>,
    /// The engine used its budget.
    pub budget_exhausted: Option<BudgetExhausted>,
}

/// The state of an engine that used its budget.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BudgetExhausted {
    /// The formulas that the engine reports as not computed.
    pub cells: Vec<CellAddress>,
    /// The number of steps that the engine used.
    pub steps_used: u64,
}

impl Workbook {
    /// Adds a sheet. After an edit or calculation, all sheets need a new calculation.
    pub fn push(&mut self, mut sheet: Sheet) -> Result<(), DuplicateSheet> {
        if self.index(&sheet.name).is_some() {
            return Err(DuplicateSheet(sheet.name));
        }
        if !matches!(self.calculation, Calculation::Loaded) {
            self.invalidate();
            sheet.cells.values_mut().for_each(invalidate_cell);
        }
        self.sheets.push(sheet);
        Ok(())
    }

    /// Returns the sheets, in order.
    pub fn sheets(&self) -> &[Sheet] {
        &self.sheets
    }

    /// Returns a cell editor. The name is case-insensitive.
    /// Build a [`Sheet`] before [`push`](Self::push) to keep imported caches.
    ///
    /// ```compile_fail,E0614
    /// use weavon_xlsx_adapter::{Sheet, Workbook};
    /// let mut book = Workbook::default();
    /// if let Some(editor) = book.sheet_mut("Data") {
    ///     *editor = Sheet::new("Other");
    /// }
    /// ```
    pub fn sheet_mut(&mut self, name: &str) -> Option<SheetMut<'_>> {
        let index = self.index(name)?;
        Some(SheetMut {
            cells: CellsMut { book: self, index },
        })
    }

    fn invalidate(&mut self) {
        if matches!(self.calculation, Calculation::Dirty) {
            return;
        }
        for sheet in &mut self.sheets {
            sheet.cells.values_mut().for_each(invalidate_cell);
        }
        self.calculation = Calculation::Dirty;
    }

    /// Returns the content of a cell.
    pub fn content(&self, at: &CellAddress) -> Option<&CellContent> {
        self.content_at(self.index(&at.sheet)?, at.pos)
    }

    /// Returns a value that a decision can depend on, which is a literal or a
    /// computed value. `None` is a cell with no value.
    ///
    /// # Errors
    ///
    /// Returns the refusal from [`Self::settle`]. Before calculation or after
    /// an edit, returns [`RefusalReason::StaleCache`] for an unverified formula.
    pub fn trusted_value(&self, at: &CellAddress) -> Result<Option<&CellValue>, Refusal> {
        let Some(sheet) = self.index(&at.sheet) else {
            return Ok(None);
        };
        match self.content_at(sheet, at.pos) {
            None => Ok(None),
            Some(
                CellContent::Literal(value)
                | CellContent::Formula {
                    state: FormulaState::Evaluated(value),
                    ..
                },
            ) => Ok(Some(value)),
            Some(CellContent::Formula { expr, .. }) => {
                let reason = match &self.calculation {
                    Calculation::Settled(reasons) => map_get(reasons, (sheet, at.pos)).cloned(),
                    _ => None,
                };
                let address = CellAddress::new(self.sheets[sheet].name(), at.pos);
                Err(Refusal::new(
                    address,
                    expr,
                    reason.unwrap_or(RefusalReason::StaleCache),
                ))
            }
        }
    }

    /// Returns a refusal for each formula that the engine must not evaluate,
    /// and for each formula that can read one of them. The order is by sheet,
    /// then by row.
    pub fn preflight(&self) -> Vec<Refusal> {
        self.refusals(&[], &[], None)
    }

    /// Applies the report of an engine to each formula, and returns the
    /// refusals in the order of [`Workbook::preflight`].
    ///
    /// Each formula becomes [`FormulaState::Evaluated`], or becomes
    /// [`FormulaState::StaleUncomputed`] and gets a refusal. No formula stays
    /// [`FormulaState::Cached`]. A value that the engine gives for a formula
    /// that [`classify`] refuses is not used.
    #[inline(never)]
    pub fn settle(&mut self, evaluation: Evaluation) -> Vec<Refusal> {
        let Evaluation {
            values,
            unevaluated,
            budget_exhausted,
        } = evaluation;
        let no_value = match &budget_exhausted {
            Some(budget) => RefusalReason::BudgetExhausted {
                steps_used: budget.steps_used,
            },
            None => RefusalReason::Unevaluated(UnevaluatedCause::NoResult),
        };
        let key = |at: &CellAddress| Some((self.index(&at.sheet)?, at.pos));
        let mut computed: Vec<(CellKey, CellValue)> = Vec::with_capacity(values.len());
        let mut causes: Vec<(CellKey, RefusalReason)> = Vec::new();
        for (address, value) in values {
            if let Some(at) = key(&address) {
                computed.push((at, value));
            }
        }
        computed.sort_unstable_by_key(|(k, _)| *k);
        let mut write = 0usize;
        for read in 0..computed.len() {
            if write > 0 && computed[write - 1].0 == computed[read].0 {
                if computed[write - 1].1 != computed[read].1 {
                    causes.push((
                        computed[read].0,
                        RefusalReason::Unevaluated(UnevaluatedCause::NoResult),
                    ));
                }
            } else {
                if write != read {
                    computed.swap(write, read);
                }
                write += 1;
            }
        }
        computed.truncate(write);
        for at in budget_exhausted
            .iter()
            .flat_map(|budget| &budget.cells)
            .filter_map(key)
        {
            causes.push((at, no_value.clone()));
        }
        for (address, cause) in unevaluated {
            if let Some(at) = key(&address) {
                causes.push((at, RefusalReason::Unevaluated(cause)));
            }
        }
        normalize_latest(&mut causes);
        let mut ci = 0usize;
        computed.retain(|(at, _)| {
            while ci < causes.len() && causes[ci].0 < *at {
                ci += 1;
            }
            causes.get(ci).is_none_or(|(k, _)| k != at)
        });
        let refusals = self.refusals(&computed, &causes, Some(no_value));
        causes.clear();
        for refusal in &refusals {
            if let Some(at) = key(&refusal.at) {
                causes.push((at, refusal.reason.clone()));
            }
        }
        normalize_latest(&mut causes);
        let mut values = computed.into_iter().peekable();
        let mut ri = 0usize;
        for (index, sheet) in self.sheets.iter_mut().enumerate() {
            for (&pos, cell) in &mut sheet.cells {
                if let Some(CellContent::Formula { state, .. }) = &mut cell.content {
                    let at = (index, pos);
                    while ri < causes.len() && causes[ri].0 < at {
                        ri += 1;
                    }
                    while values.peek().is_some_and(|(k, _)| *k < at) {
                        values.next();
                    }
                    let refused = causes.get(ri).is_some_and(|(k, _)| *k == at);
                    let value = values.next_if(|(k, _)| *k == at).map(|(_, v)| v);
                    *state = if refused {
                        FormulaState::StaleUncomputed
                    } else {
                        value.map_or(FormulaState::StaleUncomputed, FormulaState::Evaluated)
                    };
                }
            }
        }
        self.calculation = Calculation::Settled(causes);
        refusals
    }

    #[inline(never)]
    fn refusals(
        &self,
        computed: &[(CellKey, CellValue)],
        reported: &[(CellKey, RefusalReason)],
        missing: Option<RefusalReason>,
    ) -> Vec<Refusal> {
        let mut nodes = Vec::new();
        let mut formulas = Vec::new();
        for (index, sheet) in self.sheets.iter().enumerate() {
            for (&pos, cell) in &sheet.cells {
                let Some(CellContent::Formula { expr, .. }) = &cell.content else {
                    continue;
                };
                let at = CellAddress::new(sheet.name.as_str(), pos);
                let found = classify(expr);
                let key = (index, pos);
                let reason = map_get(reported, key)
                    .cloned()
                    .or_else(|| {
                        found
                            .first_cause(|cell| self.can_hold_text(index, cell, computed))
                            .map(RefusalReason::Unevaluated)
                    })
                    .or_else(|| {
                        missing
                            .as_ref()
                            .filter(|_| map_get(computed, key).is_none())
                            .cloned()
                    });
                nodes.push(self.node(index, pos, &found.precedents));
                formulas.push((at, expr, reason));
            }
        }

        let refused: Vec<_> = (0..)
            .zip(&formulas)
            .filter_map(|(index, (_, _, reason))| reason.as_ref().map(|_| index))
            .collect();
        let origins = refusal_origins(&nodes, &refused);
        let depends_on = |origin: Option<usize>| {
            let (at, _, reason) = formulas.get(origin?)?;
            Some(RefusalReason::DependsOn {
                origin: at.clone(),
                code: reason.as_ref()?.code(),
            })
        };
        formulas
            .iter()
            .zip(origins)
            .filter_map(|((at, expr, reason), origin)| {
                let reason = reason.clone().or_else(|| depends_on(origin))?;
                Some(Refusal::new(at.clone(), expr, reason))
            })
            .collect()
    }

    #[inline(never)]
    fn node(&self, sheet: usize, pos: CellPos, precedents: &Precedents) -> Node {
        let area = |reference: &Reference| {
            Some(Area {
                sheet: self.resolve(sheet, reference)?,
                first: reference.first,
                last: reference.last,
            })
        };
        Node {
            sheet,
            pos,
            reads: precedents.references.iter().filter_map(area).collect(),
            reads_unnamed_cells: precedents.open,
        }
    }

    #[inline(never)]
    fn can_hold_text(
        &self,
        own_sheet: usize,
        reference: &Reference,
        computed: &[(CellKey, CellValue)],
    ) -> bool {
        let Some(sheet) = self.resolve(own_sheet, reference) else {
            return false;
        };
        match self.content_at(sheet, reference.first) {
            None => false,
            Some(CellContent::Literal(value)) => matches!(value, CellValue::Text(_)),
            Some(content) => {
                let value =
                    map_get(computed, (sheet, reference.first)).or_else(|| content.shown_value());
                matches!(value, None | Some(CellValue::Text(_)))
            }
        }
    }

    fn resolve(&self, own_sheet: usize, reference: &Reference) -> Option<usize> {
        match &reference.sheet {
            Some(name) => self.index(name),
            None => Some(own_sheet),
        }
    }

    #[inline(never)]
    fn index(&self, name: &str) -> Option<usize> {
        if name.is_ascii() {
            return self
                .sheets
                .iter()
                .position(|sheet| sheet.name.eq_ignore_ascii_case(name));
        }
        let lower = name.to_lowercase();
        self.sheets
            .iter()
            .position(|sheet| sheet.name.to_lowercase() == lower)
    }

    fn content_at(&self, sheet: usize, pos: CellPos) -> Option<&CellContent> {
        self.sheets.get(sheet)?.cells.get(&pos)?.content.as_ref()
    }
}

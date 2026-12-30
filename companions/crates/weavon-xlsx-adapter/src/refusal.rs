//! Why a formula has no value that a decision can depend on.

use std::fmt;

use crate::cell::stored_form;
use crate::position::CellAddress;

const MAX_QUOTED_CHARS: usize = 512;

/// The stable code of a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    /// The engine did not evaluate the formula, or a formula that it reads.
    FormulaUnevaluated,
    /// The engine used its budget before it reached the formula, or a formula
    /// that it reads.
    FormulaBudget,
    /// The cached value is missing or out of date.
    StaleCache,
}

impl ErrorCode {
    /// Returns the code, for example `E_FORMULA_BUDGET`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FormulaUnevaluated => "E_FORMULA_UNEVALUATED",
            Self::FormulaBudget => "E_FORMULA_BUDGET",
            Self::StaleCache => "E_STALE_CACHE",
        }
    }

    /// Returns the `reason` of the JSON form.
    pub const fn reason(self) -> &'static str {
        match self {
            Self::FormulaUnevaluated => "unevaluated_formula",
            Self::FormulaBudget => "formula_budget_exhausted",
            Self::StaleCache => "stale_cache",
        }
    }
}

/// Why the engine must not evaluate a formula, or did not.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum UnevaluatedCause {
    /// The calculation core does not have the function.
    UnsupportedFunction {
        /// The name, in upper case and with no file prefix.
        name: String,
    },
    /// A reference to a table, for example `Sales[Amount]` or `[@Amount]`.
    StructuredReference {
        /// The reference.
        text: String,
    },
    /// `INDIRECT` with a second argument that is not a constant `TRUE`. It
    /// reads its text as an `R1C1` reference.
    R1c1Indirect,
    /// A reference to a deleted range, for example `'Sheet 1'!#REF!`.
    SheetQualifiedError {
        /// The reference.
        text: String,
    },
    /// A unary `+` before text. Excel returns the text, and an engine that
    /// converts the operand to a number returns `#VALUE!`.
    UnaryPlusOnText {
        /// The operand with its `+`.
        operand: String,
    },
    /// The formula reads a different workbook.
    ExternalWorkbookLink,
    /// A volatile function gave no settled value.
    VolatileUnresolved,
    /// The formula depends on its own cell.
    CycleDetected,
    /// The text is not a formula that this crate can read.
    Malformed {
        /// The place of the first part that is wrong. The leading `=` is 1.
        character: usize,
    },
    /// The engine gave no result for the cell.
    NoResult,
}

impl fmt::Display for UnevaluatedCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFunction { name } => {
                write!(f, "Weavon does not calculate the function {name}")
            }
            Self::StructuredReference { text } => {
                write!(f, "Weavon does not calculate the table reference {text}")
            }
            Self::R1c1Indirect => f.write_str("INDIRECT reads an R1C1 reference"),
            Self::SheetQualifiedError { text } => write!(f, "{text} is a deleted range"),
            Self::UnaryPlusOnText { operand } => {
                write!(f, "the operand of the unary + in {operand} can be text")
            }
            Self::ExternalWorkbookLink => f.write_str("the formula reads a different workbook"),
            Self::VolatileUnresolved => {
                f.write_str("a volatile function in the formula has no settled value")
            }
            Self::CycleDetected => f.write_str("the formula depends on its own cell"),
            Self::Malformed { character } => {
                write!(f, "the formula is not valid at character {character}")
            }
            Self::NoResult => f.write_str("the calculation gave no result for it"),
        }
    }
}

/// Why a formula has no trusted value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RefusalReason {
    /// The formula itself was not evaluated.
    Unevaluated(UnevaluatedCause),
    /// The engine used its budget.
    BudgetExhausted {
        /// The number of steps that the engine used.
        steps_used: u64,
    },
    /// The cached value is missing or out of date.
    StaleCache,
    /// The formula can read a refused cell.
    DependsOn {
        /// The cell that was refused for its own reason.
        origin: CellAddress,
        /// The code of that refusal.
        code: ErrorCode,
    },
}

impl RefusalReason {
    /// Returns the stable code.
    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::Unevaluated(_) => ErrorCode::FormulaUnevaluated,
            Self::BudgetExhausted { .. } => ErrorCode::FormulaBudget,
            Self::StaleCache => ErrorCode::StaleCache,
            Self::DependsOn { code, .. } => *code,
        }
    }
}

/// A formula with no trusted value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Refusal {
    /// The cell.
    pub at: CellAddress,
    /// The formula, with its leading `=`.
    pub formula: String,
    /// The reason.
    pub reason: RefusalReason,
}

impl Refusal {
    pub(crate) fn new(at: CellAddress, expr: &str, reason: RefusalReason) -> Self {
        Self {
            at,
            formula: format!("={}", stored_form(expr)),
            reason,
        }
    }

    /// Returns the stable code.
    pub const fn code(&self) -> ErrorCode {
        self.reason.code()
    }

    /// Returns what the user can do.
    pub fn fix(&self) -> String {
        let at = &self.at;
        match &self.reason {
            RefusalReason::Unevaluated(cause) => match cause {
                UnevaluatedCause::VolatileUnresolved | UnevaluatedCause::NoResult => {
                    format!("Recalculate the workbook in Excel, then read {at} again.")
                }
                UnevaluatedCause::CycleDetected => {
                    format!("Remove the circular reference from {at}.")
                }
                UnevaluatedCause::Malformed { .. } => format!("Correct the formula in {at}."),
                _ => format!("Replace the formula in {at} with a supported formula or a value."),
            },
            RefusalReason::BudgetExhausted { .. } => {
                "Increase the step limit of the calculation, then run it again.".to_owned()
            }
            RefusalReason::StaleCache => "Calculate the workbook, then read the cell again.".into(),
            RefusalReason::DependsOn { origin, .. } => format!("Correct {origin} first."),
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = &self.at;
        match &self.reason {
            RefusalReason::Unevaluated(cause) => {
                write!(f, "Cell {at} was not calculated because {cause}.")?;
            }
            RefusalReason::BudgetExhausted { steps_used } => write!(
                f,
                "Cell {at} was not calculated because the calculation stopped after {steps_used} steps."
            )?,
            RefusalReason::StaleCache => {
                write!(f, "Cell {at} has no current calculated value.")?;
            }
            RefusalReason::DependsOn { origin, .. } => write!(
                f,
                "Cell {at} was not calculated because it can read {origin}, which has no calculated value."
            )?,
        }
        f.write_str(" The formula is ")?;
        match self.formula.char_indices().nth(MAX_QUOTED_CHARS) {
            Some((end, _)) => {
                f.write_str(self.formula.get(..end).unwrap_or_default())?;
                f.write_str("...")?;
            }
            None => write!(f, "{}.", self.formula)?,
        }
        f.write_str(" No stored value was used.")
    }
}

impl std::error::Error for Refusal {}

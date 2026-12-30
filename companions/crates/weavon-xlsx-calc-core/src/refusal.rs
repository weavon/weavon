use std::fmt;

use crate::address::{CellPos, SheetId};

/// The limits of an [`Engine`](crate::Engine). A formula that reaches one is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The steps that one evaluation of one formula can use. A step is one
    /// operation or one cell that is read.
    pub formula_steps: u64,
    /// The steps that all evaluations of the engine can use together.
    pub total_steps: u64,
    /// The nesting of parentheses, function calls and names. The engine caps this at 96.
    pub depth: u32,
    /// The cells that one array can hold.
    pub array_cells: u64,
    /// The bytes of text that all stored results can hold together.
    pub text_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            formula_steps: 50_000_000,
            total_steps: 20_000_000_000,
            depth: 96,
            array_cells: 2_000_000,
            text_bytes: 256 << 20,
        }
    }
}

/// The limit that a formula reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Budget {
    /// [`Limits::formula_steps`].
    FormulaSteps,
    /// [`Limits::total_steps`].
    TotalSteps,
    /// [`Limits::depth`].
    Depth,
    /// [`Limits::array_cells`].
    ArrayCells,
    /// [`Limits::text_bytes`].
    TextBytes,
}

/// Why the engine gives no value for a formula.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CalcRefusal {
    /// The formula reached a limit.
    BudgetExhausted(Budget),
    /// The formula depends on its own cell.
    Cycle,
    /// The engine does not have the function.
    UnsupportedFunction {
        /// The name in upper case, with no `_xlfn.` prefix.
        name: String,
    },
    /// The function gives a different result at each recalculation.
    Volatile {
        /// The name of the function.
        name: String,
    },
    /// The formula names a table, for example `Sales[Amount]`.
    StructuredReference {
        /// The reference.
        text: String,
    },
    /// The formula refers to a deleted sheet or range.
    SheetQualifiedError,
    /// The operand of a unary `+` can be text.
    UnaryPlusOnText,
    /// The second argument of `INDIRECT` does not specify a constant A1 style.
    R1c1Reference,
    /// The formula reads a different workbook.
    ExternalReference,
    /// An argument asks a supported function for something that it does not do.
    UnsupportedArgument {
        /// The name of the function.
        function: &'static str,
    },
    /// A dynamic array formula has a result of a different size than the range
    /// that the file gives it.
    ArraySize,
    /// The text is not a formula.
    Malformed {
        /// The byte where the parser stopped.
        offset: usize,
    },
    /// The formula reads a cell that has no value.
    Precedent {
        /// The sheet of the cell that was refused first.
        sheet: SheetId,
        /// The position of that cell.
        cell: CellPos,
        /// Why that cell was refused.
        cause: Box<CalcRefusal>,
    },
}

impl CalcRefusal {
    /// Returns the stable code, `E_FORMULA_BUDGET` or `E_FORMULA_UNEVALUATED`.
    pub fn code(&self) -> &'static str {
        match self.root_cause() {
            Self::BudgetExhausted(_) => "E_FORMULA_BUDGET",
            _ => "E_FORMULA_UNEVALUATED",
        }
    }

    /// Returns the refusal of the first cell in the chain of precedents.
    pub fn root_cause(&self) -> &Self {
        match self {
            Self::Precedent { cause, .. } => cause.root_cause(),
            other => other,
        }
    }
}

impl fmt::Display for CalcRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())?;
        f.write_str(": ")?;
        match self {
            Self::BudgetExhausted(budget) => write!(f, "the {budget:?} limit was reached"),
            Self::Cycle => f.write_str("the formula depends on its own cell"),
            Self::UnsupportedFunction { name } => write!(f, "{name} is not supported"),
            Self::Volatile { name } => write!(f, "{name} has no fixed value"),
            Self::StructuredReference { text } => write!(f, "{text} is a table reference"),
            Self::SheetQualifiedError => f.write_str("the formula refers to a deleted range"),
            Self::UnaryPlusOnText => f.write_str("the operand of unary + can be text"),
            Self::R1c1Reference => f.write_str("INDIRECT needs a constant A1 style"),
            Self::ExternalReference => f.write_str("the formula reads a different workbook"),
            Self::UnsupportedArgument { function } => {
                write!(f, "an argument of {function} is not supported")
            }
            Self::ArraySize => f.write_str("the array result has a different size"),
            Self::Malformed { offset } => write!(f, "syntax error at byte {offset}"),
            Self::Precedent { cell, cause, .. } => {
                write!(f, "the formula reads {cell}, and {cause}")
            }
        }
    }
}

impl std::error::Error for CalcRefusal {}

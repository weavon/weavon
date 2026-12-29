//! The content of a cell, and what is known about the value of a formula.

use std::fmt;

/// A finite number.
///
/// XLSX has no form for a NaN or an infinity.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Number(f64);

impl Number {
    /// Returns the number, or `None` for a NaN or an infinity. Negative zero
    /// becomes zero.
    pub fn new(value: f64) -> Option<Self> {
        value.is_finite().then_some(Self(value + 0.0))
    }

    /// Returns the value.
    pub const fn get(self) -> f64 {
        self.0
    }
}

macro_rules! error_values {
    ($($(#[$doc:meta])* $name:ident = $text:literal,)*) => {
        /// An error that a cell of an XLSX file can store.
        ///
        /// Excel stores a later error, for example `#SPILL!`, as `#VALUE!` and
        /// puts the exact error in a separate part. So this type has no variant
        /// for it, and a formula with such a result stays unevaluated.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ErrorValue {
            $($(#[$doc])* $name,)*
        }

        impl ErrorValue {
            /// Returns the text that Excel shows and stores.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$name => $text,)*
                }
            }

            /// Returns the error with exactly this text.
            pub fn parse(text: &str) -> Option<Self> {
                match text {
                    $($text => Some(Self::$name),)*
                    _ => None,
                }
            }
        }
    };
}

error_values! {
    /// Two ranges with no cell in common.
    Null = "#NULL!",
    /// A division by zero.
    Div0 = "#DIV/0!",
    /// A value of the wrong type.
    Value = "#VALUE!",
    /// A reference to a cell that no longer exists.
    Ref = "#REF!",
    /// A name that Excel does not know.
    Name = "#NAME?",
    /// A number out of range.
    Num = "#NUM!",
    /// A value that is not available.
    NA = "#N/A",
    /// Data that has not arrived.
    GettingData = "#GETTING_DATA",
}

impl fmt::Display for ErrorValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A value. A cell with no value has no [`CellContent`].
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    /// A number, a date or a time.
    Number(Number),
    /// Text.
    Text(String),
    /// A logical value.
    Bool(bool),
    /// An error.
    Error(ErrorValue),
}

impl From<Number> for CellValue {
    fn from(value: Number) -> Self {
        Self::Number(value)
    }
}

impl From<&str> for CellValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<bool> for CellValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<ErrorValue> for CellValue {
    fn from(value: ErrorValue) -> Self {
        Self::Error(value)
    }
}

/// What is known about the value of a formula.
#[derive(Debug, Clone, PartialEq)]
pub enum FormulaState {
    /// The engine computed this value from the current cells.
    Evaluated(CellValue),
    /// The file held this value. The current cells can give a different one.
    Cached(CellValue),
    /// No value is known.
    StaleUncomputed,
}

/// The content of a cell.
///
/// A literal has no formula state, and a formula always has its text:
///
/// ```compile_fail,E0308
/// use weavon_xlsx_adapter::{CellContent, FormulaState};
/// let cell = CellContent::Literal(FormulaState::StaleUncomputed);
/// ```
///
/// ```compile_fail,E0308
/// use weavon_xlsx_adapter::{CellContent, FormulaState};
/// let cell = CellContent::Formula { expr: None, state: FormulaState::StaleUncomputed };
/// ```
#[derive(Debug, Clone, PartialEq)]
pub enum CellContent {
    /// A value that a person or a program typed.
    Literal(CellValue),
    /// A formula.
    Formula {
        /// The text as XLSX stores it, with no leading `=`.
        expr: String,
        /// What is known about the value.
        state: FormulaState,
    },
}

impl CellContent {
    /// Returns a formula cell. `text` can start with `=`.
    pub fn formula(text: &str, state: FormulaState) -> Self {
        Self::Formula {
            expr: stored_form(text).to_owned(),
            state,
        }
    }

    /// Returns the value to show. A cached value can be out of date, so use
    /// [`Workbook::trusted_value`](crate::Workbook::trusted_value) for a value
    /// that a decision depends on.
    pub fn shown_value(&self) -> Option<&CellValue> {
        match self {
            Self::Literal(value)
            | Self::Formula {
                state: FormulaState::Evaluated(value) | FormulaState::Cached(value),
                ..
            } => Some(value),
            Self::Formula {
                state: FormulaState::StaleUncomputed,
                ..
            } => None,
        }
    }

    /// Returns the formula with its leading `=`.
    pub fn formula_text(&self) -> Option<String> {
        match self {
            Self::Literal(_) => None,
            Self::Formula { expr, .. } => Some(format!("={}", stored_form(expr))),
        }
    }
}

/// A cell of a sheet. A cell with a style and no value has no content.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cell {
    /// The content.
    pub content: Option<CellContent>,
    /// The index of the style in `cellXfs`.
    pub style: Option<u32>,
}

impl From<CellContent> for Cell {
    fn from(content: CellContent) -> Self {
        Self {
            content: Some(content),
            style: None,
        }
    }
}

impl From<CellValue> for Cell {
    fn from(value: CellValue) -> Self {
        CellContent::Literal(value).into()
    }
}

pub(crate) fn stored_form(text: &str) -> &str {
    text.strip_prefix('=').unwrap_or(text)
}

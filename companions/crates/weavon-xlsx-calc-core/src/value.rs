use std::fmt;

/// An Excel error value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExcelError {
    /// `#NULL!`: two ranges have no cell in common.
    Null,
    /// `#DIV/0!`: a division by zero.
    Div0,
    /// `#VALUE!`: an operand has the wrong type.
    Value,
    /// `#REF!`: a reference to a cell that does not exist.
    Ref,
    /// `#NAME?`: a name that the workbook does not define.
    Name,
    /// `#NUM!`: a number outside the range of a function.
    Num,
    /// `#N/A`: no value is available.
    Na,
    /// `#GETTING_DATA`: an external source has not answered.
    GettingData,
    /// `#SPILL!`: the cells below or beside a dynamic array are not empty.
    Spill,
    /// `#CALC!`: an array result that Excel cannot hold, such as an empty one.
    Calc,
}

const ERRORS: [(ExcelError, &str); 10] = [
    (ExcelError::Null, "#NULL!"),
    (ExcelError::Div0, "#DIV/0!"),
    (ExcelError::Value, "#VALUE!"),
    (ExcelError::Ref, "#REF!"),
    (ExcelError::Name, "#NAME?"),
    (ExcelError::Num, "#NUM!"),
    (ExcelError::Na, "#N/A"),
    (ExcelError::GettingData, "#GETTING_DATA"),
    (ExcelError::Spill, "#SPILL!"),
    (ExcelError::Calc, "#CALC!"),
];

impl ExcelError {
    /// Returns the text that Excel shows, for example `#DIV/0!`.
    pub fn code(self) -> &'static str {
        ERRORS[self as usize].1
    }

    /// Returns the error with this text.
    pub fn from_code(code: &str) -> Option<Self> {
        ERRORS
            .iter()
            .find(|entry| entry.1.eq_ignore_ascii_case(code))
            .map(|entry| entry.0)
    }

    /// Returns the error at the start of `text`.
    pub(crate) fn prefix_of(text: &str) -> Option<Self> {
        ERRORS
            .iter()
            .find(|entry| {
                text.get(..entry.1.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(entry.1))
            })
            .map(|entry| entry.0)
    }
}

impl fmt::Display for ExcelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// The value of a cell or of a formula.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// A cell with no content.
    Empty,
    /// A number. Dates and times are numbers too.
    Number(f64),
    /// A text.
    Text(String),
    /// `TRUE` or `FALSE`.
    Bool(bool),
    /// An error value.
    Error(ExcelError),
    /// The rows of an array result. All rows have the same length.
    Array(Vec<Vec<Value>>),
}

impl From<f64> for Value {
    fn from(number: f64) -> Self {
        Self::Number(number)
    }
}

impl From<bool> for Value {
    fn from(flag: bool) -> Self {
        Self::Bool(flag)
    }
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<ExcelError> for Value {
    fn from(error: ExcelError) -> Self {
        Self::Error(error)
    }
}

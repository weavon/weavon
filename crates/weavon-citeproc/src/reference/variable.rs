//! The name of a variable and its type.

use std::cmp::Ordering;
use std::sync::LazyLock;
use weavon_ast::SortCold as _;

/// A variable name. Two names that differ only in case are equal: they
/// compare with full Unicode case folding, as the upstream `CI Text` does.
#[derive(Debug, Clone)]
pub struct Variable {
    original: String,
    pub(super) folded: String,
}

impl Variable {
    /// Makes a variable name.
    pub fn new(name: &str) -> Variable {
        Variable {
            original: name.to_owned(),
            folded: crate::case_fold::fold(name),
        }
    }

    /// The name as it was written.
    pub fn as_str(&self) -> &str {
        &self.original
    }

    /// The type of the variable, which decides how its value is read.
    pub fn kind(&self) -> VariableType {
        variable_type(&self.folded)
    }
}

impl PartialEq for Variable {
    fn eq(&self, other: &Variable) -> bool {
        self.folded == other.folded
    }
}

impl Eq for Variable {}

/// The order and the equality of a variable are those of its folded name.
impl std::borrow::Borrow<str> for Variable {
    fn borrow(&self) -> &str {
        &self.folded
    }
}

impl PartialOrd for Variable {
    fn partial_cmp(&self, other: &Variable) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Variable {
    fn cmp(&self, other: &Variable) -> Ordering {
        self.folded.cmp(&other.folded)
    }
}

/// The type of a variable (`VariableType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableType {
    /// A date, for example `issued`.
    Date,
    /// A list of names, for example `author`.
    Name,
    /// A number, for example `volume`.
    Number,
    /// A plain string with no markup, for example `DOI`.
    String,
    /// Text with markup, for example `title`.
    Standard,
    /// A name that CSL does not define.
    Unknown,
}

/// The type of a variable from its lower-case name (`variableType`).
#[inline(never)]
fn variable_type(folded: &str) -> VariableType {
    static TYPES: LazyLock<Vec<(&str, &str)>> = LazyLock::new(|| {
        let mut table: Vec<_> = weavon_data::cold::get(weavon_data::cold::CITEPROC_VAR_TYPES)
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .collect();
        table.sort_cold_by_key(|&(name, _)| name);
        table
    });
    let Ok(index) = TYPES.binary_search_by_key(&folded, |&(name, _)| name) else {
        return VariableType::Unknown;
    };
    match TYPES.get(index).map(|&(_, kind)| kind) {
        Some("D") => VariableType::Date,
        Some("N") => VariableType::Name,
        Some("U") => VariableType::Number,
        Some("S") => VariableType::String,
        Some("T") => VariableType::Standard,
        _ => VariableType::Unknown,
    }
}

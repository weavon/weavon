//! The name of a variable and its type.

use std::cmp::Ordering;
use std::sync::OnceLock;

use weavon_ast::sort::SortCold;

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
    static TYPES: OnceLock<Vec<(&str, Option<u8>)>> = OnceLock::new();
    let types = TYPES.get_or_init(|| {
        let mut types: Vec<_> = weavon_data::cold::get(weavon_data::cold::CITEPROC_VAR_TYPES)
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(name, kind)| (name, kind.bytes().next()))
            .collect();
        types.sort_cold();
        types
    });
    let index = types.binary_search_by_key(&folded, |&(name, _)| name).ok();
    match index.and_then(|index| types.get(index)?.1) {
        Some(b'D') => VariableType::Date,
        Some(b'N') => VariableType::Name,
        Some(b'U') => VariableType::Number,
        Some(b'S') => VariableType::String,
        Some(b'T') => VariableType::Standard,
        _ => VariableType::Unknown,
    }
}

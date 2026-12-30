#![forbid(unsafe_code)]

mod consolidate;
mod coverage;
mod driver;
mod inventory;
mod lower;
mod mention;
mod parse;
mod scope;
mod tables;
mod unicode;
mod wire;

pub use lower::{Checkpoint, Defeat, Evidence};

pub use coverage::{AnalysisScope, Coverage, Reason, Status};
pub use driver::{Conditional, NormOutcome, Report, analyze, inspect};
pub use inventory::{
    Anchor, Clause, Definition, Diagnostic, Inventory, Reference as TermReference, Source,
};
pub use parse::{Atom, Guard, Literal, Operand};
use std::collections::{BTreeMap, BTreeSet};
pub use unicode::{UNICODE_VERSION, term_key};
use weavon_base::{
    BudgetError, Fuel,
    hash::{Digest32, Sha256},
};
use weavon_current_engine::{Amendment, Baseline, Date, Document, Resolution};
use weavon_proof_check as proof;
pub use weavon_smt::{Answer, Stop};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    Agreement,
    Statute,
    Regulation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Bool,
    Real,
    Int,
    TimeDay,
    Enum {
        domain: Option<String>,
        values: BTreeSet<String>,
    },
}

#[derive(Clone, Debug)]
pub struct Event {
    pub day: Date,
    pub name: String,
    pub facts: BTreeMap<String, String>,
    pub guards: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Room {
    pub baseline: Baseline,
    pub role: Role,
    pub amendments: Vec<Amendment>,
    pub exhibits: Vec<Document>,
    pub effective_date: Date,
    pub variables: BTreeMap<String, Type>,
    pub contexts: BTreeMap<String, Vec<Event>>,
}

impl Room {
    pub fn new(baseline: Baseline, effective_date: Date) -> Self {
        Self {
            baseline,
            effective_date,
            role: Role::Agreement,
            amendments: Vec::new(),
            exhibits: Vec::new(),
            variables: BTreeMap::new(),
            contexts: BTreeMap::new(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Budget(BudgetError),
    InvalidSource,
    InvalidDate,
    InvalidDeclaration,
    InvalidContext,
    DuplicateClause(String),
    Provenance,
    WireRange,
    Replay(proof::Error),
    Search(Stop),
}
pub type Result<T> = std::result::Result<T, Error>;

impl From<BudgetError> for Error {
    fn from(value: BudgetError) -> Self {
        Self::Budget(value)
    }
}
impl From<Stop> for Error {
    fn from(stop: Stop) -> Self {
        match stop {
            Stop::Budget(b) | Stop::Invalid(proof::Error::Budget(b)) => Self::Budget(b),
            other => Self::Search(other),
        }
    }
}
impl From<proof::Error> for Error {
    fn from(value: proof::Error) -> Self {
        match value {
            proof::Error::Budget(b) => Self::Budget(b),
            e => Self::Replay(e),
        }
    }
}

fn metered<T>(f: &mut Fuel, work: impl FnOnce(&mut Fuel) -> Result<T>) -> Result<T> {
    let depth = f.depth();
    f.enter()?;
    let result = work(f);
    while f.depth() > depth {
        f.leave()?;
    }
    result
}

fn product(a: usize, b: usize) -> Result<usize> {
    a.checked_mul(b).ok_or(BudgetError::Overflow.into())
}
fn sum(a: usize, b: usize) -> Result<usize> {
    a.checked_add(b).ok_or(BudgetError::Overflow.into())
}

fn charge(f: &mut Fuel, n: usize, bytes: usize, steps: usize) -> Result<()> {
    f.reserve(product(n, bytes)?)?;
    f.step(product(n, steps)?)?;
    Ok(())
}
fn line(s: &str) -> bool {
    !s.trim().is_empty()
        && !s.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}
fn slug(s: &str, limit: usize) -> bool {
    s.len() <= limit
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:/-".contains(&b))
}

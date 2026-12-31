//! Contract clashes, replayed from the source rows of one pinned case.
//!
//! [`Instance::decode`] checks the graph, its policy and its independent
//! inventory. [`check_clash`] replays one witness against that case. Nothing
//! here searches for a proof, a path or a model.

mod bundle;
mod deletion;
mod derivation;
pub(crate) mod farkas;
mod input;
mod scope;
pub(crate) mod split;
mod transition;
mod types;

pub use bundle::{Bundle, emit, graph, replay};
pub use farkas::{Dual, Inequality};
pub use input::{CaseBytes, Instance, coverage};
pub use split::Branch;

use crate::{
    Error, R, V,
    arithmetic::Fraction,
    grammar::{charge, rounds},
    wire::names,
};
use weavon_base::Fuel;

macro_rules! index {
    ($($(#[$doc:meta])* $name:ident),*) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub u32);
        impl $name {
            pub(crate) fn at(self) -> usize {
                self.0 as usize
            }
            pub(crate) fn of(at: usize) -> R<Self> {
                Ok(Self(u32::try_from(at).map_err(|_| Error::Range)?))
            }
        }
    )*};
}
index!(
    ContextId,
    ClauseId,
    RowId,
    Var,
    /** Interned text of one case. */
    Symbol
);

#[derive(Debug, PartialEq, Eq)]
pub enum Sort {
    Bool,
    Real,
    Int,
    TimeDay,
    /// The values are in symbol order.
    Enum {
        domain: Option<Symbol>,
        values: V<Symbol>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Value {
    Number(Fraction),
    Bool(bool),
    Enum(Symbol),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Right {
    Var(Var),
    Literal(Value),
}

/// `lhs = rhs`, or `lhs != rhs` when negated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Predicate {
    pub lhs: Var,
    pub rhs: Right,
    pub negated: bool,
}

names! {
    /// Obligation, permission or prohibition.
    Op { O = "obligatory", P = "permitted", F = "prohibited" }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Modal {
    pub actor: Symbol,
    pub action: Symbol,
    pub op: Op,
}

/// Terms in variable order, with nonzero coefficients.
#[derive(Debug, PartialEq, Eq)]
pub struct Linear {
    pub terms: V<(Var, Fraction)>,
    pub rhs: Fraction,
    pub strict: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Expr {
    Lra(Linear),
    Lia(Linear),
    Idl(Linear),
    Eq(Predicate),
    Modal { atom: Modal, guards: V<Predicate> },
}

impl Expr {
    pub(crate) fn linear(&self) -> Option<&Linear> {
        match self {
            Self::Lra(x) | Self::Lia(x) | Self::Idl(x) => Some(x),
            Self::Eq(_) | Self::Modal { .. } => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    pub clause: ClauseId,
    pub expr: Expr,
}

/// The days on which one modal row applies.
#[derive(Debug, PartialEq, Eq)]
pub struct Window {
    pub row: RowId,
    pub first_day: i128,
    pub last_day: i128,
    /// One occurrence variable for each day, in day order.
    pub choices: V<(i128, Var)>,
}

/// Values in variable order.
#[derive(Debug, PartialEq, Eq)]
pub struct Model {
    pub values: V<(Var, Value)>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct State {
    pub key: Symbol,
    /// Days from 0001-01-01, which is day 1.
    pub day: i128,
    pub valuation: Model,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Edge {
    pub from: u32,
    pub to: u32,
    pub event: Symbol,
    pub guards: V<Predicate>,
    pub active: V<ClauseId>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Context {
    pub initial: u32,
    /// States in key order.
    pub states: V<State>,
    pub edges: V<Edge>,
    pub targets: V<u32>,
    pub windows: V<Window>,
    /// The variable of each occurrence that a window names, in occurrence order.
    pub occurrences: V<(Occurrence, Var)>,
}

/// One actor, action and day.
pub type Occurrence = (Symbol, Symbol, i128);

/// Edge indices of one context, from its initial state to a target.
#[derive(Debug, PartialEq, Eq)]
pub struct Path {
    pub edges: V<u32>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Formula {
    Eq(Predicate),
    Modal(Modal),
    Guarded(Modal, V<Predicate>),
    /// The override, its source clause and one target clause.
    Overridden(Symbol, ClauseId, ClauseId),
    False,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Axiom(RowId),
    Symmetry,
    Transitivity,
    Congruence,
    ModusPonens,
    Override(Symbol),
    ObligationBan,
    PermissionBan,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Step {
    pub rule: Rule,
    /// Indices of earlier steps. An axiom has none.
    pub earlier: V<u32>,
    pub conclusion: Formula,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Proof {
    Farkas(Dual),
    Split { postorder: V<Branch> },
    Derive(V<Step>),
}

/// One proposed clash. [`check_clash`] decides whether it holds.
#[derive(Debug, PartialEq, Eq)]
pub struct Clash {
    pub context: ContextId,
    pub path: Path,
    /// In identifier order, as are `rows`.
    pub clauses: V<ClauseId>,
    pub rows: V<RowId>,
    /// The columns of a linear proof. Empty for a derivation.
    pub columns: V<Var>,
    pub proof: Proof,
    /// For each core clause, a model of the core without it.
    pub clause_drops: V<(ClauseId, Model)>,
    /// For each core row, a model of the core rows without it.
    pub row_drops: V<(RowId, Model)>,
}

/// Require the model to satisfy each active row of the kept clauses.
///
/// The model needs a value for each variable of those rows.
pub fn check_model(
    case: &Instance,
    c: ContextId,
    p: &Path,
    keep: &[ClauseId],
    m: &Model,
    f: &mut Fuel,
) -> R<()> {
    let rows = case.active_rows(c, p, keep, f)?;
    let end = case.end(c, p, f)?;
    let context = case.context(c)?;
    deletion::check_values(case, context, end, m, f)?;
    if deletion::holds(case, Some(context), &rows, m, f)? {
        Ok(())
    } else {
        Err(Error::Model)
    }
}

/// Replay one clash against the source rows of its case.
pub fn check_clash(case: &Instance, clash: &Clash, f: &mut Fuel) -> R<()> {
    f.step(clash.clauses.len() + clash.rows.len())?;
    let core = clash.clauses.len() >= 2 && clash.rows.len() >= 2;
    let ordered = clash.clauses.is_sorted_by(|a, b| a < b) && clash.rows.is_sorted_by(|a, b| a < b);
    if !core || !ordered {
        return Err(Error::Support);
    }
    // Each row must be active, so no clause outside or inside the core defeats it.
    let end = case.end(clash.context, &clash.path, f)?;
    let active = case.active_rows(clash.context, &clash.path, &end.active, f)?;
    let mut backed = farkas::filled(clash.clauses.len(), false, f)?;
    for row in clash.rows.iter() {
        f.step(2 * rounds(active.len()))?;
        active.binary_search(row).map_err(|_| Error::Support)?;
        let clause = &case.row(*row)?.clause;
        let at = clash.clauses.binary_search(clause);
        backed[at.map_err(|_| Error::Support)?] = true;
    }
    if backed.contains(&false) {
        return Err(Error::Support);
    }
    match &clash.proof {
        Proof::Derive(steps) => {
            if !clash.columns.is_empty() {
                return Err(Error::Type);
            }
            derivation::replay(case, clash, steps, f)?;
        }
        proof => {
            let sort = |var| case.sort(var);
            System::of(case, clash, f)?.check(sort, proof, true, f)?;
        }
    }
    deletion::check(case, clash, end, f)
}

/// Replay one linear proof over its own rows, without a case.
///
/// `columns` names each variable of the rows once, and `sorts` has the sort of each
/// variable. With `minimal`, each row must carry weight, a Farkas core must be one
/// minimal circuit and a split core must not repeat a row.
///
/// This covers the arithmetic only. [`check_clash`] also requires the source rows,
/// the path and the deletion models.
pub fn check_linear(
    sorts: &[Sort],
    rows: &[&Linear],
    columns: &[Var],
    p: &Proof,
    minimal: bool,
    f: &mut Fuel,
) -> R<()> {
    let sort = |var: Var| sorts.get(var.at()).ok_or(Error::Unbound);
    System::read(sort, rows, columns, f)?.check(sort, p, minimal, f)
}

/// Linear rows as dense inequalities over their columns.
pub(crate) struct System {
    rows: V<Inequality>,
    /// Columns in variable order.
    order: V<(Var, usize)>,
}

impl System {
    /// The core rows of one clash.
    pub(crate) fn of(case: &Instance, clash: &Clash, f: &mut Fuel) -> R<Self> {
        let mut rows = V::new();
        for &row in clash.rows.iter() {
            rows.push(case.row(row)?.expr.linear().ok_or(Error::Type)?, f)?;
        }
        Self::read(|var| case.sort(var), &rows, &clash.columns, f)
    }
    fn read<'a>(
        sort: impl Fn(Var) -> R<&'a Sort>,
        rows: &[&Linear],
        columns: &[Var],
        f: &mut Fuel,
    ) -> R<Self> {
        let mut order = V::new();
        for (at, &var) in columns.iter().enumerate() {
            if !matches!(sort(var)?, Sort::Real | Sort::Int | Sort::TimeDay) {
                return Err(Error::Type);
            }
            order.push((var, at), f)?;
        }
        charge(order.len(), rounds(order.len()), f)?;
        order.sort_unstable();
        if !order.is_sorted_by(|a, b| a.0 < b.0) {
            return Err(Error::Type);
        }
        let mut system = Self {
            rows: V::new(),
            order,
        };
        for linear in rows {
            let mut coeffs = farkas::filled(columns.len(), Fraction::ZERO, f)?;
            charge(linear.terms.len(), rounds(columns.len()), f)?;
            for &(var, coeff) in linear.terms.iter() {
                let slot = &mut coeffs[system.column(var)?];
                if coeff.num == 0 || slot.num != 0 {
                    return Err(Error::Type);
                }
                *slot = coeff;
            }
            let row = Inequality {
                coeffs,
                rhs: linear.rhs,
                strict: linear.strict,
            };
            system.rows.push(row, f)?;
        }
        Ok(system)
    }
    fn check<'a>(
        &self,
        sort: impl Fn(Var) -> R<&'a Sort>,
        proof: &Proof,
        minimal: bool,
        f: &mut Fuel,
    ) -> R<()> {
        let mut rows = V::new();
        for row in self.rows.iter() {
            rows.push(row, f)?;
        }
        let width = self.order.len();
        let used = match proof {
            Proof::Farkas(dual) => farkas::replay(&rows, width, dual, f)?,
            Proof::Split { postorder } => {
                let column = |var| match sort(var)? {
                    Sort::Int | Sort::TimeDay => self.column(var),
                    _ => Err(Error::Split),
                };
                split::replay(&rows, width, postorder, column, f)?
            }
            Proof::Derive(_) => return Err(Error::Evidence),
        };
        if !minimal {
            return Ok(());
        }
        if used.contains(&false) {
            return Err(Error::Support);
        }
        match proof {
            Proof::Farkas(_) => farkas::minimal(&rows, f),
            _ => farkas::distinct(&rows, f),
        }
    }
    pub(crate) fn column(&self, var: Var) -> R<usize> {
        let at = self.order.binary_search_by_key(&var, |x| x.0);
        Ok(self.order[at.map_err(|_| Error::Unbound)?].1)
    }
    pub(crate) fn into_rows(self) -> V<Inequality> {
        self.rows
    }
}

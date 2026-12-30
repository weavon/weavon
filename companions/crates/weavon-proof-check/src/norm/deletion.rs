//! Exact models that satisfy a core after one deletion.

use super::{
    Clash, Context, Edge, Expr, Instance, Modal, Model, Op, Predicate, Proof, Right, RowId, Sort,
    Value, Window,
};
use crate::{
    Error, R, V,
    arithmetic::{BigRational, Interval},
    grammar::{charge, rounds},
};
use core::cmp::Ordering;
use weavon_base::Fuel;

/// The value that a model gives to a variable.
fn value(m: &Model, var: super::Var, f: &mut Fuel) -> R<Value> {
    f.step(rounds(m.values.len()))?;
    let at = m.values.binary_search_by_key(&var, |x| x.0);
    Ok(m.values[at.map_err(|_| Error::Model)?].1)
}

pub(super) fn eval(p: Predicate, m: &Model, f: &mut Fuel) -> R<bool> {
    let lhs = value(m, p.lhs, f)?;
    let rhs = match p.rhs {
        Right::Var(var) => value(m, var, f)?,
        Right::Literal(x) => x,
    };
    Ok((lhs == rhs) != p.negated)
}

/// Require a canonical value of the declared sort.
pub(super) fn check_sort(sort: &Sort, x: Value, f: &mut Fuel) -> R<()> {
    let agrees = match (sort, x) {
        (Sort::Bool, Value::Bool(_)) => true,
        (Sort::Enum { values, .. }, Value::Enum(x)) => {
            f.step(rounds(values.len()))?;
            values.binary_search(&x).is_ok()
        }
        (Sort::Real, Value::Number(x)) => BigRational::from_wire(x, f).map(|_| true)?,
        (Sort::Int | Sort::TimeDay, Value::Number(x)) => x.den == 1,
        _ => false,
    };
    if agrees { Ok(()) } else { Err(Error::Type) }
}

/// Check the order and sorts of a model and the facts of the reached state.
pub(super) fn check_values(
    case: &Instance,
    context: &Context,
    end: &Edge,
    m: &Model,
    f: &mut Fuel,
) -> R<()> {
    f.step(m.values.len())?;
    if !m.values.is_sorted_by(|a, b| a.0 < b.0) {
        return Err(Error::Model);
    }
    for &(var, x) in m.values.iter() {
        check_sort(case.sort(var)?, x, f)?;
    }
    for &(var, fact) in context.states[end.to as usize].valuation.values.iter() {
        match value(m, var, f) {
            Ok(x) if x == fact => {}
            Err(Error::Model) => {}
            Ok(_) => return Err(Error::Model),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn satisfies(expr: &super::Linear, m: &Model, f: &mut Fuel) -> R<bool> {
    let mut sum = BigRational::integer(0, f)?;
    for &(var, coeff) in expr.terms.iter() {
        let Value::Number(x) = value(m, var, f)? else {
            return Err(Error::Model);
        };
        let term = BigRational::from_wire(coeff, f)?.mul(&BigRational::from_wire(x, f)?, f)?;
        sum = sum.add(&term, f)?;
    }
    Ok(match sum.cmp(&BigRational::from_wire(expr.rhs, f)?, f)? {
        Ordering::Less => true,
        Ordering::Equal => !expr.strict,
        Ordering::Greater => false,
    })
}

/// The days of a row. A row without a window applies on every day.
pub(super) fn span(window: Option<&Window>) -> R<Interval> {
    match window {
        Some(window) => Interval::new(window.first_day, window.last_day),
        None => Interval::new(i128::MIN, i128::MAX),
    }
}

/// Whether two norms on one action exclude each other on these days.
///
/// A ban defeats an obligation only when it covers each day on which the
/// obligation can be met. It defeats a permission on any shared day.
pub(super) fn excludes(a: (Op, Interval), b: (Op, Interval)) -> bool {
    let (ban, other) = match (a.0, b.0) {
        (Op::F, Op::F) => return false,
        (Op::F, _) => (a, b),
        (_, Op::F) => (b, a),
        _ => return false,
    };
    match other.0 {
        Op::O => ban.1.covers(other.1),
        _ => ban.1.overlaps(other.1),
    }
}

impl Context {
    /// Whether a model lets the banned action happen on one of these days.
    ///
    /// The variable can belong to the window of a different row. A model that omits
    /// it says nothing about that day, and no kept row needs the action there.
    fn breaks(&self, ban: Modal, days: Interval, m: &Model, f: &mut Fuel) -> R<bool> {
        let all = &self.occurrences;
        f.step(2 * rounds(all.len()))?;
        let key = |day| (ban.actor, ban.action, day);
        let first = all.partition_point(|x| x.0 < key(days.first()));
        let last = all.partition_point(|x| x.0 <= key(days.last()));
        for &(_, var) in &all[first..last] {
            match value(m, var, f) {
                Ok(Value::Bool(false)) | Err(Error::Model) => {}
                Ok(_) => return Ok(true),
                Err(e) => return Err(e),
            }
        }
        Ok(false)
    }
}

/// Whether a model satisfies each row and leaves no clash between norms.
///
/// A context applies its windows. Without a context each norm applies on every
/// day, which is the RFC 10 wire rule. Each variable of each row needs a value.
pub(super) fn holds(
    case: &Instance,
    context: Option<&Context>,
    rows: &[RowId],
    m: &Model,
    f: &mut Fuel,
) -> R<bool> {
    let mut ok = true;
    let mut norms: V<(Modal, Interval)> = V::new();
    for &id in rows {
        f.step(1)?;
        match &case.row(id)?.expr {
            Expr::Lra(x) | Expr::Lia(x) | Expr::Idl(x) => ok &= satisfies(x, m, f)?,
            Expr::Eq(p) => ok &= eval(*p, m, f)?,
            Expr::Modal { atom, guards } => {
                let window = context.and_then(|c| c.window(id));
                let mut applies = true;
                for &guard in guards.iter() {
                    applies &= eval(guard, m, f)?;
                }
                let mut occurs = false;
                for &(_, var) in window.iter().flat_map(|x| x.choices.iter()) {
                    occurs |= value(m, var, f)? == Value::Bool(true);
                }
                if applies {
                    let days = span(window)?;
                    ok &= match (atom.op, context) {
                        (Op::O, _) => window.is_none() || occurs,
                        (Op::F, Some(context)) => !context.breaks(*atom, days, m, f)?,
                        _ => true,
                    };
                    norms.push((*atom, days), f)?;
                }
            }
        }
    }
    charge(norms.len(), rounds(norms.len()), f)?;
    norms.sort_unstable_by_key(|x| x.0);
    for group in norms.chunk_by(|a, b| (a.0.actor, a.0.action) == (b.0.actor, b.0.action)) {
        // Bans sort last, so each pair with a ban ends in one.
        let first = group.partition_point(|x| x.0.op != Op::F);
        for ban in &group[first..] {
            f.step(first + 1)?;
            let clash = |x: &(Modal, Interval)| excludes((x.0.op, x.1), (Op::F, ban.1));
            ok &= !group[..first].iter().any(clash);
        }
    }
    Ok(ok)
}

/// Check one model for each core clause, and one for each core row when needed.
///
/// A rank proof already shows that no single row is redundant. A split proof
/// does not, so it needs a model for each row.
pub(super) fn check(case: &Instance, clash: &Clash, end: &Edge, f: &mut Fuel) -> R<()> {
    let context = case.context(clash.context)?;
    let rows = case.rows_of(&case.marked(&clash.clauses, f)?, f)?;
    if clash.clause_drops.len() != clash.clauses.len() {
        return Err(Error::Deletion);
    }
    let rules = [Some(context), None];
    let rules = if context.windows.is_empty() {
        &rules[1..]
    } else {
        &rules[..]
    };
    for (&clause, (dropped, m)) in clash.clauses.iter().zip(clash.clause_drops.iter()) {
        if *dropped != clause {
            return Err(Error::Deletion);
        }
        check_values(case, context, end, m, f)?;
        for &var in clash.columns.iter() {
            value(m, var, f)?;
        }
        let mut rest = V::new();
        for &row in rows.iter() {
            if case.row(row)?.clause != clause {
                rest.push(row, f)?;
            }
        }
        for &rule in rules {
            if !holds(case, rule, &rest, m, f)? || holds(case, rule, &rows, m, f)? {
                return Err(Error::Deletion);
            }
        }
    }
    let split = matches!(clash.proof, Proof::Split { .. });
    if clash.row_drops.is_empty() && !split {
        return Ok(());
    }
    if clash.row_drops.len() != clash.rows.len() {
        return Err(Error::Deletion);
    }
    for (at, (dropped, m)) in clash.row_drops.iter().enumerate() {
        if *dropped != clash.rows[at] {
            return Err(Error::Deletion);
        }
        check_values(case, context, end, m, f)?;
        let mut rest = V::new();
        rest.extend_from_slice(&clash.rows[..at], f)?;
        rest.extend_from_slice(&clash.rows[at + 1..], f)?;
        let context = Some(context);
        if !holds(case, context, &rest, m, f)? || holds(case, context, &clash.rows, m, f)? {
            return Err(Error::Deletion);
        }
    }
    Ok(())
}

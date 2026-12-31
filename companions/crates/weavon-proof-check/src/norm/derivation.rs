//! Equality and deontic derivations over the core rows.

use super::{
    Clash, ClauseId, Expr, Formula, Instance, Modal, Op, Predicate, Right, RowId, Rule, Step,
    deletion::{excludes, span},
};
use crate::{
    Error, R, V,
    grammar::{charge, rounds},
    norm::farkas::filled,
};
use weavon_base::Fuel;

/// Whether two guard lists hold the same predicates.
fn same_guards(a: &[Predicate], b: &[Predicate], f: &mut Fuel) -> R<bool> {
    charge(a.len(), b.len(), f)?;
    charge(a.len(), b.len(), f)?;
    Ok(a.iter().all(|x| b.contains(x)) && b.iter().all(|x| a.contains(x)))
}

fn same(a: &Formula, b: &Formula, f: &mut Fuel) -> R<bool> {
    match (a, b) {
        (Formula::Guarded(a, x), Formula::Guarded(b, y)) => Ok(a == b && same_guards(x, y, f)?),
        _ => Ok(a == b),
    }
}

fn substitute(mut p: Predicate, from: super::Var, to: super::Var) -> Predicate {
    if p.lhs == from {
        p.lhs = to;
    }
    if p.rhs == Right::Var(from) {
        p.rhs = Right::Var(to);
    }
    p
}

/// Whether one variable equality rewrites `target` into a different conclusion.
fn congruent(equality: &Formula, target: &Formula, conclusion: &Formula, f: &mut Fuel) -> R<bool> {
    let Formula::Eq(Predicate {
        lhs,
        rhs: Right::Var(rhs),
        negated: false,
    }) = *equality
    else {
        return Ok(false);
    };
    if same(target, conclusion, f)? {
        return Ok(false);
    }
    for (from, to) in [(lhs, rhs), (rhs, lhs)] {
        let rewritten = match target {
            Formula::Eq(p) => Formula::Eq(substitute(*p, from, to)),
            Formula::Guarded(atom, guards) => {
                let mut all = V::new();
                for &p in guards.iter() {
                    all.push(substitute(p, from, to), f)?;
                }
                Formula::Guarded(*atom, all)
            }
            _ => return Ok(false),
        };
        if same(&rewritten, conclusion, f)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn transitive(a: &Formula, b: &Formula, conclusion: &Formula) -> bool {
    let (Formula::Eq(a), Formula::Eq(b), Formula::Eq(c)) = (a, b, conclusion) else {
        return false;
    };
    let joins = |a: &Predicate, b: &Predicate| {
        let negated = a.negated || b.negated;
        a.rhs == Right::Var(b.lhs) && (c.lhs, c.rhs, c.negated) == (a.lhs, b.rhs, negated)
    };
    !(a.negated && b.negated) && (joins(a, b) || joins(b, a))
}

/// Discharge distinct guards of the one guarded premise.
fn discharges(premises: &[&Formula], conclusion: &Formula, f: &mut Fuel) -> R<bool> {
    let mut guarded = None;
    let mut facts = V::new();
    for premise in premises {
        match premise {
            Formula::Eq(p) => facts.push(*p, f)?,
            Formula::Guarded(atom, guards) if guarded.is_none() => guarded = Some((atom, guards)),
            _ => return Ok(false),
        }
    }
    let Some((atom, guards)) = guarded else {
        return Ok(false);
    };
    charge(facts.len(), facts.len() + guards.len(), f)?;
    let known = |(at, x): (usize, &Predicate)| guards.contains(x) && !facts[..at].contains(x);
    if facts.is_empty() || !facts.iter().enumerate().all(known) {
        return Ok(false);
    }
    let mut rest = V::new();
    for guard in guards.iter().filter(|x| !facts.contains(x)) {
        rest.push(*guard, f)?;
    }
    let expected = if rest.is_empty() {
        Formula::Modal(*atom)
    } else {
        Formula::Guarded(*atom, rest)
    };
    same(&expected, conclusion, f)
}

fn axiom(expr: &Expr, conclusion: &Formula, f: &mut Fuel) -> R<bool> {
    match (expr, conclusion) {
        (Expr::Eq(a), Formula::Eq(b)) => Ok(a == b),
        (Expr::Modal { atom, guards }, Formula::Modal(b)) => Ok(atom == b && guards.is_empty()),
        (Expr::Modal { atom, guards }, Formula::Guarded(b, given)) => {
            Ok(atom == b && !guards.is_empty() && same_guards(guards, given, f)?)
        }
        _ => Ok(false),
    }
}

/// Check the form of a conclusion before any rule uses it.
fn check_formula(case: &Instance, x: &Formula, f: &mut Fuel) -> R<()> {
    match x {
        Formula::Eq(p) => case.check_predicate(*p, f),
        Formula::Guarded(_, guards) => {
            charge(guards.len(), guards.len(), f)?;
            let mut all = guards.iter().enumerate();
            if guards.is_empty() || all.any(|(at, x)| guards[..at].contains(x)) {
                return Err(Error::Derivation);
            }
            guards.iter().try_for_each(|p| case.check_predicate(*p, f))
        }
        _ => Ok(()),
    }
}

/// Replay each step and require the last one to be a ban on a live norm.
pub(super) fn replay(case: &Instance, clash: &Clash, steps: &[Step], f: &mut Fuel) -> R<()> {
    let context = case.context(clash.context)?;
    // The modal row behind each step. A norm has exactly one.
    let mut origins: V<Option<RowId>> = V::new();
    for (at, step) in steps.iter().enumerate() {
        f.step(1)?;
        let conclusion = &step.conclusion;
        check_formula(case, conclusion, f)?;
        let mut premises = V::new();
        for &earlier in step.earlier.iter() {
            let earlier = earlier as usize;
            if earlier >= at {
                return Err(Error::Derivation);
            }
            premises.push(&steps[earlier].conclusion, f)?;
        }
        charge(step.earlier.len(), step.earlier.len(), f)?;
        let mut all = step.earlier.iter().enumerate();
        if all.any(|(at, x)| step.earlier[..at].contains(x)) {
            return Err(Error::Derivation);
        }
        let mut norm = step.earlier.iter().find_map(|&x| origins[x as usize]);
        let valid = match (step.rule, &premises[..]) {
            (Rule::Axiom(row), []) => {
                f.step(rounds(clash.rows.len()))?;
                clash
                    .rows
                    .binary_search(&row)
                    .map_err(|_| Error::Derivation)?;
                let expr = &case.row(row)?.expr;
                norm = matches!(expr, Expr::Modal { .. }).then_some(row);
                axiom(expr, conclusion, f)?
            }
            (Rule::Symmetry, [Formula::Eq(p)]) => match p.rhs {
                Right::Var(rhs) => {
                    let reversed = Predicate {
                        lhs: rhs,
                        rhs: Right::Var(p.lhs),
                        negated: p.negated,
                    };
                    *conclusion == Formula::Eq(reversed)
                }
                Right::Literal(_) => false,
            },
            (Rule::Transitivity, [a, b]) => transitive(a, b, conclusion),
            (Rule::Congruence, [a, b]) => {
                congruent(a, b, conclusion, f)? || congruent(b, a, conclusion, f)?
            }
            (Rule::ModusPonens, all) => discharges(all, conclusion, f)?,
            (Rule::Override(id), [_]) => {
                let source = case.override_source(id, conclusion, f)?;
                derives(case, steps, step.earlier[0], source, f)?
            }
            (Rule::ObligationBan | Rule::PermissionBan, [Formula::Modal(a), Formula::Modal(b)]) => {
                let days = |at: usize| {
                    let row = origins[step.earlier[at] as usize];
                    span(row.and_then(|row| context.window(row)))
                };
                let norms = [(a.op, days(0)?), (b.op, days(1)?)];
                bans(step.rule, a, b)
                    && excludes(norms[0], norms[1])
                    && *conclusion == Formula::False
            }
            _ => false,
        };
        if !valid {
            return Err(Error::Derivation);
        }
        origins.push(norm, f)?;
    }
    let Some(last) = steps.last() else {
        return Err(Error::Derivation);
    };
    if !matches!(last.rule, Rule::ObligationBan | Rule::PermissionBan) {
        return Err(Error::Derivation);
    }
    let reached = axioms(steps, steps.len() - 1, f)?;
    let cited = |row: &RowId| reached.binary_search(row).is_ok();
    charge(clash.rows.len(), rounds(reached.len()), f)?;
    if clash.rows.iter().all(cited) {
        Ok(())
    } else {
        Err(Error::Support)
    }
}

fn bans(rule: Rule, a: &Modal, b: &Modal) -> bool {
    let other = match rule {
        Rule::ObligationBan => Op::O,
        _ => Op::P,
    };
    let ops = (a.op, b.op);
    (a.actor, a.action) == (b.actor, b.action) && (ops == (other, Op::F) || ops == (Op::F, other))
}

/// The rows that one step rests on, in order.
fn axioms(steps: &[Step], last: usize, f: &mut Fuel) -> R<V<RowId>> {
    let mut live = filled(last + 1, false, f)?;
    live[last] = true;
    let mut rows = V::new();
    for (at, step) in steps[..=last].iter().enumerate().rev() {
        f.step(step.earlier.len() + 1)?;
        if !live[at] {
            continue;
        }
        for &earlier in step.earlier.iter() {
            live[earlier as usize] = true;
        }
        if let Rule::Axiom(row) = step.rule {
            rows.push(row, f)?;
        }
    }
    charge(rows.len(), rounds(rows.len()), f)?;
    rows.sort_unstable();
    Ok(rows)
}

fn derives(case: &Instance, steps: &[Step], at: u32, clause: ClauseId, f: &mut Fuel) -> R<bool> {
    let rows = axioms(steps, at as usize, f)?;
    for &row in rows.iter() {
        if case.row(row)?.clause == clause {
            return Ok(true);
        }
    }
    Ok(false)
}

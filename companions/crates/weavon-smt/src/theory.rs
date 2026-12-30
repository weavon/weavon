use super::*;
use linear::{Arithmetic, feasibility};
use proof_bridge::arithmetic::Interval;
use sat::Sat;

pub(super) enum Trial {
    Sat(Model),
    Conflict(V<RowId>),
}

fn window<'a>(ctx: &'a Context, id: RowId, f: &mut Fuel) -> R<Option<&'a Window>> {
    f.step(32)?;
    Ok(ctx
        .windows
        .binary_search_by_key(&id, |w| w.row)
        .ok()
        .map(|i| &ctx.windows[i]))
}

fn span(window: Option<&Window>) -> R<Interval> {
    match window {
        Some(w) => Interval::new(w.first_day, w.last_day),
        None => Interval::new(i128::MIN, i128::MAX),
    }
}

pub(super) fn days(ctx: &Context, id: RowId, f: &mut Fuel) -> R<Interval> {
    span(window(ctx, id, f)?)
}

pub(super) fn excludes(a: (Modal, Interval), b: (Modal, Interval)) -> bool {
    let (ban, act) = if a.0.op == Op::F { (a, b) } else { (b, a) };
    ban.0.op == Op::F
        && ban.0.actor == act.0.actor
        && ban.0.action == act.0.action
        && match act.0.op {
            Op::O => ban.1.covers(act.1),
            Op::P => ban.1.overlaps(act.1),
            Op::F => false,
        }
}

struct Encoding<'a> {
    sorts: &'a [Sort],
    sat: Sat,
    domain: V<V<i32>>,
    numeric: V<(Predicate, i32, i32)>,
    guards: V<(RowId, Modal, Interval, V<i32>)>,
}
impl<'a> Encoding<'a> {
    fn new(sorts: &'a [Sort], f: &mut Fuel) -> R<Self> {
        let mut sat = Sat::default();
        let mut domain = V::new();
        for t in sorts {
            f.step(1)?;
            let mut bits = V::new();
            match t {
                Sort::Bool => {
                    let v = sat.variable(f)?;
                    bits.extend_from_slice(&[-v, v], f)?;
                }
                Sort::Enum { values, .. } => {
                    for _ in values.iter() {
                        let v = sat.variable(f)?;
                        for &b in bits.iter() {
                            sat.clause(&[-v, -b], f)?;
                        }
                        bits.push(v, f)?;
                    }
                    sat.clause(&bits, f)?;
                }
                _ => {}
            }
            domain.push(bits, f)?;
        }
        Ok(Self {
            sorts,
            sat,
            domain,
            numeric: V::new(),
            guards: V::new(),
        })
    }
    fn predicate(&mut self, p: Predicate, f: &mut Fuel) -> R<i32> {
        let k = p.lhs.0 as usize;
        let bits = &self.domain[k];
        let v = if bits.is_empty() {
            let eq = self.sat.variable(f)?;
            let less = self.sat.variable(f)?;
            self.numeric.push((p, eq, less), f)?;
            eq
        } else {
            match p.rhs {
                Right::Literal(Value::Bool(b)) => bits[usize::from(b)],
                Right::Literal(Value::Enum(s)) => {
                    let Sort::Enum { values, .. } = &self.sorts[k] else {
                        return Err(Error::Type);
                    };
                    f.step(values.len())?;
                    bits[values.iter().position(|&x| x == s).ok_or(Error::Type)?]
                }
                Right::Var(v) => {
                    let eq = self.sat.variable(f)?;
                    for (&a, &b) in bits.iter().zip(self.domain[v.0 as usize].iter()) {
                        self.sat.clause(&[-a, -b, eq], f)?;
                        self.sat.clause(&[-a, b, -eq], f)?;
                    }
                    eq
                }
                _ => return Err(Error::Type),
            }
        };
        Ok(if p.negated { -v } else { v })
    }
    fn modal(
        &mut self,
        id: RowId,
        atom: Modal,
        guards: &[Predicate],
        ctx: &Context,
        f: &mut Fuel,
    ) -> R<()> {
        let mut cond = V::new();
        for &g in guards {
            cond.push(-self.predicate(g, f)?, f)?;
        }
        let window = window(ctx, id, f)?;
        let span = span(window)?;
        if atom.op == Op::F {
            for &((actor, action, day), v) in ctx.occurrences.iter() {
                f.step(1)?;
                if (actor, action) == (atom.actor, atom.action) && span.contains(day) {
                    cond.push(-self.domain[v.0 as usize][1], f)?;
                    self.sat.assert_rows(&cond, &[id], f)?;
                    cond.pop();
                }
            }
        } else if atom.op == Op::O
            && let Some(w) = window
        {
            let mut clause = copy(&cond, f)?;
            for &(_, v) in w.choices.iter() {
                f.step(1)?;
                clause.push(self.domain[v.0 as usize][1], f)?;
            }
            self.sat.assert_rows(&clause, &[id], f)?;
        }
        for (old, other, prior_days, prior) in self.guards.iter() {
            f.step(1)?;
            if excludes((atom, span), (*other, *prior_days)) {
                let mut row = copy(&cond, f)?;
                row.extend_from_slice(prior, f)?;
                self.sat.assert_rows(&row, &[*old, id], f)?;
            }
        }
        self.guards.push((id, atom, span, cond), f)?;
        Ok(())
    }
    fn search(
        mut self,
        rows: &[&Linear],
        origins: &[RowId],
        idl: bool,
        f: &mut Fuel,
    ) -> Search<Trial> {
        let base_support = |used: &[bool], f: &mut Fuel| -> R<V<RowId>> {
            let mut support = V::new();
            f.step(origins.len())?;
            for (&id, &needed) in origins.iter().zip(used) {
                if needed {
                    support.push(id, f)?;
                }
            }
            Ok(support)
        };
        if !rows.is_empty()
            && !self.numeric.is_empty()
            && let Arithmetic::Conflict(used) = feasibility(self.sorts, rows, idl, f)?
        {
            return Ok(Trial::Conflict(base_support(&used, f)?));
        }
        while self.sat.solve(f)? {
            let mut extra = V::new();
            let mut assumptions = V::new();
            for &(p, eq, less) in self.numeric.iter() {
                let equal = self.sat.value(eq)?;
                let lt = self.sat.value(less)?;
                for forward in [true, false] {
                    if !equal && forward != lt {
                        continue;
                    }
                    let a = if forward { 1 } else { -1 };
                    let mut terms = copy(&[(p.lhs, Fraction::integer(a))], f)?;
                    let rhs = match p.rhs {
                        Right::Literal(Value::Number(q)) => {
                            if forward {
                                q
                            } else {
                                Fraction {
                                    num: q.num.checked_neg().ok_or(Stop::WireRange)?,
                                    den: q.den,
                                }
                            }
                        }
                        Right::Var(v) => {
                            terms.push((v, Fraction::integer(-a)), f)?;
                            Fraction::integer(0)
                        }
                        _ => return Err(Stop::OutsideFragment),
                    };
                    let causes = if equal {
                        (-eq, None)
                    } else {
                        (eq, Some(if lt { -less } else { less }))
                    };
                    assumptions.push(causes, f)?;
                    extra.push(
                        Linear {
                            terms,
                            rhs,
                            strict: !equal,
                        },
                        f,
                    )?;
                }
            }
            let mut all = copy(rows, f)?;
            for x in extra.iter() {
                all.push(x, f)?;
            }
            let values = if all.is_empty() {
                fill(self.sorts.len(), Fraction::integer(0), f)?
            } else {
                match feasibility(self.sorts, &all, idl && extra.is_empty(), f)? {
                    Arithmetic::Conflict(used) => {
                        let mut learned = V::new();
                        f.step(assumptions.len())?;
                        for (&needed, &(eq, side)) in
                            used[rows.len()..].iter().zip(assumptions.iter())
                        {
                            if needed {
                                learned.push(eq, f)?;
                                if let Some(lit) = side {
                                    learned.push(lit, f)?;
                                }
                            }
                        }
                        if learned.is_empty() {
                            return Ok(Trial::Conflict(base_support(&used, f)?));
                        }
                        self.sat
                            .assert_rows(&learned, &base_support(&used, f)?, f)?;
                        continue;
                    }
                    Arithmetic::Values(v) => v,
                }
            };
            let mut model = Model { values: V::new() };
            for (i, t) in self.sorts.iter().enumerate() {
                f.step(1 + self.domain[i].len())?;
                let x = match t {
                    Sort::Bool => Value::Bool(self.sat.value(self.domain[i][1])?),
                    Sort::Enum { values, .. } => {
                        let k = self.domain[i]
                            .iter()
                            .position(|&v| self.sat.value(v) == Ok(true))
                            .ok_or(Error::Model)?;
                        Value::Enum(values[k])
                    }
                    _ => Value::Number(values[i]),
                };
                model.values.push((Var(i as u32), x), f)?;
            }
            return Ok(Trial::Sat(model));
        }
        Ok(Trial::Conflict(self.sat.support(f)?))
    }
}
pub(crate) fn model(
    case: &Instance,
    ctx: &Context,
    facts: &Model,
    ids: &[RowId],
    f: &mut Fuel,
) -> Search<Trial> {
    let mut enc = Encoding::new(case.sorts(), f)?;
    let mut rows = V::new();
    let mut origins = V::new();
    for &(lhs, x) in facts.values.iter() {
        let value = enc.predicate(
            Predicate {
                lhs,
                rhs: Right::Literal(x),
                negated: false,
            },
            f,
        )?;
        enc.sat.clause(&[value], f)?;
    }
    let mut idl = true;
    for &id in ids {
        f.step(1)?;
        match &case.rows()[id.0 as usize].expr {
            Expr::Lra(a) | Expr::Lia(a) => {
                idl = false;
                origins.push(id, f)?;
                rows.push(a, f)?;
            }
            Expr::Idl(a) => {
                origins.push(id, f)?;
                rows.push(a, f)?;
            }
            Expr::Eq(p) => {
                let l = enc.predicate(*p, f)?;
                enc.sat.assert_rows(&[l], &[id], f)?;
            }
            Expr::Modal { atom, guards } => enc.modal(id, *atom, guards, ctx, f)?,
        }
    }
    enc.search(&rows, &origins, idl, f)
}

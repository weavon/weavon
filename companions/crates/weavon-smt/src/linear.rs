use super::*;
use BigRational as Q;
use core::cmp::Ordering;

#[derive(Debug, PartialEq, Eq)]
pub enum Feasible {
    Model(V<Fraction>),
    Refuted(Proof),
}

struct Tableau {
    data: V<Q>,
    basis: V<usize>,
    width: usize,
    slack: usize,
    artificial: usize,
}
impl Tableau {
    fn row(&self, i: usize) -> &[Q] {
        &self.data[i * self.width..(i + 1) * self.width]
    }
    fn rhs(&self, i: usize) -> &Q {
        &self.row(i)[self.width - 1]
    }
    fn eliminate(&mut self, i: usize, j: usize, p: usize, f: &mut Fuel) -> R<()> {
        let width = self.width;
        let scale = self.row(i)[j].copy(f)?;
        if scale.signum() == 0 {
            return Ok(());
        }
        f.step(width)?;
        for k in 0..width {
            if self.row(p)[k].signum() != 0 {
                let delta = self.row(p)[k].mul(&scale, f)?;
                self.data[i * width + k] = self.row(i)[k].sub(&delta, f)?;
            }
        }
        Ok(())
    }
    fn pivot(&mut self, p: usize, j: usize, f: &mut Fuel) -> R<()> {
        let d = self.row(p)[j].copy(f)?;
        f.step(self.width + self.basis.len())?;
        for k in p * self.width..(p + 1) * self.width {
            if self.data[k].signum() != 0 {
                self.data[k] = self.data[k].div(&d, f)?;
            }
        }
        for i in 0..=self.basis.len() {
            if i != p {
                self.eliminate(i, j, p, f)?;
            }
        }
        self.basis[p] = j;
        Ok(())
    }
    fn maximize(&mut self, end: usize, f: &mut Fuel) -> R<()> {
        let m = self.basis.len();
        for i in 0..m {
            self.eliminate(m, self.basis[i], i, f)?;
        }
        loop {
            f.step(end + m)?;
            let Some(j) = self.row(m)[..end].iter().position(|x| x.signum() < 0) else {
                return Ok(());
            };
            let mut best: Option<(usize, Q)> = None;
            for i in 0..m {
                if self.row(i)[j].signum() <= 0 {
                    continue;
                }
                let q = self.rhs(i).div(&self.row(i)[j], f)?;
                if let Some((old, min)) = &best
                    && q.cmp(min, f)?.then(self.basis[i].cmp(&self.basis[*old])) != Ordering::Less
                {
                    continue;
                }
                best = Some((i, q));
            }
            self.pivot(best.ok_or(Error::Evidence)?.0, j, f)?;
        }
    }
    fn dual(&self, rows: &[&Linear], f: &mut Fuel) -> R<Dual> {
        let m = self.basis.len();
        let coeff = &self.row(m)[self.slack..self.slack + rows.len()];

        let mut lcm = 1i128;
        for a in coeff {
            ensure(a.signum() >= 0, Error::Evidence)?;
            let den = a.to_wire(f)?.den;
            let (mut x, mut y) = (lcm, den);
            while y > 0 {
                f.step(1)?;
                (x, y) = (y, x % y);
            }
            let Some(next) = (lcm / x).checked_mul(den) else {
                lcm = 1;
                break;
            };
            lcm = next;
        }
        let encode = |factor, f: &mut Fuel| -> R<Dual> {
            let mut multipliers = V::new();
            let mut strict = false;
            let scale = Q::integer(factor, f)?;
            let rhs = self.rhs(m).mul(&scale, f)?.to_wire(f)?;
            for (a, r) in coeff.iter().zip(rows) {
                strict |= r.strict && a.signum() > 0;
                multipliers.push(a.mul(&scale, f)?.to_wire(f)?, f)?;
            }
            Ok(Dual {
                multipliers,
                rhs,
                strict,
            })
        };
        match encode(lcm, f) {
            Err(Error::Range) if lcm != 1 => encode(1, f),
            result => result,
        }
    }
    fn build(n: usize, rows: &[&Linear], strict: bool, f: &mut Fuel) -> R<Self> {
        let m = rows.len() + usize::from(strict);
        let slack = 2 * n + usize::from(strict);
        let artificial = slack + m;
        let width = artificial + 2;
        let size = (m + 1).checked_mul(width).ok_or(Error::Range)?;
        let mut data = V::new();
        data.try_reserve_exact(size, f)?;
        for _ in 0..size {
            data.push(Q::integer(0, f)?, f)?;
        }
        let mut basis = V::new();
        for (i, &r) in rows.iter().enumerate() {
            let d = Q::integer(1, f)?;
            let base = i * width;
            for &(v, a) in r.terms.iter() {
                let j = 2 * v.0 as usize;
                let q = Q::from_wire(a, f)?;
                data[base + j + 1] = q.neg(f)?;
                data[base + j] = q;
            }
            if r.strict {
                data[base + 2 * n] = d.copy(f)?;
            }
            data[base + slack + i] = d.copy(f)?;
            data[base + width - 1] = Q::from_wire(r.rhs, f)?;
            data[base + artificial] = Q::integer(-1, f)?;
            basis.push(slack + i, f)?;
        }
        if strict {
            let base = (m - 1) * width;
            for j in [2 * n, slack + m - 1, width - 1] {
                data[base + j] = Q::integer(1, f)?;
            }
            basis.push(slack + m - 1, f)?;
        }
        data[m * width + artificial] = Q::integer(1, f)?;
        let mut tab = Self {
            data,
            basis,
            width,
            slack,
            artificial,
        };
        let mut p = 0;
        for i in 1..m {
            if tab.rhs(i).cmp(tab.rhs(p), f)?.is_lt() {
                p = i;
            }
        }
        if m > 0 && tab.rhs(p).signum() < 0 {
            tab.pivot(p, artificial, f)?;
        }
        Ok(tab)
    }
}
enum Relax {
    Sat(V<Q>),
    Unsat(Dual),
}

fn relax(n: usize, rows: &[&Linear], f: &mut Fuel) -> R<Relax> {
    f.step(rows.len())?;
    let strict = rows.iter().any(|r| r.strict);
    let mut tab = Tableau::build(n, rows, strict, f)?;
    let m = tab.basis.len();
    tab.maximize(tab.width - 1, f)?;
    if tab.rhs(m).signum() < 0 {
        return Ok(Relax::Unsat(tab.dual(rows, f)?));
    }
    if strict {
        for i in 0..m {
            f.step(tab.artificial)?;
            if tab.basis[i] >= tab.artificial {
                let j = tab.row(i)[..tab.artificial]
                    .iter()
                    .position(|a| a.signum() != 0)
                    .ok_or(Error::Evidence)?;
                tab.pivot(i, j, f)?;
            }
        }
        for a in &mut tab.data[m * tab.width..] {
            *a = Q::integer(0, f)?;
        }
        tab.data[m * tab.width + 2 * n] = Q::integer(-1, f)?;
        tab.maximize(tab.artificial, f)?;
        if tab.rhs(m).signum() == 0 {
            return Ok(Relax::Unsat(tab.dual(rows, f)?));
        }
    }
    let mut values = V::new();
    for _ in 0..n {
        values.push(Q::integer(0, f)?, f)?;
    }
    for (i, &j) in tab.basis.iter().enumerate() {
        if j < 2 * n {
            values[j / 2] = if j % 2 == 0 {
                tab.rhs(i).copy(f)?
            } else {
                tab.rhs(i).neg(f)?
            };
        }
    }
    Ok(Relax::Sat(values))
}

fn bound(v: Var, k: i128, right: bool, f: &mut Fuel) -> R<Linear> {
    let rhs = if right {
        k.checked_add(1)
            .and_then(i128::checked_neg)
            .ok_or(Error::Range)?
    } else {
        k
    };
    Ok(Linear {
        terms: copy(&[(v, Fraction::integer(if right { -1 } else { 1 }))], f)?,
        rhs: Fraction::integer(rhs),
        strict: false,
    })
}

/// Exact feasibility on the supplied conjunction. Core shrinking happens in solve.
pub fn linear(sorts: &[Sort], rows: &[&Linear], f: &mut Fuel) -> Search<Feasible> {
    branch_search(sorts, rows, false, f)
}

pub(super) fn refute(sorts: &[Sort], rows: &[&Linear], f: &mut Fuel) -> Search<Proof> {
    match branch_search(sorts, rows, true, f)? {
        Feasible::Model(_) => Err(Stop::NoReplay),
        Feasible::Refuted(p) => Ok(p),
    }
}

enum Visit {
    Model(V<Fraction>),
    Closed,
    Open,
}

const SPLIT_STEPS: usize = 16_000_000;

fn branch_search(
    sorts: &[Sort],
    rows: &[&Linear],
    proof_only: bool,
    f: &mut Fuel,
) -> Search<Feasible> {
    ensure(sorts.len() <= 4096 && rows.len() <= 65536, Error::Range)?;
    let mut marks = fill(sorts.len(), usize::MAX, f)?;
    let mut total = 0;
    for (i, r) in rows.iter().enumerate() {
        f.step(1)?;
        ensure(r.terms.len() <= sorts.len(), Error::Range)?;
        total += r.terms.len();
        ensure(total <= 1048576, Error::Range)?;
        for &(v, a) in r.terms.iter() {
            f.step(1)?;
            let k = v.0 as usize;
            ensure(
                matches!(sorts.get(k), Some(Sort::Int | Sort::Real | Sort::TimeDay))
                    && a.num != 0
                    && marks[k] != i,
                Error::Type,
            )?;
            marks[k] = i;
        }
    }
    let values = match relax(sorts.len(), rows, f)? {
        Relax::Unsat(d) => return Ok(Feasible::Refuted(Proof::Farkas(d))),
        Relax::Sat(v) => v,
    };
    let mut search = Splits {
        sorts,
        proof_only,
        start_steps: f.steps_left(),
        tree: V::new(),
    };
    for limit in 1..=16 {
        match search.visit(rows, &values, limit, f)? {
            Visit::Model(v) => return Ok(Feasible::Model(v)),
            Visit::Closed => {
                return Ok(Feasible::Refuted(Proof::Split {
                    postorder: search.tree,
                }));
            }
            Visit::Open => {}
        }
    }
    Err(Stop::SplitDepth)
}

struct Splits<'a> {
    start_steps: usize,
    sorts: &'a [Sort],
    proof_only: bool,
    tree: V<Branch>,
}

impl Splits<'_> {
    fn visit(
        &mut self,
        rows: &[&Linear],
        values: &[Q],
        depth_left: u8,
        f: &mut Fuel,
    ) -> Search<Visit> {
        let mut choices = V::new();
        f.step(values.len())?;
        for (i, q) in values.iter().enumerate() {
            if !matches!(self.sorts[i], Sort::Int | Sort::TimeDay) || q.is_integer() {
                continue;
            }
            if depth_left == 0 {
                return Ok(Visit::Open);
            }
            let k = q.floor(f)?.to_wire(f)?.num;
            choices.push((Var(i as u32), k), f)?;
        }
        if choices.is_empty() {
            let mut model = V::new();
            for q in values {
                model.push(q.to_wire(f)?, f)?;
            }
            return Ok(Visit::Model(model));
        }
        let start = self.tree.len();
        'choice: for (i, &(var, k)) in choices.iter().enumerate() {
            for &(prev, limit) in &choices[..i] {
                f.step(1)?;
                if k == limit && interchangeable(rows, prev, var, f)? {
                    continue 'choice;
                }
            }
            if self.proof_only && has_identical_column(rows, var, f)? {
                continue;
            }
            let mut children = [None, None];
            for right in [false, true] {
                if self.start_steps - f.steps_left() >= SPLIT_STEPS {
                    return Err(Stop::SplitDepth);
                }
                let b = bound(var, k, right, f)?;
                let mut branch = copy(rows, f)?;
                branch.push(&b, f)?;
                let result = match relax(self.sorts.len(), &branch, f)? {
                    Relax::Unsat(d) => {
                        self.tree.push(Branch::Leaf(d), f)?;
                        Visit::Closed
                    }
                    Relax::Sat(v) => self.visit(&branch, &v, depth_left - 1, f)?,
                };
                match result {
                    Visit::Model(_) => return Ok(result),
                    Visit::Closed => {
                        children[usize::from(right)] = Some(self.tree.len() as u32 - 1)
                    }
                    Visit::Open if self.proof_only => break,
                    Visit::Open => {}
                }
            }
            if let [Some(left), Some(right)] = children {
                self.tree.push(
                    Branch::Split {
                        var,
                        bound: k,
                        left,
                        right,
                    },
                    f,
                )?;
                return Ok(Visit::Closed);
            }
            while self.tree.len() > start {
                f.step(1)?;
                self.tree.pop();
            }
        }
        Ok(Visit::Open)
    }
}

fn coeff(r: &Linear, var: Var) -> Option<Fraction> {
    r.terms.iter().find(|x| x.0 == var).map(|x| x.1)
}

fn has_identical_column(rows: &[&Linear], var: Var, f: &mut Fuel) -> R<bool> {
    for r in rows {
        f.step(r.terms.len() + 1)?;
        let Some(a) = coeff(r, var) else { continue };
        'other: for &(v, b) in r.terms.iter() {
            if v == var || a != b {
                continue;
            }
            for row in rows {
                f.step(2 * row.terms.len() + 1)?;
                if coeff(row, var) != coeff(row, v) {
                    continue 'other;
                }
            }
            return Ok(true);
        }
        return Ok(false);
    }
    Ok(false)
}

fn interchangeable(rows: &[&Linear], a: Var, b: Var, f: &mut Fuel) -> R<bool> {
    for row in rows {
        f.step(2 * row.terms.len() + 1)?;
        if let &[(v, q)] = &row.terms[..] {
            if v != a && v != b {
                continue;
            }
            let other = if v == a { b } else { a };
            f.step(rows.len())?;
            if !rows
                .iter()
                .any(|r| r.rhs == row.rhs && r.strict == row.strict && r.terms[..] == [(other, q)])
            {
                return Ok(false);
            }
        } else if coeff(row, a) != coeff(row, b) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn integer_row(row: &Linear, f: &mut Fuel) -> R<Linear> {
    let mut divisor = 0u128;
    for &(_, q) in row.terms.iter() {
        let mut y = q.num.unsigned_abs();
        while y > 0 {
            f.step(1)?;
            (divisor, y) = (y, divisor % y);
        }
    }
    let divisor = i128::try_from(divisor).unwrap_or(1).max(1);
    let mut terms = V::new();
    for &(v, a) in row.terms.iter() {
        f.step(1)?;
        terms.push((v, Fraction::integer(a.num / divisor)), f)?;
    }
    let b = Q::from_wire(row.rhs, f)?.div(&Q::integer(divisor, f)?, f)?;
    let floor = if row.strict && b.is_integer() {
        b.sub(&Q::integer(1, f)?, f)?
    } else {
        b.floor(f)?
    };
    Ok(Linear {
        terms,
        rhs: floor.to_wire(f)?,
        strict: false,
    })
}

fn fractional_cut(
    t: &Tableau,
    i: usize,
    rows: &[&Linear],
    f: &mut Fuel,
) -> R<Option<(Linear, V<usize>)>> {
    let mut sums = V::new();
    for _ in 0..t.slack / 2 {
        sums.push(Q::integer(0, f)?, f)?;
    }
    let mut rhs = Q::integer(0, f)?;
    let mut sources = V::new();
    for (index, (row, weight)) in rows
        .iter()
        .zip(&t.row(i)[t.slack..t.artificial])
        .enumerate()
    {
        let w = weight.sub(&weight.floor(f)?, f)?;
        if w.signum() == 0 {
            continue;
        }
        sources.push(index, f)?;
        for &(v, a) in row.terms.iter() {
            let x = &mut sums[v.0 as usize];
            *x = x.add(&w.mul(&Q::from_wire(a, f)?, f)?, f)?;
        }
        rhs = rhs.add(&w.mul(&Q::from_wire(row.rhs, f)?, f)?, f)?;
    }
    let mut terms = V::new();
    for (i, q) in sums.iter().enumerate() {
        if !q.is_integer() {
            return Ok(None);
        }
        if q.signum() != 0 {
            terms.push((Var(i as u32), q.to_wire(f)?), f)?;
        }
    }
    if rhs.is_integer() {
        return Ok(None);
    }
    Ok(Some((
        Linear {
            terms,
            rhs: rhs.floor(f)?.to_wire(f)?,
            strict: false,
        },
        sources,
    )))
}

pub(super) enum Arithmetic {
    Values(V<Fraction>),
    Conflict(V<bool>),
}

fn support(
    result: Feasible,
    n: usize,
    cuts: &[(Linear, V<usize>)],
    f: &mut Fuel,
) -> Search<Arithmetic> {
    let proof = match result {
        Feasible::Model(v) => return Ok(Arithmetic::Values(v)),
        Feasible::Refuted(p) => p,
    };
    let mut used = fill(n + cuts.len(), false, f)?;
    let mut mark = |dual: &Dual, f: &mut Fuel| -> R<()> {
        f.step(used.len())?;
        for (flag, q) in used.iter_mut().zip(dual.multipliers.iter()) {
            *flag |= q.num != 0;
        }
        Ok(())
    };
    match proof {
        Proof::Farkas(d) => mark(&d, f)?,
        Proof::Split { postorder } => {
            f.step(postorder.len())?;
            for node in postorder.iter() {
                if let Branch::Leaf(d) = node {
                    mark(d, f)?;
                }
            }
        }
        Proof::Derive(_) => return Err(Error::Evidence.into()),
    }
    for (_, sources) in cuts.iter().rev() {
        if used.pop() == Some(true) {
            f.step(sources.len())?;
            for &i in sources.iter() {
                used[i] = true;
            }
        }
    }
    Ok(Arithmetic::Conflict(used))
}

pub(super) fn feasibility(
    sorts: &[Sort],
    rows: &[&Linear],
    idl: bool,
    f: &mut Fuel,
) -> Search<Arithmetic> {
    if idl {
        return support(difference(sorts, rows, f)?, rows.len(), &[], f);
    }
    for row in rows {
        f.step(1 + row.terms.len())?;
        if row
            .terms
            .iter()
            .any(|&(v, q)| q.den != 1 || !matches!(sorts[v.0 as usize], Sort::Int | Sort::TimeDay))
        {
            return support(linear(sorts, rows, f)?, rows.len(), &[], f);
        }
    }
    let mut integral = V::new();
    for row in rows {
        match integer_row(row, f) {
            Ok(r) => integral.push(r, f)?,
            Err(Error::Range) => return support(linear(sorts, rows, f)?, rows.len(), &[], f),
            Err(e) => return Err(e.into()),
        }
    }
    let mut active = V::new();
    for r in integral.iter() {
        active.push(r, f)?;
    }
    let mut t = Tableau::build(sorts.len(), &active, false, f)?;
    t.maximize(t.width - 1, f)?;
    if t.rhs(active.len()).signum() < 0 {
        let mut used = V::new();
        for q in &t.row(active.len())[t.slack..t.artificial] {
            f.step(1)?;
            used.push(q.signum() != 0, f)?;
        }
        return Ok(Arithmetic::Conflict(used));
    }
    let mut cuts = V::new();
    for (i, &j) in t.basis.iter().enumerate() {
        f.step(1)?;
        if j < t.slack && !t.rhs(i).is_integer() && active.len() + cuts.len() < 65536 {
            match fractional_cut(&t, i, &active, f) {
                Ok(Some(cut)) => cuts.push(cut, f)?,
                Ok(None) | Err(Error::Range) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    for (cut, _) in cuts.iter() {
        active.push(cut, f)?;
    }
    support(linear(sorts, &active, f)?, rows.len(), &cuts, f)
}

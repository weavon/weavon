use super::*;
use BigRational as Q;

struct Arc {
    from: usize,
    to: usize,
    weight: Q,
}
/// Difference bounds use a fixed zero vertex. Rounded cycles fall back to integer splits.
pub fn difference(sorts: &[Sort], rows: &[&Linear], f: &mut Fuel) -> Search<Feasible> {
    ensure(sorts.len() <= 4096 && rows.len() <= 65536, Error::Range)?;
    let zero = sorts.len();
    let mut arcs = V::new();
    for a in rows {
        ensure(
            (1..=2).contains(&a.terms.len()) && a.rhs.den == 1,
            Error::Type,
        )?;
        let (mut from, mut to) = (zero, zero);
        for &(v, q) in a.terms.iter() {
            f.step(1)?;
            ensure(
                matches!(sorts.get(v.0 as usize), Some(Sort::Int | Sort::TimeDay))
                    && q.den == 1
                    && q.num.unsigned_abs() == 1,
                Error::Type,
            )?;
            let slot = if q.num < 0 { &mut from } else { &mut to };
            ensure(*slot == zero, Error::Type)?;
            *slot = v.0 as usize;
        }
        ensure(from != to, Error::Type)?;
        let weight = Q::integer(a.rhs.num, f)?.sub(&Q::integer(i128::from(a.strict), f)?, f)?;
        arcs.push(Arc { from, to, weight }, f)?;
    }
    let mut distances = V::new();
    for _ in 0..=zero {
        distances.push(Q::integer(0, f)?, f)?;
    }
    let mut pred = fill(zero + 1, None, f)?;
    let mut last = 0;
    for _ in 0..=zero {
        f.step(1 + arcs.len())?;
        let mut changed = false;
        for (i, e) in arcs.iter().enumerate() {
            let d = distances[e.from].add(&e.weight, f)?;
            if d.cmp(&distances[e.to], f)?.is_lt() {
                distances[e.to] = d;
                pred[e.to] = Some(i);
                last = e.to;
                changed = true;
            }
        }
        if !changed {
            let mut model = V::new();
            for d in &distances[..zero] {
                model.push(d.sub(&distances[zero], f)?.to_wire(f)?, f)?;
            }
            return Ok(Feasible::Model(model));
        }
    }
    for _ in 0..=zero {
        f.step(1)?;
        last = arcs[pred[last].ok_or(Error::Evidence)?].from;
    }
    let mut v = last;
    let mut multipliers = fill(rows.len(), Fraction::integer(0), f)?;
    let mut rhs = Q::integer(0, f)?;
    let mut strict = false;
    loop {
        f.step(1)?;
        let i = pred[v].ok_or(Error::Evidence)?;
        multipliers[i] = Fraction::integer(1);
        rhs = rhs.add(&Q::integer(rows[i].rhs.num, f)?, f)?;
        strict |= rows[i].strict;
        v = arcs[i].from;
        if v == last {
            break;
        }
    }
    if rhs.signum() > 0 {
        return linear(sorts, rows, f);
    }
    Ok(Feasible::Refuted(Proof::Farkas(Dual {
        multipliers,
        rhs: rhs.to_wire(f)?,
        strict,
    })))
}

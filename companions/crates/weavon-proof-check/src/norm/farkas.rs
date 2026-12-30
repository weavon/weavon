//! Exact refutations of linear inequalities.

use crate::{
    Error, R, V,
    arithmetic::{BigRational, Fraction},
};
use weavon_base::Fuel;

/// Nonnegative row weights and the contradiction that they claim to derive.
#[derive(Debug, PartialEq, Eq)]
pub struct Dual {
    pub multipliers: V<Fraction>,
    pub rhs: Fraction,
    pub strict: bool,
}

/// `coeffs · x <= rhs`, or `<` when strict.
#[derive(Debug, PartialEq, Eq)]
pub struct Inequality {
    pub coeffs: V<Fraction>,
    pub rhs: Fraction,
    pub strict: bool,
}

/// `x <= limit`, or `-x <= limit` when negated.
#[derive(Clone, Copy)]
pub(crate) struct Bound {
    pub(crate) column: usize,
    pub(crate) negated: bool,
    pub(crate) limit: i128,
}

pub(crate) fn filled<T: Copy>(len: usize, x: T, f: &mut Fuel) -> R<V<T>> {
    f.step(len)?;
    let mut all = V::new();
    all.try_reserve_exact(len, f)?;
    for _ in 0..len {
        all.push(x, f)?;
    }
    Ok(all)
}

/// Add the weighted rows and the weighted path bounds. Mark each weighted row in `used`.
pub(crate) fn contradiction(
    rows: &[&Inequality],
    path: &[Bound],
    width: usize,
    dual: &Dual,
    used: &mut [bool],
    f: &mut Fuel,
) -> R<()> {
    if dual.multipliers.len() != rows.len() + path.len() {
        return Err(Error::Mismatch);
    }
    let mut columns = V::new();
    columns.try_reserve_exact(width, f)?;
    for _ in 0..width {
        columns.push(BigRational::integer(0, f)?, f)?;
    }
    let mut rhs = BigRational::integer(0, f)?;
    let mut strict = false;
    let (row_weights, path_weights) = dual.multipliers.split_at(rows.len());
    for ((row, &weight), used) in rows.iter().zip(row_weights).zip(used) {
        let weight = BigRational::from_wire(weight, f)?;
        match weight.signum() {
            0 => continue,
            -1 => return Err(Error::Range),
            _ => *used = true,
        }
        f.step(width)?;
        for (sum, &coeff) in columns.iter_mut().zip(row.coeffs.iter()) {
            if coeff.num != 0 {
                *sum = sum.add(&weight.mul(&BigRational::from_wire(coeff, f)?, f)?, f)?;
            }
        }
        rhs = rhs.add(&weight.mul(&BigRational::from_wire(row.rhs, f)?, f)?, f)?;
        strict |= row.strict;
    }
    for (bound, &weight) in path.iter().zip(path_weights) {
        let weight = BigRational::from_wire(weight, f)?;
        if weight.signum() < 0 {
            return Err(Error::Range);
        }
        let sum = columns.get_mut(bound.column).ok_or(Error::Unbound)?;
        *sum = if bound.negated {
            sum.sub(&weight, f)?
        } else {
            sum.add(&weight, f)?
        };
        rhs = rhs.add(&weight.mul(&BigRational::integer(bound.limit, f)?, f)?, f)?;
    }
    f.step(width)?;
    let contradicts = rhs.signum() < 0 || rhs.signum() == 0 && strict;
    if columns.iter().any(|sum| sum.signum() != 0)
        || !contradicts
        || strict != dual.strict
        || rhs != BigRational::from_wire(dual.rhs, f)?
    {
        return Err(Error::Mismatch);
    }
    Ok(())
}

/// Replay one combination and return the rows that carry weight.
pub(crate) fn replay(rows: &[&Inequality], width: usize, dual: &Dual, f: &mut Fuel) -> R<V<bool>> {
    let mut used = filled(rows.len(), false, f)?;
    contradiction(rows, &[], width, dual, &mut used, f)?;
    Ok(used)
}

/// A weighted contradiction gives one dependency. Rank `rows - 1` rules out a second.
///
/// The rank modulo a prime never exceeds the exact rank, so it can prove the
/// bound. Exact elimination decides only when it does not.
pub(crate) fn minimal(rows: &[&Inequality], f: &mut Fuel) -> R<()> {
    if modular_rank(rows, f)? + 1 == rows.len() || rank(rows, f)? + 1 == rows.len() {
        Ok(())
    } else {
        Err(Error::Rank)
    }
}

const PRIME: u64 = (1 << 61) - 1;

fn times(a: u64, b: u64) -> u64 {
    let wide = u128::from(a) * u128::from(b);
    let sum = (wide >> 61) as u64 + (wide as u64 & PRIME);
    if sum >= PRIME { sum - PRIME } else { sum }
}

/// The inverse of a nonzero residue, by Fermat's little theorem.
fn inverse(mut a: u64, f: &mut Fuel) -> R<u64> {
    f.step(122)?;
    let mut out = 1;
    let mut power = PRIME - 2;
    while power > 0 {
        if power & 1 == 1 {
            out = times(out, a);
        }
        a = times(a, a);
        power >>= 1;
    }
    Ok(out)
}

fn residue(n: i128) -> u64 {
    n.rem_euclid(i128::from(PRIME)) as u64
}

/// A lower bound of the rank. It is 0 when the prime divides a denominator.
fn modular_rank(rows: &[&Inequality], f: &mut Fuel) -> R<usize> {
    let width = rows.first().map_or(0, |row| row.coeffs.len());
    let mut matrix = V::new();
    matrix.try_reserve_exact(rows.len().saturating_mul(width), f)?;
    for x in rows.iter().flat_map(|row| row.coeffs.iter()) {
        f.step(1)?;
        let scale = match residue(x.den) {
            0 => return Ok(0),
            1 => 1,
            den => inverse(den, f)?,
        };
        matrix.push(times(residue(x.num), scale), f)?;
    }
    let mut rank = 0;
    for column in 0..width {
        f.step(rows.len() - rank)?;
        let Some(at) = (rank..rows.len()).find(|&at| matrix[at * width + column] != 0) else {
            continue;
        };
        let (done, rest) = matrix.split_at_mut((rank + 1) * width);
        let pivot = &mut done[rank * width..];
        if at > rank {
            pivot.swap_with_slice(&mut rest[(at - rank - 1) * width..][..width]);
        }
        let scale = PRIME - inverse(pivot[column], f)?;
        for line in rest.chunks_exact_mut(width) {
            f.step(width - column)?;
            let scale = times(line[column], scale);
            for (x, &p) in line[column..].iter_mut().zip(&pivot[column..]) {
                *x = (*x + times(scale, p)) % PRIME;
            }
        }
        rank += 1;
        if rank == rows.len() {
            break;
        }
    }
    Ok(rank)
}

fn rank(rows: &[&Inequality], f: &mut Fuel) -> R<usize> {
    let width = rows.first().map_or(0, |row| row.coeffs.len());
    let mut matrix = V::new();
    for row in rows {
        let mut line = V::new();
        line.try_reserve_exact(width, f)?;
        for &coeff in row.coeffs.iter() {
            line.push(BigRational::from_wire(coeff, f)?, f)?;
        }
        matrix.push(line, f)?;
    }
    let mut rank = 0;
    for column in 0..width {
        f.step(matrix.len() - rank)?;
        let Some(at) = (rank..matrix.len()).find(|&i| matrix[i][column].signum() != 0) else {
            continue;
        };
        matrix.swap(rank, at);
        let (done, rest) = matrix.split_at_mut(rank + 1);
        let pivot = &done[rank];
        for line in rest {
            if line[column].signum() == 0 {
                continue;
            }
            let scale = line[column].div(&pivot[column], f)?;
            for (x, p) in line[column..].iter_mut().zip(&pivot[column..]) {
                if p.signum() != 0 {
                    *x = x.sub(&scale.mul(p, f)?, f)?;
                }
            }
        }
        rank += 1;
        if rank == matrix.len() {
            break;
        }
    }
    Ok(rank)
}

/// Reject two rows that are positive multiples of each other.
pub(crate) fn distinct(rows: &[&Inequality], f: &mut Fuel) -> R<()> {
    let mut seen: V<(V<BigRational>, bool)> = V::new();
    for row in rows {
        let values = || row.coeffs.iter().chain([&row.rhs]);
        f.step(row.coeffs.len() + 1)?;
        let first = values().find(|x| x.num != 0).copied();
        let scale = BigRational::from_wire(first.unwrap_or(Fraction::integer(1)), f)?;
        let scale = if scale.signum() < 0 {
            scale.neg(f)?
        } else {
            scale
        };
        let mut line = V::new();
        line.try_reserve_exact(row.coeffs.len() + 1, f)?;
        for &x in values() {
            line.push(BigRational::from_wire(x, f)?.div(&scale, f)?, f)?;
        }
        for (other, strict) in seen.iter() {
            let same = other.iter().zip(line.iter()).take_while(|(a, b)| a == b);
            let same = same.count();
            f.step(same + 1)?;
            if same == line.len() && *strict == row.strict {
                return Err(Error::Support);
            }
        }
        seen.push((line, row.strict), f)?;
    }
    Ok(())
}

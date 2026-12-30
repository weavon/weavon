//! Line break opportunities of UAX #14.
use super::data::{Line, Line::*, Mark, line};
use alloc::vec::Vec;
use weavon_base::{BoundedVec, BudgetError, Fuel};

/// What can happen between a character and the one before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Joint {
    /// Both belong to one user-perceived character.
    #[default]
    Fused,
    /// Only a word that is wider than the line breaks here.
    Tight,
    /// A line can end here.
    Open,
    /// A line must end here.
    Required,
}

#[derive(Clone, Copy)]
struct Unit {
    c: char,
    class: Line,
    mark: Mark,
    wide: bool,
    at: usize,
    joiner: bool,
}

fn required(c: Line) -> bool {
    matches!(c, Bk | Cr | Lf | Nl)
}
fn alphabetic(c: Line) -> bool {
    matches!(c, Al | Hl)
}
fn korean(c: Line) -> bool {
    matches!(c, Jl | Jv | Jt | H2 | H3)
}
fn syllable(u: Unit) -> bool {
    matches!(u.class, Ak | As) || u.c == '\u{25cc}'
}

/// The joint before each character. `strict` applies the East Asian rules
/// for the first and last character of a line (`w:kinsoku`).
pub(crate) fn joints(
    chars: &[char],
    strict: bool,
    f: &mut Fuel,
) -> Result<Vec<Joint>, BudgetError> {
    f.step(chars.len().checked_mul(2).ok_or(BudgetError::Overflow)?)?;
    let mut units: BoundedVec<Unit> = BoundedVec::new();
    units.try_reserve_exact(chars.len(), f)?;
    for (at, &c) in chars.iter().enumerate() {
        let (mut class, mark, wide) = line(c);
        class = match class {
            Cj if strict => Ns,
            Cj => Id,
            Cl | Op | Ns | Ex | In if wide && !strict => Id,
            other => other,
        };
        let joiner = class == Zwj;
        if matches!(class, Cm | Zwj) {
            if let Some(last) = units
                .last_mut()
                .filter(|u| !required(u.class) && !matches!(u.class, Sp | Zw))
            {
                last.joiner = joiner;
                continue;
            }
            class = Al;
        }
        units.push(
            Unit {
                c,
                class,
                mark,
                wide,
                at,
                joiner,
            },
            f,
        )?;
    }
    let mut out = BoundedVec::new();
    out.try_reserve_exact(chars.len(), f)?;
    let mut out = out.into_vec();
    out.resize(chars.len(), Joint::Fused);
    let mut solid = None;
    let mut regional = 0;
    let mut number = false;
    for i in 1..units.len() {
        let before = units[i - 1].class;
        if before != Sp {
            solid = Some(i - 1);
        }
        regional = if before == Ri { regional + 1 } else { 0 };
        let closed = number && matches!(before, Cl | Cp);
        number = before == Nu || number && matches!(before, Sy | Is);
        out[units[i].at] = if fused(&units, i, regional) {
            Joint::Fused
        } else if required(before) {
            Joint::Required
        } else if open(&units, i, solid, number, closed) {
            Joint::Open
        } else {
            Joint::Tight
        };
    }
    Ok(out)
}

/// Rules LB5, LB8a, LB26, LB28a, LB30a and LB30b.
fn fused(units: &[Unit], i: usize, regional: usize) -> bool {
    let (left, right) = (units[i - 1], units[i]);
    let before = i.checked_sub(2).map(|at| units[at]);
    let after = units.get(i + 1).map(|u| u.class);
    let (a, b) = (left.class, right.class);
    a == Cr && b == Lf
        || left.joiner && !required(b)
        || matches!(
            (a, b),
            (Jl, Jl | Jv | H2 | H3) | (Jv | H2, Jv | Jt) | (Jt | H3, Jt)
        )
        || a == Ap && syllable(right)
        || syllable(left) && (matches!(b, Vf | Vi) || syllable(right) && after == Some(Vf))
        || a == Vi && before.is_some_and(syllable) && (b == Ak || right.c == '\u{25cc}')
        || b == Ri && regional % 2 == 1
        || b == Em && (a == Eb || left.mark == Mark::Reserved)
}

/// Rules LB6 to LB31 without the ones in [`fused`].
fn open(units: &[Unit], i: usize, solid: Option<usize>, number: bool, closed: bool) -> bool {
    let (left, right) = (units[i - 1], units[i]);
    let (a, b) = (left.class, right.class);
    if required(b) || matches!(b, Sp | Zw) {
        return false;
    }
    let last = solid.map(|at| units[at].class);
    if last == Some(Zw) {
        return true;
    }
    if a == Wj
        || b == Wj
        || a == Gl
        || b == Gl && !matches!(a, Sp | Hy | Hh)
        || matches!(b, Cl | Cp | Ex | Sy)
        || last == Some(Op)
    {
        return false;
    }
    let before = i.checked_sub(2).map(|at| units[at]);
    let next = units.get(i + 1);
    let after = next.map(|u| u.class);
    if let Some(at) = solid
        && units[at].class == Qu
        && units[at].mark == Mark::Initial
        && (at == 0
            || matches!(
                units[at - 1].class,
                Bk | Cr | Lf | Nl | Op | Qu | Gl | Sp | Zw
            ))
    {
        return false;
    }
    if b == Qu
        && right.mark == Mark::Final
        && after.is_none_or(|c| {
            matches!(
                c,
                Sp | Gl | Wj | Cl | Qu | Cp | Ex | Is | Sy | Bk | Cr | Lf | Nl | Zw
            )
        })
    {
        return false;
    }
    if b == Is {
        return a == Sp && after == Some(Nu);
    }
    if b == Ns && matches!(last, Some(Cl | Cp)) || b == B2 && last == Some(B2) {
        return false;
    }
    if a == Sp {
        return true;
    }
    if b == Qu && (right.mark != Mark::Initial || !left.wide || next.is_none_or(|u| !u.wide))
        || a == Qu && (left.mark != Mark::Final || !right.wide || before.is_none_or(|u| !u.wide))
    {
        return false;
    }
    if a == Cb || b == Cb {
        return true;
    }
    if matches!(a, Hy | Hh)
        && (alphabetic(b)
            && before.is_none_or(|u| matches!(u.class, Bk | Cr | Lf | Nl | Sp | Zw | Cb | Gl))
            || b != Hl && before.is_some_and(|u| u.class == Hl))
    {
        return false;
    }
    if matches!(b, Ba | Hh | Hy | Ns | In) || a == Bb || a == Sy && b == Hl {
        return false;
    }
    if alphabetic(a) && matches!(b, Nu | Pr | Po | Al | Hl)
        || alphabetic(b) && matches!(a, Nu | Pr | Po | Is)
    {
        return false;
    }
    if a == Pr && (matches!(b, Id | Eb | Em) || korean(b))
        || b == Po && (matches!(a, Id | Eb | Em) || korean(a))
    {
        return false;
    }
    if (closed || number) && matches!(b, Po | Pr)
        || b == Nu && (matches!(a, Po | Pr | Hy | Is) || number)
        || matches!(a, Po | Pr)
            && b == Op
            && (after == Some(Nu)
                || after == Some(Is) && units.get(i + 2).is_some_and(|u| u.class == Nu))
    {
        return false;
    }
    !((alphabetic(a) || a == Nu) && b == Op && !right.wide
        || a == Cp && !left.wide && (alphabetic(b) || b == Nu))
}

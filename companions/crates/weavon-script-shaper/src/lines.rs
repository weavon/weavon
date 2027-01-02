use super::*;
use unicode::{Category, Line, Line::*, category, east, line, pict};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Break {
    pub byte: usize,
    pub mandatory: bool,
}

#[derive(Clone, Copy)]
struct Unit {
    /// A letter stands in for a mark that has no base.
    c: char,
    kind: Line,
    byte: usize,
    zwj: bool,
}

fn hard(l: Line) -> bool {
    matches!(l, Bk | Cr | Lf | Nl)
}
fn alpha(l: Line) -> bool {
    matches!(l, Al | Hl)
}
fn korean(l: Line) -> bool {
    matches!(l, Jl | Jv | Jt | H2 | H3)
}
fn syllable(a: Unit) -> bool {
    matches!(a.kind, Ak | As) || a.c == '◌'
}

/// Return UTF-8 positions after allowed and mandatory breaks, including end of text.
pub fn line_breaks(text: &str, f: &mut Fuel) -> Result<Vec<Break>> {
    f.step(text.len())?;
    let mut units: Vec<Unit> = buffer(text.chars().count(), f)?;
    for (byte, c) in text.char_indices() {
        let kind = match line(c) {
            Ai | Sg | Xx => Al,
            Sa if matches!(category(c), Category::Mn | Category::Mc) => Cm,
            Sa => Al,
            Cj => Ns,
            k => k,
        };
        let zwj = kind == Zwj;
        if matches!(kind, Cm | Zwj) {
            if let Some(last) = units
                .last_mut()
                .filter(|a| !hard(a.kind) && !matches!(a.kind, Sp | Zw))
            {
                last.zwj = zwj;
                continue;
            }
            units.push(Unit {
                byte,
                c: 'A',
                kind: Al,
                zwj,
            });
            continue;
        }
        units.push(Unit { byte, c, kind, zwj });
    }
    let mut out = Vec::new();
    let mut ri = 0;
    let mut non_space = None;
    let mut number = false;
    for i in 1..units.len() {
        let a = units[i - 1].kind;
        if a != Sp {
            non_space = Some(i - 1)
        }
        if a == Ri {
            ri += 1
        } else {
            ri = 0
        }
        let closed = number && matches!(a, Cl | Cp);
        number = a == Nu || number && matches!(a, Sy | Is);
        if allowed(&units, i, non_space, ri, number, closed) {
            push(
                &mut out,
                Break {
                    byte: units[i].byte,
                    mandatory: hard(a),
                },
                f,
            )?
        }
    }
    push(
        &mut out,
        Break {
            byte: text.len(),
            mandatory: true,
        },
        f,
    )?;
    Ok(out)
}

fn allowed(
    u: &[Unit],
    i: usize,
    non_space: Option<usize>,
    ri: usize,
    number: bool,
    closed: bool,
) -> bool {
    let left = u[i - 1];
    let right = u[i];
    let (a, b) = (left.kind, right.kind);
    if a == Cr && b == Lf {
        return false;
    }
    if hard(a) {
        return true;
    }
    if hard(b) || matches!(b, Sp | Zw) {
        return false;
    }
    let last = non_space.map(|j| u[j].kind);
    if last == Some(Zw) {
        return true;
    }
    if left.zwj
        || a == Wj
        || b == Wj
        || a == Gl
        || b == Gl && !matches!(a, Sp | Hy | Hh)
        || matches!(b, Cl | Cp | Ex | Sy)
        || last == Some(Op)
    {
        return false;
    }
    if let Some(j) = non_space
        && u[j].kind == Qu
        && category(u[j].c) == Category::Pi
        && (j == 0 || matches!(u[j - 1].kind, Bk | Cr | Lf | Nl | Op | Qu | Gl | Sp | Zw))
    {
        return false;
    }
    let next = u.get(i + 1);
    let following = next.map(|x| x.kind);
    let prev = i.checked_sub(2).map(|j| u[j]);
    if b == Qu
        && category(right.c) == Category::Pf
        && matches!(
            following,
            None | Some(Sp | Gl | Wj | Cl | Qu | Cp | Ex | Is | Sy | Bk | Cr | Lf | Nl | Zw)
        )
    {
        return false;
    }
    if b == Is {
        return a == Sp && following == Some(Nu);
    }
    if b == Ns && matches!(last, Some(Cl | Cp)) || b == B2 && last == Some(B2) {
        return false;
    }
    if a == Sp {
        return true;
    }
    if b == Qu
        && (category(right.c) != Category::Pi || !east(left.c) || next.is_none_or(|x| !east(x.c)))
        || a == Qu
            && (category(left.c) != Category::Pf
                || !east(right.c)
                || prev.is_none_or(|x| !east(x.c)))
    {
        return false;
    }
    if matches!(a, Cb) || matches!(b, Cb) {
        return true;
    }
    if matches!(a, Hy | Hh)
        && (alpha(b)
            && prev.is_none_or(|x| matches!(x.kind, Bk | Cr | Lf | Nl | Sp | Zw | Cb | Gl))
            || b != Hl && prev.is_some_and(|x| x.kind == Hl))
    {
        return false;
    }
    if matches!(b, Ba | Hh | Hy | Ns | In) || a == Bb || a == Sy && b == Hl {
        return false;
    }
    if alpha(a) && matches!(b, Nu | Pr | Po | Al | Hl) || alpha(b) && matches!(a, Nu | Pr | Po | Is)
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
            && (following == Some(Nu)
                || following == Some(Is) && u.get(i + 2).is_some_and(|x| x.kind == Nu))
    {
        return false;
    }
    if matches!(
        (a, b),
        (Jl, Jl | Jv | H2 | H3) | (Jv | H2, Jv | Jt) | (Jt | H3, Jt)
    ) {
        return false;
    }
    if a == Ap && syllable(right)
        || syllable(left) && (matches!(b, Vf | Vi) || syllable(right) && following == Some(Vf))
        || a == Vi && prev.is_some_and(syllable) && (b == Ak || right.c == '◌')
    {
        return false;
    }
    if (alpha(a) || a == Nu) && b == Op && !east(right.c)
        || a == Cp && !east(left.c) && (alpha(b) || b == Nu)
    {
        return false;
    }
    if b == Ri && ri % 2 == 1
        || b == Em && (a == Eb || category(left.c) == Category::Cn && pict(left.c))
    {
        return false;
    }
    true
}

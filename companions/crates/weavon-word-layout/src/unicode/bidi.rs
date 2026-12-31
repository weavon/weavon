//! The Unicode bidirectional algorithm of UAX #9 for one paragraph.
use super::data::{Bidi, Bidi::*, bracket};
use alloc::vec::Vec;
use weavon_base::{BoundedVec, BudgetError, Fuel};

type Result<T> = core::result::Result<T, BudgetError>;
const MAX_DEPTH: u8 = 125;
const BRACKET_DEPTH: usize = 63;

fn isolate(c: Bidi) -> bool {
    matches!(c, Lri | Rli | Fsi)
}
/// Rule X9 removes these classes, so they have no place in the visual order.
pub(crate) fn removed(c: Bidi) -> bool {
    matches!(c, Bn | Lre | Rle | Lro | Rlo | Pdf)
}
fn direction(level: u8) -> Bidi {
    if level % 2 == 1 { R } else { L }
}
fn strong(c: Bidi) -> Option<Bidi> {
    match c {
        L => Some(L),
        R | En | An => Some(R),
        _ => None,
    }
}
fn filled<T: Copy>(value: T, count: usize, f: &mut Fuel) -> Result<Vec<T>> {
    let mut out = BoundedVec::new();
    out.try_reserve_exact(count, f)?;
    let mut out = out.into_vec();
    out.resize(count, value);
    Ok(out)
}
/// Rules P2 and P3 from `at` to the matching isolate end or the paragraph end.
fn first_strong(classes: &[Bidi], mut at: usize, pairs: &[usize], f: &mut Fuel) -> Result<u8> {
    while let Some(&class) = classes.get(at) {
        f.step(1)?;
        match class {
            L => return Ok(0),
            R | Al => return Ok(1),
            Pdi if pairs[at] < classes.len() => break,
            _ if isolate(class) => at = pairs[at],
            _ => {}
        }
        at += 1;
    }
    Ok(0)
}

#[derive(Clone, Copy)]
struct Status {
    level: u8,
    forced: Option<Bidi>,
    isolate: bool,
}

/// The paragraph level and one resolved level for each character, before rule L1.
pub(crate) fn resolve(
    chars: &[char],
    classes: &[Bidi],
    base: Option<bool>,
    f: &mut Fuel,
) -> Result<(u8, Vec<u8>)> {
    let n = classes.len();
    f.step(n)?;
    if base != Some(true)
        && classes
            .iter()
            .all(|c| matches!(c, L | En | Es | Et | Cs | Nsm | On | Ws | S | Bn))
    {
        return Ok((0, filled(0, n, f)?));
    }
    let mut pairs = filled(n, n, f)?;
    let mut open = BoundedVec::new();
    for (i, &class) in classes.iter().enumerate() {
        if isolate(class) {
            open.push(i, f)?;
        } else if class == Pdi
            && let Some(start) = open.pop()
        {
            pairs[start] = i;
            pairs[i] = start;
        }
    }
    let base = match base {
        Some(rtl) => u8::from(rtl),
        None => first_strong(classes, 0, &pairs, f)?,
    };
    let mut types = filled(On, n, f)?;
    types.copy_from_slice(classes);
    let levels = explicit(classes, &pairs, base, &mut types, f)?;
    let levels = implicit(chars, classes, &pairs, (base, levels), &mut types, f)?;
    Ok((base, levels))
}

/// Rules X1 to X8.
fn explicit(
    classes: &[Bidi],
    pairs: &[usize],
    base: u8,
    types: &mut [Bidi],
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    let mut levels = filled(base, classes.len(), f)?;
    let mut stack = [Status {
        level: base,
        forced: None,
        isolate: false,
    }; MAX_DEPTH as usize + 1];
    let (mut top, mut valid) = (0, 0usize);
    let (mut overflow_isolates, mut overflow_embeddings) = (0usize, 0usize);
    for (i, &class) in classes.iter().enumerate() {
        f.step(1)?;
        let current = stack[top];
        levels[i] = current.level;
        match class {
            Rle | Lre | Rlo | Lro | Rli | Lri | Fsi => {
                let right = matches!(class, Rle | Rlo | Rli)
                    || class == Fsi && first_strong(classes, i + 1, pairs, f)? == 1;
                let level = current.level + 1 + u8::from((current.level % 2 == 1) == right);
                if isolate(class) {
                    types[i] = current.forced.unwrap_or(class);
                }
                if level <= MAX_DEPTH && overflow_isolates == 0 && overflow_embeddings == 0 {
                    valid += usize::from(isolate(class));
                    top += 1;
                    stack[top] = Status {
                        level,
                        forced: match class {
                            Lro => Some(L),
                            Rlo => Some(R),
                            _ => None,
                        },
                        isolate: isolate(class),
                    };
                } else if isolate(class) {
                    overflow_isolates += 1;
                } else if overflow_isolates == 0 {
                    overflow_embeddings += 1;
                }
            }
            Pdi => {
                if overflow_isolates > 0 {
                    overflow_isolates -= 1;
                } else if valid > 0 {
                    overflow_embeddings = 0;
                    while !stack[top].isolate {
                        top -= 1;
                    }
                    top -= 1;
                    valid -= 1;
                }
                levels[i] = stack[top].level;
                types[i] = stack[top].forced.unwrap_or(class);
            }
            Pdf if overflow_isolates > 0 => {}
            Pdf if overflow_embeddings > 0 => overflow_embeddings -= 1,
            Pdf => top -= usize::from(top > 0 && !current.isolate),
            B => levels[i] = base,
            Bn => {}
            _ => types[i] = current.forced.unwrap_or(class),
        }
    }
    Ok(levels)
}

/// Rules X10 to I2 on each isolating run sequence.
fn implicit(
    chars: &[char],
    classes: &[Bidi],
    pairs: &[usize],
    (base, embedding): (u8, Vec<u8>),
    types: &mut [Bidi],
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    let n = classes.len();
    let mut kept = BoundedVec::new();
    let mut rank = filled(n, n, f)?;
    for (i, &class) in classes.iter().enumerate() {
        if !removed(class) {
            rank[i] = kept.len();
            kept.push(i, f)?;
        }
    }
    let mut levels = filled(0, n, f)?;
    levels.copy_from_slice(&embedding);
    let mut done = filled(false, n, f)?;
    let mut sequence = BoundedVec::new();
    for (at, &first) in kept.iter().enumerate() {
        f.step(1)?;
        if done[first] {
            continue;
        }
        let level = embedding[first];
        let before = at.checked_sub(1).map_or(base, |p| embedding[kept[p]]);
        let start = direction(level.max(before));
        while sequence.pop().is_some() {}
        let mut next = at;
        let end = loop {
            f.step(1)?;
            let i = kept[next];
            sequence.push(i, f)?;
            done[i] = true;
            next += 1;
            let after = kept.get(next).map(|&k| embedding[k]);
            if after == Some(level) {
                continue;
            }
            if isolate(classes[i]) && pairs[i] < n {
                next = rank[pairs[i]];
                continue;
            }
            let after = after.filter(|_| !isolate(classes[i])).unwrap_or(base);
            break direction(level.max(after));
        };
        f.step(sequence.len().checked_mul(6).ok_or(BudgetError::Overflow)?)?;
        weak(&sequence, types, start, end);
        brackets(
            &sequence,
            chars,
            classes,
            types,
            (direction(level), start),
            f,
        )?;
        neutral(&sequence, types, direction(level), start, end);
        for &i in sequence.iter() {
            levels[i] = level
                + match (level % 2, types[i]) {
                    (0, R) | (1, L | En | An) => 1,
                    (0, En | An) => 2,
                    _ => 0,
                };
        }
    }
    let mut last = base;
    for (i, &class) in classes.iter().enumerate() {
        if removed(class) {
            levels[i] = last;
        }
        last = levels[i];
    }
    Ok(levels)
}

/// Rules W1 to W7.
fn weak(sequence: &[usize], types: &mut [Bidi], start: Bidi, end: Bidi) {
    let (mut previous, mut last) = (start, start);
    for &i in sequence {
        if types[i] == Nsm {
            types[i] = if isolate(previous) || previous == Pdi {
                On
            } else {
                previous
            };
        }
        previous = types[i];
        match types[i] {
            En if last == Al => types[i] = An,
            Al => {
                last = Al;
                types[i] = R;
            }
            L | R => last = types[i],
            _ => {}
        }
    }
    for part in sequence.windows(3) {
        let (before, i, after) = (types[part[0]], part[1], types[part[2]]);
        if before == after
            && (types[i] == Es && before == En || types[i] == Cs && matches!(before, An | En))
        {
            types[i] = before;
        }
    }
    let mut from = 0;
    previous = start;
    for at in 0..=sequence.len() {
        let class = sequence.get(at).map_or(end, |&i| types[i]);
        if class == Et {
            continue;
        }
        let number = previous == En || class == En;
        for &i in &sequence[from..at] {
            types[i] = if number { En } else { On };
        }
        previous = class;
        from = at + 1;
    }
    last = start;
    for &i in sequence {
        match types[i] {
            Es | Cs => types[i] = On,
            En if last == L => types[i] = L,
            L | R => last = types[i],
            _ => {}
        }
    }
}

/// Rule N0.
fn brackets(
    sequence: &[usize],
    chars: &[char],
    classes: &[Bidi],
    types: &mut [Bidi],
    (embedding, start): (Bidi, Bidi),
    f: &mut Fuel,
) -> Result<()> {
    let canonical = |c: i32| if c == 0x232a { 0x3009 } else { c };
    let mut stack = [(0, 0); BRACKET_DEPTH];
    let mut depth = 0;
    let mut found = BoundedVec::new();
    for (at, &i) in sequence.iter().enumerate() {
        if types[i] != On {
            continue;
        }
        let pair = bracket(chars[i]);
        if pair > 0 {
            if depth == BRACKET_DEPTH {
                break;
            }
            stack[depth] = (canonical(pair), at);
            depth += 1;
        } else if pair < 0 {
            f.step(depth)?;
            let close = canonical(chars[i] as i32);
            if let Some(k) = stack[..depth].iter().rposition(|open| open.0 == close) {
                found.push((stack[k].1, at), f)?;
                depth = k;
            }
        }
    }
    let rounds = found.len().checked_ilog2().unwrap_or(0) as usize + 1;
    f.step(found.len() * rounds)?;
    found.sort_unstable();
    for &(open, close) in found.iter() {
        let mut inside = None;
        for &i in &sequence[open + 1..close] {
            f.step(1)?;
            inside = strong(types[i]).or(inside);
            if inside == Some(embedding) {
                break;
            }
        }
        let Some(mut resolved) = inside else { continue };
        if resolved != embedding {
            let mut before = start;
            for &i in sequence[..open].iter().rev() {
                f.step(1)?;
                if let Some(class) = strong(types[i]) {
                    before = class;
                    break;
                }
            }
            if before != resolved {
                resolved = embedding;
            }
        }
        for at in [open, close] {
            types[sequence[at]] = resolved;
            for &i in sequence[at + 1..]
                .iter()
                .take_while(|&&i| classes[i] == Nsm)
            {
                types[i] = resolved;
            }
        }
    }
    Ok(())
}

/// Rules N1 and N2.
fn neutral(sequence: &[usize], types: &mut [Bidi], embedding: Bidi, start: Bidi, end: Bidi) {
    let mut before = start;
    let mut from = 0;
    for at in 0..=sequence.len() {
        let after = match sequence.get(at) {
            Some(&i) => match strong(types[i]) {
                Some(class) => class,
                None => continue,
            },
            None => end,
        };
        for &i in &sequence[from..at] {
            types[i] = if before == after { before } else { embedding };
        }
        before = after;
        from = at + 1;
    }
}

/// Rule L1 for one line of `count` characters. `reset` gets each character
/// that takes the paragraph level.
pub(crate) fn reset_line(
    count: usize,
    class: impl Fn(usize) -> Bidi,
    mut reset: impl FnMut(usize),
) {
    let mut trailing = true;
    for i in (0..count).rev() {
        let class = class(i);
        if removed(class) {
            continue;
        }
        let separator = matches!(class, B | S);
        trailing = separator || trailing && (matches!(class, Ws | Pdi) || isolate(class));
        if trailing {
            reset(i);
        }
    }
}

/// Rule L2.
pub(crate) fn reorder(line: &mut [usize], levels: &[u8], f: &mut Fuel) -> Result<()> {
    let highest = line.iter().map(|&i| levels[i]).max().unwrap_or(0);
    let lowest_odd = line.iter().map(|&i| levels[i] | 1).min().unwrap_or(1);
    for level in (lowest_odd..=highest).rev() {
        f.step(line.len())?;
        for part in line.split_mut(|&i| levels[i] < level) {
            part.reverse();
        }
    }
    Ok(())
}

use super::*;
use unicode::{Bidi, Bidi::*, bidi, bracket};

/// Indices count Unicode scalar values. X9 controls have no visual index.
#[derive(Debug, PartialEq, Eq)]
pub struct BidiMap {
    /// Resolved base level of the first paragraph.
    pub base: u8,
    pub levels: Vec<u8>,
    pub visual_to_logical: Vec<usize>,
    pub logical_to_visual: Vec<Option<usize>>,
}
fn isolate(c: Bidi) -> bool {
    matches!(c, Lri | Rli | Fsi)
}
fn removed(c: Bidi) -> bool {
    matches!(c, Bn | Lre | Rle | Lro | Rlo | Pdf)
}
fn dir(level: u8) -> Bidi {
    if level & 1 == 1 { R } else { L }
}
fn strong(c: Bidi) -> Option<Bidi> {
    match c {
        L => Some(L),
        R | En | An => Some(R),
        _ => None,
    }
}
fn first(raw: &[Bidi], mut i: usize, links: &[usize], f: &mut Fuel) -> Result<u8> {
    while i < raw.len() {
        f.step(1)?;
        match raw[i] {
            L => return Ok(0),
            R | Al => return Ok(1),
            Pdi if links[i] < raw.len() => break,
            B => break,
            c if isolate(c) => i = links[i],
            _ => {}
        }
        i += 1
    }
    Ok(0)
}
#[derive(Clone, Copy)]
struct Status {
    level: u8,
    override_dir: Option<Bidi>,
    isolate: bool,
}

/// Resolve paragraphs as single lines through UAX #9 rule L2.
/// Consult `logical_to_visual` to exclude X9 controls when reading levels.
pub fn bidi_map(text: &str, rtl: Option<bool>, f: &mut Fuel) -> Result<BidiMap> {
    f.step(text.len())?;
    let n = text.chars().count();
    let mut chars = buffer(n, f)?;
    chars.extend(text.chars());
    let mut raw = buffer(n, f)?;
    raw.extend(chars.iter().copied().map(bidi));
    let mut order = buffer(n, f)?;
    let mut levels = buffer(n, f)?;
    levels.resize(n, 0);
    let mut inverse = buffer(n, f)?;
    inverse.resize(n, None);
    let mut start = 0;
    let mut base = rtl.unwrap_or(false) as u8;
    for end in 1..=n {
        if raw[end - 1] != B && end < n {
            continue;
        }
        let before = order.len();
        let level = paragraph(
            &chars[start..end],
            &raw[start..end],
            rtl,
            &mut levels[start..end],
            &mut order,
            f,
        )?;
        if start == 0 {
            base = level
        }
        for (j, i) in order[before..].iter_mut().enumerate() {
            *i += start;
            inverse[*i] = Some(before + j)
        }
        start = end
    }
    Ok(BidiMap {
        base,
        levels,
        visual_to_logical: order,
        logical_to_visual: inverse,
    })
}
fn paragraph(
    chars: &[char],
    raw: &[Bidi],
    rtl: Option<bool>,
    levels: &mut [u8],
    order: &mut Vec<usize>,
    f: &mut Fuel,
) -> Result<u8> {
    let n = raw.len();
    f.step(n)?;
    let mut links = buffer(n, f)?;
    links.resize(n, n);
    let mut seq = buffer(n, f)?;
    for (i, &c) in raw.iter().enumerate() {
        if isolate(c) {
            seq.push(i)
        }
        if c == Pdi
            && let Some(j) = seq.pop()
        {
            links[j] = i;
            links[i] = j
        }
    }
    let base = match rtl {
        Some(b) => b as u8,
        None => first(raw, 0, &links, f)?,
    };
    let mut stack = [Status {
        level: base,
        override_dir: None,
        isolate: false,
    }; 126];
    let (mut top, mut embeddings, mut overflow, mut valid) = (0usize, 0, 0, 0);
    let mut types = buffer(n, f)?;
    types.extend_from_slice(raw);
    let offset = order.len();
    let mut rank = buffer(n, f)?;
    rank.resize(n, n);
    for (i, &c) in raw.iter().enumerate() {
        f.step(1)?;
        let current = stack[top];
        levels[i] = current.level;
        match c {
            Rle | Lre | Rlo | Lro | Rli | Lri | Fsi => {
                let iso = isolate(c);
                if iso {
                    types[i] = current.override_dir.unwrap_or(c)
                }
                let right =
                    matches!(c, Rle | Rlo | Rli) || c == Fsi && first(raw, i + 1, &links, f)? == 1;
                let level = current.level
                    + if (current.level % 2 == 1) == right {
                        2
                    } else {
                        1
                    };
                if level <= 125 && overflow == 0 && embeddings == 0 {
                    if iso {
                        valid += 1
                    }
                    top += 1;
                    stack[top] = Status {
                        level,
                        override_dir: match c {
                            Lro => Some(L),
                            Rlo => Some(R),
                            _ => None,
                        },
                        isolate: iso,
                    };
                } else if iso {
                    overflow += 1
                } else if overflow == 0 {
                    embeddings += 1
                }
            }
            Pdi => {
                if overflow > 0 {
                    overflow -= 1
                } else if valid > 0 {
                    embeddings = 0;
                    while !stack[top].isolate {
                        top -= 1
                    }
                    top -= 1;
                    valid -= 1
                }
                levels[i] = stack[top].level;
                types[i] = stack[top].override_dir.unwrap_or(c)
            }
            Pdf => {
                if overflow == 0 {
                    if embeddings > 0 {
                        embeddings -= 1
                    } else if top > 0 && !current.isolate {
                        top -= 1
                    }
                }
            }
            B => levels[i] = base,
            Bn => {}
            _ => types[i] = current.override_dir.unwrap_or(c),
        }
        if !removed(c) {
            rank[i] = order.len() - offset;
            order.push(i)
        }
    }
    let active = &mut order[offset..];
    let mut explicit = buffer(n, f)?;
    explicit.extend_from_slice(levels);
    let mut done = buffer(n, f)?;
    done.resize(n, false);
    for (p, &i) in active.iter().enumerate() {
        if done[i] {
            continue;
        }
        let level = explicit[i];
        let sos = dir(level.max(if p == 0 {
            base
        } else {
            explicit[active[p - 1]]
        }));
        seq.clear();
        let mut j = p;
        let eos = loop {
            let k = active[j];
            seq.push(k);
            done[k] = true;
            j += 1;
            if j < active.len() && explicit[active[j]] == level {
                continue;
            }
            if isolate(raw[k]) && links[k] < n && !done[links[k]] {
                j = rank[links[k]];
                continue;
            }
            break dir(level.max(if j == active.len() || isolate(raw[k]) {
                base
            } else {
                explicit[active[j]]
            }));
        };
        weak(&seq, &mut types, sos, eos);
        pairs(&seq, chars, raw, &mut types, (dir(level), sos), f)?;
        let mut before = sos;
        let mut pending = 0;
        for j in 0..=seq.len() {
            let after = if j == seq.len() {
                eos
            } else if let Some(d) = strong(types[seq[j]]) {
                d
            } else {
                continue;
            };
            for &k in &seq[pending..j] {
                types[k] = if before == after { before } else { dir(level) }
            }
            before = after;
            pending = j + 1;
        }
        for &k in &seq {
            levels[k] += match (level % 2, types[k]) {
                (0, R) => 1,
                (0, En | An) => 2,
                (1, L | En | An) => 1,
                _ => 0,
            }
        }
    }
    let mut reset = true;
    for &i in active.iter().rev() {
        let c = raw[i];
        reset = matches!(c, B | S) || reset && (matches!(c, Ws | Pdi) || isolate(c));
        if reset {
            levels[i] = base
        }
    }
    let max = active.iter().map(|&i| levels[i]).max().unwrap_or(0);
    for level in (1..=max).rev() {
        f.step(active.len())?;
        for run in active.split_mut(|i| levels[*i] < level) {
            run.reverse()
        }
    }
    Ok(base)
}

fn weak(seq: &[usize], t: &mut [Bidi], sos: Bidi, eos: Bidi) {
    let mut prev = sos;
    let mut last = sos;
    for &k in seq {
        if t[k] == Nsm {
            t[k] = if isolate(prev) || prev == Pdi {
                On
            } else {
                prev
            }
        }
        prev = t[k];
        if t[k] == En && last == Al {
            t[k] = An
        }
        if matches!(t[k], L | R | Al) {
            last = t[k]
        }
        if t[k] == Al {
            t[k] = R
        }
    }
    for triple in seq.windows(3) {
        let (a, b, c) = (t[triple[0]], triple[1], t[triple[2]]);
        if a == c && (t[b] == Es && a == En || t[b] == Cs && matches!(a, An | En)) {
            t[b] = a
        }
    }
    let mut start = 0;
    prev = sos;
    for i in 0..=seq.len() {
        let c = if i < seq.len() { t[seq[i]] } else { eos };
        if c == Et {
            continue;
        }
        for &k in &seq[start..i] {
            t[k] = if prev == En || c == En { En } else { On }
        }
        prev = c;
        start = i + 1
    }
    last = sos;
    for &k in seq {
        match t[k] {
            Es | Cs => t[k] = On,
            En if last == L => t[k] = L,
            L | R => last = t[k],
            _ => {}
        }
    }
}

fn pairs(
    seq: &[usize],
    chars: &[char],
    raw: &[Bidi],
    t: &mut [Bidi],
    (embedding, sos): (Bidi, Bidi),
    f: &mut Fuel,
) -> Result<()> {
    let mut stack = [(0i32, 0usize); 63];
    let mut depth = 0;
    let mut paired = Vec::new();
    let canonical = |x| if x == 0x232a { 0x3009 } else { x };
    for (j, &k) in seq.iter().enumerate() {
        if t[k] != On {
            continue;
        }
        let b = bracket(chars[k]);
        if b > 0 {
            if depth == 63 {
                break;
            }
            stack[depth] = (canonical(b), j);
            depth += 1
        } else if b < 0 {
            f.step(depth)?;
            if let Some(p) = stack[..depth]
                .iter()
                .rposition(|v| v.0 == canonical(chars[k] as i32))
            {
                push(&mut paired, (stack[p].1, j), f)?;
                depth = p
            }
        }
    }
    f.step(
        paired
            .len()
            .saturating_mul(paired.len().checked_ilog2().unwrap_or(0) as usize + 1),
    )?;
    paired.sort_unstable();
    for (a, b) in paired {
        let mut found = None;
        for &k in &seq[a + 1..b] {
            f.step(1)?;
            if let Some(d) = strong(t[k]) {
                found = Some(d);
                if d == embedding {
                    break;
                }
            }
        }
        let Some(mut d) = found else { continue };
        if d != embedding {
            let mut prev = sos;
            for &k in seq[..a].iter().rev() {
                f.step(1)?;
                if let Some(s) = strong(t[k]) {
                    prev = s;
                    break;
                }
            }
            if prev != d {
                d = embedding
            }
        }
        for j in [a, b] {
            t[seq[j]] = d;
            for &k in &seq[j + 1..] {
                if raw[k] != Nsm {
                    break;
                }
                t[k] = d
            }
        }
    }
    Ok(())
}

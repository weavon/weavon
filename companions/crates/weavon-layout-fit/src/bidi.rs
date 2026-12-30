use super::*;
use Bidi::*;
use grapheme::property;
use properties::{BIDI, BIDI_TYPES, BRACKETS, Bidi};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirectionalRun {
    pub start: usize,
    pub end: usize,
    pub level: u8,
}
impl DirectionalRun {
    pub const fn direction(&self) -> TextDirection {
        if self.level.is_multiple_of(2) {
            TextDirection::Ltr
        } else {
            TextDirection::Rtl
        }
    }
}
fn class(c: char) -> Bidi {
    BIDI_TYPES[property(BIDI, c) as usize]
}
pub(crate) fn strong(c: char) -> Option<bool> {
    match class(c) {
        R | Al => Some(true),
        L => Some(false),
        _ => None,
    }
}
pub(crate) fn isolate_end(text: &str) -> (usize, bool) {
    let mut depth = 0;
    let mut dir = None;
    for (i, c) in text.char_indices() {
        match c {
            '\u{2066}'..='\u{2068}' => depth += 1,
            '\u{2069}' if depth == 0 => return (i, dir.unwrap_or(false)),
            '\u{2069}' => depth -= 1,
            _ if depth == 0 && dir.is_none() => dir = strong(c),
            _ => {}
        }
    }
    (text.len(), dir.unwrap_or(false))
}

struct Scalar {
    start: usize,
    end: usize,
    ch: char,
    kind: Bidi,
    closing: Option<usize>,
}
fn weak(units: &mut [Scalar], outer: Bidi) {
    let mut previous = outer;
    let mut strong = outer;
    for u in units.iter_mut() {
        if u.kind == Nsm {
            u.kind = previous;
        }
        previous = u.kind;
        match u.kind {
            L | R | Al => strong = u.kind,
            En if strong == Al => u.kind = An,
            _ => {}
        }
        if u.kind == Al {
            u.kind = R;
        }
    }
    for i in 1..units.len().saturating_sub(1) {
        let a = units[i - 1].kind;
        let b = units[i].kind;
        if a == units[i + 1].kind && matches!((a, b), (En, Es | Cs) | (An, Cs)) {
            units[i].kind = a;
        }
    }
    let mut cursor = 0;
    while cursor < units.len() {
        if units[cursor].kind != Et {
            cursor += 1;
            continue;
        }
        let start = cursor;
        while cursor < units.len() && units[cursor].kind == Et {
            cursor += 1;
        }
        if start > 0 && units[start - 1].kind == En
            || units.get(cursor).is_some_and(|u| u.kind == En)
        {
            for unit in &mut units[start..cursor] {
                unit.kind = En;
            }
        }
    }
    strong = outer;
    for u in units {
        match u.kind {
            Es | Et | Cs => u.kind = On,
            L | R => strong = u.kind,
            En if strong == L => u.kind = L,
            _ => {}
        }
    }
}
fn direction(kind: Bidi) -> Bidi {
    match kind {
        En | An => R,
        other => other,
    }
}
fn canonical(c: u32) -> u32 {
    match c {
        0x2329 => 0x3008,
        0x232a => 0x3009,
        _ => c,
    }
}
fn brackets(units: &mut [Scalar], outer: Bidi, f: &mut Fuel) -> Result<()> {
    let mut stack = [(0, 0); 63];
    let mut depth = 0;
    for i in 0..units.len() {
        let u = &units[i];
        if u.kind != On {
            continue;
        }
        let Ok(k) = BRACKETS.binary_search_by_key(&(u.ch as u32), |p| p.0) else {
            continue;
        };
        let (ch, pair, open) = BRACKETS[k];
        if open {
            if depth == stack.len() {
                return Ok(());
            }
            stack[depth] = (canonical(pair), i);
            depth += 1;
        } else {
            f.step(depth)?;
            if let Some(p) = stack[..depth]
                .iter()
                .rposition(|&(c, _)| c == canonical(ch))
            {
                units[stack[p].1].closing = Some(i);
                depth = p;
            }
        }
    }
    let mut before = outer;
    for i in 0..units.len() {
        if let Some(end) = units[i].closing {
            let mut resolved = On;
            for inner in &units[i + 1..end] {
                f.step(1)?;
                let d = direction(inner.kind);
                if d == outer {
                    resolved = outer;
                    break;
                }
                if d != On {
                    resolved = before;
                }
            }
            if resolved != On {
                for pos in [i, end] {
                    units[pos].kind = resolved;
                    for next in &mut units[pos + 1..] {
                        if class(next.ch) != Nsm {
                            break;
                        }
                        next.kind = resolved;
                    }
                }
            }
        }
        if units[i].kind != On {
            before = direction(units[i].kind);
        }
    }
    Ok(())
}

fn resolve(text: &str, base: u8, offset: usize, f: &mut Fuel) -> Result<Vec<DirectionalRun>> {
    require(base <= 125, "bidi depth")?;
    f.step(text.len())?;
    let count = text.chars().count();
    charge(f, 40, count)?;
    let mut units: Vec<Scalar> = Vec::with_capacity(count);
    let mut children = BTreeMap::new();
    let mut start = 0;
    let mut from = 0;
    while start < text.len() {
        let c = text[start..]
            .chars()
            .next()
            .ok_or(Error::Invalid("scalar"))?;
        let mut end = start + c.len_utf8();
        let kind = match c {
            '\u{2066}'..='\u{2068}' => {
                let (len, first_rtl) = isolate_end(&text[end..]);
                let rtl = c == '\u{2067}' || c == '\u{2068}' && first_rtl;
                let next = base + 1 + u8::from(base % 2 == u8::from(rtl));
                charge(f, 64, 1)?;
                f.enter()?;
                let result = resolve(&text[end..end + len], next, offset + end, f);
                f.leave()?;
                children.insert(from, result?);
                end += len;
                if end < text.len() {
                    end += '\u{2069}'.len_utf8();
                }
                On
            }
            '\u{2069}' => {
                start = end;
                from = end;
                continue;
            }
            '\u{202a}'..='\u{202e}' => return Err(Error::Invalid("use directional isolates")),
            _ => class(c),
        };
        if kind == Bn {
            if let Some(last) = units.last_mut() {
                last.end = end;
                from = end;
            }
        } else {
            units.push(Scalar {
                start: from,
                end,
                ch: c,
                kind,
                closing: None,
            });
            from = end;
        }
        start = end;
    }
    let outer = if base % 2 == 1 { R } else { L };
    weak(&mut units, outer);
    brackets(&mut units, outer, f)?;
    let mut previous = outer;
    let mut neutral = 0;
    for i in 0..=units.len() {
        let next = units.get(i).map_or(outer, |u| direction(u.kind));
        if next == On {
            continue;
        }
        for u in &mut units[neutral..i] {
            u.kind = if previous == next { next } else { outer };
        }
        neutral = i + 1;
        previous = next;
    }
    let mut reset = true;
    for unit in units.iter_mut().rev() {
        if matches!(
            unit.ch,
            '\t' | '\n' | '\r' | '\u{b}' | '\u{1c}'..='\u{1f}' | '\u{85}' | '\u{2029}'
        ) {
            reset = true;
        } else if !unit.ch.is_whitespace() && !matches!(unit.ch, '\u{2066}'..='\u{2069}') {
            reset = false;
        }
        if reset {
            unit.kind = outer;
        }
    }
    let mut runs: Vec<(u8, Vec<DirectionalRun>)> = Vec::new();
    for u in units {
        let level = match u.kind {
            R => base | 1,
            En | An => base + 2 - base % 2,
            _ => base + base % 2,
        };
        if let Some(child) = children.remove(&u.start) {
            charge(f, 32, 1)?;
            runs.push((level, child));
        } else if let Some((previous, chunk)) = runs.last_mut()
            && *previous == level
            && chunk.len() == 1
            && chunk[0].end == offset + u.start
        {
            chunk[0].end = offset + u.end;
        } else {
            charge(f, 80, 1)?;
            runs.push((
                level,
                vec![DirectionalRun {
                    start: offset + u.start,
                    end: offset + u.end,
                    level,
                }],
            ));
        }
    }
    let max = runs.iter().map(|r| r.0).max().unwrap_or(base);
    for level in ((base | 1)..=max).rev() {
        let mut i = 0;
        while i < runs.len() {
            if runs[i].0 < level {
                i += 1;
                continue;
            }
            let from = i;
            while i < runs.len() && runs[i].0 >= level {
                i += 1;
            }
            runs[from..i].reverse();
        }
    }
    Ok(runs.into_iter().flat_map(|(_, v)| v).collect())
}
pub fn visual_runs(text: &str, dir: TextDirection, f: &mut Fuel) -> Result<Vec<DirectionalRun>> {
    let rtl = match dir {
        TextDirection::Rtl => true,
        TextDirection::Ltr => false,
        TextDirection::MixedBidi => isolate_end(text).1,
    };
    resolve(text, u8::from(rtl), 0, f)
}

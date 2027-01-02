use super::*;
const FIX: i64 = 65536;
struct Machine<'a, 'b> {
    local: &'b [Data<'a>],
    global: &'b [Data<'a>],
    stack: Vec<i64>,
    transient: [i64; 32],
    active: Set<(u8, usize)>,
    hints: bool,
    stems: usize,
    width: Option<i64>,
    first: bool,
    out: Vec<u8>,
    spans: Vec<Span>,
    components: Option<[u8; 2]>,
}
fn emit(b: &mut Vec<u8>, value: i64) -> Result<()> {
    let v = i32::try_from(value).map_err(|_| Error::Invalid)?;
    if v & 65535 != 0 {
        b.push(255);
        long(b, v as u32);
        return Ok(());
    }
    let n = v >> 16;
    match n {
        -107..=107 => b.push((139 + n) as u8),
        108..=1131 => {
            b.push((247 + (n - 108) / 256) as u8);
            b.push((n - 108) as u8)
        }
        -1131..=-108 => {
            b.push((251 + (-n - 108) / 256) as u8);
            b.push((-n - 108) as u8)
        }
        _ => {
            b.push(28);
            push(b, n as u16)
        }
    }
    Ok(())
}
impl Machine<'_, '_> {
    fn pop(&mut self) -> Result<i64> {
        self.stack.pop().ok_or(Error::Invalid)
    }
    fn integer(&mut self) -> Result<i64> {
        let v = self.pop()?;
        if v % FIX != 0 {
            return Err(Error::Invalid);
        }
        Ok(v / FIX)
    }
    fn push(&mut self, x: i64) -> Result<()> {
        if self.stack.len() >= 48 || i32::try_from(x).is_err() {
            return Err(Error::Invalid);
        }
        self.stack.push(x);
        Ok(())
    }
    fn escape(&mut self, op: u8) -> Result<()> {
        match op {
            0 => Ok(()),
            3 | 4 | 10 | 11 | 12 | 15 | 24 => {
                let b = self.pop()?;
                let a = self.pop()?;
                self.push(match op {
                    3 => i64::from(a != 0 && b != 0) * FIX,
                    4 => i64::from(a != 0 || b != 0) * FIX,
                    10 => a + b,
                    11 => a - b,
                    12 => (a * FIX).checked_div(b).ok_or(Error::Invalid)?,
                    15 => i64::from(a == b) * FIX,
                    _ => a * b / FIX,
                })
            }
            5 | 9 | 14 | 26 => {
                let x = self.pop()?;
                self.push(match op {
                    5 => i64::from(x == 0) * FIX,
                    9 => x.abs(),
                    14 => -x,
                    26 if x >= 0 => (x * FIX).isqrt(),
                    _ => return Err(Error::Invalid),
                })
            }
            18 => self.pop().map(|_| ()),
            20 => {
                let i = self.integer()? as usize;
                let x = self.pop()?;
                *self.transient.get_mut(i).ok_or(Error::Invalid)? = x;
                Ok(())
            }
            21 => {
                let i = self.integer()? as usize;
                self.push(*self.transient.get(i).ok_or(Error::Invalid)?)
            }
            22 => {
                let v2 = self.pop()?;
                let v1 = self.pop()?;
                let s2 = self.pop()?;
                let s1 = self.pop()?;
                self.push(if v1 <= v2 { s1 } else { s2 })
            }
            27 => self.push(*self.stack.last().ok_or(Error::Invalid)?),
            28 => {
                let a = self.pop()?;
                let b = self.pop()?;
                self.push(a)?;
                self.push(b)
            }
            29 => {
                let i = self.integer()?.max(0) as usize;
                self.push(*self.stack.iter().rev().nth(i).ok_or(Error::Invalid)?)
            }
            30 => {
                let j = self.integer()?;
                let n = self.integer()?;
                if n <= 0 || n as usize > self.stack.len() {
                    return Err(Error::Invalid);
                }
                let a = self.stack.len() - n as usize;
                self.stack[a..].rotate_right(j.rem_euclid(n) as usize);
                Ok(())
            }
            _ => Err(Error::Unsupported(*b"CFF ")),
        }
    }
    fn run(&mut self, d: Data<'_>, sub: bool) -> Result<bool> {
        let mut p = 0;
        while p < d.0.len() {
            let op = d.b(p)?;
            d.work(1, 12)?;
            if op == 28 || (32..=254).contains(&op) {
                self.push(i64::from(number(d, &mut p)?) * FIX)?;
                continue;
            }
            p += 1;
            match op {
                255 => {
                    self.push(i64::from(d.long(p)? as i32))?;
                    p += 4;
                    continue;
                }
                10 | 29 => {
                    let n = self.integer()?;
                    let set = if op == 10 { self.local } else { self.global };
                    let bias = match set.len() {
                        0..=1239 => 107,
                        1240..=33899 => 1131,
                        _ => 32768,
                    };
                    let index = (n + bias) as usize;
                    let body = *set.get(index).ok_or(Error::Invalid)?;
                    if !self.active.insert((op, index)) {
                        return Err(Error::Cycle);
                    }
                    if self.active.len() > 10 {
                        return Err(Error::Limit);
                    }
                    let start = self.out.len();
                    let children = self.spans.len();
                    let end = scoped(d.1, || self.run(body, true))?;
                    if !end && children == self.spans.len() && self.out.len() - start > 4 {
                        d.work(1, 192)?;
                        self.spans.push(Span {
                            start,
                            end: self.out.len(),
                            local: op == 10,
                            index,
                        });
                    }
                    self.active.remove(&(op, index));
                    if end {
                        return Ok(true);
                    }
                    continue;
                }
                11 if sub => return Ok(false),
                _ => {}
            }
            let escaped = if op == 12 {
                p += 1;
                let e = d.b(p - 1)?;
                if !(34..=37).contains(&e) {
                    self.escape(e)?;
                    continue;
                }
                Some(e)
            } else {
                None
            };
            let hint = matches!(op, 1 | 3 | 18 | 19 | 20 | 23);
            if self.first {
                let has_width = match op {
                    1 | 3 | 18 | 19 | 20 | 23 | 14 => self.stack.len() % 2 == 1,
                    4 | 22 => self.stack.len() == 2,
                    21 => self.stack.len() == 3,
                    _ => return Err(Error::Invalid),
                };
                if has_width {
                    self.width = Some(self.stack.remove(0))
                }
                self.first = false
            }
            let n = self.stack.len();
            let valid = match op {
                1 | 3 | 18 | 19 | 20 | 23 => n.is_multiple_of(2),
                4 | 22 => n == 1,
                21 => n == 2,
                5 => n >= 2 && n.is_multiple_of(2),
                6 | 7 => n > 0,
                8 => n >= 6 && n.is_multiple_of(6),
                12 => matches!(
                    (escaped, n),
                    (Some(34), 7) | (Some(35), 13) | (Some(36), 9) | (Some(37), 11)
                ),
                14 => n == 0 || n == 4,
                24 => n >= 8 && (n - 2).is_multiple_of(6),
                25 => n >= 8 && (n - 6).is_multiple_of(2),
                26 | 27 | 30 | 31 => n >= 4 && n % 4 <= 1,
                _ => false,
            };
            if !valid {
                return Err(Error::Invalid);
            }
            let mut mask = &[][..];
            if hint {
                self.stems += n / 2;
                if self.stems > 96 {
                    return Err(Error::Invalid);
                }
                if op == 19 || op == 20 {
                    let len = self.stems.div_ceil(8);
                    mask = d.bytes(p, len)?;
                    p += len
                }
                if !self.hints {
                    self.stack.clear();
                    continue;
                }
            }
            if op == 14 && n == 4 {
                let code = |i: usize| -> Result<u8> {
                    let value = self.stack[i];
                    if value % FIX != 0 {
                        return Err(Error::Invalid);
                    }
                    u8::try_from(value / FIX).map_err(|_| Error::Invalid)
                };
                self.components = Some([code(2)?, code(3)?]);
            }
            if let Some(w) = self.width.take() {
                emit(&mut self.out, w)?
            }
            for v in self.stack.drain(..) {
                emit(&mut self.out, v)?
            }
            self.out.push(op);
            if let Some(e) = escaped {
                self.out.push(e)
            }
            self.out.extend(mask);
            if op == 14 {
                return Ok(true);
            }
        }
        Err(Error::Invalid)
    }
}
struct Span {
    start: usize,
    end: usize,
    local: bool,
    index: usize,
}
pub(super) struct Program {
    bytes: Vec<u8>,
    spans: Vec<Span>,
    pub(super) components: Option<[u8; 2]>,
    fd: usize,
}
pub(super) fn flatten(
    d: Data<'_>,
    global: &[Data<'_>],
    local: &[Data<'_>],
    hints: bool,
    fd: usize,
) -> Result<Program> {
    d.work(1, 768)?;
    let mut vm = Machine {
        local,
        global,
        stack: Vec::with_capacity(48),
        transient: [0; 32],
        active: Set::new(),
        hints,
        stems: 0,
        width: None,
        first: true,
        out: Vec::new(),
        spans: Vec::new(),
        components: None,
    };
    vm.run(d, false)?;
    if vm.out.len() > 65535 {
        return Err(Error::Limit);
    }
    Ok(Program {
        bytes: vm.out,
        spans: vm.spans,
        components: vm.components,
        fd,
    })
}
type Key = (Option<usize>, usize);
impl Program {
    fn key(&self, s: &Span) -> Key {
        (s.local.then_some(self.fd), s.index)
    }
}
pub(super) struct Programs {
    pub chars: Vec<Vec<u8>>,
    pub global: Vec<Vec<u8>>,
    pub locals: Map<usize, Vec<Vec<u8>>>,
}
pub(super) fn compact(d: Data<'_>, glyphs: &[Program]) -> Result<Programs> {
    let mut candidates = Map::<Key, (&[u8], usize)>::new();
    for g in glyphs {
        for span in &g.spans {
            let body = &g.bytes[span.start..span.end];
            d.work(body.len(), 2)?;
            let (canonical, count) = candidates.entry(g.key(span)).or_insert((body, 0));
            if *canonical == body {
                *count += 1
            }
        }
    }
    let mut programs = Programs {
        chars: Vec::new(),
        global: Vec::new(),
        locals: Map::new(),
    };
    let mut indices = Map::new();
    for (key, (body, n)) in candidates {
        let overhead = if key.0.is_some() { 14 } else { 5 };
        if (body.len() - 4).saturating_mul(n) <= body.len() + overhead {
            continue;
        }
        let bucket = if let Some(fd) = key.0 {
            programs.locals.entry(fd).or_default()
        } else {
            &mut programs.global
        };
        indices.insert(key, (bucket.len(), body));
        let mut code = body.to_vec();
        code.push(11);
        bucket.push(code);
    }
    for g in glyphs {
        let mut b = Vec::new();
        let mut prev = 0;
        for span in &g.spans {
            let Some(&(i, body)) = indices.get(&g.key(span)) else {
                continue;
            };
            if body != &g.bytes[span.start..span.end] {
                continue;
            }
            b.extend(&g.bytes[prev..span.start]);
            prev = span.end;
            let n = if span.local {
                programs.locals.get(&g.fd).ok_or(Error::Invalid)?.len()
            } else {
                programs.global.len()
            };
            let bias = match n {
                0..=1239 => 107,
                1240..=33899 => 1131,
                _ => 32768,
            };
            emit(&mut b, (i as i64 - bias) * FIX)?;
            b.push(if span.local { 10 } else { 29 })
        }
        b.extend(&g.bytes[prev..]);
        programs.chars.push(b)
    }
    Ok(programs)
}

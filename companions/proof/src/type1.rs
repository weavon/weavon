use crate::{
    pdf::{Tokens, get, required},
    wire::{Error::*, *},
};
use std::collections::BTreeMap;
use weavon_base::Fuel;

fn decode(bytes: &[u8], mut state: u16, skip: usize) -> Result<Vec<u8>> {
    check(skip <= bytes.len())?;
    Ok(bytes
        .iter()
        .map(|&v| {
            let plain = v ^ (state >> 8) as u8;
            state = state
                .wrapping_add(u16::from(v))
                .wrapping_mul(52845)
                .wrapping_add(22719);
            plain
        })
        .skip(skip)
        .collect())
}
fn integer(v: &[u8]) -> Result<usize> {
    std::str::from_utf8(v)
        .map_err(|_| Invalid)?
        .parse()
        .map_err(|_| Invalid)
}
pub(super) struct Type1 {
    codes: BTreeMap<u16, Vec<u8>>,
    glyphs: BTreeMap<Vec<u8>, Vec<u8>>,
    subrs: BTreeMap<usize, Vec<u8>>,
}

impl Type1 {
    pub fn load(bytes: &[u8], dict: &[u8], encoding: &[u8], f: &mut Fuel) -> Result<Self> {
        let first = integer(required(dict, b"/Length1")?)?;
        let clear = bytes.get(..first).ok_or(Invalid)?;
        let mut codes = BTreeMap::new();
        if encoding == b"/Builtin" {
            let mut t = Tokens(clear);
            while t.more() {
                if t.pop()? != b"dup" {
                    continue;
                }
                let mut entry = t;
                let Ok(code) = entry.pop().and_then(integer) else {
                    continue;
                };
                let name = entry.pop()?;
                if code <= 255 && name.starts_with(b"/") && entry.pop()? == b"put" {
                    f.reserve(name.len() + 64)?;
                    codes.insert(code as u16, name.to_vec());
                }
            }
            if codes.is_empty() && clear.windows(16).any(|v| v == b"StandardEncoding") {
                codes = crate::font::encoding::names(b"/StandardEncoding")?
            }
        } else {
            codes = crate::font::encoding::names(encoding)?;
        }
        let n = integer(required(dict, b"/Length2")?)?;
        let binary = bytes.get(first..).and_then(|s| s.get(..n)).ok_or(Invalid)?;
        f.reserve(binary.len() * 2)?;
        f.step(binary.len() * 2)?;
        let private = decode(binary, 55665, 4)?;
        let mut t = Tokens(&private);
        let mut glyphs = BTreeMap::new();
        let mut subrs = BTreeMap::new();
        let mut skip = Some(4);
        let mut section = false;
        let (mut a, mut b) = (&[][..], &[][..]);
        while t.more() {
            let word = t.pop()?;
            match word {
                b"/lenIV" => {
                    let value = t.pop()?;
                    skip = if value == b"-1" {
                        None
                    } else {
                        Some(integer(value)?)
                    };
                }
                b"/CharStrings" => section = true,
                b"RD" | b"-|" => {
                    let n = integer(b)?;
                    check(t.0.first().is_some_and(u8::is_ascii_whitespace))?;
                    let (raw, tail) = t.0[1..].split_at_checked(n).ok_or(Invalid)?;
                    t.0 = tail;
                    f.reserve(a.len() + 128)?;
                    let data = match skip {
                        Some(n) => decode(raw, 4330, n)?,
                        None => raw.to_vec(),
                    };
                    if section {
                        check(a.starts_with(b"/") && glyphs.insert(a.to_vec(), data).is_none())?;
                    } else {
                        check(subrs.insert(integer(a)?, data).is_none())?
                    }
                }
                b"end" if section && !glyphs.is_empty() => break,
                _ => {}
            }
            (a, b) = (b, word);
        }
        check(!glyphs.is_empty())?;
        Ok(Self {
            codes,
            glyphs,
            subrs,
        })
    }

    pub fn outline(&self, id: u16, f: &mut Fuel) -> Result<String> {
        let name = self.codes.get(&id).ok_or(Unsupported)?;
        let code = self.glyphs.get(name).ok_or(Unsupported)?;
        let mut path = Path::default();
        path.run(code, &self.subrs, 0, f)?;
        check(path.flex.is_none())?;
        path.close();
        Ok(format!("[{}]", path.contours))
    }
}

#[derive(Default)]
struct Path {
    x: i32,
    y: i32,
    open: bool,
    results: Vec<i32>,
    flex: Option<Vec<(i32, i32)>>,
    contours: String,
    stack: Vec<i32>,
}
impl Path {
    fn close(&mut self) {
        if self.open {
            self.contours.push(']');
            self.open = false
        }
    }
    fn point(&mut self, dx: i32, dy: i32) -> Result<String> {
        self.x = self.x.checked_add(dx).ok_or(Invalid)?;
        self.y = self.y.checked_add(dy).ok_or(Invalid)?;
        Ok(format!("{},{}", self.x, self.y))
    }
    fn run(
        &mut self,
        mut code: &[u8],
        subrs: &BTreeMap<usize, Vec<u8>>,
        depth: usize,
        f: &mut Fuel,
    ) -> Result<()> {
        if depth >= 10 {
            return Err(Limit);
        }
        while let Some((&op, rest)) = code.split_first() {
            f.step(1)?;
            code = rest;
            if op >= 32 {
                let n = match op {
                    32..=246 => i32::from(op) - 139,
                    247..=254 => {
                        let (&b, rest) = code.split_first().ok_or(Invalid)?;
                        code = rest;
                        let sign = if op < 251 { 1 } else { -1 };
                        sign * (108 + i32::from(b) + 256 * i32::from((op - 247) % 4))
                    }
                    _ => {
                        let (n, rest) = code.split_first_chunk().ok_or(Invalid)?;
                        code = rest;
                        i32::from_be_bytes(*n)
                    }
                };
                if self.stack.len() == 24 {
                    return Err(Limit);
                }
                self.stack.push(n);
                continue;
            }
            if op == 12 {
                let (&escape, rest) = code.split_first().ok_or(Invalid)?;
                code = rest;
                match escape {
                    0..=2 => self.stack.clear(),
                    7 if self.stack.len() == 4 => {
                        self.x = self.stack[0];
                        self.y = self.stack[1];
                        self.stack.clear();
                    }
                    12 => {
                        let den = self.stack.pop().ok_or(Invalid)?;
                        let num = self.stack.pop().ok_or(Invalid)?;
                        self.stack.push(num.checked_div(den).ok_or(Invalid)?);
                    }
                    16 => {
                        let op = self.stack.pop().ok_or(Invalid)?;
                        let count = self.stack.pop().ok_or(Invalid)?;
                        match (op, count) {
                            (1, 0) if self.open && self.flex.is_none() => {
                                self.flex = Some(Vec::with_capacity(7))
                            }
                            (2, 0) => {
                                let points = self.flex.as_mut().ok_or(Invalid)?;
                                check(points.len() < 7)?;
                                points.push((self.x, self.y));
                            }
                            (0, 3) if self.stack.len() >= 3 => {
                                let points = self.flex.take().ok_or(Invalid)?;
                                check(points.len() == 7)?;
                                self.stack.truncate(self.stack.len() - 3);
                                f.reserve(192)?;
                                for p in points[1..].as_chunks::<3>().0 {
                                    self.contours.push_str(&format!(
                                        ",[{},{},{},{},{},{}]",
                                        p[0].0, p[0].1, p[1].0, p[1].1, p[2].0, p[2].1
                                    ));
                                }
                                self.results = vec![self.y, self.x];
                            }
                            (3, 1) => self.results = vec![self.stack.pop().ok_or(Invalid)?],
                            _ => return Err(Unsupported),
                        }
                    }
                    17 if self.stack.len() < 24 => {
                        self.stack.push(self.results.pop().ok_or(Invalid)?)
                    }
                    33 if self.stack.len() == 2 => {
                        self.x = self.stack[0];
                        self.y = self.stack[1];
                        self.stack.clear();
                    }
                    _ => return Err(Unsupported),
                }
                continue;
            }
            if op == 10 {
                let i = usize::try_from(self.stack.pop().ok_or(Invalid)?).map_err(|_| Invalid)?;
                self.run(subrs.get(&i).ok_or(Invalid)?, subrs, depth + 1, f)?;
                continue;
            }
            if op == 11 && depth > 0 || op == 14 && depth == 0 {
                return Ok(());
            }
            f.reserve(96)?;
            let args = std::mem::take(&mut self.stack);
            match (op, args.as_slice()) {
                (1 | 3, [_, _]) => {}
                (13, [x, _]) => {
                    self.x = *x;
                    self.y = 0;
                }
                (9, []) => self.close(),
                (4 | 5 | 6 | 7 | 21 | 22, values) => {
                    let (dx, dy) = match (op, values) {
                        (4 | 7, [y]) => (0, *y),
                        (6 | 22, [x]) => (*x, 0),
                        (5 | 21, [x, y]) => (*x, *y),
                        _ => return Err(Invalid),
                    };
                    let point = self.point(dx, dy)?;
                    if matches!(op, 4 | 21 | 22) {
                        if self.flex.is_some() {
                            continue;
                        }
                        self.close();
                        if !self.contours.is_empty() {
                            self.contours.push(',')
                        }
                        self.contours.push('[');
                        self.open = true;
                    } else {
                        check(self.open)?;
                        self.contours.push(',')
                    }
                    self.contours.push_str(&format!("[{point}]"));
                }
                (8 | 30 | 31, values) => {
                    check(self.open)?;
                    let [a, b, c, d, e, g] = match (op, values) {
                        (8, [a, b, c, d, e, g]) => [*a, *b, *c, *d, *e, *g],
                        (30, [b, c, d, e]) => [0, *b, *c, *d, *e, 0],
                        (31, [a, c, d, g]) => [*a, 0, *c, *d, 0, *g],
                        _ => return Err(Invalid),
                    };
                    let p = self.point(a, b)?;
                    let q = self.point(c, d)?;
                    let r = self.point(e, g)?;
                    self.contours.push_str(&format!(",[{p},{q},{r}]"));
                }
                _ => return Err(Unsupported),
            }
            self.stack = args;
            self.stack.clear();
        }
        Err(Invalid)
    }
}

pub(super) fn lengths(dict: &[u8]) -> Result<bool> {
    Ok(get(dict, b"/Length1")?.is_some() && get(dict, b"/Length2")?.is_some())
}

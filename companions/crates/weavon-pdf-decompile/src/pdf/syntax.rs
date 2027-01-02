use super::*;
use alloc::collections::BTreeMap;
use weavon_base::deflate::{DeflateError, Trailing, decode_zlib};

pub(super) const BAD: Error = Error::Malformed("PDF syntax");

#[derive(Debug)]
pub enum Value {
    Num(f64),
    Name(String),
    Word(String),
    Bytes(Vec<u8>),
    Array(Vec<Value>),
    Dict(BTreeMap<String, Value>),
    Ref(u32, u32),
}
impl Value {
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Dict(map) => map.get(key),
            _ => None,
        }
    }
    pub fn name(&self) -> Result<&str> {
        match self {
            Self::Name(s) => Ok(s),
            _ => Err(BAD),
        }
    }
    pub fn num(&self) -> Result<f64> {
        match self {
            Self::Num(n) => Ok(*n),
            _ => Err(BAD),
        }
    }
    pub fn int(&self) -> Result<u32> {
        let x = self.num()?;
        if x as u32 as f64 != x {
            return Err(BAD);
        }
        Ok(x as u32)
    }
    pub fn array(&self) -> Result<&[Self]> {
        match self {
            Self::Array(a) => Ok(a),
            _ => Err(BAD),
        }
    }
    pub fn bytes(&self) -> Result<&[u8]> {
        match self {
            Self::Bytes(s) => Ok(s),
            _ => Err(BAD),
        }
    }
    pub fn is(&self, k: &str, v: &str) -> bool {
        self.get(k).and_then(|a| a.name().ok()) == Some(v)
    }
}
fn blank(b: u8) -> bool {
    b == 0 || b.is_ascii_whitespace()
}
fn end(b: u8) -> bool {
    blank(b) || b"()<>[]{}/%".contains(&b)
}
fn digit(b: u8) -> Result<u8> {
    (b as char).to_digit(16).map(|n| n as u8).ok_or(BAD)
}

pub(super) struct Lexer<'a>(pub &'a [u8]);
impl<'a> Lexer<'a> {
    fn advance(&mut self, bytes: usize, f: &mut Fuel) -> Result<()> {
        f.step(bytes)?;
        self.0 = &self.0[bytes..];
        Ok(())
    }
    /// Skip blanks and comments. Each skipped byte costs one step, because a
    /// file can point at the same bytes many times.
    pub fn skip(&mut self, f: &mut Fuel) -> Result<()> {
        loop {
            let end = |found: Option<usize>| found.unwrap_or(self.0.len());
            let blanks = end(self.0.iter().position(|&b| !blank(b)));
            self.advance(blanks, f)?;
            if !self.0.starts_with(b"%") {
                return Ok(());
            }
            let comment = self.0.iter().position(|c| matches!(c, b'\r' | b'\n'));
            self.advance(comment.unwrap_or(self.0.len()), f)?;
        }
    }
    fn byte(&mut self) -> Result<u8> {
        let (&b, rest) = self.0.split_first().ok_or(BAD)?;
        self.0 = rest;
        Ok(b)
    }
    fn eat(&mut self, s: &[u8]) -> bool {
        if let Some(rest) = self.0.strip_prefix(s) {
            self.0 = rest;
            true
        } else {
            false
        }
    }
    fn token(&mut self, f: &mut Fuel) -> Result<&'a str> {
        self.skip(f)?;
        self.word()
    }
    fn word(&mut self) -> Result<&'a str> {
        let head = &self.0[..self.0.len().min(256)];
        let n = head.iter().position(|&b| end(b)).unwrap_or(head.len());
        if n == 0 || n > 255 {
            return Err(BAD);
        }
        let (s, rest) = self.0.split_at(n);
        self.0 = rest;
        core::str::from_utf8(s).map_err(|_| BAD)
    }
    fn generation(&mut self, f: &mut Fuel) -> Result<u32> {
        let g = self.uint(f)?;
        if self.token(f)? != "R" {
            return Err(BAD);
        }
        Ok(g)
    }
    fn uint(&mut self, f: &mut Fuel) -> Result<u32> {
        self.token(f)?.parse().map_err(|_| BAD)
    }
    /// Read a name after its slash. `#41` stands for the byte 0x41.
    fn name(&mut self, f: &mut Fuel) -> Result<String> {
        let size = self.0.iter().position(|&b| end(b)).unwrap_or(self.0.len());
        if size > 255 {
            return Err(BAD);
        }
        let mut raw = &self.0[..size];
        self.advance(size, f)?;
        f.reserve(size * 2)?;
        let mut bytes = Vec::with_capacity(size);
        while let Some((&b, rest)) = raw.split_first() {
            raw = rest;
            let escaped = match (b, rest) {
                (b'#', [hi, lo, ..]) => digit(*hi).ok().zip(digit(*lo).ok()),
                _ => None,
            };
            let Some((hi, lo)) = escaped else {
                bytes.push(b);
                continue;
            };
            if hi | lo == 0 {
                return Err(BAD);
            }
            bytes.push(hi * 16 + lo);
            raw = &rest[2..];
        }
        Ok(String::from_utf8(bytes)
            .unwrap_or_else(|e| e.as_bytes().iter().map(|&b| char::from(b)).collect()))
    }
    fn literal(&mut self, f: &mut Fuel) -> Result<Value> {
        let mut out = Vec::new();
        let mut depth = 1;
        while depth > 0 {
            f.step(1)?;
            let c = match self.byte()? {
                b'(' => {
                    depth += 1;
                    b'('
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    b')'
                }
                b'\r' => {
                    self.eat(b"\n");
                    b'\n'
                }
                b'\\' => match self.byte()? {
                    b'r' => b'\r',
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'b' => 8,
                    b'f' => 12,
                    b'\r' => {
                        self.eat(b"\n");
                        continue;
                    }
                    b'\n' => continue,
                    c @ b'0'..=b'7' => {
                        let mut v = c - b'0';
                        for _ in 0..2 {
                            if matches!(self.0.first(), Some(b'0'..=b'7')) {
                                v = v.wrapping_mul(8).wrapping_add(self.byte()? - b'0')
                            } else {
                                break;
                            }
                        }
                        v
                    }
                    c => c,
                },
                c => c,
            };
            f.reserve(2)?;
            out.push(c);
        }
        Ok(Value::Bytes(out))
    }
    pub fn read(&mut self, refs: bool, f: &mut Fuel) -> Result<Value> {
        self.skip(f)?;
        charge(f, 1, 192, 2)?;
        if self.eat(b"<<") {
            return nested(f, |f| {
                let mut dict = BTreeMap::new();
                loop {
                    self.skip(f)?;
                    if self.eat(b">>") {
                        break;
                    }
                    let Value::Name(key) = self.read(false, f)? else {
                        return Err(BAD);
                    };
                    if dict.insert(key, self.read(true, f)?).is_some() {
                        return Err(BAD);
                    }
                }
                Ok(Value::Dict(dict))
            });
        }
        if self.eat(b"[") {
            return nested(f, |f| {
                let mut a = Vec::new();
                loop {
                    self.skip(f)?;
                    if self.eat(b"]") {
                        break;
                    }
                    a.push(self.read(refs, f)?)
                }
                Ok(Value::Array(a))
            });
        }
        if self.eat(b"(") {
            return self.literal(f);
        }
        if self.eat(b"<") {
            let mut hi = None;
            let mut out = Vec::new();
            loop {
                f.step(1)?;
                let b = self.byte()?;
                if b == b'>' {
                    break;
                }
                if blank(b) {
                    continue;
                }
                if let Some(top) = hi.take() {
                    f.reserve(2)?;
                    out.push(top * 16 + digit(b)?)
                } else {
                    hi = Some(digit(b)?)
                }
            }
            if let Some(top) = hi {
                out.push(top * 16)
            }
            return Ok(Value::Bytes(out));
        }
        if self.eat(b"/") {
            return self.name(f).map(Value::Name);
        }
        let s = self.word()?;
        f.reserve(s.len())?;
        if let Ok(n) = s.parse::<f64>() {
            if !n.is_finite() || n.abs() > 1e30 {
                return Err(BAD);
            }
            if refs && let Ok(id) = s.parse::<u32>() {
                let save = self.0;
                match self.generation(f) {
                    Ok(g) => return Ok(Value::Ref(id, g)),
                    Err(e @ Error::Budget(_)) => return Err(e),
                    Err(_) => self.0 = save,
                }
            }
            return Ok(Value::Num(n));
        }
        Ok(Value::Word(s.into()))
    }
}

pub struct Object<'a> {
    pub value: Value,
    pub stream: Option<&'a [u8]>,
}
pub struct Objects<'a>(BTreeMap<(u32, u32), Object<'a>>);

impl<'a> Objects<'a> {
    pub fn resolve<'b>(&'b self, v: &'b Value) -> Result<&'b Value> {
        match v {
            Value::Ref(i, g) => Ok(&self.0.get(&(*i, *g)).ok_or(BAD)?.value),
            _ => Ok(v),
        }
    }
    pub fn get<'b>(&'b self, v: &'b Value, k: &str) -> Result<Option<&'b Value>> {
        self.resolve(v)?.get(k).map(|p| self.resolve(p)).transpose()
    }
    pub fn object(&self, v: &Value) -> Result<&Object<'a>> {
        let Value::Ref(i, g) = v else { return Err(BAD) };
        self.0.get(&(*i, *g)).ok_or(BAD)
    }
    pub fn stream(&self, v: &Value, f: &mut Fuel) -> Result<Vec<u8>> {
        let o = self.object(v)?;
        let bytes = o.stream.ok_or(BAD)?;
        if self.get(v, "Length")?.ok_or(BAD)?.int()? as usize != bytes.len() {
            return Err(BAD);
        }
        let filter = match self.get(v, "Filter")? {
            Some(Value::Array(a)) if a.len() == 1 => Some(a[0].name()?),
            Some(a) => Some(a.name()?),
            None => None,
        };
        let decoded = match filter {
            None => {
                f.reserve(bytes.len())?;
                bytes.to_vec()
            }
            Some("FlateDecode" | "Fl") => {
                decode_zlib(bytes, Trailing::AllowPdfLf, f).map_err(|e| match e {
                    DeflateError::Budget(b) => Error::Budget(b),
                    _ => BAD,
                })?
            }
            _ => return Err(Error::Unsupported("stream filter")),
        };
        charge(f, decoded.len(), 0, 4)?;
        Ok(decoded)
    }
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.0.values().map(|o| &o.value)
    }

    /// Reads a sequence of complete indirect objects for inventory only.
    /// Document extraction always uses the cross-reference table.
    pub fn fragment(data: &'a [u8], f: &mut Fuel) -> Result<(Self, Option<Value>)> {
        xref::fragment(data, f)
    }

    pub fn parse(data: &'a [u8], f: &mut Fuel) -> Result<(Self, Value)> {
        xref::load(data, f)
    }
}
mod xref;

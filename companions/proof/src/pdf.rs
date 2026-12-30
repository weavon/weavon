mod filters;
mod index;
use crate::{
    Observation, Occurrence,
    font::{Drawing, Font},
    wire::{Error::*, *},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};
use weavon_base::{
    Fuel,
    deflate::{Trailing, decode_zlib},
    hash::{Digest32, Sha256},
    json::JsonRef,
};
use weavon_brotli::{BrotliLimits, decode_to};
use weavon_companion_ipc::records::{MAX_PDF_BODY, Record, RecordLimits, decode_records};

#[derive(Clone, Copy, Debug)]
pub(super) struct Tokens<'a>(pub &'a [u8]);

fn white(c: u8) -> bool {
    matches!(c, 0 | 9 | 10 | 12 | 13 | 32)
}
fn delimiter(c: u8) -> bool {
    white(c) || b"()<>[]{}/%".contains(&c)
}
pub(super) fn name(bytes: &[u8]) -> Result<Cow<'_, [u8]>> {
    check(bytes.starts_with(b"/"))?;
    if !bytes.contains(&b'#') {
        return Ok(Cow::Borrowed(bytes));
    }
    let mut result = Vec::with_capacity(bytes.len());
    let mut it = bytes.iter().copied();
    while let Some(c) = it.next() {
        if c == b'#' {
            let mut digit = || char::from(it.next()?).to_digit(16);
            let byte = (digit().ok_or(Invalid)? * 16 + digit().ok_or(Invalid)?) as u8;
            check(byte != 0)?;
            result.push(byte);
        } else {
            result.push(c);
        }
    }
    Ok(Cow::Owned(result))
}

fn num(v: &[u8]) -> Result<usize> {
    std::str::from_utf8(v)
        .map_err(|_| Invalid)?
        .parse()
        .map_err(|_| Invalid)
}
impl<'a> Tokens<'a> {
    fn skip(&mut self) {
        loop {
            while self.0.first().is_some_and(|v| white(*v)) {
                self.0 = &self.0[1..];
            }
            if self.0.first() != Some(&b'%') {
                break;
            }
            let n = self
                .0
                .iter()
                .position(|b| matches!(b, 10 | 13))
                .unwrap_or(self.0.len());
            self.0 = &self.0[n..];
        }
    }
    pub fn pop(&mut self) -> Result<&'a [u8]> {
        self.skip();
        let s = self.0;
        let n = match s.first().ok_or(Invalid)? {
            b'<' if s.starts_with(b"<<") => 2,
            b'>' if s.starts_with(b">>") => 2,
            b'<' => s.iter().position(|&c| c == b'>').ok_or(Invalid)? + 1,
            b'(' => {
                let mut depth = 1;
                let mut n = 1;
                while depth != 0 {
                    let c = *s.get(n).ok_or(Invalid)?;
                    match c {
                        b'\\' => n += 1,
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    n += 1;
                }
                n
            }
            b'[' | b']' => 1,
            _ => 1 + s[1..].iter().take_while(|&&b| !delimiter(b)).count(),
        };
        let (word, rest) = s.split_at(n);
        self.0 = rest;
        Ok(word)
    }
    fn take(&mut self, word: &[u8]) -> bool {
        let mut peek = *self;
        if peek.pop() == Ok(word) {
            *self = peek;
            true
        } else {
            false
        }
    }
    pub fn more(&mut self) -> bool {
        self.skip();
        !self.0.is_empty()
    }
    pub fn value(&mut self, depth: usize) -> Result<&'a [u8]> {
        if depth > 32 {
            return Err(Limit);
        }
        self.skip();
        let s = self.0;
        match self.pop()? {
            b"[" => {
                while !self.take(b"]") {
                    self.value(depth + 1)?;
                }
            }
            b"<<" => {
                let mut seen = BTreeSet::new();
                while !self.take(b">>") {
                    if seen.len() >= 4096 {
                        return Err(Limit);
                    }
                    let key = self.pop()?;
                    check(seen.insert(name(key)?))?;
                    self.value(depth + 1)?;
                }
            }
            b"]" | b">>" => return Err(Invalid),
            x if x.first().is_some_and(u8::is_ascii_digit) => {
                let mut peek = *self;
                if peek.take(b"0") && peek.take(b"R") {
                    *self = peek
                }
            }
            _ => {}
        }
        Ok(&s[..s.len() - self.0.len()])
    }
}
pub(super) fn get<'a>(dict: &'a [u8], key: &[u8]) -> Result<Option<&'a [u8]>> {
    let mut t = Tokens(dict);
    check(t.pop()? == b"<<")?;
    let key = name(key)?;
    while !t.take(b">>") {
        let name = name(t.pop()?)?;
        let value = t.value(1)?;
        if name == key {
            return Ok(Some(value));
        }
    }
    Ok(None)
}
pub(super) fn required<'a>(dict: &'a [u8], key: &[u8]) -> Result<&'a [u8]> {
    get(dict, key)?.ok_or(Invalid)
}
pub(super) fn object_id(v: &[u8]) -> Result<usize> {
    let mut t = Tokens(v);
    let id = num(t.pop()?)?;
    check(id > 0 && t.take(b"0") && t.take(b"R") && !t.more())?;
    Ok(id)
}
pub(super) fn string_bytes(v: &[u8]) -> Result<Vec<u8>> {
    if v.len() < 2 {
        return Err(Invalid);
    }
    let raw = &v[1..v.len() - 1];
    let mut out = Vec::new();
    match v[0] {
        b'<' => {
            let mut digits = raw.iter().copied().filter(|&c| !white(c));
            while let Some(a) = digits.next() {
                let b = digits.next().unwrap_or(b'0');
                let digit = |c: u8| (c as char).to_digit(16).ok_or(Invalid);
                out.push((digit(a)? * 16 + digit(b)?) as u8);
            }
        }
        b'(' => {
            let mut it = raw.iter().copied().peekable();
            while let Some(c) = it.next() {
                if c != b'\\' {
                    out.push(c);
                    continue;
                }
                let c = it.next().ok_or(Invalid)?;
                out.push(match c {
                    b'n' => 10,
                    b'r' => 13,
                    b't' => 9,
                    b'b' => 8,
                    b'f' => 12,
                    10 => continue,
                    13 => {
                        it.next_if_eq(&10);
                        continue;
                    }
                    b'0'..=b'7' => {
                        let mut x = c - b'0';
                        for _ in 0..2 {
                            if let Some(d) = it.next_if(|d| matches!(d, b'0'..=b'7')) {
                                x = x.wrapping_mul(8) + (d - b'0')
                            } else {
                                break;
                            }
                        }
                        x
                    }
                    _ => c,
                });
            }
        }
        _ => return Err(Invalid),
    }
    Ok(out)
}

struct Object<'a> {
    value: &'a [u8],
    stream: Option<&'a [u8]>,
}
pub(super) struct Pdf<'a> {
    objects: BTreeMap<usize, Object<'a>>,
    records: Vec<Record<'a>>,
    used: BTreeSet<Digest32>,
    remaining: usize,
}
impl<'a> Pdf<'a> {
    pub fn dict(&self, id: usize) -> Result<&'a [u8]> {
        Ok(self.objects.get(&id).ok_or(Invalid)?.value)
    }
    pub fn resolve(&self, v: &'a [u8]) -> Result<&'a [u8]> {
        if v.starts_with(b"<<") || v.starts_with(b"[") {
            Ok(v)
        } else {
            self.dict(object_id(v)?)
        }
    }
    pub fn stream(&mut self, id: usize, f: &mut Fuel) -> Result<Cow<'a, [u8]>> {
        let obj = self.objects.get(&id).ok_or(Invalid)?;
        let bytes = obj.stream.ok_or(Invalid)?;
        f.step(bytes.len())?;
        let decoded = match filters::single(obj.value, b"/Filter")? {
            None => Cow::Borrowed(bytes),
            Some(b"/FlateDecode" | b"/Fl") => {
                Cow::Owned(filters::flate(bytes, obj.value, self.remaining, f)?)
            }
            Some(b"/BrotliDecode" | b"/Brotli") => {
                let key = Sha256::digest(bytes);
                let i = self
                    .records
                    .binary_search_by_key(&key, |r| r.key)
                    .map_err(|_| Invalid)?;
                let out = self.records[i].bytes;
                let mut limits = BrotliLimits::for_pdf(bytes.len(), bytes.len(), self.remaining)
                    .map_err(|_| Limit)?;
                limits.max_window_bits = 24;
                if out.len() > limits.max_output_bytes {
                    return Err(Limit);
                }
                let mut tail = out;
                decode_to(bytes, limits, f, |chunk| {
                    tail = tail
                        .strip_prefix(chunk)
                        .ok_or(weavon_brotli::BrotliError::Writer)?;
                    Ok(())
                })
                .map_err(|e| {
                    if matches!(e, weavon_brotli::BrotliError::Budget(_)) {
                        Limit
                    } else {
                        Invalid
                    }
                })?;
                check(tail.is_empty())?;
                self.used.insert(key);
                Cow::Borrowed(out)
            }
            _ => return Err(Unsupported),
        };
        self.remaining = self.remaining.checked_sub(decoded.len()).ok_or(Limit)?;
        Ok(decoded)
    }
}
#[derive(Clone, Copy, Default)]
struct State {
    font: Option<usize>,
    mode: u8,
    fill_hidden: bool,
    stroke_hidden: bool,
}
struct Reader<'a> {
    pdf: Pdf<'a>,
    adapters: Option<JsonRef<'a>>,
    fonts: BTreeMap<usize, Font<'a>>,
    occurrences: BTreeMap<(usize, u16, bool), Rc<Occurrence>>,
    visited: BTreeSet<usize>,
    observed: Observation,
}
impl<'a> Reader<'a> {
    fn page(
        &mut self,
        id: usize,
        inherited: Option<&'a [u8]>,
        depth: usize,
        f: &mut Fuel,
    ) -> Result<()> {
        if depth > 32 || !self.visited.insert(id) {
            return Err(Invalid);
        }
        let node = self.pdf.dict(id)?;
        let resources = get(node, b"/Resources")?.or(inherited);
        match required(node, b"/Type")? {
            b"/Pages" => {
                let mut kids = Tokens(self.pdf.resolve(required(node, b"/Kids")?)?);
                check(kids.take(b"["))?;
                while !kids.take(b"]") {
                    self.page(object_id(kids.value(0)?)?, resources, depth + 1, f)?;
                }
            }
            b"/Page" => {
                let Some(contents) = get(node, b"/Contents")? else {
                    return Ok(());
                };
                let resources = self.pdf.resolve(resources.ok_or(Invalid)?)?;
                let mut state = State::default();
                let mut stack = Vec::new();
                let contents = if !contents.starts_with(b"[")
                    && self.pdf.resolve(contents)?.starts_with(b"[")
                {
                    self.pdf.resolve(contents)?
                } else {
                    contents
                };
                let data = if contents.starts_with(b"[") {
                    let mut t = Tokens(contents);
                    t.pop()?;
                    let mut joined = Vec::new();
                    while !t.take(b"]") {
                        let data = self.pdf.stream(object_id(t.value(0)?)?, f)?;
                        f.reserve(data.len())?;
                        joined.extend_from_slice(&data);
                    }
                    Cow::Owned(joined)
                } else {
                    self.pdf.stream(object_id(contents)?, f)?
                };
                self.content(&data, resources, &mut state, &mut stack, 0, f)?;
                check(stack.is_empty())?;
                if self.fonts.len() > 64 {
                    self.fonts.clear();
                    self.occurrences.clear();
                }
            }
            _ => return Err(Invalid),
        }
        Ok(())
    }
    fn content(
        &mut self,
        data: &[u8],
        resources: &'a [u8],
        state: &mut State,
        stack: &mut Vec<State>,
        depth: usize,
        f: &mut Fuel,
    ) -> Result<()> {
        if depth > 16 {
            return Err(Limit);
        }
        f.step(data.len())?;
        let mut t = Tokens(data);
        let mut args = Vec::new();
        while t.more() {
            let v = t.value(0)?;
            if v[0].is_ascii_alphabetic() || matches!(v, b"'" | b"\"") {
                let last = || args.last().copied().ok_or(Invalid);
                match v {
                    b"q" => {
                        if stack.len() >= 96 {
                            return Err(Limit);
                        }
                        stack.push(*state)
                    }
                    b"Q" => *state = stack.pop().ok_or(Invalid)?,
                    b"Tf" => {
                        check(args.len() == 2)?;
                        let fonts = self.pdf.resolve(required(resources, b"/Font")?)?;
                        let idx = object_id(required(fonts, args[0])?)?;
                        if !self.fonts.contains_key(&idx) {
                            let font = Font::load(&mut self.pdf, idx, self.adapters, f)?;
                            self.fonts.insert(idx, font);
                        }
                        state.font = Some(idx);
                    }
                    b"Tr" => {
                        let mode = num(last()?)?;
                        check(mode < 8)?;
                        state.mode = mode as u8;
                    }
                    b"Tj" | b"'" | b"\"" => self.show(*state, &string_bytes(last()?)?, f)?,
                    b"TJ" => {
                        let mut array = Tokens(last()?);
                        check(array.take(b"["))?;
                        let mut bytes = Vec::new();
                        while !array.take(b"]") {
                            let part = array.pop()?;
                            if matches!(part[0], b'(' | b'<') {
                                bytes.extend(string_bytes(part)?);
                            } else {
                                check(
                                    std::str::from_utf8(part)
                                        .is_ok_and(|x| x.parse::<f64>().is_ok()),
                                )?
                            }
                        }
                        self.show(*state, &bytes, f)?;
                    }
                    b"Do" => {
                        let xobj = self.pdf.resolve(required(resources, b"/XObject")?)?;
                        let id = object_id(required(xobj, last()?)?)?;
                        let d = self.pdf.dict(id)?;
                        match required(d, b"/Subtype")? {
                            b"/Image" => {}
                            b"/Form" => {
                                let r = self
                                    .pdf
                                    .resolve(get(d, b"/Resources")?.unwrap_or(resources))?;
                                let mut copy = *state;
                                let mut local = Vec::new();
                                let data = self.pdf.stream(id, f)?;
                                self.content(&data, r, &mut copy, &mut local, depth + 1, f)?;
                                check(local.is_empty())?;
                            }
                            _ => return Err(Unsupported),
                        }
                    }
                    b"BI" => return Err(Unsupported),
                    b"gs" => {
                        let states = self.pdf.resolve(required(resources, b"/ExtGState")?)?;
                        let dict = self.pdf.resolve(required(states, last()?)?)?;
                        for (key, flag) in [
                            (b"/ca".as_slice(), &mut state.fill_hidden),
                            (b"/CA", &mut state.stroke_hidden),
                        ] {
                            if let Some(raw) = get(dict, key)? {
                                let alpha = std::str::from_utf8(raw)
                                    .map_err(|_| Invalid)?
                                    .parse::<f64>()
                                    .map_err(|_| Invalid)?;
                                check((0.0..=1.0).contains(&alpha))?;
                                *flag = alpha == 0.0;
                            }
                        }
                        if get(dict, b"/Font")?.is_some() {
                            return Err(Unsupported);
                        }
                    }
                    b"BDC" if args.first() == Some(&b"/OC".as_slice()) => return Err(Unsupported),
                    _ => {}
                }
                args.clear();
            } else {
                if args.len() > 4096 {
                    return Err(Limit);
                }
                args.push(v);
            }
        }
        check(args.is_empty())
    }
    fn show(&mut self, state: State, bytes: &[u8], f: &mut Fuel) -> Result<()> {
        if (state.mode & 1 != 0 || state.fill_hidden)
            && (matches!(state.mode & 3, 0 | 3) || state.stroke_hidden)
        {
            return Ok(());
        }
        let idx = state.font.ok_or(Invalid)?;
        let font = self.fonts.get_mut(&idx).ok_or(Invalid)?;
        let width = font.width;
        check(bytes.len().is_multiple_of(width))?;
        let leader = bytes.len() >= width * 4
            && bytes
                .chunks_exact(width)
                .enumerate()
                .all(|(i, b)| b == &bytes[i % 2 * width..(i % 2 + 1) * width]);
        for code in bytes.chunks_exact(width) {
            f.step(1)?;
            let n = if width == 1 {
                u16::from(code[0])
            } else {
                u16::from_be_bytes([code[0], code[1]])
            };
            if self.observed.shown.len() >= 262_144 {
                return Err(Limit);
            }
            f.reserve(16)?;
            if let Some(o) = self.occurrences.get(&(idx, n, leader)) {
                self.observed.shown.push(o.clone());
                continue;
            }
            let text = font.text(n);
            f.reserve(256 + text.len())?;
            let drawing = font.drawing(n, f)?;
            if let Drawing::Outline(key, ref outline) = drawing {
                self.observed
                    .outlines
                    .entry(key)
                    .or_insert_with(|| outline.clone());
            }
            let o = Rc::new(Occurrence {
                code: n,
                width,
                text,
                leader,
                drawing,
            });
            self.occurrences.insert((idx, n, leader), o.clone());
            self.observed.shown.push(o);
        }
        Ok(())
    }
}

pub(super) fn read<'a>(
    body: &'a [u8],
    suffix: u64,
    config: JsonRef<'a>,
    f: &mut Fuel,
) -> Result<(&'a [u8], Observation)> {
    if body.len() as u64 > MAX_PDF_BODY {
        return Err(Limit);
    }
    let payload = decode_records(
        body,
        suffix,
        RecordLimits {
            max_record: 16 << 20,
            max_suffix: 256 << 20,
        },
        f,
    )?;
    let mut storage = Vec::new();
    let (pdf, root) = index::load(payload.primary, payload.records, &mut storage, f)?;
    let pages = object_id(required(pdf.dict(root)?, b"/Pages")?)?;
    let mut reader = Reader {
        pdf,
        adapters: config.get("adapters"),
        fonts: BTreeMap::new(),
        occurrences: BTreeMap::new(),
        visited: BTreeSet::new(),
        observed: Observation::default(),
    };
    reader.page(pages, None, 0, f)?;
    check(reader.pdf.records.len() == reader.pdf.used.len())?;
    Ok((payload.primary, reader.observed))
}

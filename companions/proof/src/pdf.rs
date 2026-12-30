mod content;
mod filters;
mod index;
mod inflate;
mod layers;
use crate::{
    Observation, Occurrence, Outlines,
    font::Font,
    optics::{is_blank, needs_ink},
    wire::{Error::*, *},
};
use content::{Text, skip_image};
pub(crate) use index::Pdf;
use layers::Layers;
use std::{
    borrow::Cow,
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
};
use weavon_base::{
    Fuel,
    hash::{Digest32, Sha256},
    json::JsonRef,
};
use weavon_companion_ipc::records::{MAX_PDF_BODY, Record, RecordLimits, decode_records};

/// Viewers skip an operator whose resource is missing.
const NONE: &[u8] = b"<<>>";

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

pub(super) fn num(v: &[u8]) -> Result<usize> {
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
            b'<' => match s.iter().position(|&c| c == b'>') {
                Some(end) => end + 1,
                None => {
                    self.0 = &[];
                    return Err(Invalid);
                }
            },
            b'(' => {
                let mut depth = 1;
                let mut n = 1;
                while depth != 0 {
                    let Some(&c) = s.get(n) else {
                        self.0 = &[];
                        return Err(Invalid);
                    };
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
                let mut entries = 0;
                while !self.take(b">>") {
                    if entries >= 4096 {
                        return Err(Limit);
                    }
                    entries += 1;
                    name(self.pop()?)?;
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
/// The value of a key as it stands. Readers disagree about a key with two values, so
/// it is refused where its value matters.
pub(super) fn get<'a>(dict: &'a [u8], key: &[u8]) -> Result<Option<&'a [u8]>> {
    let mut t = Tokens(dict);
    check(t.pop()? == b"<<")?;
    let key = name(key)?;
    let mut found = None;
    while !t.take(b">>") {
        let name = name(t.pop()?)?;
        let value = t.value(1)?;
        if name == key {
            check(found.replace(value).is_none_or(|old| old == value))?;
        }
    }
    Ok(found)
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

#[derive(Clone, Copy, Default)]
struct State {
    font: Option<u32>,
    mode: u8,
    fill_hidden: bool,
    stroke_hidden: bool,
}
/// One way to show a code. Each distinct one becomes one occurrence.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Show {
    font: u32,
    code: u16,
    leader: bool,
    starts_page: bool,
    vertical: bool,
    /// `/ActualText` replaces the text of the code.
    replaced: bool,
}

/// What the open marked-content sections do with their text.
#[derive(Clone, Copy, Default)]
struct Mark {
    /// `/ActualText` gives the text.
    replaced: bool,
    /// The layer is off when the document opens.
    hidden: bool,
}

struct FontInfo<'a> {
    dict: &'a [u8],
    width: usize,
    vertical: bool,
}

struct Reader<'a> {
    pdf: Pdf<'a>,
    layers: Layers,
    fonts: Vec<FontInfo<'a>>,
    font_ids: BTreeMap<usize, u32>,
    marks: Vec<Mark>,
    in_text: bool,
    shows: BTreeMap<Show, u32>,
    shown: Vec<u32>,
    page_start: usize,
    visited: BTreeSet<usize>,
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
        let node = self.pdf.dict(id, f)?;
        let resources = get(node, b"/Resources")?.or(inherited);
        match self.pdf.required(node, b"/Type", f)? {
            b"/Pages" => {
                let mut kids = Tokens(self.pdf.required(node, b"/Kids", f)?);
                check(kids.take(b"["))?;
                while !kids.take(b"]") {
                    self.page(object_id(kids.value(0)?)?, resources, depth + 1, f)?;
                }
            }
            b"/Page" => {
                let Some(contents) = get(node, b"/Contents")? else {
                    return Ok(());
                };
                let resources = self.pdf.resolve(resources.ok_or(Invalid)?, f)?;
                let mut state = State::default();
                let mut stack = Vec::new();
                let contents = if !contents.starts_with(b"[")
                    && self.pdf.resolve(contents, f)?.starts_with(b"[")
                {
                    self.pdf.resolve(contents, f)?
                } else {
                    contents
                };
                let mut streams = Vec::new();
                if contents.starts_with(b"[") {
                    let mut t = Tokens(contents);
                    t.pop()?;
                    while !t.take(b"]") {
                        streams.push(object_id(t.value(0)?)?);
                    }
                    f.reserve(streams.len() * 8)?;
                } else {
                    streams.push(object_id(contents)?);
                }
                self.page_start = self.shown.len();
                self.in_text = false;
                self.content(streams, resources, &mut state, &mut stack, 0, f)?;
                check(stack.is_empty())?;
                self.marks.clear();
            }
            _ => return Err(Invalid),
        }
        Ok(())
    }
    fn content(
        &mut self,
        streams: Vec<usize>,
        resources: &'a [u8],
        state: &mut State,
        stack: &mut Vec<State>,
        depth: usize,
        f: &mut Fuel,
    ) -> Result<()> {
        if depth > 16 {
            return Err(Limit);
        }
        let mut text = Text::new(streams);
        while !text.ended {
            text.fill(&mut self.pdf, f)?;
            text.done += self.operators(&text, resources, state, stack, depth, f)?;
        }
        Ok(())
    }

    /// Run each complete operator and return the length of their text.
    fn operators(
        &mut self,
        text: &Text<'a>,
        resources: &'a [u8],
        state: &mut State,
        stack: &mut Vec<State>,
        depth: usize,
        f: &mut Fuel,
    ) -> Result<usize> {
        let (data, ended) = (text.unread(), text.ended);
        f.step(data.len())?;
        let mut t = Tokens(data);
        let mut args = Vec::new();
        let mut done = 0;
        while t.more() {
            let v = match t.value(0) {
                Err(Invalid) if !ended => return Ok(done),
                v => v?,
            };
            if v[0].is_ascii_alphabetic() || matches!(v, b"'" | b"\"") {
                if t.0.is_empty() && !ended {
                    return Ok(done);
                }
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
                        let fonts = self.pdf.required(resources, b"/Font", f)?;
                        let font = self.pdf.required(fonts, args[0], f)?;
                        state.font = Some(self.font(font, f)?);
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
                        let xobj = self.pdf.get(resources, b"/XObject", f)?;
                        if let Some(target) = get(xobj.unwrap_or(NONE), last()?)? {
                            let id = object_id(target)?;
                            let d = self.pdf.dict(id, f)?;
                            match self.pdf.required(d, b"/Subtype", f)? {
                                b"/Image" => {}
                                b"/Form" => {
                                    let own = self.pdf.get(d, b"/Resources", f)?;
                                    let r = own.unwrap_or(resources);
                                    let mut copy = *state;
                                    let mut local = Vec::new();
                                    let marks = self.marks.len();
                                    let was_in_text = self.in_text;
                                    if let Some(layer) = get(d, b"/OC")? {
                                        let hidden = self.layers.hides(&mut self.pdf, layer, f)?;
                                        self.mark(false, hidden);
                                    }
                                    self.content(vec![id], r, &mut copy, &mut local, depth + 1, f)?;
                                    self.marks.truncate(marks);
                                    self.in_text = was_in_text;
                                    check(local.is_empty())?;
                                }
                                _ => return Err(Unsupported),
                            }
                        }
                    }
                    b"BT" => self.in_text = true,
                    b"ET" => self.in_text = false,
                    b"ID" | b"EI" => return Err(Invalid),
                    b"BI" => {
                        if !skip_image(&mut t, ended, self.in_text, f)? {
                            return Ok(done);
                        }
                    }
                    b"gs" => {
                        let states = self.pdf.get(resources, b"/ExtGState", f)?;
                        let dict = self.pdf.get(states.unwrap_or(NONE), last()?, f)?;
                        let dict = dict.unwrap_or(NONE);
                        for (key, flag) in [
                            (b"/ca".as_slice(), &mut state.fill_hidden),
                            (b"/CA", &mut state.stroke_hidden),
                        ] {
                            if let Some(raw) = self.pdf.get(dict, key, f)? {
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
                    b"BDC" if args.first() == Some(&b"/OC".as_slice()) => {
                        let known = self.pdf.get(resources, b"/Properties", f)?;
                        let layer = known.map(|d| get(d, last()?)).transpose()?.flatten();
                        let hidden = match layer {
                            Some(layer) => self.layers.hides(&mut self.pdf, layer, f)?,
                            None => false,
                        };
                        self.mark(false, hidden);
                    }
                    b"BDC" | b"BMC" => {
                        let replaced = match args.get(1) {
                            Some(list) => match self.is_replacement(list, resources, f) {
                                Err(Limit) => return Err(Limit),
                                // A list that cannot be read replaces nothing.
                                found => found.unwrap_or(false),
                            },
                            None => false,
                        };
                        self.mark(replaced, false);
                    }
                    b"EMC" => {
                        self.marks.pop();
                    }
                    _ => {}
                }
                args.clear();
                done = data.len() - t.0.len();
            } else {
                if args.len() > 4096 {
                    return Err(Limit);
                }
                args.push(v);
            }
        }
        check(!ended || args.is_empty())?;
        Ok(done)
    }
    /// Open a section inside the current one.
    fn mark(&mut self, replaced: bool, hidden: bool) {
        let outer = self.marks.last().copied().unwrap_or_default();
        self.marks.push(Mark {
            replaced: outer.replaced || replaced,
            hidden: outer.hidden || hidden,
        });
    }

    fn show(&mut self, state: State, bytes: &[u8], f: &mut Fuel) -> Result<()> {
        let mark = self.marks.last().copied().unwrap_or_default();
        if mark.hidden {
            return Ok(());
        }
        if (state.mode & 1 != 0 || state.fill_hidden)
            && (matches!(state.mode & 3, 0 | 3) || state.stroke_hidden)
        {
            return Ok(());
        }
        let font = state.font.ok_or(Invalid)?;
        let FontInfo {
            width, vertical, ..
        } = self.fonts[font as usize];
        check(bytes.len().is_multiple_of(width))?;
        let leader = bytes.len() >= width * 4
            && bytes
                .chunks_exact(width)
                .enumerate()
                .all(|(i, b)| b == &bytes[i % 2 * width..(i % 2 + 1) * width]);
        for code in bytes.chunks_exact(width) {
            f.step(1)?;
            let show = Show {
                font,
                code: code.iter().fold(0, |n, &b| (n << 8) | u16::from(b)),
                leader,
                starts_page: self.shown.len() == self.page_start,
                vertical,
                replaced: mark.replaced,
            };
            if self.shown.len() >= 262_144 {
                return Err(Limit);
            }
            f.reserve(8)?;
            let next = self.shows.len() as u32;
            let id = *self.shows.entry(show).or_insert(next);
            if id == next {
                f.reserve(128)?;
            }
            self.shown.push(id);
        }
        Ok(())
    }

    fn font(&mut self, font: &'a [u8], f: &mut Fuel) -> Result<u32> {
        let next = self.fonts.len() as u32;
        // Two dictionaries never start at one address.
        let id = *self.font_ids.entry(font.as_ptr() as usize).or_insert(next);
        if id == next {
            f.reserve(64)?;
            let mut info = FontInfo {
                dict: font,
                width: 1,
                vertical: false,
            };
            if self.pdf.required(font, b"/Subtype", f)? == b"/Type0" {
                info.width = 2;
                // Another character map can give its codes another length.
                let map = self.pdf.required(font, b"/Encoding", f)?;
                info.vertical = map == b"/Identity-V";
                if !matches!(map, b"/Identity-H" | b"/Identity-V") {
                    return Err(Unsupported);
                }
            }
            self.fonts.push(info);
        }
        Ok(id)
    }

    /// Whether a property list holds `/ActualText` that shows something.
    fn is_replacement(&mut self, list: &[u8], resources: &'a [u8], f: &mut Fuel) -> Result<bool> {
        let own;
        let list = if list.starts_with(b"<<") {
            list
        } else {
            let lists = self.pdf.required(resources, b"/Properties", f)?;
            own = self.pdf.required(lists, list, f)?;
            own
        };
        let Some(text) = get(list, b"/ActualText")? else {
            return Ok(false);
        };
        let bytes = if text.ends_with(b"R") {
            string_bytes(self.pdf.dict(object_id(text)?, f)?)?
        } else {
            string_bytes(text)?
        };
        f.reserve(bytes.len() * 4)?;
        Ok(!is_blank(&text_string(&bytes)))
    }

    /// Load each font once and look up every code that it shows.
    fn observe(mut self, adapters: Option<JsonRef<'a>>, f: &mut Fuel) -> Result<Observation> {
        let mut outlines = Outlines::default();
        let mut kinds = vec![None; self.shows.len()];
        let mut shows = self.shows.iter().peekable();
        for (id, &FontInfo { dict, width, .. }) in (0..).zip(&self.fonts) {
            let mut font = Font::load(&mut self.pdf, dict, width, adapters, f)?;
            while let Some((show, &kind)) = shows.next_if(|(show, _)| show.font == id) {
                let text = font.text(show.code);
                f.reserve(size_of::<Occurrence>() + text.len())?;
                kinds[kind as usize] = Some(Occurrence {
                    code: show.code,
                    width: width as u8,
                    leader: show.leader,
                    starts_page: show.starts_page,
                    vertical: show.vertical,
                    replaced: show.replaced && !needs_ink(&text),
                    text,
                    drawing: font.drawing(show.code, &mut outlines, f)?,
                });
            }
        }
        check(self.pdf.is_exhausted())?;
        let kinds = kinds.into_iter().collect::<Option<Vec<_>>>();
        Ok(outlines.finish(kinds.ok_or(Invalid)?, self.shown))
    }
}

/// Decode a text string. Only the presence of ink matters, so the few codes where
/// PDFDocEncoding differs from Latin-1 make no difference.
fn text_string(bytes: &[u8]) -> String {
    if let Some(units) = bytes.strip_prefix(b"\xfe\xff") {
        let units = units
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_be_bytes(*b));
        return char::decode_utf16(units).filter_map(|c| c.ok()).collect();
    }
    match bytes.strip_prefix(b"\xef\xbb\xbf") {
        Some(text) => String::from_utf8_lossy(text).into_owned(),
        None => bytes.iter().copied().map(char::from).collect(),
    }
}

/// Read the source once. The second value never refers to the body.
pub(super) fn read<'a>(
    body: &'a [u8],
    suffix: u64,
    config: JsonRef<'_>,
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
    let index = index::Index::read(payload.primary, f)?;
    let cells = index.cells();
    let (mut pdf, root) = index.open(payload.primary, payload.records, &cells, f)?;
    let root = pdf.dict(root, f)?;
    let pages = object_id(required(root, b"/Pages")?)?;
    let layers = Layers::of(&mut pdf, root, f)?;
    let mut reader = Reader {
        pdf,
        layers,
        fonts: Vec::new(),
        font_ids: BTreeMap::new(),
        marks: Vec::new(),
        in_text: false,
        shows: BTreeMap::new(),
        shown: Vec::new(),
        page_start: 0,
        visited: BTreeSet::new(),
    };
    reader.page(pages, None, 0, f)?;
    let observed = reader.observe(config.get("adapters"), f)?;
    Ok((payload.primary, observed))
}

use super::{
    BudgetExceeded, InvalidPdf, Result, UnsupportedPdf, inflate,
    lexer::{Lexer, Token},
};
use crate::geometry::MAX_DEPTH;
use std::collections::{BTreeMap, BTreeSet};

const MAX_OBJECTS: usize = 16384;
const TOKEN_LIMIT: usize = 500_000;

pub(super) enum Value {
    Dict(BTreeMap<String, Value>),
    Array(Vec<Value>),
    Name(String),
    Number(f64),
    Ref(usize),
    Other,
}
impl Value {
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Dict(d) => d.get(key),
            _ => None,
        }
    }
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Name(n) => Some(n),
            _ => None,
        }
    }
    pub fn reference(&self) -> Result<usize> {
        match self {
            Self::Ref(id) => Ok(*id),
            _ => Err(UnsupportedPdf),
        }
    }
    pub fn number(&self) -> Result<f64> {
        match self {
            Self::Number(n) => Ok(*n),
            _ => Err(InvalidPdf),
        }
    }
    pub fn integer(&self) -> Result<usize> {
        Token::Number(self.number()?).integer().ok_or(InvalidPdf)
    }
    pub fn numbers<const N: usize>(&self) -> Result<[f64; N]> {
        let Self::Array(a) = self else {
            return Err(InvalidPdf);
        };
        if a.len() != N {
            return Err(InvalidPdf);
        }
        let mut result = [0.; N];
        for (v, item) in result.iter_mut().zip(a) {
            *v = item.number()?;
        }
        Ok(result)
    }
    fn read(lex: &mut Lexer<'_>, first: Token<'_>, depth: usize) -> Result<Self> {
        match first {
            Token::Word("<<" | "[") if depth >= MAX_DEPTH => Err(BudgetExceeded),
            Token::Word("<<") => {
                let mut d = BTreeMap::new();
                loop {
                    let key = lex.required()?.word().ok_or(InvalidPdf)?;
                    if key == ">>" {
                        return Ok(Self::Dict(d));
                    }
                    if !key.starts_with('/') {
                        return Err(InvalidPdf);
                    }
                    let token = lex.required()?;
                    let v = Self::read(lex, token, depth + 1)?;
                    if d.insert(key.to_string(), v).is_some() {
                        return Err(InvalidPdf);
                    }
                }
            }
            Token::Word("[") => {
                let mut a = Vec::new();
                loop {
                    let t = lex.required()?;
                    if t.word() == Some("]") {
                        return Ok(Self::Array(a));
                    }
                    a.push(Self::read(lex, t, depth + 1)?);
                }
            }
            Token::Word(s) if s.starts_with('/') => Ok(Self::Name(s.to_string())),
            Token::Word("true" | "false" | "null") | Token::Text(_) => Ok(Self::Other),
            Token::Number(n) => {
                let pos = lex.pos;
                if let Some(id) = first.integer()
                    && let Some(gen_num) = lex.next()?.and_then(|t| t.integer())
                    && lex.next()?.and_then(|t| t.word()) == Some("R")
                {
                    if gen_num != 0 {
                        return Err(UnsupportedPdf);
                    }
                    return Ok(Self::Ref(id));
                }
                lex.pos = pos;
                Ok(Self::Number(n))
            }
            _ => Err(InvalidPdf),
        }
    }
}

pub(super) struct Object<'a> {
    pub value: Value,
    stream: Option<&'a [u8]>,
}
impl Object<'_> {
    fn raw_stream(&self, limit: usize) -> Result<Vec<u8>> {
        let data = self.stream.ok_or(InvalidPdf)?;
        let filter = match self.value.get("/Filter") {
            None if data.len() <= limit => return Ok(data.to_vec()),
            None => return Err(BudgetExceeded),
            Some(Value::Array(a)) if a.len() == 1 => a[0].name(),
            Some(v) => v.name(),
        };
        match filter {
            Some("/FlateDecode" | "/Fl") => inflate::decode(data, limit),
            _ => Err(UnsupportedPdf),
        }
    }
    pub fn stream(&self, limit: usize) -> Result<Vec<u8>> {
        if self.value.get("/DecodeParms").is_some() {
            return Err(UnsupportedPdf);
        }
        self.raw_stream(limit)
    }
}
#[derive(Copy, Clone)]
enum Entry {
    Free,
    Direct(usize),
    Packed(usize, usize),
}
type Index = BTreeMap<usize, Entry>;

fn length(lex: &mut Lexer<'_>, value: &Value, index: &Index) -> Result<usize> {
    let Value::Ref(id) = value else {
        return value.integer();
    };
    let Some(Entry::Direct(offset)) = index.get(id) else {
        return Err(UnsupportedPdf);
    };
    let pos = lex.pos;
    lex.pos = *offset;
    if lex.integer()? != *id || lex.integer()? != 0 {
        return Err(InvalidPdf);
    }
    lex.require("obj")?;
    let n = lex.integer()?;
    lex.require("endobj")?;
    lex.pos = pos;
    Ok(n)
}

fn read_object<'a>(lex: &mut Lexer<'a>, index: &Index) -> Result<(usize, Object<'a>)> {
    let id = lex.integer()?;
    if lex.integer()? != 0 {
        return Err(UnsupportedPdf);
    }
    lex.require("obj")?;
    let first = lex.required()?;
    let value = Value::read(lex, first, 0)?;
    let end = lex.required()?;
    let stream = match end.word() {
        Some("endobj") => None,
        Some("stream") => {
            let n = length(lex, value.get("/Length").ok_or(UnsupportedPdf)?, index)?;
            if lex.data.get(lex.pos) == Some(&b'\r') {
                lex.pos += 1
            }
            if lex.data.get(lex.pos) != Some(&b'\n') {
                return Err(InvalidPdf);
            }
            lex.pos += 1;
            let bytes = lex.data.get(lex.pos..lex.pos + n).ok_or(InvalidPdf)?;
            lex.pos += n;
            lex.require("endstream")?;
            lex.require("endobj")?;
            Some(bytes)
        }
        _ => return Err(InvalidPdf),
    };
    Ok((id, Object { value, stream }))
}

fn table(lex: &mut Lexer<'_>, index: &mut Index) -> Result<Value> {
    loop {
        let first = lex.required()?;
        if first.word() == Some("trailer") {
            let token = lex.required()?;
            return Value::read(lex, token, 0);
        }
        let from = first.integer().ok_or(InvalidPdf)?;
        let n = lex.integer()?;
        if n > TOKEN_LIMIT {
            return Err(BudgetExceeded);
        }
        for id in from..from + n {
            let offset = lex.integer()?;
            let generation = lex.integer()?;
            let entry = match lex.required()?.word() {
                Some("n") if generation == 0 => Entry::Direct(offset),
                Some("n") => return Err(UnsupportedPdf),
                Some("f") => Entry::Free,
                _ => return Err(InvalidPdf),
            };
            index.entry(id).or_insert(entry);
        }
    }
}

fn xref_stream(lex: &mut Lexer<'_>, index: &mut Index, remaining: &mut usize) -> Result<Value> {
    let (_, obj) = read_object(lex, index)?;
    let d = &obj.value;
    if d.get("/Type").and_then(Value::name) != Some("/XRef") {
        return Err(InvalidPdf);
    }
    let widths = d.get("/W").ok_or(InvalidPdf)?.numbers::<3>()?;
    if widths
        .iter()
        .any(|v| !(0.0..=8.).contains(v) || v.fract() != 0.)
    {
        return Err(UnsupportedPdf);
    }
    let widths = widths.map(|v| v as usize);
    let size = widths.iter().sum::<usize>();
    if size == 0 {
        return Err(InvalidPdf);
    }
    let mut rows = obj.raw_stream(*remaining)?;
    *remaining -= rows.len();
    let filter = if let Some(params) = d.get("/DecodeParms") {
        if params.get("/Predictor").map(Value::integer).transpose()? != Some(12)
            || params.get("/Columns").map(Value::integer).transpose()? != Some(size)
        {
            return Err(UnsupportedPdf);
        }
        1
    } else {
        0
    };
    let mut chunks = rows.chunks_exact_mut(size + filter);
    let mut previous = vec![0u8; size];
    let ranges = match d.get("/Index") {
        Some(Value::Array(a)) if a.len() % 2 == 0 => {
            a.iter().map(Value::integer).collect::<Result<Vec<_>>>()?
        }
        None => vec![0, d.get("/Size").ok_or(InvalidPdf)?.integer()?],
        _ => return Err(InvalidPdf),
    };
    for pair in ranges.as_chunks::<2>().0 {
        if pair[1] > TOKEN_LIMIT {
            return Err(BudgetExceeded);
        }
        for id in pair[0]..pair[0] + pair[1] {
            let row = chunks.next().ok_or(InvalidPdf)?;
            if filter == 1 {
                if row[0] != 2 {
                    return Err(UnsupportedPdf);
                }
                for (v, prior) in row[1..].iter_mut().zip(&mut previous) {
                    *v = v.wrapping_add(*prior);
                    *prior = *v;
                }
            }
            let mut cursor = filter;
            let [kind, offset, generation] = widths.map(|width| {
                let start = cursor;
                cursor += width;
                row[start..cursor]
                    .iter()
                    .fold(0u64, |v, b| (v << 8) | u64::from(*b))
            });
            let offset = usize::try_from(offset).map_err(|_| InvalidPdf)?;
            let entry = match if widths[0] == 0 { 1 } else { kind } {
                0 => Entry::Free,
                1 if generation == 0 => Entry::Direct(offset),
                2 => Entry::Packed(offset, usize::try_from(generation).map_err(|_| InvalidPdf)?),
                _ => return Err(UnsupportedPdf),
            };
            index.entry(id).or_insert(entry);
            if index.len() > TOKEN_LIMIT {
                return Err(BudgetExceeded);
            }
        }
    }
    if chunks.next().is_some() || !chunks.into_remainder().is_empty() {
        return Err(InvalidPdf);
    }
    Ok(obj.value)
}

fn start(data: &[u8]) -> Result<Option<usize>> {
    let Some(end) = data.trim_ascii_end().strip_suffix(b"%%EOF") else {
        return Ok(None);
    };
    let tail = end.trim_ascii_end();
    let n = tail
        .iter()
        .rposition(|b| !b.is_ascii_digit())
        .map_or(0, |i| i + 1);
    if !tail[..n].trim_ascii_end().ends_with(b"startxref") {
        return Ok(None);
    }
    let offset = std::str::from_utf8(&tail[n..])
        .map_err(|_| InvalidPdf)?
        .parse()
        .map_err(|_| InvalidPdf)?;
    Ok(Some(offset))
}

pub(super) struct File<'a> {
    pub objects: BTreeMap<usize, Object<'a>>,
    pub root: Option<usize>,
    pub remaining: usize,
}
impl<'a> File<'a> {
    fn unpack(&mut self, index: &Index, left: &mut usize) -> Result<()> {
        let mut streams = BTreeSet::new();
        for e in index.values() {
            if let Entry::Packed(id, _) = e {
                streams.insert(*id);
            }
        }
        for id in streams {
            let obj = self.objects.get(&id).ok_or(InvalidPdf)?;
            if obj.value.get("/Type").and_then(Value::name) != Some("/ObjStm") {
                return Err(InvalidPdf);
            }
            let n = obj.value.get("/N").ok_or(InvalidPdf)?.integer()?;
            let first = obj.value.get("/First").ok_or(InvalidPdf)?.integer()?;
            if n > MAX_OBJECTS {
                return Err(BudgetExceeded);
            }
            let bytes = obj.stream(self.remaining)?;
            self.remaining -= bytes.len();
            let mut lex = Lexer {
                data: &bytes,
                pos: 0,
                left: *left,
            };
            let mut header = Vec::new();
            for _ in 0..n {
                header.push((lex.integer()?, lex.integer()?));
            }
            if lex.pos > first {
                return Err(InvalidPdf);
            }
            for (i, (key, offset)) in header.into_iter().enumerate() {
                if !matches!(index.get(&key),Some(Entry::Packed(stream,pos)) if *stream==id && *pos==i)
                {
                    continue;
                }
                lex.pos = first + offset;
                let token = lex.required()?;
                let value = Value::read(&mut lex, token, 0)?;
                self.objects.insert(
                    key,
                    Object {
                        value,
                        stream: None,
                    },
                );
            }
            *left = lex.left;
        }
        Ok(())
    }
    pub fn load(data: &'a [u8]) -> Result<Self> {
        if data.len() > 64 * 1024 * 1024 {
            return Err(BudgetExceeded);
        }
        if !data.starts_with(b"%PDF-") {
            return Err(InvalidPdf);
        }
        let mut file = Self {
            objects: BTreeMap::new(),
            root: None,
            remaining: super::document::LIMIT,
        };
        let mut lex = Lexer {
            data,
            pos: 0,
            left: TOKEN_LIMIT,
        };
        let mut index = Index::new();
        let Some(mut offset) = start(data)? else {
            loop {
                let pos = lex.pos;
                if lex.next()?.is_none() {
                    break;
                }
                lex.pos = pos;
                let (id, obj) = read_object(&mut lex, &index)?;
                if obj.value.get("/Type").and_then(Value::name) == Some("/XRef") {
                    return Err(InvalidPdf);
                }
                if file.objects.len() >= MAX_OBJECTS {
                    return Err(BudgetExceeded);
                }
                if file.objects.insert(id, obj).is_some() {
                    return Err(UnsupportedPdf);
                }
            }
            return Ok(file);
        };
        let mut seen = BTreeSet::new();
        loop {
            if !seen.insert(offset) {
                return Err(InvalidPdf);
            }
            if seen.len() > MAX_DEPTH {
                return Err(BudgetExceeded);
            }
            lex.pos = offset;
            let trailer = if data.get(offset..).is_some_and(|v| v.starts_with(b"xref")) {
                lex.require("xref")?;
                table(&mut lex, &mut index)?
            } else {
                xref_stream(&mut lex, &mut index, &mut file.remaining)?
            };
            if trailer.get("/XRefStm").is_some() || trailer.get("/Encrypt").is_some() {
                return Err(UnsupportedPdf);
            }
            if file.root.is_none() {
                file.root = trailer.get("/Root").map(Value::reference).transpose()?;
            }
            let Some(prev) = trailer.get("/Prev") else {
                break;
            };
            offset = prev.integer()?;
        }
        if index.values().filter(|v| !matches!(v, Entry::Free)).count() > MAX_OBJECTS {
            return Err(BudgetExceeded);
        }
        for (&id, entry) in &index {
            let Entry::Direct(pos) = entry else { continue };
            lex.pos = *pos;
            let (key, obj) = read_object(&mut lex, &index)?;
            if key != id {
                return Err(InvalidPdf);
            }
            file.objects.insert(id, obj);
        }
        file.unpack(&index, &mut lex.left)?;
        Ok(file)
    }
}

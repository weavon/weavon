mod cff;
pub(crate) mod encoding;
use crate::{
    pdf::{Pdf, Tokens, get, object_id, required, string_bytes},
    wire::{Error::*, *},
};
use std::{borrow::Cow, collections::BTreeMap, rc::Rc};
use weavon_base::{
    Fuel,
    hash::{Digest32, Sha256},
    json::{JsonKind, JsonRef},
};

#[derive(Clone, PartialEq)]
pub(super) enum Drawing {
    Outline(Digest32, Rc<str>),
    Unavailable(&'static str),
}
fn code(v: &[u8]) -> Result<u16> {
    let raw = string_bytes(v)?;
    check((1..=2).contains(&raw.len()))?;
    Ok(raw.iter().fold(0, |a, b| a * 256 + u16::from(*b)))
}
fn unicode(raw: &[u8]) -> Result<String> {
    check(raw.len().is_multiple_of(2) && raw.len() <= 512)?;
    String::from_utf16(
        &raw.as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
            .collect::<Vec<_>>(),
    )
    .map_err(|_| Invalid)
}
fn cmap(data: &[u8], width: usize, f: &mut Fuel) -> Result<BTreeMap<u16, String>> {
    let mut t = Tokens(data);
    let mut map = BTreeMap::new();
    f.step(data.len())?;
    while t.more() {
        let kind = t.pop()?;
        if kind == b"usecmap" {
            return Err(Unsupported);
        }
        if !matches!(kind, b"beginbfchar" | b"beginbfrange") {
            continue;
        }
        let range = kind == b"beginbfrange";
        let end = if range {
            b"endbfrange".as_slice()
        } else {
            b"endbfchar"
        };
        loop {
            let x = t.pop()?;
            if x == end {
                break;
            }
            let lo = code(x)?;
            let hi = if range { code(t.pop()?)? } else { lo };
            check(lo <= hi)?;
            let dst = t.pop()?;
            let list = dst == b"[";
            let mut value = if list { Vec::new() } else { string_bytes(dst)? };
            for n in lo..=hi {
                if list {
                    value = string_bytes(t.pop()?)?;
                } else if n != lo {
                    let mut carry = true;
                    for b in value.iter_mut().rev() {
                        (*b, carry) = b.overflowing_add(1);
                        if !carry {
                            break;
                        }
                    }
                    check(!carry)?;
                }
                f.reserve(64 + value.len() * 2)?;
                f.step(value.len())?;
                if width == 2 || n <= 255 {
                    let text = unicode(&value)?;
                    if let Some(prior) = map.get(&n) {
                        check(
                            prior == &text || (n == 0 && prior == "\u{fffd}" && text == "\u{ffff}"),
                        )?;
                    } else {
                        map.insert(n, text);
                    }
                }
            }
            if list {
                check(t.pop()? == b"]")?;
            }
        }
    }
    Ok(map)
}

enum Program<'a> {
    Type1(crate::type1::Type1),
    Sfnt(Cow<'a, [u8]>),
    Adapter(JsonRef<'a>),
    Unsupported(&'static str),
}
pub(super) struct Font<'a> {
    pub width: usize,
    text: BTreeMap<u16, Rc<str>>,
    cache: BTreeMap<u16, Drawing>,
    glyph_ids: Option<BTreeMap<u16, u16>>,
    cid: Option<Cow<'a, [u8]>>,
    program: Program<'a>,
}
impl<'a> Font<'a> {
    pub fn load(
        pdf: &mut Pdf<'a>,
        id: usize,
        adapters: Option<JsonRef<'a>>,
        f: &mut Fuel,
    ) -> Result<Self> {
        let root = pdf.dict(id)?;
        let kind = required(root, b"/Subtype")?;
        let width = if kind == b"/Type0" { 2 } else { 1 };
        let enc = get(root, b"/Encoding")?.unwrap_or(b"/Builtin");
        let encoding = if enc.starts_with(b"/") {
            enc
        } else {
            pdf.resolve(enc)?
        };
        let text = if let Some(link) = get(root, b"/ToUnicode")? {
            cmap(&pdf.stream(object_id(link)?, f)?, width, f)?
        } else if width == 1
            && kind != b"/Type3"
            && (encoding != b"/Builtin" || get(root, b"/FontDescriptor")?.is_none())
        {
            encoding::text(encoding)?
        } else {
            BTreeMap::new()
        };
        let mut font = Self {
            width,
            text: text.into_iter().map(|(k, v)| (k, Rc::from(v))).collect(),
            cache: BTreeMap::new(),
            cid: None,
            glyph_ids: None,
            program: Program::Unsupported("unsupported_program"),
        };
        if kind == b"/Type3" {
            font.program = Program::Unsupported("type3_font");
            return Ok(font);
        }
        let dict = if width == 2 {
            if !matches!(
                required(root, b"/Encoding")?,
                b"/Identity-H" | b"/Identity-V"
            ) {
                return Err(Unsupported);
            }
            let mut list = Tokens(pdf.resolve(required(root, b"/DescendantFonts")?)?);
            check(list.pop()? == b"[")?;
            let child = list.value(0)?;
            check(list.pop()? == b"]")?;
            pdf.resolve(child)?
        } else {
            root
        };
        if let Some(link) = get(dict, b"/CIDToGIDMap")?
            && link != b"/Identity"
        {
            font.cid = Some(pdf.stream(object_id(link)?, f)?);
        }
        let Some(desc) = get(dict, b"/FontDescriptor")? else {
            return Ok(font);
        };
        let desc = pdf.resolve(desc)?;
        for tag in [b"/FontFile2".as_slice(), b"/FontFile3", b"/FontFile"] {
            if let Some(link) = get(desc, tag)? {
                let bytes = pdf.stream(object_id(link)?, f)?;
                f.step(bytes.len())?;
                let stream = pdf.dict(object_id(link)?)?;
                if tag == b"/FontFile" {
                    if crate::type1::lengths(stream)? {
                        match crate::type1::Type1::load(&bytes, stream, encoding, f) {
                            Ok(p) => font.program = Program::Type1(p),
                            Err(Unsupported) => {}
                            Err(e) => return Err(e),
                        }
                    }
                } else if let Some(map) =
                    adapters.and_then(|files| files.get(&Sha256::digest(&bytes).to_string()))
                {
                    font.program = Program::Adapter(map);
                } else if tag == b"/FontFile2" || bytes.starts_with(b"OTTO") {
                    if width == 1 {
                        match encoding::simple_ids(&bytes, encoding, f) {
                            Ok(ids) => font.glyph_ids = Some(ids),
                            Err(Unsupported) => return Ok(font),
                            Err(e) => return Err(e),
                        }
                    }
                    font.program = Program::Sfnt(bytes);
                } else if matches!(
                    get(stream, b"/Subtype")?,
                    Some(b"/Type1C" | b"/CIDFontType0C")
                ) {
                    match cff::adapt(&bytes, width == 2, encoding, f) {
                        Ok(face) => {
                            font.glyph_ids = Some(face.ids);
                            font.program = Program::Sfnt(Cow::Owned(face.sfnt));
                        }
                        Err(Unsupported) => {}
                        Err(e) => return Err(e),
                    }
                }
                break;
            }
        }
        Ok(font)
    }
    pub fn text(&self, code: u16) -> Rc<str> {
        self.text.get(&code).cloned().unwrap_or_default()
    }
    pub fn drawing(&mut self, code: u16, f: &mut Fuel) -> Result<Drawing> {
        let id = match &self.cid {
            Some(table) => u16_at(table, usize::from(code) * 2)?,
            None => code,
        };
        let id = if let Some(ids) = &self.glyph_ids {
            let Some(&id) = ids.get(&id) else {
                return Ok(Drawing::Unavailable("broken_mapping"));
            };
            id
        } else {
            id
        };
        if let Some(hit) = self.cache.get(&id) {
            return Ok(hit.clone());
        }
        f.reserve(128)?;
        let outline = match &self.program {
            Program::Unsupported(reason) => return Ok(Drawing::Unavailable(reason)),
            Program::Type1(program) => match program.outline(id, f) {
                Ok(s) => s,
                Err(Unsupported) => return Ok(Drawing::Unavailable("unsupported_program")),
                Err(e) => return Err(e),
            },
            Program::Sfnt(data) => match outline(data, id, f) {
                Ok(s) => s,
                Err(Unsupported) => return Ok(Drawing::Unavailable("unsupported_program")),
                Err(e) => return Err(e),
            },
            Program::Adapter(map) => match map.get(&id.to_string()).map(JsonRef::kind) {
                Some(JsonKind::String(s)) => {
                    f.reserve(s.len())?;
                    s.to_owned()
                }
                _ => return Ok(Drawing::Unavailable("unsupported_program")),
            },
        };
        let result = if outline == "[]" || !crate::raster::Shape::has_ink(outline.as_bytes(), f)? {
            Drawing::Unavailable("empty_outline")
        } else {
            Drawing::Outline(Sha256::digest(outline.as_bytes()), Rc::from(outline))
        };
        self.cache.insert(id, result.clone());
        Ok(result)
    }
}

fn u16_at(b: &[u8], i: usize) -> Result<u16> {
    Ok(u16::from_be_bytes(
        b.get(i..)
            .and_then(|s| s.first_chunk())
            .copied()
            .ok_or(Invalid)?,
    ))
}
fn u32_at(b: &[u8], i: usize) -> Result<usize> {
    Ok(u32::from_be_bytes(
        b.get(i..)
            .and_then(|s| s.first_chunk())
            .copied()
            .ok_or(Invalid)?,
    ) as usize)
}
fn table<'a>(data: &'a [u8], name: &[u8]) -> Result<&'a [u8]> {
    let n = usize::from(u16_at(data, 4)?);
    if n > 256 {
        return Err(Limit);
    }
    for row in data
        .get(12..12 + n * 16)
        .ok_or(Invalid)?
        .as_chunks::<16>()
        .0
    {
        if &row[..4] == name {
            let start = u32_at(row, 8)?;
            return data
                .get(start..)
                .and_then(|s| s.get(..u32_at(row, 12).ok()?))
                .ok_or(Invalid);
        }
    }
    Err(Invalid)
}

fn outline(data: &[u8], id: u16, f: &mut Fuel) -> Result<String> {
    use weavon_vector_raster::{Command::*, Font as Face, Point};
    let error = |e| match e {
        weavon_vector_raster::Error::Budget(_) => Limit,
        weavon_vector_raster::Error::Unsupported => Unsupported,
        _ => Invalid,
    };
    let face = Face::parse(data, f).map_err(error)?;
    let commands = face.outline(id, f).map_err(error)?;
    f.reserve(commands.len() * 64)?;
    let mut path = String::from("[");
    let point = |Point(x, y): Point| -> Result<String> {
        check(x.abs() <= 524288. && y.abs() <= 524288.)?;
        Ok(format!(
            "{},{}",
            (2. * x).round() as i32,
            (2. * y).round() as i32
        ))
    };
    for command in commands {
        match command {
            MoveTo(p) => {
                if path.len() > 1 {
                    path.push(',')
                }
                path.push_str(&format!("[[{}]", point(p)?));
            }
            LineTo(p) => path.push_str(&format!(",[{}]", point(p)?)),
            QuadTo(a, b) => path.push_str(&format!(",[{},{}]", point(a)?, point(b)?)),
            CubicTo(a, b, c) => {
                path.push_str(&format!(",[{},{},{}]", point(a)?, point(b)?, point(c)?))
            }
            Close => path.push(']'),
            Arc { .. } => return Err(Unsupported),
        }
    }
    path.push(']');
    Ok(path)
}

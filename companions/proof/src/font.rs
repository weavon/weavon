mod cff;
pub(crate) mod encoding;
use crate::{
    Drawing, Outlines,
    pdf::{Pdf, Tokens, num, string_bytes},
    wire::{Error::*, *},
};
use encoding::{Encoding, Known, Names};
use std::{borrow::Cow, collections::BTreeMap, rc::Rc};
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind, JsonRef},
};

fn code(v: &[u8]) -> Result<u16> {
    let raw = string_bytes(v)?;
    check((1..=2).contains(&raw.len()))?;
    Ok(raw.iter().fold(0, |a, b| a * 256 + u16::from(*b)))
}
/// Decode UTF-16BE. An unpaired surrogate is no text.
fn unicode(raw: &[u8]) -> Result<String> {
    check(raw.len().is_multiple_of(2) && raw.len() <= 512)?;
    let units = raw.as_chunks().0.iter().map(|&b| u16::from_be_bytes(b));
    Ok(String::from_utf16(&Vec::from_iter(units)).unwrap_or_default())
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
    width: usize,
    text: BTreeMap<u16, Rc<str>>,
    /// The character collection of a composite font, such as `Japan1`.
    collection: String,
    cache: BTreeMap<u16, Drawing>,
    glyph_ids: Option<BTreeMap<u16, u16>>,
    cid: Option<Cow<'a, [u8]>>,
    program: Program<'a>,
}

impl<'a> Font<'a> {
    pub fn load(
        pdf: &mut Pdf<'a>,
        root: &'a [u8],
        width: usize,
        adapters: Option<JsonRef<'a>>,
        f: &mut Fuel,
    ) -> Result<Self> {
        let encoding = Encoding::load(pdf, root, f)?;
        // Some writers put the name of a CID map here, which gives no text.
        let mapped = match pdf.link(root, b"/ToUnicode", f)? {
            Some(id) => cmap(&pdf.stream(id, f)?, width, f)?,
            None => BTreeMap::new(),
        };
        let mut font = Self {
            width,
            text: BTreeMap::new(),
            collection: String::new(),
            cache: BTreeMap::new(),
            cid: None,
            glyph_ids: None,
            program: Program::Unsupported("unsupported_program"),
        };
        let name = pdf.get(root, b"/BaseFont", f)?.unwrap_or_default();
        let named = if pdf.required(root, b"/Subtype", f)? == b"/Type3" {
            font.program = Program::Unsupported("type3_font");
            Names::new()
        } else {
            font.open(pdf, root, name, encoding, adapters, f)?
        };
        // A glyph name or the character collection gives the text of a code that the map
        // leaves out or leaves empty.
        let mut text = encoding::text(&named, name.windows(8).any(|v| v == b"Dingbats"));
        text.extend(mapped.into_iter().filter(|(_, text)| !text.is_empty()));
        font.text = text.into_iter().map(|(k, v)| (k, Rc::from(v))).collect();
        Ok(font)
    }

    /// Load the embedded program and return the glyph names of a simple font.
    fn open(
        &mut self,
        pdf: &mut Pdf<'a>,
        root: &'a [u8],
        name: &[u8],
        encoding: Encoding<'a>,
        adapters: Option<JsonRef<'a>>,
        f: &mut Fuel,
    ) -> Result<Names> {
        let dict = if self.width == 2 {
            let mut list = Tokens(pdf.required(root, b"/DescendantFonts", f)?);
            check(list.pop()? == b"[")?;
            let child = list.value(0)?;
            check(list.pop()? == b"]")?;
            pdf.resolve(child, f)?
        } else {
            root
        };
        if let Some(id) = pdf.link(dict, b"/CIDToGIDMap", f)? {
            self.cid = Some(pdf.stream(id, f)?);
        }
        if self.width == 2
            && let Some(info) = pdf.get(dict, b"/CIDSystemInfo", f)?
            && let Some(registry) = pdf.get(info, b"/Registry", f)?
            && let Some(ordering) = pdf.get(info, b"/Ordering", f)?
            && string_bytes(registry)? == b"Adobe"
        {
            self.collection = String::from_utf8(string_bytes(ordering)?).unwrap_or_default();
        }
        let desc = pdf.get(dict, b"/FontDescriptor", f)?;
        // A program without names leaves the base encoding to the dictionary, then
        // to the two standard symbol fonts. An embedded font states its own codes.
        let known = Known::of_font(name);
        let bare = self.width == 1 && (!encoding.is(b"/Builtin") || desc.is_none());
        let own = known.or(bare.then_some(Known::Standard));
        let mut named = if self.width == 1 {
            encoding.names(|| own.map(Known::names).unwrap_or_default())?
        } else {
            Names::new()
        };
        let Some(desc) = desc else {
            return Ok(named);
        };
        for tag in [b"/FontFile2".as_slice(), b"/FontFile3", b"/FontFile"] {
            let Some(id) = pdf.link(desc, tag, f)? else {
                continue;
            };
            let bytes = pdf.stream(id, f)?;
            f.step(bytes.len())?;
            let stream = pdf.dict(id, f)?;
            if tag == b"/FontFile" {
                let mut length = |key| pdf.get(stream, key, f)?.map(num).transpose();
                let lengths = (length(b"/Length1")?, length(b"/Length2")?);
                if let (Some(clear), Some(binary)) = lengths {
                    let (clear, rest) = bytes.split_at_checked(clear).ok_or(Invalid)?;
                    let binary = rest.get(..binary).ok_or(Invalid)?;
                    match crate::type1::Type1::load(clear, binary, encoding, f) {
                        Ok(p) => {
                            named = p.codes.clone();
                            self.program = Program::Type1(p);
                        }
                        Err(Unsupported) => {}
                        Err(e) => return Err(e),
                    }
                }
            } else if let Some(map) =
                adapters.and_then(|files| files.get(&Sha256::digest(&bytes).to_string()))
            {
                self.program = Program::Adapter(map);
            } else if tag == b"/FontFile2" || bytes.starts_with(b"OTTO") {
                if self.width == 1 {
                    match encoding::simple_ids(&bytes, encoding, f) {
                        Ok((ids, own)) => {
                            self.glyph_ids = Some(ids);
                            named.extend(own);
                        }
                        Err(Unsupported) => return Ok(named),
                        Err(e) => return Err(e),
                    }
                }
                self.program = Program::Sfnt(bytes);
            } else if matches!(
                pdf.get(stream, b"/Subtype", f)?,
                Some(b"/Type1C" | b"/CIDFontType0C")
            ) {
                match cff::adapt(&bytes, self.width == 2, encoding, f) {
                    Ok(face) => {
                        self.glyph_ids = Some(face.ids);
                        self.program = Program::Sfnt(Cow::Owned(face.sfnt));
                        named = face.names;
                    }
                    Err(Unsupported) => {}
                    Err(e) => return Err(e),
                }
            }
            break;
        }
        Ok(named)
    }

    pub fn text(&self, code: u16) -> Rc<str> {
        let own = self.text.get(&code).cloned();
        // The character map is an identity, so the code is the identifier.
        own.unwrap_or_else(|| {
            let collected = encoding::collected(&self.collection, code);
            collected.unwrap_or_default().into()
        })
    }

    fn glyph(&self, code: u16) -> Result<Option<u16>> {
        let id = match &self.cid {
            Some(table) => u16_at(table, usize::from(code) * 2)?,
            None => code,
        };
        Ok(match &self.glyph_ids {
            Some(ids) => ids.get(&id).copied(),
            None => Some(id),
        })
    }

    pub fn drawing(&mut self, code: u16, all: &mut Outlines, f: &mut Fuel) -> Result<Drawing> {
        let Some(id) = self.glyph(code)? else {
            return Ok(Drawing::Unavailable("broken_mapping"));
        };
        if let Some(&hit) = self.cache.get(&id) {
            return Ok(hit);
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
        let result = all.add(outline, f)?;
        self.cache.insert(id, result);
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
    // A damaged font hides its own glyphs only, not the rest of the document.
    let error = |e| match e {
        weavon_vector_raster::Error::Budget(_) => Limit,
        _ => Unsupported,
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

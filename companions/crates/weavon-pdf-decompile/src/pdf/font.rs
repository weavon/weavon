use super::encoding::{Base, push_name};
use super::*;
use crate::unicode::unusable;

pub(super) struct Font {
    pub name: String,
    widths: BTreeMap<u32, u32>,
    default_width: Option<u32>,
    codes: Codes,
    wide: bool,
}
/// The one source of characters for a font. A font without either is refused.
enum Codes {
    Map(BTreeMap<u32, String>),
    Encoding {
        base: Option<Base>,
        differences: BTreeMap<u32, String>,
    },
}
/// One painted character code. `end` closes its characters in the run text.
pub(super) struct Glyph {
    pub end: usize,
    pub width: u32,
    pub word_space: bool,
}

fn code(v: &Value) -> Result<u32> {
    match v.bytes()? {
        [a] => Ok(u32::from(*a)),
        [a, b] => Ok(u16::from_be_bytes([*a, *b]).into()),
        _ => Err(BAD),
    }
}
fn utf16(b: &[u8]) -> Result<String> {
    if !b.len().is_multiple_of(2) || b.is_empty() {
        return Err(BAD);
    }
    core::char::decode_utf16(
        b.as_chunks::<2>()
            .0
            .iter()
            .map(|x| u16::from_be_bytes([x[0], x[1]])),
    )
    .collect::<core::result::Result<String, _>>()
    .map_err(|_| BAD)
}
fn cmap(bytes: &[u8], f: &mut Fuel) -> Result<BTreeMap<u32, String>> {
    let mut lexer = Lexer(bytes);
    let mut map = BTreeMap::new();
    let mut count = 0;
    loop {
        lexer.skip(f)?;
        if lexer.0.is_empty() {
            break;
        }
        match lexer.read(false, f)? {
            Value::Num(n) => count = n as u32,
            Value::Word(op) if op == "beginbfchar" || op == "beginbfrange" => {
                for _ in 0..count {
                    let lo = code(&lexer.read(false, f)?)?;
                    let hi = if op == "beginbfchar" {
                        lo
                    } else {
                        code(&lexer.read(false, f)?)?
                    };
                    if hi < lo {
                        return Err(BAD);
                    }
                    let to = lexer.read(false, f)?;
                    for k in lo..=hi {
                        charge(f, 1, 160, 8)?;
                        let text = match &to {
                            Value::Array(a) => {
                                utf16(a.get((k - lo) as usize).ok_or(BAD)?.bytes()?)?
                            }
                            Value::Bytes(b) if k == lo => utf16(b)?,
                            Value::Bytes(b) if b.len() == 2 => utf16(
                                &u16::from_be_bytes([b[0], b[1]])
                                    .checked_add((k - lo) as u16)
                                    .ok_or(BAD)?
                                    .to_be_bytes(),
                            )?,
                            _ => return Err(Error::Unsupported("ToUnicode range")),
                        };
                        map.insert(k, text);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(map)
}

fn differences(list: &Value, f: &mut Fuel) -> Result<BTreeMap<u32, String>> {
    let mut map = BTreeMap::new();
    let mut next = 0u32;
    for entry in list.array()? {
        if let Value::Num(_) = entry {
            next = entry.int()?;
            continue;
        }
        charge(f, 1, 160, 64)?;
        let mut text = String::new();
        push_name(entry.name()?, &mut text);
        map.insert(next, text);
        next = next.checked_add(1).ok_or(BAD)?;
    }
    Ok(map)
}
fn text_face(name: &str) -> bool {
    ["Helvetica", "Times", "Courier", "Arial"]
        .iter()
        .any(|face| name.starts_with(face))
}

impl Codes {
    /// Find the characters behind the codes of a font. A Type 1 encoding selects
    /// glyphs by name, also in a symbolic font. A symbolic TrueType font ignores
    /// it.
    fn read(objects: &Objects<'_>, font: &Value, name: &str, f: &mut Fuel) -> Result<Self> {
        if let Some(id) = font.get("ToUnicode") {
            let map = cmap(&objects.stream(id, f)?, f)?;
            if !map.is_empty() {
                return Ok(Self::Map(map));
            }
        }
        let missing = Error::Unsupported("missing character map");
        if font.is("Subtype", "Type0") || font.is("Subtype", "Type3") {
            return Err(missing);
        }
        let descriptor = objects.get(font, "FontDescriptor")?;
        let flags = descriptor
            .and_then(|d| d.get("Flags"))
            .map_or(Ok(0), Value::int)?;
        let embedded = name.contains('+')
            || descriptor.is_some_and(|d| {
                ["FontFile", "FontFile2", "FontFile3"]
                    .iter()
                    .any(|key| d.get(key).is_some())
            });
        let encoding = objects.get(font, "Encoding")?;
        let (base, listed) = match encoding {
            Some(Value::Name(base)) => (Some(base.as_str()), None),
            Some(value) => (
                value.get("BaseEncoding").map(Value::name).transpose()?,
                objects.get(value, "Differences")?,
            ),
            None => (None, None),
        };
        let symbolic = flags & 4 != 0 && (base.is_none() || font.is("Subtype", "TrueType"));
        let base = match base {
            _ if symbolic
                || ["Symbol", "Dingbats", "Wingdings", "Webdings"]
                    .iter()
                    .any(|face| {
                        name.as_bytes()
                            .windows(face.len())
                            .any(|part| part.eq_ignore_ascii_case(face.as_bytes()))
                    }) =>
            {
                None
            }
            Some("WinAnsiEncoding") => Some(Base::WinAnsi),
            Some("MacRomanEncoding") => Some(Base::MacRoman),
            Some("StandardEncoding") => Some(Base::Standard),
            None if !embedded && (text_face(name) || flags & 32 != 0) => Some(Base::Standard),
            _ => None,
        };
        let differences = listed.map_or(Ok(BTreeMap::new()), |list| differences(list, f))?;
        if base.is_none() && differences.is_empty() {
            return Err(missing);
        }
        Ok(Self::Encoding { base, differences })
    }
    fn push(&self, code: u32, out: &mut String) -> bool {
        let start = out.len();
        match self {
            Self::Map(map) => out.push_str(map.get(&code).map_or("", String::as_str)),
            Self::Encoding { base, differences } => {
                if let Some(text) = differences.get(&code) {
                    out.push_str(text)
                } else if let Some(base) = base {
                    base.push(code, out);
                }
            }
        }
        out.len() > start && !out[start..].contains(unusable)
    }
}

impl Font {
    pub fn read(objects: &Objects<'_>, resources: &Value, key: &str, f: &mut Fuel) -> Result<Self> {
        let font = objects
            .get(objects.get(resources, "Font")?.ok_or(BAD)?, key)?
            .ok_or(BAD)?;
        let wide = font.is("Subtype", "Type0");
        if wide && !font.is("Encoding", "Identity-H") {
            return Err(Error::Unsupported("composite font encoding"));
        }
        let base_font = font
            .get("BaseFont")
            .map(Value::name)
            .transpose()?
            .unwrap_or(key);
        let codes = Codes::read(objects, font, base_font, f)?;
        let name = base_font
            .split_once('+')
            .map_or(base_font, |(_, suffix)| suffix)
            .into();
        let mut widths = BTreeMap::new();
        let mut default_width = None;
        if let Some(w) = objects.get(font, "Widths")? {
            let scale = match objects.get(font, "FontMatrix")? {
                Some(m) if font.is("Subtype", "Type3") => Matrix::read(m.array()?)?.a * 1000.0,
                _ => 1.0,
            };
            let start = font.get("FirstChar").ok_or(BAD)?.int()?;
            for (i, n) in w.array()?.iter().enumerate() {
                charge(f, 1, 96, 5)?;
                widths.insert(
                    start.checked_add(i as u32).ok_or(BAD)?,
                    (n.num()? * scale) as u32,
                );
            }
        }
        if wide {
            let desc = objects
                .get(font, "DescendantFonts")?
                .ok_or(BAD)?
                .array()?
                .first()
                .ok_or(BAD)?;
            default_width = Some(
                objects
                    .get(desc, "DW")?
                    .map(Value::int)
                    .transpose()?
                    .unwrap_or(1000),
            );
            if let Some(w) = objects.get(desc, "W")? {
                let mut entries = w.array()?.iter();
                while let Some(start) = entries.next() {
                    let start = start.int()?;
                    let next = entries.next().ok_or(BAD)?;
                    match next {
                        Value::Array(a) => {
                            for (i, n) in a.iter().enumerate() {
                                charge(f, 1, 96, 6)?;
                                widths.insert(
                                    start.checked_add(i as u32).ok_or(BAD)?,
                                    n.num()? as u32,
                                );
                            }
                        }
                        n => {
                            let value = entries.next().ok_or(BAD)?.num()? as u32;
                            for i in start..=n.int()? {
                                charge(f, 1, 96, 6)?;
                                widths.insert(i, value);
                            }
                        }
                    }
                }
            }
        }
        Ok(Self {
            name,
            widths,
            codes,
            wide,
            default_width,
        })
    }

    /// Decode a string and keep the extent of each character code.
    pub fn decode(&self, raw: &[u8], f: &mut Fuel) -> Result<(String, Vec<Glyph>)> {
        let mut text = String::new();
        let mut glyphs = Vec::new();
        charge(f, raw.len(), 48, 25)?;
        for pair in raw.chunks(if self.wide { 2 } else { 1 }) {
            let code = if self.wide {
                u32::from(u16::from_be_bytes(pair.try_into().map_err(|_| BAD)?))
            } else {
                u32::from(pair[0])
            };
            let old = text.len();
            if !self.codes.push(code, &mut text) {
                return Err(Error::Unsupported("unmapped glyph"));
            }
            let glyph = &text[old..];
            charge(f, glyph.len(), 16, 5)?;
            let width = self
                .widths
                .get(&code)
                .copied()
                .or(self.default_width)
                .unwrap_or_else(|| standard_width(&self.name, glyph));
            if width > 100_000 {
                return Err(BAD);
            }
            glyphs.push(Glyph {
                end: text.len(),
                width,
                word_space: !self.wide && code == 32,
            });
        }
        Ok((text, glyphs))
    }
}
fn standard_width(font: &str, s: &str) -> u32 {
    if font.contains("Courier") || font.contains("Mono") {
        return 600;
    }
    if font.starts_with("Times") {
        return match s {
            " " | "." | "," => 250,
            "i" | "l" | "t" => 278,
            "m" => 778,
            "w" => 722,
            _ => 500,
        };
    }
    match s {
        " " | "." | "," | ":" | ";" | "!" | "t" | "f" => 278,
        "i" | "j" | "l" => 222,
        "r" | "-" | "(" | ")" => 333,
        "m" => 833,
        "w" => 722,
        "M" => 833,
        "W" => 944,
        "I" => 278,
        "s" | "v" | "x" | "y" | "z" | "c" | "k" => 500,
        "G" | "O" | "Q" | "D" | "H" | "N" | "R" | "U" => 722,
        a if a.starts_with(|c: char| c.is_ascii_uppercase()) => 667,
        _ => 556,
    }
}

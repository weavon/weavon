use super::*;

/// One line for each built-in encoding, then the standard names of CFF and TrueType.
static NAMES: &str = include_str!("names.txt");
static GLYPHS: &str = include_str!("glyphs.tsv");
static CIDS: &str = include_str!("cids.tsv");
static DINGBATS: &str = include_str!("dingbats.tsv");

/// The glyph name of each code, with its slash.
pub(crate) type Names = BTreeMap<u16, Vec<u8>>;

/// The line of an encoding in `names.txt`.
#[derive(Clone, Copy)]
pub(crate) enum Known {
    Standard,
    MacRoman,
    WinAnsi,
    Symbol,
    ZapfDingbats,
}

impl Known {
    pub fn names(self) -> Names {
        line(self as usize)
            .zip(0..)
            .filter(|(name, _)| *name != "-")
            .map(|(name, code)| (code, format!("/{name}").into_bytes()))
            .collect()
    }
    /// The two standard fonts whose built-in encoding is not the standard one.
    pub fn of_font(name: &[u8]) -> Option<Self> {
        match name.rsplit(|&b| matches!(b, b'/' | b'+')).next()? {
            b"Symbol" => Some(Self::Symbol),
            b"ZapfDingbats" => Some(Self::ZapfDingbats),
            _ => None,
        }
    }
}

fn line(at: usize) -> impl Iterator<Item = &'static str> {
    NAMES.lines().skip(at).take(1).flat_map(|s| s.split(' '))
}

/// The `/Encoding` of a font, where `/Builtin` stands for a missing entry.
#[derive(Clone, Copy)]
pub(crate) struct Encoding<'a> {
    /// `None` stands for a dictionary without `/BaseEncoding`.
    base: Option<&'a [u8]>,
    differences: Option<&'a [u8]>,
}

impl<'a> Encoding<'a> {
    pub fn load(pdf: &mut Pdf<'a>, font: &'a [u8], f: &mut Fuel) -> Result<Self> {
        let value = pdf.get(font, b"/Encoding", f)?.unwrap_or(b"/Builtin");
        let (base, differences) = if value.starts_with(b"<<") {
            let base = pdf.get(value, b"/BaseEncoding", f)?;
            (base, pdf.get(value, b"/Differences", f)?)
        } else {
            (Some(value), None)
        };
        Ok(Self { base, differences })
    }

    pub fn is(self, name: &[u8]) -> bool {
        self.differences.is_none() && self.base == Some(name)
    }

    /// The name of each code. `own` answers when the font states no base.
    pub fn names(self, own: impl FnOnce() -> Names) -> Result<Names> {
        let mut map = match self.base {
            None | Some(b"/Builtin") => own(),
            Some(b"/StandardEncoding") => Known::Standard.names(),
            Some(b"/MacRomanEncoding") => Known::MacRoman.names(),
            Some(b"/WinAnsiEncoding") => Known::WinAnsi.names(),
            Some(_) => Names::new(),
        };
        if let Some(d) = self.differences {
            let mut t = Tokens(d);
            check(t.pop()? == b"[")?;
            let mut next = 256;
            loop {
                let v = t.pop()?;
                if v == b"]" {
                    break;
                }
                if v.starts_with(b"/") {
                    check(next < 256 && v.len() <= 128)?;
                    map.insert(next as u16, crate::pdf::name(v)?.into_owned());
                    next += 1;
                } else {
                    next = crate::pdf::num(v)?;
                }
            }
        }
        Ok(map)
    }
}

/// The text of each code whose glyph name has one.
pub(super) fn text(names: &Names, dingbats: bool) -> BTreeMap<u16, String> {
    names
        .iter()
        .filter_map(|(&code, name)| {
            let name = std::str::from_utf8(name.strip_prefix(b"/")?).ok()?;
            Some((code, unicode(name, dingbats)?))
        })
        .collect()
}

/// The Adobe Glyph List algorithm. A name with an unknown part has no text.
fn unicode(name: &str, dingbats: bool) -> Option<String> {
    let stem = name.split('.').next()?;
    stem.split('_')
        .map(|part| component(part, dingbats))
        .collect()
}

fn component(name: &str, dingbats: bool) -> Option<String> {
    let special = dingbats.then(|| crate::row(DINGBATS, name)).flatten();
    if let Some(text) = special.or_else(|| crate::row(GLYPHS, name)) {
        return Some(text.to_owned());
    }
    let hex = |digits: &str| {
        let valid = digits.bytes().all(|b| b.is_ascii_hexdigit());
        let code = valid.then(|| u32::from_str_radix(digits, 16).ok())??;
        char::from_u32(code)
    };
    if let Some(digits) = name.strip_prefix("uni")
        && !digits.is_empty()
        && digits.len().is_multiple_of(4)
        && digits.is_ascii()
    {
        return (0..digits.len())
            .step_by(4)
            .map(|i| hex(&digits[i..i + 4]))
            .collect();
    }
    let digits = name.strip_prefix('u')?;
    ((4..=6).contains(&digits.len()) && !digits.bytes().any(|b| b.is_ascii_lowercase()))
        .then(|| hex(digits).map(String::from))?
}

/// The text of an identifier in a character collection of Adobe.
pub(super) fn collected(collection: &str, cid: u16) -> Option<&'static str> {
    let texts = crate::row(CIDS, &format!("{collection}-{:03x}", cid / 64))?;
    let place = usize::from(cid % 64);
    let text = if texts.contains('\t') {
        texts.split('\t').nth(place)?
    } else {
        let (start, c) = texts.char_indices().nth(place)?;
        &texts[start..start + c.len_utf8()]
    };
    (text != "\u{fffd}").then_some(text)
}

/// The name that a TrueType program gives to a glyph.
struct GlyphNames<'a> {
    table: &'a [u8],
    custom: Vec<&'a [u8]>,
}

impl<'a> GlyphNames<'a> {
    fn load(data: &'a [u8], f: &mut Fuel) -> Result<Self> {
        let table = table(data, b"post").unwrap_or_default();
        f.reserve(table.len())?;
        let mut custom = Vec::new();
        if table.starts_with(&[0, 2, 0, 0]) {
            let count = usize::from(u16_at(table, 32)?);
            let mut rest = table.get(34 + 2 * count..).unwrap_or_default();
            while let Some((&n, tail)) = rest.split_first()
                && let Some((name, tail)) = tail.split_at_checked(n.into())
            {
                custom.push(name);
                rest = tail;
            }
        }
        Ok(Self { table, custom })
    }

    fn get(&self, glyph: u16) -> Option<&'a [u8]> {
        let at = match self.table.first_chunk()? {
            [0, 1, 0, 0] => glyph,
            [0, 2, 0, 0] => u16_at(self.table, 34 + 2 * usize::from(glyph)).ok()?,
            _ => return None,
        };
        let mut standard = line(Known::ZapfDingbats as usize + 2);
        match standard.nth(at.into()) {
            Some(name) => Some(name.as_bytes()),
            None => self.custom.get(usize::from(at) - 258).copied(),
        }
    }
}

/// The CFF string of an identifier, where `custom` continues the standard ones.
pub(super) fn string<'a>(sid: u16, custom: &[&'a [u8]]) -> Option<&'a [u8]> {
    let sid = usize::from(sid);
    match line(Known::ZapfDingbats as usize + 1).nth(sid) {
        Some(name) => Some(name.as_bytes()),
        None => custom.get(sid - STRINGS).copied(),
    }
}

const STRINGS: usize = 391;

/// The first glyph whose name matches. The standard strings come first.
pub(super) fn glyph(name: &[u8], custom: &[&[u8]], glyphs: &BTreeMap<u16, u16>) -> Option<u16> {
    let name = name.get(1..)?;
    let standard = line(Known::ZapfDingbats as usize + 1).map(|s| s.as_bytes() == name);
    let all = standard.chain(custom.iter().map(|s| *s == name));
    let mut found = all.zip(0..).filter(|(same, _)| *same);
    found.find_map(|(_, sid)| glyphs.get(&sid).copied())
}

/// The glyph of each code, and the names that a font without `/Encoding` gives to them.
pub(super) fn simple_ids(
    data: &[u8],
    enc: Encoding<'_>,
    f: &mut Fuel,
) -> Result<(BTreeMap<u16, u16>, Names)> {
    let guess = enc.names(|| Known::Standard.names())?;
    let unicode = text(&guess, false);
    let own = GlyphNames::load(data, f)?;
    let table = table(data, b"cmap").map_err(|_| Unsupported)?;
    let mut maps = Vec::new();
    let count = usize::from(u16_at(table, 2)?);
    if count > 128 {
        return Err(Limit);
    }
    for i in 0..count {
        let off = 4 + i * 8;
        let platform = u16_at(table, off)?;
        let encoding = u16_at(table, off + 2)?;
        let start = u32_at(table, off + 4)?;
        let sub = table.get(start..).ok_or(Invalid)?;
        let format = u16_at(sub, 0)?;
        if matches!(format, 0 | 4 | 6 | 12) {
            let rank = match (platform, encoding) {
                (3, 0) if enc.is(b"/Builtin") => 0,
                (3, 10) | (0, _) => 1,
                (3, 1) => 2,
                (1, 0) => 3,
                _ => continue,
            };
            maps.push((rank, sub));
        }
    }
    maps.sort_by_key(|x| x.0);
    let (mut ids, mut names) = (BTreeMap::new(), Names::new());
    for code in 0..=255u16 {
        for &(rank, sub) in &maps {
            let direct = rank == 0 || rank == 3 && enc.is(b"/Builtin");
            let id = if rank == 0 {
                let mut gid = 0;
                for base in [0, 0xf000, 0xf100, 0xf200] {
                    gid = lookup(sub, base + code, f)?;
                    if gid != 0 {
                        break;
                    }
                }
                gid
            } else if rank == 3 && (enc.is(b"/MacRomanEncoding") || enc.is(b"/Builtin")) {
                lookup(sub, code, f)?
            } else if let Some(c) = unicode.get(&code).and_then(|s| s.chars().next()) {
                if rank == 3 && !c.is_ascii() {
                    continue;
                }
                u16::try_from(c as u32).map_or(Ok(0), |c| lookup(sub, c, f))?
            } else {
                continue;
            };
            if id != 0 {
                ids.insert(code, id);
                let name = if direct {
                    own.get(id).map(|name| [b"/", name].concat())
                } else {
                    guess.get(&code).cloned()
                };
                if let Some(name) = name.filter(|_| enc.is(b"/Builtin")) {
                    names.insert(code, name);
                }
                break;
            }
        }
    }
    Ok((ids, names))
}

fn lookup(t: &[u8], code: u16, f: &mut Fuel) -> Result<u16> {
    f.step(32)?;
    match u16_at(t, 0)? {
        0 => Ok(t.get(6 + usize::from(code)).copied().map_or(0, u16::from)),
        6 => {
            let start = u16_at(t, 6)?;
            let n = u16_at(t, 8)?;
            if code >= start && code - start < n {
                u16_at(t, 10 + 2 * usize::from(code - start))
            } else {
                Ok(0)
            }
        }
        4 => {
            let count = usize::from(u16_at(t, 6)?) / 2;
            let mut lo = 0;
            let mut hi = count;
            while lo < hi {
                let mid = (lo + hi) / 2;
                if u16_at(t, 14 + 2 * mid)? < code {
                    lo = mid + 1
                } else {
                    hi = mid
                }
            }
            if lo == count {
                return Ok(0);
            }
            let start = 16 + count * 2 + 2 * lo;
            let low = u16_at(t, start)?;
            if code < low {
                return Ok(0);
            }
            let delta = u16_at(t, start + count * 2)?;
            let offset = start + count * 4;
            let range = usize::from(u16_at(t, offset)?);
            if range == 0 {
                return Ok(code.wrapping_add(delta));
            }
            let id = u16_at(t, offset + range + 2 * usize::from(code - low))?;
            Ok(if id == 0 { 0 } else { id.wrapping_add(delta) })
        }
        12 => {
            let mut lo = 0;
            let mut hi = u32_at(t, 12)?;
            check(hi <= t.len() / 12)?;
            let code = usize::from(code);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let pos = 16 + 12 * mid;
                let start = u32_at(t, pos)?;
                if code < start {
                    hi = mid
                } else if code > u32_at(t, pos + 4)? {
                    lo = mid + 1
                } else {
                    return (u32_at(t, pos + 8)? + code - start)
                        .try_into()
                        .map_err(|_| Invalid);
                }
            }
            Ok(0)
        }
        _ => Err(Unsupported),
    }
}

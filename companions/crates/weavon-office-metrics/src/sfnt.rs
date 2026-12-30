//! Reads the tables of a TrueType or OpenType file that set the size of a line
//! of text: `head`, `hhea`, `OS/2`, `maxp`, `hmtx` and `name`.

use std::fmt;
use std::num::NonZeroU16;

const TRUETYPE: u32 = 0x0001_0000;
const APPLE_TRUETYPE: u32 = u32::from_be_bytes(*b"true");
const CFF: u32 = u32::from_be_bytes(*b"OTTO");
const COLLECTION: u32 = u32::from_be_bytes(*b"ttcf");

const USE_TYPO_METRICS: u16 = 1 << 7;
/// The length of `OS/2` version 0. The older 68-byte table of Apple has no
/// line metrics.
const OS2_MIN_LEN: usize = 78;

const FAMILY: u16 = 1;
const SUBFAMILY: u16 = 2;

/// The reason that [`FontMetrics::parse`] rejects a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SfntError {
    /// The data does not start as a TrueType, OpenType or collection file.
    NotAFont,
    /// The collection has no face with this index, or the file is one font and
    /// the index is not 0.
    NoFace(u32),
    /// The font has no table with this tag.
    MissingTable(&'static str),
    /// The table is outside the file, is too short, or has a value that the
    /// OpenType specification does not permit.
    BadTable(&'static str),
}

impl fmt::Display for SfntError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAFont => f.write_str("the data is not a TrueType or OpenType font"),
            Self::NoFace(index) => write!(f, "the file has no font face {index}"),
            Self::MissingTable(tag) => write!(f, "the font has no `{tag}` table"),
            Self::BadTable(tag) => write!(f, "the `{tag}` table of the font is not valid"),
        }
    }
}

impl std::error::Error for SfntError {}

#[derive(Debug, Clone, Copy)]
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn array<const N: usize>(self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..)?.first_chunk().copied()
    }

    fn u16(self, at: usize) -> Option<u16> {
        self.array(at).map(u16::from_be_bytes)
    }

    fn i16(self, at: usize) -> Option<i16> {
        self.array(at).map(i16::from_be_bytes)
    }

    fn u32(self, at: usize) -> Option<u32> {
        self.array(at).map(u32::from_be_bytes)
    }

    fn offset(self, at: usize) -> Option<usize> {
        usize::try_from(self.u32(at)?).ok()
    }

    fn slice(self, at: usize, len: usize) -> Option<Self> {
        self.0.get(at..at.checked_add(len)?).map(Self)
    }
}

/// The line metrics of the `hhea` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hhea {
    /// `ascender`.
    pub ascender: i16,
    /// `descender`, which is negative below the baseline.
    pub descender: i16,
    /// `lineGap`.
    pub line_gap: i16,
    /// `numberOfHMetrics`, the number of advance widths in `hmtx`.
    /// Every face must have at least one width.
    ///
    /// ```compile_fail,E0308
    /// fn clear_widths(font: &mut weavon_office_metrics::FontMetrics<'_>) {
    ///     font.hhea.number_of_h_metrics = 0;
    /// }
    /// ```
    pub number_of_h_metrics: NonZeroU16,
}

/// The weight and the line metrics of the `OS/2` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Os2 {
    /// `version`.
    pub version: u16,
    /// `usWeightClass`, for example 400 for Regular and 700 for Bold.
    pub weight_class: u16,
    /// `fsSelection`.
    pub selection: u16,
    /// `sTypoAscender`.
    pub typo_ascender: i16,
    /// `sTypoDescender`, which is negative below the baseline.
    pub typo_descender: i16,
    /// `sTypoLineGap`.
    pub typo_line_gap: i16,
    /// `usWinAscent`.
    pub win_ascent: u16,
    /// `usWinDescent`, which is positive below the baseline.
    pub win_descent: u16,
}

impl Os2 {
    fn read(table: Bytes<'_>) -> Option<Self> {
        Some(Self {
            version: table.u16(0)?,
            weight_class: table.u16(4)?,
            selection: table.u16(62)?,
            typo_ascender: table.i16(68)?,
            typo_descender: table.i16(70)?,
            typo_line_gap: table.i16(72)?,
            win_ascent: table.u16(74)?,
            win_descent: table.u16(76)?,
        })
    }

    /// Returns `true` when the font asks for its `sTypo` values in place of its
    /// `usWin` values. The OpenType specification tells applications to ignore
    /// `fsSelection` bit 7 before version 4 of the table. Cambria Math sets the
    /// bit in a version 3 table.
    pub fn uses_typo_metrics(&self) -> bool {
        self.version >= 4 && self.selection & USE_TYPO_METRICS != 0
    }
}

/// The metrics of one font face. It borrows the advance widths and the names
/// from the file.
#[derive(Debug, Clone, Copy)]
pub struct FontMetrics<'a> {
    /// `unitsPerEm` of the `head` table, from 16 to 16384.
    pub units_per_em: NonZeroU16,
    /// The `hhea` table.
    pub hhea: Hhea,
    /// The `OS/2` table. `None` when the font has none, or has the 68-byte
    /// Apple table without line metrics.
    pub os2: Option<Os2>,
    /// `numGlyphs` of the `maxp` table.
    pub num_glyphs: u16,
    cmap: Option<Bytes<'a>>,
    math: Option<Bytes<'a>>,
    hmtx: Bytes<'a>,
    name: Option<Bytes<'a>>,
}

impl<'a> FontMetrics<'a> {
    /// Reads the face `index` of `data`. The index is 0 for a file with one
    /// font.
    ///
    /// # Errors
    ///
    /// Returns [`SfntError`] when the file is not a font, has no face `index`,
    /// or does not have valid `head`, `hhea`, `maxp` and `hmtx` tables.
    pub fn parse(data: &'a [u8], index: u32) -> Result<Self, SfntError> {
        let file = Bytes(data);
        let face = Face::find(file, index)?;

        let units_per_em = face
            .required("head")?
            .u16(18)
            .filter(|units| (16..=16384).contains(units))
            .and_then(NonZeroU16::new)
            .ok_or(SfntError::BadTable("head"))?;
        let num_glyphs = face
            .required("maxp")?
            .u16(4)
            .filter(|count| *count > 0)
            .ok_or(SfntError::BadTable("maxp"))?;
        let hhea = read_hhea(face.required("hhea")?)
            .filter(|hhea| hhea.number_of_h_metrics.get() <= num_glyphs)
            .ok_or(SfntError::BadTable("hhea"))?;
        let hmtx = face
            .required("hmtx")?
            .slice(0, usize::from(hhea.number_of_h_metrics.get()) * 4)
            .ok_or(SfntError::BadTable("hmtx"))?;
        let os2 = face
            .table("OS/2")?
            .filter(|table| table.0.len() >= OS2_MIN_LEN)
            .and_then(Os2::read);

        Ok(Self {
            units_per_em,
            hhea,
            os2,
            num_glyphs,
            cmap: face.table("cmap").ok().flatten(),
            math: face.table("MATH").ok().flatten(),
            hmtx,
            name: face.table("name")?,
        })
    }

    /// The advance width of `glyph` in font units. `None` when the font has no
    /// such glyph.
    pub fn advance_width(&self, glyph: u16) -> Option<u16> {
        let last = self.hhea.number_of_h_metrics.get().checked_sub(1)?;
        (glyph < self.num_glyphs)
            .then(|| self.hmtx.u16(usize::from(glyph.min(last)) * 4))
            .flatten()
    }

    /// The family name (name ID 1), in US English when the font has it.
    pub fn family(&self) -> Option<String> {
        self.name(FAMILY)
    }

    /// The name of the style in the family (name ID 2), for example
    /// `Bold Italic`.
    pub fn subfamily(&self) -> Option<String> {
        self.name(SUBFAMILY)
    }

    fn name(&self, id: u16) -> Option<String> {
        let table = self.name?;
        let count = usize::from(table.u16(2)?);
        let strings = table.0.get(usize::from(table.u16(4)?)..).map(Bytes)?;
        let mut best = None;
        for record in (0..count).map_while(|index| NameRecord::read(table, 6 + index * 12)) {
            if record.id != id {
                continue;
            }
            let Some(rank) = record.rank() else { continue };
            if best.as_ref().is_some_and(|(prior, _)| *prior <= rank) {
                continue;
            }
            if let Some(text) = record.text(strings) {
                if rank == 0 {
                    return Some(text);
                }
                best = Some((rank, text));
            }
        }
        best.map(|(_, text)| text)
    }
}

fn read_hhea(table: Bytes<'_>) -> Option<Hhea> {
    Some(Hhea {
        ascender: table.i16(4)?,
        descender: table.i16(6)?,
        line_gap: table.i16(8)?,
        number_of_h_metrics: NonZeroU16::new(table.u16(34)?)?,
    })
}

struct Face<'a> {
    file: Bytes<'a>,
    directory: Bytes<'a>,
}

impl<'a> Face<'a> {
    fn find(file: Bytes<'a>, index: u32) -> Result<Self, SfntError> {
        let no_face = SfntError::NoFace(index);
        let start = if file.u32(0) == Some(COLLECTION) {
            let offsets = file
                .offset(8)
                .and_then(|count| file.slice(12, count.checked_mul(4)?))
                .ok_or(SfntError::NotAFont)?;
            usize::try_from(index)
                .ok()
                .and_then(|place| offsets.offset(place.checked_mul(4)?))
                .ok_or(no_face)?
        } else {
            0
        };
        let head = file.0.get(start..).map(Bytes).ok_or(SfntError::NotAFont)?;
        if !matches!(head.u32(0), Some(TRUETYPE | APPLE_TRUETYPE | CFF)) {
            return Err(SfntError::NotAFont);
        }
        if start == 0 && index != 0 {
            return Err(no_face);
        }
        let directory = head
            .u16(4)
            .and_then(|count| head.slice(12, usize::from(count) * 16))
            .ok_or(SfntError::NotAFont)?;
        Ok(Self { file, directory })
    }

    fn table(&self, tag: &'static str) -> Result<Option<Bytes<'a>>, SfntError> {
        let (records, _) = self.directory.0.as_chunks::<16>();
        let Some(record) = records.iter().find(|r| r.starts_with(tag.as_bytes())) else {
            return Ok(None);
        };
        let record = Bytes(record);
        record
            .offset(8)
            .zip(record.offset(12))
            .and_then(|(at, len)| self.file.slice(at, len))
            .map(Some)
            .ok_or(SfntError::BadTable(tag))
    }

    fn required(&self, tag: &'static str) -> Result<Bytes<'a>, SfntError> {
        self.table(tag)?.ok_or(SfntError::MissingTable(tag))
    }
}

struct NameRecord {
    platform: u16,
    encoding: u16,
    language: u16,
    id: u16,
    len: usize,
    at: usize,
}

impl NameRecord {
    fn read(table: Bytes<'_>, at: usize) -> Option<Self> {
        Some(Self {
            platform: table.u16(at)?,
            encoding: table.u16(at + 2)?,
            language: table.u16(at + 4)?,
            id: table.u16(at + 6)?,
            len: usize::from(table.u16(at + 8)?),
            at: usize::from(table.u16(at + 10)?),
        })
    }

    /// The order of preference, or `None` for an encoding that
    /// [`NameRecord::text`] does not read.
    fn rank(&self) -> Option<u8> {
        match (self.platform, self.encoding, self.language) {
            (3, 0 | 1 | 10, 0x0409) => Some(0),
            (0, ..) => Some(1),
            (3, 0 | 1 | 10, _) => Some(2),
            (1, 0, 0) => Some(3),
            _ => None,
        }
    }

    fn text(&self, strings: Bytes<'_>) -> Option<String> {
        let raw = strings.slice(self.at, self.len)?.0;
        if self.platform == 1 {
            // Mac Roman agrees with UTF-8 only in ASCII.
            return raw
                .is_ascii()
                .then(|| raw.iter().copied().map(char::from).collect());
        }
        let (units, tail) = raw.as_chunks::<2>();
        if !tail.is_empty() {
            return None;
        }
        char::decode_utf16(units.iter().copied().map(u16::from_be_bytes))
            .collect::<Result<String, _>>()
            .ok()
    }
}

/// Borrowed faces indexed by the actual family, weight and slant.
#[derive(Default, Debug)]
pub struct Faces<'a>(std::collections::BTreeMap<String, [Option<FontMetrics<'a>>; 4]>);
impl<'a> Faces<'a> {
    /// Install one face under its document family name.
    pub fn insert(&mut self, family: &str, bold: bool, italic: bool, face: FontMetrics<'a>) {
        let slots = self.0.entry(family.to_ascii_lowercase()).or_default();
        slots[usize::from(bold) * 2 + usize::from(italic)] = Some(face);
    }
    /// Return the requested face without silently substituting regular metrics.
    pub fn get(&self, family: &str, bold: bool, italic: bool) -> Option<&FontMetrics<'a>> {
        self.0.get(&family.to_ascii_lowercase())?[usize::from(bold) * 2 + usize::from(italic)]
            .as_ref()
    }
}
impl<'a> FontMetrics<'a> {
    /// OpenType MATH table for this face.
    pub fn math_table(&self) -> Option<&'a [u8]> {
        self.math.map(|b| b.0)
    }

    /// Look up a Unicode scalar or a Windows symbol character.
    pub fn glyph_index(&self, ch: char) -> Option<u16> {
        let cmap = self.cmap?;
        let records = cmap.slice(4, usize::from(cmap.u16(2)?) * 8)?;
        let cp = u32::from(ch);
        for wanted in [12, 4, 13, 0] {
            for record in records.0.as_chunks::<8>().0.iter().map(|r| Bytes(r)) {
                let platform = (record.u16(0)?, record.u16(2)?);
                if !matches!(platform, (0, _) | (3, 0 | 1 | 10)) {
                    continue;
                }
                let Some(raw) = cmap.0.get(record.offset(4)?..).map(Bytes) else {
                    continue;
                };
                if raw.u16(0) != Some(wanted) {
                    continue;
                }
                let code = if platform == (3, 0) && cp <= 255 {
                    cp + 0xf000
                } else {
                    cp
                };
                if let Some(id) = lookup(raw, wanted, code)
                    .or_else(|| (code != cp).then(|| lookup(raw, wanted, cp)).flatten())
                    .filter(|&i| i > 0 && i < self.num_glyphs)
                {
                    return Some(id);
                }
            }
        }
        None
    }
}
fn lookup(raw: Bytes<'_>, format: u16, code: u32) -> Option<u16> {
    if matches!(format, 12 | 13) {
        let table = raw.slice(0, raw.offset(4)?)?;
        let groups = table
            .slice(16, table.offset(12)?.checked_mul(12)?)?
            .0
            .as_chunks::<12>()
            .0;
        let at = groups.partition_point(|g| Bytes(g).u32(4).is_some_and(|end| end < code));
        let g = Bytes(groups.get(at)?);
        let offset = code.checked_sub(g.u32(0)?)?;
        return u16::try_from(
            g.u32(8)?
                .checked_add(if format == 13 { 0 } else { offset })?,
        )
        .ok();
    }
    let t = raw.slice(0, usize::from(raw.u16(2)?))?;
    if format == 0 {
        return t
            .0
            .get(6 + usize::from(u8::try_from(code).ok()?))
            .copied()
            .map(u16::from);
    }
    let c = u16::try_from(code).ok()?;
    let size = usize::from(t.u16(6)?);
    let ends = t.slice(14, size)?.0.as_chunks::<2>().0;
    let idx = ends.partition_point(|&end| u16::from_be_bytes(end) < c);
    ends.get(idx)?;
    let start = 16 + size + idx * 2;
    let diff = c.checked_sub(t.u16(start)?)?;
    let delta = t.u16(start + size)?;
    let at = start + 2 * size;
    let offset = usize::from(t.u16(at)?);
    let id = if offset == 0 {
        c
    } else {
        let glyph = t.u16(at + offset + usize::from(diff) * 2)?;
        if glyph == 0 {
            return None;
        }
        glyph
    };
    Some(id.wrapping_add(delta))
}

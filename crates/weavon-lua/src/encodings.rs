//! Legacy single-byte and CJK text encodings for `pandoc.text.fromencoding`
//! and `pandoc.text.toencoding`.
//!
//! `tools/gen_encodings.py` writes `encodings.lzma` and describes its format.
//! The first conversion decodes the tables.

use std::ops::RangeInclusive;
use std::sync::OnceLock;
use weavon_ast::slicing::SliceExt as _;

const SINGLE_BYTE_COUNT: usize = 31;
const SINGLE_BYTE_LEN: usize = 128;
const JIS_LEN: usize = 94 * JIS.width();
const GBK_LEN: usize = 126 * GBK.width();
const BIG5_LEN: usize = 126 * BIG5.width();
const CP949_LEN: usize = 126 * CP949.width();
const TOTAL_U16: usize =
    SINGLE_BYTE_COUNT * SINGLE_BYTE_LEN + JIS_LEN + GBK_LEN + BIG5_LEN + CP949_LEN;

static COMPRESSED_TABLES: &[u8] = include_bytes!("encodings.lzma");

/// All supported legacy encodings beyond UTF-8/16/32, ASCII, and Latin-1.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyKind {
    SingleByte(usize),
    ShiftJis,
    EucJp,
    Iso2022Jp,
    Gb2312,
    Gbk,
    Gb18030,
    Big5,
    EucKr,
    Cp949,
}

/// Error handling policy from encoding suffixes (`//IGNORE`, `//TRANSLIT`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorMode {
    Strict,
    Ignore,
    Translit,
}

/// The bytes of the two-byte codes of a standard.
struct Layout {
    first_lead: u8,
    trails: &'static [(u8, u8)],
}

const JIS: Layout = Layout {
    first_lead: 0xA1,
    trails: &[(0xA1, 0xFE)],
};
const GBK: Layout = Layout {
    first_lead: 0x81,
    trails: &[(0x40, 0x7E), (0x80, 0xFE)],
};
const BIG5: Layout = Layout {
    first_lead: 0x81,
    trails: &[(0x40, 0x7E), (0xA1, 0xFE)],
};
const CP949: Layout = Layout {
    first_lead: 0x81,
    trails: &[(0x41, 0x5A), (0x61, 0x7A), (0x81, 0xFE)],
};

impl Layout {
    const fn width(&self) -> usize {
        let (mut width, mut i) = (0, 0);
        while i < self.trails.len() {
            let (first, last) = self.trails[i];
            width += (last - first) as usize + 1;
            i += 1;
        }
        width
    }

    fn column(&self, trail: u8) -> Option<usize> {
        let mut before = 0;
        for &(first, last) in self.trails {
            if (first..=last).contains(&trail) {
                return Some(before + usize::from(trail - first));
            }
            before += usize::from(last - first) + 1;
        }
        None
    }
}

/// The characters of a standard with two-byte codes.
struct Charset {
    layout: Layout,
    cells: Vec<u16>,
    codes: OnceLock<Vec<(u8, u8)>>,
}

impl Charset {
    const UNMAPPED: (u8, u8) = (0xff, 0xff);

    const fn new(layout: Layout, cells: Vec<u16>) -> Self {
        Self {
            layout,
            cells,
            codes: OnceLock::new(),
        }
    }

    fn decode(&self, lead: u8, trail: u8) -> Option<char> {
        let row = usize::from(lead.checked_sub(self.layout.first_lead)?);
        let cell = row * self.layout.width() + self.layout.column(trail)?;
        character(*self.cells.get(cell)?)
    }

    fn encode(&self, code: u32) -> Option<(u8, u8)> {
        let codes = self.codes.get_or_init(|| {
            let mut codes = vec![Self::UNMAPPED; 1 << 16];
            let rows = self.cells.chunks_exact(self.layout.width());
            for (row, lead) in rows.zip(self.layout.first_lead..) {
                let trails = self.layout.trails.iter().flat_map(|&(a, b)| a..=b);
                for (trail, &cell) in trails.zip(row) {
                    let code = codes.at_mut(usize::from(cell));
                    if cell != 0 && *code == Self::UNMAPPED {
                        *code = (lead, trail);
                    }
                }
            }
            codes
        });
        let code = *codes.get(code as usize)?;
        (code != Self::UNMAPPED).then_some(code)
    }
}

/// The character of a table cell. An empty cell holds 0.
fn character(cell: u16) -> Option<char> {
    char::from_u32(u32::from(cell)).filter(|c| *c != '\0')
}

struct Tables {
    single_byte: Vec<[u16; SINGLE_BYTE_LEN]>,
    jis: Charset,
    gbk: Charset,
    big5: Charset,
    cp949: Charset,
    gb18030_bmp: OnceLock<Vec<u16>>,
}

/// The first row of the older standard that GBK and CP949 extend.
const ROW_OF_LEAD_A1: usize = 0xA1 - 0x81;

struct ExtendedTable {
    layout: Layout,
    standard_column: usize,
    completed_block: RangeInclusive<u16>,
}

const EXTENDED_GBK: ExtendedTable = ExtendedTable {
    layout: GBK,
    standard_column: 96,
    completed_block: 0x4E00..=0x9FA5,
};
const EXTENDED_CP949: ExtendedTable = ExtendedTable {
    layout: CP949,
    standard_column: 84,
    completed_block: 0xAC00..=0xD7A3,
};

struct Deltas<'a>(std::iter::Zip<std::slice::Iter<'a, u8>, std::slice::Iter<'a, u8>>);

impl Deltas<'_> {
    fn apply(&mut self, prediction: u16) -> u16 {
        let (&high, &low) = self.0.next().unwrap_or((&0, &0));
        let zigzag = u16::from_be_bytes([high, low]);
        prediction.wrapping_add((zigzag >> 1) ^ (zigzag & 1).wrapping_neg())
    }

    fn sequence(&mut self, len: usize) -> Vec<u16> {
        let mut previous = 0;
        std::iter::repeat_with(|| {
            previous = self.apply(previous);
            previous
        })
        .take(len)
        .collect()
    }

    fn extended(&mut self, len: usize, format: &ExtendedTable) -> Vec<u16> {
        let width = format.layout.width();
        let is_standard =
            |cell: &usize| cell / width >= ROW_OF_LEAD_A1 && cell % width >= format.standard_column;
        let mut table = vec![0; len];
        let mut in_standard = vec![false; 1 << 16];
        let mut previous = 0;
        for cell in (0..len).filter(is_standard) {
            previous = self.apply(previous);
            *table.at_mut(cell) = previous;
            *in_standard.at_mut(usize::from(previous)) = true;
        }
        let mut next = *format.completed_block.start();
        for cell in (0..len).filter(|cell| !is_standard(cell)) {
            while in_standard.copy_at(usize::from(next)) {
                next = next.wrapping_add(1);
            }
            let code = self.apply(next);
            *table.at_mut(cell) = code;
            if format.completed_block.contains(&code) {
                next = code + 1;
            }
        }
        table
    }
}

static TABLES: OnceLock<Tables> = OnceLock::new();

fn tables() -> &'static Tables {
    TABLES.get_or_init(|| {
        let raw = weavon_core::lzma_decompress_prefix(COMPRESSED_TABLES, TOTAL_U16 * 2)
            .unwrap_or_default();
        let (high, low) = raw.split_at(raw.len() / 2);
        let mut deltas = Deltas(high.iter().zip(low));
        Tables {
            single_byte: deltas
                .sequence(SINGLE_BYTE_COUNT * SINGLE_BYTE_LEN)
                .as_chunks()
                .0
                .to_vec(),
            jis: Charset::new(JIS, deltas.sequence(JIS_LEN)),
            gbk: Charset::new(GBK, deltas.extended(GBK_LEN, &EXTENDED_GBK)),
            big5: Charset::new(BIG5, deltas.sequence(BIG5_LEN)),
            cp949: Charset::new(CP949, deltas.extended(CP949_LEN, &EXTENDED_CP949)),
            gb18030_bmp: OnceLock::new(),
        }
    })
}

impl Tables {
    fn gb18030_bmp(&self) -> &[u16] {
        self.gb18030_bmp.get_or_init(|| {
            (0x0080..=0xFFFF)
                .filter(|cp| !(0xD800..=0xDFFF).contains(cp))
                .filter(|cp| self.gbk.encode(u32::from(*cp)).is_none())
                .collect()
        })
    }
}

fn jis_to_sjis(row: u8, col: u8) -> (u8, u8) {
    let lead = row / 2;
    let b1 = if lead < 31 { 0x81 + lead } else { 0xC1 + lead };
    let b2 = if row.is_multiple_of(2) {
        let raw = 0x40 + col;
        if raw >= 0x7F { raw + 1 } else { raw }
    } else {
        0x9F + col
    };
    (b1, b2)
}

fn sjis_to_jis(b1: u8, b2: u8) -> Option<(u8, u8)> {
    let lead = match b1 {
        0x81..=0x9F => b1 - 0x81,
        0xE0..=0xFC => b1 - 0xC1,
        _ => return None,
    };
    let (row, col) = match b2 {
        0x40..=0x7E => (lead * 2, b2 - 0x40),
        0x80..=0x9E => (lead * 2, b2 - 0x41),
        0x9F..=0xFC => (lead * 2 + 1, b2 - 0x9F),
        _ => return None,
    };
    (row < 94 && col < 94).then_some((row, col))
}

/// Parses an uppercase alphanumeric encoding key (with `-` and `_` stripped)
/// into a [`LegacyKind`].
pub(crate) fn parse_legacy(key: &str) -> Option<LegacyKind> {
    use LegacyKind::*;
    Some(weavon_ast::match_name! { key,
        "ISO88592" | "LATIN2" | "L2" => SingleByte(0),
        "ISO88593" | "LATIN3" | "L3" => SingleByte(1),
        "ISO88594" | "LATIN4" | "L4" => SingleByte(2),
        "ISO88595" | "CYRILLIC" => SingleByte(3),
        "ISO88596" | "ARABIC" => SingleByte(4),
        "ISO88597" | "GREEK" | "GREEK8" => SingleByte(5),
        "ISO88598" | "HEBREW" => SingleByte(6),
        "ISO88599" | "LATIN5" | "L5" => SingleByte(7),
        "ISO885910" | "LATIN6" | "L6" => SingleByte(8),
        "ISO885911" | "TIS620" => SingleByte(9),
        "ISO885913" | "LATIN7" | "L7" => SingleByte(10),
        "ISO885914" | "LATIN8" | "L8" => SingleByte(11),
        "ISO885915" | "LATIN9" | "L9" => SingleByte(12),
        "ISO885916" | "LATIN10" | "L10" => SingleByte(13),
        "CP1250" | "WINDOWS1250" | "MSEE" => SingleByte(14),
        "CP1251" | "WINDOWS1251" | "MSCYRL" => SingleByte(15),
        "CP1252" | "WINDOWS1252" | "MSANSI" => SingleByte(16),
        "CP1253" | "WINDOWS1253" | "MSGREEK" => SingleByte(17),
        "CP1254" | "WINDOWS1254" | "MSTURK" => SingleByte(18),
        "CP1255" | "WINDOWS1255" | "MSHEBR" => SingleByte(19),
        "CP1256" | "WINDOWS1256" | "MSARAB" => SingleByte(20),
        "CP1257" | "WINDOWS1257" => SingleByte(21),
        "CP1258" | "WINDOWS1258" => SingleByte(22),
        "KOI8R" => SingleByte(23),
        "KOI8U" => SingleByte(24),
        "MACINTOSH" | "MACROMAN" | "MAC" => SingleByte(25),
        "CP437" | "IBM437" => SingleByte(26),
        "CP850" | "IBM850" => SingleByte(27),
        "CP852" | "IBM852" => SingleByte(28),
        "CP866" | "IBM866" => SingleByte(29),
        "CP874" | "WINDOWS874" => SingleByte(30),
        "SHIFTJIS" | "SJIS" | "MSKANJI" | "CP932" | "WINDOWS31J" | "MS932" => ShiftJis,
        "EUCJP" => EucJp,
        "ISO2022JP" => Iso2022Jp,
        "GB2312" | "EUCCN" => Gb2312,
        "GBK" | "CP936" | "MS936" | "WINDOWS936" => Gbk,
        "GB18030" => Gb18030,
        "BIG5" | "BIG5HKSCS" | "CP950" => Big5,
        "EUCKR" | "KSC5601" => EucKr,
        "CP949" | "MS949" | "UHC" => Cp949,
        _ => return None,
    })
}

/// Decodes `bytes` using `kind`. Returns `Err(first_bad_byte)` on the first
/// invalid sequence when `mode != ErrorMode::Ignore`.
pub(crate) fn decode_legacy(
    kind: LegacyKind,
    mode: ErrorMode,
    mut bytes: &[u8],
) -> Result<String, u8> {
    let tbl = tables();
    let mut out = String::with_capacity(bytes.len());
    let mut kanji = false;
    while let Some(&first) = bytes.first() {
        if kind == LegacyKind::Iso2022Jp
            && let Some((escape, rest)) = bytes.split_first_chunk()
            && let Some(starts_kanji) = match escape {
                b"\x1B$B" | b"\x1B$@" => Some(true),
                b"\x1B(B" | b"\x1B(J" => Some(false),
                _ => None,
            }
        {
            kanji = starts_kanji;
            bytes = rest;
            continue;
        }
        let decoded = if first < 0x80 && !kanji {
            Some((char::from(first), 1))
        } else {
            tbl.decode_first(kind, first, bytes)
        };
        let len = match decoded {
            Some((c, len)) => {
                out.push(c);
                len
            }
            None if mode == ErrorMode::Ignore => 1,
            None => return Err(first),
        };
        bytes = bytes.get(len..).unwrap_or_default();
    }
    Ok(out)
}

impl Tables {
    /// Decodes the first character that is not ASCII and returns the length of
    /// its bytes.
    fn decode_first(&self, kind: LegacyKind, first: u8, bytes: &[u8]) -> Option<(char, usize)> {
        use LegacyKind::*;
        let half_width = |b: u8, len| match b {
            0xA1..=0xDF => char::from_u32(0xFF61 + u32::from(b - 0xA1)).map(|c| (c, len)),
            _ => None,
        };
        if let SingleByte(slot) = kind {
            let cells = self.single_byte.at(slot);
            return character(cells[usize::from(first - 0x80)]).map(|c| (c, 1));
        }
        if kind == ShiftJis
            && let Some(decoded) = half_width(first, 1)
        {
            return Some(decoded);
        }
        let &second = bytes.get(1)?;
        let c = match kind {
            SingleByte(_) => None,
            ShiftJis => {
                let (row, col) = sjis_to_jis(first, second)?;
                self.jis.decode(0xA1 + row, 0xA1 + col)
            }
            EucJp if first == 0x8E => return half_width(second, 2),
            EucJp => self.jis.decode(first, second),
            Iso2022Jp => self
                .jis
                .decode(first.checked_add(0x80)?, second.checked_add(0x80)?),
            Gb2312 | EucKr if first < 0xA1 || second < 0xA1 => None,
            Gb18030 if second.is_ascii_digit() => {
                return self.decode_four(bytes).map(|c| (c, 4));
            }
            Gb2312 | Gbk | Gb18030 => self.gbk.decode(first, second),
            Big5 => self.big5.decode(first, second),
            EucKr | Cp949 => self.cp949.decode(first, second),
        };
        c.map(|c| (c, 2))
    }

    /// Decodes a four-byte code of GB 18030.
    fn decode_four(&self, bytes: &[u8]) -> Option<char> {
        let &[
            b1 @ 0x81..=0xFE,
            b2 @ b'0'..=b'9',
            b3 @ 0x81..=0xFE,
            b4 @ b'0'..=b'9',
            ..,
        ] = bytes
        else {
            return None;
        };
        let linear = (u32::from(b1 - 0x81) * 10 + u32::from(b2 - 0x30)) * 1260
            + u32::from(b3 - 0x81) * 10
            + u32::from(b4 - 0x30);
        if linear >= 189_000 {
            return char::from_u32(0x10000 + (linear - 189_000));
        }
        let cp = *self.gb18030_bmp().get(linear as usize)?;
        char::from_u32(u32::from(cp))
    }

    /// Adds the bytes of a character that is not ASCII. Returns `None` and adds
    /// nothing when `kind` does not have the character.
    fn encode_one(
        &self,
        kind: LegacyKind,
        code: u32,
        kanji: &mut bool,
        out: &mut Vec<u8>,
    ) -> Option<()> {
        use LegacyKind::*;
        let half_width = match code {
            0xFF61..=0xFF9F => Some((0xA1 + (code - 0xFF61)) as u8),
            _ => None,
        };
        let (b1, b2) = match (kind, half_width) {
            (SingleByte(slot), _) => {
                let cells = self.single_byte.at(slot);
                let column = cells.iter().position(|&cell| u32::from(cell) == code)?;
                out.push(0x80 + column as u8);
                return Some(());
            }
            (ShiftJis, Some(byte)) => {
                out.push(byte);
                return Some(());
            }
            (ShiftJis, None) => {
                let (b1, b2) = self.jis.encode(code)?;
                jis_to_sjis(b1 - 0xA1, b2 - 0xA1)
            }
            (EucJp, Some(byte)) => (0x8E, byte),
            (EucJp, None) => self.jis.encode(code)?,
            (Iso2022Jp, _) => {
                let (b1, b2) = self.jis.encode(code)?;
                if !std::mem::replace(kanji, true) {
                    out.extend_from_slice(b"\x1B$B");
                }
                (b1 - 0x80, b2 - 0x80)
            }
            (Gb2312, _) => self.gbk.encode(code).filter(is_standard)?,
            (Gbk, _) => self.gbk.encode(code)?,
            (Gb18030, _) => match self.gbk.encode(code) {
                Some(bytes) => bytes,
                None => {
                    out.extend_from_slice(&self.encode_four(code)?);
                    return Some(());
                }
            },
            (Big5, _) => self.big5.encode(code)?,
            (EucKr, _) => self.cp949.encode(code).filter(is_standard)?,
            (Cp949, _) => self.cp949.encode(code)?,
        };
        out.extend_from_slice(&[b1, b2]);
        Some(())
    }

    /// The four-byte code of a character in GB 18030.
    fn encode_four(&self, code: u32) -> Option<[u8; 4]> {
        let linear = match u16::try_from(code) {
            Ok(cp) => self.gb18030_bmp().binary_search(&cp).ok()? as u32,
            Err(_) => 189_000 + (code - 0x10000),
        };
        Some([
            (linear / 12_600) as u8 + 0x81,
            (linear / 1260 % 10) as u8 + 0x30,
            (linear / 10 % 126) as u8 + 0x81,
            (linear % 10) as u8 + 0x30,
        ])
    }
}

/// Tells whether a code is in the older standard that GBK or CP949 extends.
fn is_standard(&(lead, trail): &(u8, u8)) -> bool {
    lead >= 0xA1 && trail >= 0xA1
}

/// Encodes `text` using `kind`. Returns `Err(c)` on the first unencodable
/// character when `mode == ErrorMode::Strict`.
pub(crate) fn encode_legacy(
    kind: LegacyKind,
    mode: ErrorMode,
    text: &str,
) -> Result<Vec<u8>, char> {
    let tbl = tables();
    let mut out = Vec::with_capacity(text.len());
    let mut kanji = false;
    for c in text.chars() {
        let ascii = if c.is_ascii() {
            c as u8
        } else if tbl
            .encode_one(kind, u32::from(c), &mut kanji, &mut out)
            .is_some()
        {
            continue;
        } else {
            match mode {
                ErrorMode::Strict => return Err(c),
                ErrorMode::Ignore => continue,
                ErrorMode::Translit => b'?',
            }
        };
        if std::mem::take(&mut kanji) {
            out.extend_from_slice(b"\x1B(B");
        }
        out.push(ascii);
    }
    if kanji {
        out.extend_from_slice(b"\x1B(B");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{ErrorMode, LegacyKind, SINGLE_BYTE_COUNT, decode_legacy, encode_legacy};

    const SHA256_OF_CONVERSION_BYTES: &str =
        "f44600306cfd89fa52e220fc9da1926bea39255597fa762080a7e1c73242b326";

    #[test]
    fn each_byte_pair_and_each_character_converts_as_in_the_standard_tables() {
        use LegacyKind::{Big5, Cp949, EucJp, EucKr, Gb2312, Gb18030, Gbk, ShiftJis};
        let mut results = String::new();
        let single = (0..SINGLE_BYTE_COUNT).map(LegacyKind::SingleByte);
        for kind in single.chain([ShiftJis, EucJp, Gb2312, Gbk, Gb18030, Big5, EucKr, Cp949]) {
            for lead in 0x80..=0xFF {
                let trails = if matches!(kind, LegacyKind::SingleByte(_)) {
                    0x41..=0x41
                } else {
                    0x00..=0xFF
                };
                for trail in trails {
                    let decoded = decode_legacy(kind, ErrorMode::Strict, &[lead, trail]);
                    let bytes = decoded.as_deref().map(str::as_bytes);
                    results.push_str(&format!("{bytes:?}\n"));
                }
            }
            for c in (0x80..=0xFFFF).filter_map(char::from_u32) {
                let encoded = encode_legacy(kind, ErrorMode::Strict, c.encode_utf8(&mut [0; 4]))
                    .map_err(u32::from);
                results.push_str(&format!("{encoded:?}\n"));
            }
        }
        assert_eq!(
            weavon_core::shared::sha256_hex(results.as_bytes()),
            SHA256_OF_CONVERSION_BYTES
        );
    }

    #[test]
    fn first_and_last_jis_cells_keep_their_byte_positions() {
        let kind = LegacyKind::EucJp;
        let text = "\u{3000}熙";
        let bytes = [0xa1, 0xa1, 0xf4, 0xa6];
        assert_eq!(
            encode_legacy(kind, ErrorMode::Strict, text).as_deref(),
            Ok(bytes.as_slice())
        );
        assert_eq!(
            decode_legacy(kind, ErrorMode::Strict, &bytes).as_deref(),
            Ok(text)
        );
        assert_eq!(encode_legacy(kind, ErrorMode::Strict, "☃"), Err('☃'));
    }
}

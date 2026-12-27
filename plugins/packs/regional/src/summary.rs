//! The metadata of a document, from its property set stream (MS-OLEPS).

use weavon_ast::{Meta, MetaValue};
use weavon_core::shared::civil_date;
use weavon_plugin_kit::doc::{copy, meta_text};
use weavon_plugin_kit::text::split;
use weavon_plugin_kit::work::{Kept, Work};
use weavon_plugin_sdk::Failure;

use crate::bytes::{index, slice, u16_at, u32_at, u64_at, units, utf16};
use crate::container::Container;
use crate::cp932;

const FIELDS: [(u32, &str); 6] = [
    (2, "title"),
    (3, "subject"),
    (4, "author"),
    (5, "keywords"),
    (6, "description"),
    (12, "date"),
];

const UNITS_PER_BYTE: u64 = 150;
const UNITS_PER_COUNTED_BYTE: u64 = 40;
const UNITS_PER_PROPERTY: u64 = 60;
/// A usual document has less than 100 properties.
const MAX_PROPERTIES: usize = 1 << 12;

const FIRST_SET_OFFSET: usize = 44;
const CODEPAGE: u32 = 1;
const SHIFT_JIS: u16 = 932;
const UTF_8: u16 = 65_001;
const VT_LPSTR: u16 = 0x1E;
const VT_LPWSTR: u16 = 0x1F;
const VT_FILETIME: u16 = 0x40;

pub(crate) fn read(container: &Container<'_>, name: &str) -> Result<Kept<Meta>, Failure> {
    let mut meta = Kept::new(Meta::default());
    if !container.has(name) {
        return Ok(meta);
    }
    let stream = container.stream(name)?;
    let work = container.work();
    let Some(set) = PropertySet::first(&stream, work)? else {
        return Ok(meta);
    };
    for (id, field) in FIELDS {
        let Some(text) = set.text(id, work)? else {
            continue;
        };
        work.spend(text.len(), UNITS_PER_COUNTED_BYTE)?;
        work.spend(1, text_units(field, &text))?;
        if let Some(value) = field_value(field, &text) {
            meta.insert(field, value);
        }
    }
    Ok(meta)
}

/// The measured fuel to divide `text` into words and keywords and to write them,
/// without the fuel of each byte.
fn text_units(field: &str, text: &str) -> u64 {
    const UNITS_PER_WORD: u64 = 520;
    const UNITS_PER_KEYWORD: u64 = 1_650;
    const UNITS_PER_ESCAPE: u64 = 180;
    let units = text.bytes().map(|byte| match byte {
        b' ' | b'\t'..=b'\r' => UNITS_PER_WORD,
        b',' | b';' if field == "keywords" => UNITS_PER_KEYWORD,
        0..b' ' | b'"' | b'\\' => UNITS_PER_ESCAPE,
        _ => 0,
    });
    units.sum()
}

fn field_value(field: &str, text: &str) -> Option<MetaValue> {
    if field != "keywords" {
        return meta_text(text);
    }
    let keywords = split(text, ",").flat_map(|part| split(part, ";"));
    let keywords: Vec<MetaValue> = keywords.filter_map(meta_text).collect();
    (!keywords.is_empty()).then_some(MetaValue::MetaList(keywords))
}

struct PropertySet<'a> {
    bytes: &'a [u8],
    codepage: u16,
    /// The identifiers that the plugin knows, with the offsets of their values.
    known: Vec<(u32, u32)>,
}

impl<'a> PropertySet<'a> {
    fn first(stream: &'a [u8], work: &Work) -> Result<Option<Self>, Failure> {
        let start = u32_at(stream, FIRST_SET_OFFSET).map(index);
        let Some(bytes) = start.and_then(|start| stream.get(start..)) else {
            return Ok(None);
        };
        let (Some(count), Some(entries)) = (u32_at(bytes, 4), bytes.get(8..)) else {
            return Ok(None);
        };
        let entries = entries.as_chunks::<8>().0;
        let count = index(count).min(entries.len());
        if count > MAX_PROPERTIES {
            return Err(Failure::Limit);
        }
        work.spend(count, UNITS_PER_PROPERTY)?;
        let mut known: Vec<(u32, u32)> = Vec::new();
        for entry in entries.iter().take(count) {
            let (Some(id), Some(offset)) = (u32_at(entry, 0), u32_at(entry, 4)) else {
                continue;
            };
            let is_known = id == CODEPAGE || FIELDS.iter().any(|(field, _)| *field == id);
            if is_known && known.iter().all(|(other, _)| *other != id) {
                known.push((id, offset));
            }
        }
        let mut set = PropertySet {
            bytes,
            codepage: SHIFT_JIS,
            known,
        };
        if let Some((_, value)) = set.value(CODEPAGE) {
            let Some(codepage) = u16_at(value, 0) else {
                return Ok(None);
            };
            set.codepage = codepage;
        }
        Ok(Some(set))
    }

    fn value(&self, id: u32) -> Option<(u16, &'a [u8])> {
        let (_, offset) = self.known.iter().find(|(known, _)| *known == id)?;
        let value = self.bytes.get(index(*offset)..)?;
        Some((u16_at(value, 0)?, value.get(4..)?))
    }

    fn text(&self, id: u32, work: &Work) -> Result<Option<String>, Failure> {
        let Some((kind, value)) = self.value(id) else {
            return Ok(None);
        };
        let bytes_per_unit = match kind {
            VT_LPSTR => 1,
            VT_LPWSTR => 2,
            VT_FILETIME => return Ok(u64_at(value, 0).and_then(utc_time)),
            _ => return Ok(None),
        };
        let len = u32_at(value, 0).and_then(|len| index(len).checked_mul(bytes_per_unit));
        let Some(bytes) = len.and_then(|len| slice(value, 4, len)) else {
            return Ok(None);
        };
        work.spend(bytes.len(), UNITS_PER_BYTE)?;
        if kind == VT_LPWSTR {
            return Ok(Some(utf16(units(bytes).take_while(|&unit| unit != 0))));
        }
        let bytes = bytes.split(|&byte| byte == 0).next().unwrap_or_default();
        Ok(match self.codepage {
            SHIFT_JIS => Some(cp932::decode(bytes)),
            UTF_8 => str::from_utf8(bytes).ok().map(copy),
            _ => bytes.is_ascii().then(|| cp932::decode(bytes)),
        })
    }
}

/// The time `ticks` in units of 100 nanoseconds since 1601. A program that
/// does not know the time writes 0.
fn utc_time(ticks: u64) -> Option<String> {
    const DAYS_1601_TO_1970: i64 = 134_774;
    const LAST_YEAR: i64 = 9999;
    if ticks == 0 {
        return None;
    }
    let seconds = ticks / 10_000_000;
    let days = i64::try_from(seconds / 86_400).ok()?;
    let (year, month, day) = civil_date(days - DAYS_1601_TO_1970);
    let (hour, minute, second) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    (year <= LAST_YEAR)
        .then(|| format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"))
}

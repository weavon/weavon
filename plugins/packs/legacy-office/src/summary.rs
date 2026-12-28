//! The metadata of a document, from its property set streams (MS-OLEPS).

use weavon_ast::{Meta, MetaValue};
use weavon_core::shared::civil_date;
use weavon_plugin_kit::doc::meta_text;
use weavon_plugin_kit::text::split;
use weavon_plugin_kit::work::Kept;
use weavon_plugin_sdk::{Failure, fueled};

use crate::bytes::{index, slice, u16_at, u32_at, u64_at, units};
use crate::charset::{codepage_text, utf16};
use crate::container::Container;

const SUMMARY: &str = "\u{5}SummaryInformation";
const DOCUMENT_SUMMARY: &str = "\u{5}DocumentSummaryInformation";
const SUMMARY_FIELDS: [(u32, &str); 6] = [
    (2, "title"),
    (3, "subject"),
    (4, "author"),
    (5, "keywords"),
    (6, "description"),
    (12, "date"),
];
const DOCUMENT_FIELDS: [(u32, &str); 3] = [(2, "category"), (14, "manager"), (15, "company")];

const FIRST_SET_OFFSET: usize = 44;
const CODEPAGE: u32 = 1;
const CP1252: u16 = 1252;
const VT_LPSTR: u16 = 0x1E;
const VT_LPWSTR: u16 = 0x1F;
const VT_FILETIME: u16 = 0x40;

pub(crate) fn read(container: &Container<'_>) -> Result<Kept<Meta>, Failure> {
    let mut meta = Kept::new(Meta::default());
    let streams = [
        (SUMMARY, SUMMARY_FIELDS.as_slice()),
        (DOCUMENT_SUMMARY, DOCUMENT_FIELDS.as_slice()),
    ];
    for (name, fields) in streams {
        if !container.has(name) {
            continue;
        }
        let stream = container.stream(name)?;
        let Some(set) = PropertySet::first(&stream) else {
            continue;
        };
        for &(id, field) in fields {
            if let Some(value) = set.text(id).and_then(|text| field_value(field, &text)) {
                meta.insert(field, value);
            }
        }
    }
    Ok(meta)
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
}

impl<'a> PropertySet<'a> {
    fn first(stream: &'a [u8]) -> Option<Self> {
        let bytes = stream.get(index(u32_at(stream, FIRST_SET_OFFSET)?)..)?;
        let mut set = PropertySet {
            bytes,
            codepage: CP1252,
        };
        if let Some((_, value)) = set.value(CODEPAGE) {
            set.codepage = u16_at(value, 0)?;
        }
        Some(set)
    }

    fn value(&self, id: u32) -> Option<(u16, &'a [u8])> {
        let count = index(u32_at(self.bytes, 4)?);
        let (entries, _) = self.bytes.get(8..)?.as_chunks::<8>();
        let entry = fueled(entries)
            .take(count)
            .find(|entry| u32_at(*entry, 0) == Some(id))?;
        let value = self.bytes.get(index(u32_at(entry, 4)?)..)?;
        Some((u16_at(value, 0)?, value.get(4..)?))
    }

    fn text(&self, id: u32) -> Option<String> {
        let (kind, value) = self.value(id)?;
        match kind {
            VT_LPSTR => {
                let bytes = slice(value, 4, index(u32_at(value, 0)?))?;
                codepage_text(bytes, self.codepage)
            }
            VT_LPWSTR => {
                let len = index(u32_at(value, 0)?).checked_mul(2)?;
                let text = units(slice(value, 4, len)?).take_while(|&unit| unit != 0);
                Some(utf16(text))
            }
            VT_FILETIME => utc_time(u64_at(value, 0)?),
            _ => None,
        }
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

//! The texts of an ICC profile (ISO 15076-1, clauses 7.3 and 10).

use crate::gather::Put as _;
use crate::map::CosSet;
use std::cmp::Reverse;
use std::ops::Range;

use super::image::Reader;
use super::pattern::Encoding;
use super::plain::{is_control, is_text_of_run};

const ID: Range<usize> = 84..100;
const TAG_TABLE: usize = 128;
const TAG_LEN: usize = 12;
/// Each tag can name the same data, so the count limits the work.
const MAX_TAGS: usize = 100;
/// The type and the reserved bytes of the data of a tag.
const TYPE_LEN: usize = 8;
const NAME_LEN: usize = 12;
const NAMES: &[u8] = b"mluc";
/// Names can share their bytes, so the length of a profile does not limit the work.
const MAX_NAMES_LEN: usize = 1 << 20;

/// Returns `None` when the tag table is not valid. Also returns `None` when a text overlaps a
/// different tag, because the removal changes that tag.
pub(super) fn without_texts(profile: &[u8]) -> Option<Vec<u8>> {
    let tags = tags(profile)?;
    let mut clean = profile.to_vec();
    // The value 0 means that nobody computed the identifier.
    clean.get_mut(ID)?.fill(0);
    for tag in &tags {
        let (kind, value) = clean.get_mut(tag.clone())?.split_at_mut_checked(TYPE_LEN)?;
        let is_names = kind.starts_with(NAMES);
        if !is_names && !kind.starts_with(b"text") && !kind.starts_with(b"desc") {
            continue;
        }
        let overlaps =
            |other: &Range<usize>| other != tag && other.start < tag.end && tag.start < other.end;
        if tags.iter().any(overlaps) {
            return None;
        }
        value.fill(0);
        if is_names {
            value
                .get_mut(4..8)?
                .copy_from_slice(&[0, 0, 0, NAME_LEN as u8]);
        }
    }
    Some(clean)
}

fn tags(profile: &[u8]) -> Option<Vec<Range<usize>>> {
    let mut table = Reader {
        data: profile,
        at: TAG_TABLE,
    };
    let count = table.number(4)?;
    if count > MAX_TAGS {
        return None;
    }
    let table_end = table.at + count * TAG_LEN;
    let tag = |_| next_tag(&mut table).filter(|tag| tag.start >= table_end);
    (0..count).map(tag).collect()
}

fn next_tag(table: &mut Reader) -> Option<Range<usize>> {
    table.take(4)?;
    let start = table.number(4)?;
    Some(start..start.checked_add(table.number(4)?)?)
}

#[derive(Default)]
pub(super) struct Names {
    pub(super) texts: Vec<String>,
    pub(super) known_places: Vec<Range<usize>>,
}

/// A name can start directly after a different name, so the profile as one text can hide a
/// match. Returns `None` when the names and their records have too many bytes.
pub(super) fn names(profile: &[u8]) -> Option<Names> {
    let mut found = CosSet::new();
    let mut ends = CosSet::new();
    let mut max_len = MAX_NAMES_LEN;
    let mut table = Reader {
        data: profile,
        at: TAG_TABLE,
    };
    for _ in 0..table.number(4).unwrap_or_default() {
        let Some(tag) = next_tag(&mut table) else {
            break;
        };
        let data = profile.get(tag.start..tag.end.min(profile.len()));
        let Some(data) = data.filter(|data| data.starts_with(NAMES)) else {
            continue;
        };
        let mut records = Reader { data, at: TYPE_LEN };
        let (Some(count), Some(record_len)) = (records.number(4), records.number(4)) else {
            continue;
        };
        let records_len = count.checked_mul(record_len);
        let Some(records_end) = records_len.and_then(|len| len.checked_add(records.at)) else {
            continue;
        };
        if record_len < NAME_LEN || records_end > data.len() {
            continue;
        }
        ends.insert(tag.start + records_end);
        for _ in 0..count {
            max_len = max_len.checked_sub(NAME_LEN)?;
            // The language and the country come before the length and the start.
            let mut record = Reader {
                data: records.take(record_len)?,
                at: 4,
            };
            let (len, start) = (record.number(4)?, record.number(4)?);
            let end = start.saturating_add(len);
            let is_name = start >= records_end && end <= data.len() && len % 2 == 0;
            if is_name && found.insert((tag.start + start, Reverse(tag.start + end))) {
                max_len = max_len.checked_sub(len)?;
            }
        }
    }
    let mut texts = Vec::new();
    let mut places: Vec<Range<usize>> = Vec::new();
    for (start, Reverse(end)) in found.into_sorted_vec() {
        let name = Encoding::Utf16Be.decode(profile.get(start..end)?);
        let parts = name.split(|c| is_control(c) || c == char::REPLACEMENT_CHARACTER);
        let parts = parts.filter(|part| !part.is_empty());
        texts.put_all(parts.map(str::to_owned));
        if places.last().is_none_or(|last| last.end < end) {
            places.push(start..end);
        }
    }
    let starts: CosSet<usize> = places.iter().map(|place| place.start).collect();
    ends.extend(places.iter().map(|place| place.end));
    let has_text = |at: usize| {
        let unit = profile.get(at..).and_then(|rest| rest.first_chunk());
        let c = unit.and_then(|&unit| char::from_u32(u16::from_be_bytes(unit).into()));
        c.is_some_and(is_text_of_run)
    };
    // A text that is longer than its name can have a match that the name does not have.
    places.retain(|place| {
        let continues_before =
            !ends.contains(&place.start) && place.start.checked_sub(2).is_some_and(has_text);
        let continues_after = !starts.contains(&place.end) && has_text(place.end);
        !continues_before && !continues_after
    });
    Some(Names {
        texts,
        known_places: places,
    })
}

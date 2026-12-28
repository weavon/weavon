use weavon_plugin_kit::work::{Kept, check_fuel, push};
use weavon_plugin_sdk::{Failure, has_room};

use crate::palm::{PalmDb, be_u16, be_u32};
use crate::{MAX_INDEX_ENTRIES, MAX_TABLE_RECORDS};

const SKELETON_FRAGMENTS: u8 = 1;
const POSITION_AND_LENGTH: u8 = 6;

pub(crate) fn first_flow(fdst: &[u8], text_len: usize) -> Result<(usize, usize), Failure> {
    if !fdst.starts_with(b"FDST") {
        return Err(Failure::Malformed);
    }
    let data = be_u32(fdst, 4).ok_or(Failure::Malformed)? as usize;
    let count = be_u32(fdst, 8).ok_or(Failure::Malformed)?;
    let start = be_u32(fdst, data).ok_or(Failure::Malformed)? as usize;
    let end = be_u32(fdst, data + 4).ok_or(Failure::Malformed)? as usize;
    if count == 0 || start > end || end > text_len {
        return Err(Failure::Malformed);
    }
    Ok((start, end))
}

#[derive(Debug, Clone, Copy)]
struct TagSpec {
    tag: u8,
    values: u8,
    mask: u8,
    end: bool,
}

/// The first two values of a tag.
type Values = [Option<u64>; 2];

#[derive(Debug, Default)]
pub(crate) struct Entry {
    label: Vec<u8>,
    fragments: Option<Values>,
    place: Option<Values>,
}

fn number(bytes: &[u8], at: &mut usize) -> Result<u64, Failure> {
    let mut value: u64 = 0;
    for _ in 0..9 {
        let byte = *bytes.get(*at).ok_or(Failure::Malformed)?;
        *at += 1;
        value = (value << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 != 0 {
            return Ok(value);
        }
    }
    Err(Failure::Malformed)
}

fn size(value: u64) -> Result<usize, Failure> {
    usize::try_from(value).map_err(|_| Failure::Malformed)
}

fn tag_table(header: &[u8]) -> Result<(usize, Vec<TagSpec>), Failure> {
    let start = be_u32(header, 4).ok_or(Failure::Malformed)? as usize;
    let tagx = header.get(start..).ok_or(Failure::Malformed)?;
    if !tagx.starts_with(b"TAGX") {
        return Err(Failure::Malformed);
    }
    let len = be_u32(tagx, 4).ok_or(Failure::Malformed)? as usize;
    let control = be_u32(tagx, 8).ok_or(Failure::Malformed)? as usize;
    let table = tagx.get(12..len).ok_or(Failure::Malformed)?;
    let (specs, _) = table.as_chunks::<4>();
    let specs = specs
        .iter()
        .map(|&[tag, values, mask, flags]| TagSpec {
            tag,
            values,
            mask,
            end: flags & 1 != 0,
        })
        .collect();
    Ok((control, specs))
}

fn entry(bytes: &[u8], control: usize, specs: &[TagSpec]) -> Result<Entry, Failure> {
    const UNITS_PER_SPEC: u64 = 100;
    const UNITS_PER_BYTE: u64 = 40;
    check_fuel(specs.len() as u64 * UNITS_PER_SPEC + bytes.len() as u64 * UNITS_PER_BYTE)?;
    let label_len = usize::from(*bytes.first().ok_or(Failure::Malformed)?);
    let label = bytes.get(1..1 + label_len).ok_or(Failure::Malformed)?;
    let controls = bytes
        .get(1 + label_len..1 + label_len + control)
        .ok_or(Failure::Malformed)?;
    let mut at = 1 + label_len + control;
    let mut counts = Vec::new();
    let mut control_index = 0;
    for spec in specs {
        if spec.end {
            control_index += 1;
            continue;
        }
        let byte = *controls.get(control_index).ok_or(Failure::Malformed)?;
        let value = byte & spec.mask;
        if value == 0 || spec.mask == 0 {
            continue;
        }
        let count = if value != spec.mask {
            Count::Groups(u64::from(value >> spec.mask.trailing_zeros()))
        } else if spec.mask.count_ones() > 1 {
            Count::Bytes(number(bytes, &mut at)?)
        } else {
            Count::Groups(1)
        };
        push(&mut counts, (spec.tag, spec.values, count))?;
    }
    let mut entry = Entry {
        label: label.to_vec(),
        ..Entry::default()
    };
    for (tag, values_per_group, count) in counts {
        let mut first = Values::default();
        let mut index = 0;
        let mut add = |value| {
            if let Some(slot) = first.get_mut(index) {
                *slot = Some(value);
            }
            index += 1;
        };
        match count {
            Count::Groups(groups) => {
                for _ in 0..groups * u64::from(values_per_group) {
                    add(number(bytes, &mut at)?);
                }
            }
            Count::Bytes(len) => {
                let end = at.checked_add(size(len)?).ok_or(Failure::Malformed)?;
                while at < end {
                    add(number(bytes, &mut at)?);
                }
            }
        }
        match tag {
            SKELETON_FRAGMENTS => entry.fragments.get_or_insert(first),
            POSITION_AND_LENGTH => entry.place.get_or_insert(first),
            _ => continue,
        };
    }
    Ok(entry)
}

enum Count {
    Groups(u64),
    Bytes(u64),
}

pub(crate) fn read_index(db: &PalmDb<'_>, first: usize) -> Result<Kept<Vec<Entry>>, Failure> {
    let header = db.record(first)?;
    if !header.starts_with(b"INDX") {
        return Err(Failure::Malformed);
    }
    let (control, specs) = tag_table(&header)?;
    let records = be_u32(&header, 24).ok_or(Failure::Malformed)?;
    if records > MAX_TABLE_RECORDS {
        return Err(Failure::Limit);
    }
    let mut entries = Kept::new(Vec::new());
    for number in 1..=records as usize {
        let record = db.record(first + number)?;
        if !record.starts_with(b"INDX") {
            return Err(Failure::Malformed);
        }
        let idxt = be_u32(&record, 20).ok_or(Failure::Malformed)? as usize;
        let count = be_u32(&record, 24).ok_or(Failure::Malformed)? as usize;
        if record.get(idxt..idxt + 4) != Some(b"IDXT") {
            return Err(Failure::Malformed);
        }
        if count > MAX_INDEX_ENTRIES - entries.len() {
            return Err(Failure::Limit);
        }
        for index in 0..count {
            let start =
                usize::from(be_u16(&record, idxt + 4 + 2 * index).ok_or(Failure::Malformed)?);
            let end = if index + 1 < count {
                usize::from(be_u16(&record, idxt + 6 + 2 * index).ok_or(Failure::Malformed)?)
            } else {
                idxt
            };
            let bytes = record.get(start..end).ok_or(Failure::Malformed)?;
            push(&mut entries, entry(bytes, control, &specs)?)?;
        }
    }
    Ok(entries)
}

fn position_and_length(entry: &Entry) -> Result<(usize, usize), Failure> {
    match entry.place {
        Some([Some(position), Some(len)]) => Ok((size(position)?, size(len)?)),
        _ => Err(Failure::Malformed),
    }
}

/// Puts `piece` into `file` at `at`.
fn insert_piece(file: &mut Vec<u8>, at: usize, piece: &[u8]) -> Result<(), Failure> {
    const UNITS_PER_BYTE: u64 = 20;
    let moved = file.len() - at;
    check_fuel(piece.len() as u64 * UNITS_PER_BYTE + moved as u64)?;
    if !has_room(file.try_reserve(piece.len())) {
        return Err(Failure::Limit);
    }
    file.splice(at..at, piece.iter().copied());
    Ok(())
}

pub(crate) fn files(
    text: &[u8],
    skeletons: &[Entry],
    fragments: &[Entry],
    each: &mut dyn FnMut(&[u8]) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let mut fragments = fragments.iter();
    for skeleton in skeletons {
        let Some([Some(count), _]) = skeleton.fragments else {
            return Err(Failure::Malformed);
        };
        let (start, len) = position_and_length(skeleton)?;
        let mut file = Vec::new();
        insert_piece(&mut file, 0, slice(text, start, len)?)?;
        let mut next = start + len;
        for _ in 0..count {
            let fragment = fragments.next().ok_or(Failure::Malformed)?;
            let insert = std::str::from_utf8(&fragment.label)
                .ok()
                .and_then(|label| label.parse::<usize>().ok())
                .ok_or(Failure::Malformed)?;
            let (_, len) = position_and_length(fragment)?;
            let piece = slice(text, next, len)?;
            let at = insert
                .checked_sub(start)
                .filter(|at| *at <= file.len())
                .ok_or(Failure::Malformed)?;
            insert_piece(&mut file, at, piece)?;
            next += len;
        }
        each(&file)?;
    }
    match fragments.next() {
        Some(_) => Err(Failure::Malformed),
        None => Ok(()),
    }
}

fn slice(text: &[u8], start: usize, len: usize) -> Result<&[u8], Failure> {
    start
        .checked_add(len)
        .and_then(|end| text.get(start..end))
        .ok_or(Failure::Malformed)
}

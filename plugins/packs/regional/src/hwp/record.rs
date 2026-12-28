use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::{Failure, proceed};

use crate::bytes::{index, u32_at};

const FIRST_TAG: u16 = 0x10;
pub(crate) const CHAR_SHAPE: u16 = FIRST_TAG + 5;
pub(crate) const NUMBERING: u16 = FIRST_TAG + 7;
pub(crate) const PARA_SHAPE: u16 = FIRST_TAG + 9;
pub(crate) const STYLE: u16 = FIRST_TAG + 10;
pub(crate) const DISTRIBUTE_DOC_DATA: u16 = FIRST_TAG + 12;
pub(crate) const PARA_HEADER: u16 = FIRST_TAG + 50;
pub(crate) const PARA_TEXT: u16 = FIRST_TAG + 51;
pub(crate) const PARA_CHAR_SHAPE: u16 = FIRST_TAG + 52;
pub(crate) const CTRL_HEADER: u16 = FIRST_TAG + 55;
pub(crate) const LIST_HEADER: u16 = FIRST_TAG + 56;
pub(crate) const TABLE: u16 = FIRST_TAG + 61;
pub(crate) const EQEDIT: u16 = FIRST_TAG + 72;

const MAX_RECORDS: usize = 1 << 20;
const LONG_SIZE: u32 = 0xFFF;
/// The measured fuel of a record with no data.
const UNITS_PER_RECORD: u64 = 230;
const RECORDS_PER_QUESTION: usize = 1 << 10;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Record<'a> {
    pub(crate) tag: u16,
    pub(crate) level: u16,
    pub(crate) data: &'a [u8],
}

pub(crate) fn take<'a>(bytes: &mut &'a [u8]) -> Option<Record<'a>> {
    let header = u32_at(bytes, 0)?;
    let (start, size) = match header >> 20 {
        LONG_SIZE => (8, u32_at(bytes, 4)?),
        size => (4, size),
    };
    let (data, rest) = bytes.get(start..)?.split_at_checked(index(size))?;
    *bytes = rest;
    Some(Record {
        tag: (header & 0x3FF) as u16,
        level: (header >> 10 & 0x3FF) as u16,
        data,
    })
}

pub(crate) fn records<'a>(mut bytes: &'a [u8], work: &Work) -> Result<Vec<Record<'a>>, Failure> {
    let mut records = Vec::new();
    while !bytes.is_empty() {
        if records.len() == MAX_RECORDS {
            return Err(Failure::Limit);
        }
        work.spend(1, UNITS_PER_RECORD)?;
        records.try_reserve(1).map_err(|_| Failure::Limit)?;
        records.push(take(&mut bytes).ok_or(Failure::Malformed)?);
    }
    Ok(records)
}

/// Gives the first record, the records below it, and the records after them. Without fuel,
/// this gives nothing and ends the run as [`proceed`] does.
pub(crate) fn split_tree<'r, 'a>(
    records: &'r [Record<'a>],
) -> Option<(Record<'a>, &'r [Record<'a>], &'r [Record<'a>])> {
    let (first, rest) = records.split_first()?;
    let mut end = 0;
    for part in rest.chunks(RECORDS_PER_QUESTION) {
        if !proceed(0) {
            return None;
        }
        let is_next = |record: &Record<'_>| record.level <= first.level;
        let below = part.iter().position(is_next);
        end += below.unwrap_or(part.len());
        if below.is_some() {
            break;
        }
    }
    let (below, after) = rest.split_at_checked(end)?;
    Some((*first, below, after))
}

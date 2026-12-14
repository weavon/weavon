//! The central directory header of a copied ZIP entry at a new offset
//! (APPNOTE.TXT 4.3.12 and 4.5.3).

const CENTRAL_LEN: usize = 46;
const VERSION_NEEDED_AT: usize = 6;
const COMPRESSED_AT: usize = 20;
const UNCOMPRESSED_AT: usize = 24;
const NAME_LEN_AT: usize = 28;
const EXTRA_LEN_AT: usize = 30;
const OFFSET_AT: usize = 42;
const ZIP64_ID: u16 = 0x0001;
const ZIP64_VERSION: u16 = 45;
const SENTINEL: u32 = u32::MAX;

/// Returns the central header `old` with the local header offset `offset`,
/// as the archive writer makes it for a copy. Only the offset changes. A
/// header whose offset is in the ZIP64 extra field gets the new offset
/// there. A header with a 4-byte offset gets the new offset there when it
/// fits, and otherwise the writer moves it into the ZIP64 extra field.
/// Returns `None` when `old` is not a valid central header.
pub(super) fn moved(old: &[u8], offset: u64) -> Option<Vec<u8>> {
    let sizes = [u32_at(old, COMPRESSED_AT)?, u32_at(old, UNCOMPRESSED_AT)?];
    let sizes_in_zip64 = 8 * sizes.iter().filter(|&&size| size == SENTINEL).count();
    let extra_start = CENTRAL_LEN.checked_add(usize::from(u16_at(old, NAME_LEN_AT)?))?;
    let extra_end = extra_start.checked_add(usize::from(u16_at(old, EXTRA_LEN_AT)?))?;
    let extra = old.get(extra_start..extra_end)?;
    let zip64 = field(extra, ZIP64_ID);
    let mut header = old.to_vec();
    if u32_at(old, OFFSET_AT)? == SENTINEL {
        let values = zip64?;
        let at = extra_start + values.start + sizes_in_zip64;
        if at + 8 > extra_start + values.end {
            return None;
        }
        header
            .get_mut(at..at + 8)?
            .copy_from_slice(&offset.to_le_bytes());
        return Some(header);
    }
    if let Ok(fixed) = u32::try_from(offset)
        && fixed != SENTINEL
    {
        header
            .get_mut(OFFSET_AT..OFFSET_AT + 4)?
            .copy_from_slice(&fixed.to_le_bytes());
        return Some(header);
    }
    let (before, values, after) = match zip64 {
        Some(values) => (
            extra.get(..values.start.checked_sub(4)?)?,
            extra.get(values.clone())?,
            extra.get(values.end..)?,
        ),
        None => (extra, &[][..], &[][..]),
    };
    let mut record = values.get(..sizes_in_zip64)?.to_vec();
    record.extend_from_slice(&offset.to_le_bytes());
    record.extend_from_slice(values.get(sizes_in_zip64..)?);
    let record_len = u16::try_from(record.len()).ok()?;
    let extra_len = u16::try_from(before.len() + 4 + record.len() + after.len()).ok()?;
    let needed = u16_at(old, VERSION_NEEDED_AT)?.max(ZIP64_VERSION);
    header.truncate(extra_start);
    header
        .get_mut(VERSION_NEEDED_AT..VERSION_NEEDED_AT + 2)?
        .copy_from_slice(&needed.to_le_bytes());
    header
        .get_mut(EXTRA_LEN_AT..EXTRA_LEN_AT + 2)?
        .copy_from_slice(&extra_len.to_le_bytes());
    header
        .get_mut(OFFSET_AT..OFFSET_AT + 4)?
        .copy_from_slice(&SENTINEL.to_le_bytes());
    header.extend_from_slice(before);
    header.extend_from_slice(&ZIP64_ID.to_le_bytes());
    header.extend_from_slice(&record_len.to_le_bytes());
    header.extend_from_slice(&record);
    header.extend_from_slice(after);
    header.extend_from_slice(old.get(extra_end..)?);
    Some(header)
}

/// Returns the range of the data of the extra field `id` in `extra`.
fn field(extra: &[u8], id: u16) -> Option<std::ops::Range<usize>> {
    let mut at = 0;
    while at + 4 <= extra.len() {
        let len = usize::from(u16_at(extra, at + 2)?);
        let data = at + 4..at + 4 + len;
        if data.end > extra.len() {
            return None;
        }
        if u16_at(extra, at)? == id {
            return Some(data);
        }
        at = data.end;
    }
    None
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests;

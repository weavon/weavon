use super::*;

pub(in crate::zip) fn any_entry(raw: &[u8]) -> Entry<'_> {
    Entry {
        raw,
        central_header: &[],
        name: None,
        flags: kani::any(),
        method: kani::any(),
        time: kani::any(),
        date: kani::any(),
        crc: kani::any(),
        compressed: kani::any(),
        uncompressed: kani::any(),
        header_start: kani::any(),
        end: kani::any(),
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn an_extra_field_range_is_the_data_of_a_field_with_the_id() {
    let bytes: [u8; 12] = kani::any();
    let len: usize = kani::any_where(|len| *len <= bytes.len());
    let extra = &bytes[..len];
    let id: u16 = kani::any();
    if let Some(range) = extra_field_range(extra, id) {
        assert!(range.start >= 4 && range.start <= range.end && range.end <= len);
        assert!(le_u16(extra, range.start - 4) == Some(id));
        assert!(le_u16(extra, range.start - 2) == Some(range.len() as u16));
    }
}

const TAIL: usize = ZIP64_EOCD_LEN + ZIP64_LOCATOR_LEN + EOCD_LEN;
const FILE: usize = TAIL + 2;

#[kani::proof]
#[kani::unwind(6)]
fn an_end_record_gives_a_directory_inside_the_file_before_the_record() {
    let bytes: [u8; FILE] = kani::any();
    let eocd: usize = kani::any_where(|at| *at <= FILE - EOCD_LEN);
    let Some(record) = EndRecord::read(&bytes, eocd) else {
        return;
    };
    assert!(record.directory_end <= eocd);
    assert!(record.largest_count >= record.count);
    if record.directory_end != eocd {
        assert!(record.directory_end + ZIP64_EOCD_LEN + ZIP64_LOCATOR_LEN <= eocd);
    }
    if let Some((directory, start, prefix)) = record.directory(&bytes) {
        assert!(directory.len() as u64 == record.size);
        assert!(start as usize + directory.len() == record.directory_end);
        assert!(directory.as_ptr() as usize - bytes.as_ptr() as usize == start as usize);
        assert!(u128::from(prefix) + u128::from(record.offset) == u128::from(start));
    }
}

const HEADER: usize = CENTRAL_LEN + 14;

/// The entry has an empty UTF-8 name, because the solver does not finish on
/// the text check of a name.
#[kani::proof]
#[kani::unwind(5)]
fn a_central_entry_stays_in_the_directory_and_its_offset_does_not_wrap() {
    let mut bytes: [u8; HEADER] = kani::any();
    let prefix: u64 = kani::any();
    bytes[8..10].copy_from_slice(&FLAG_UTF8.to_le_bytes());
    bytes[28..30].fill(0);
    let mut fields = Fields { rest: &bytes };
    let Some(entry) = parse_central_entry(&mut fields, prefix) else {
        return;
    };
    assert!(entry.header_start >= prefix);
    assert!(entry.central_header.len() >= CENTRAL_LEN);
    assert!(entry.central_header.len() + fields.rest.len() == HEADER);
    assert!(entry.central_header.as_ptr() == bytes.as_ptr());
    assert!(entry.raw.as_ptr() as usize == bytes.as_ptr() as usize + CENTRAL_LEN);
}

/// Two entries reach each branch, and the solver does not finish the sort of
/// three.
#[kani::proof]
#[kani::unwind(5)]
#[kani::solver(kissat)]
fn two_entries_share_no_byte_and_none_reaches_the_directory() {
    let mut entries = [any_entry(&[]), any_entry(&[])];
    let [first, second] = entries.map(|entry| entry.header_start);
    let directory_start: u64 = kani::any();
    set_entry_ends(&mut entries, directory_start);
    let [a, b] = entries;
    assert!(a.header_start == first && b.header_start == second);
    let at: u64 = kani::any();
    let holds = |entry: Entry<'_>| entry.header_start <= at && at < entry.end;
    assert!(!(holds(a) && holds(b)));
    assert!(!(holds(a) || holds(b)) || at < directory_start);
}

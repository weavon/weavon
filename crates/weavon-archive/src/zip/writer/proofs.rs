use super::super::directory::parse_central_entry;
use super::super::{CENTRAL_LEN, Fields};
use super::*;

/// A slice has at most `isize::MAX` bytes.
#[kani::proof]
fn the_deflate_bound_of_a_slice_does_not_wrap() {
    let len: u64 = kani::any_where(|len| *len <= isize::MAX as u64);
    assert!(deflate_bound(len) > len);
}

fn assert_central_header_keeps_its_values(record: &Record) {
    let mut out = Vec::with_capacity(CENTRAL_LEN + 1 + 4 + 24);
    record.central_header(b"a", 1, &mut out);
    let mut fields = Fields { rest: &out };
    let Some(entry) = parse_central_entry(&mut fields, 0) else {
        unreachable!("a reader accepts each header of the writer");
    };
    assert!(fields.rest.is_empty());
    assert!(le_u32(entry.central_header, 38) == Some(record.external_attr));
    assert!(entry.compressed == record.compressed);
    assert!(entry.uncompressed == record.uncompressed);
    assert!(entry.header_start == record.offset);
}

fn any_record(zip64_sizes: bool) -> Record {
    let sizes: [u64; 2] = kani::any();
    kani::assume(zip64_sizes || (sizes[0] < SENTINEL32 && sizes[1] < SENTINEL32));
    Record {
        method: kani::any(),
        flags: FLAG_UTF8,
        time: kani::any(),
        date: kani::any(),
        crc: kani::any(),
        compressed: sizes[0],
        uncompressed: sizes[1],
        offset: kani::any(),
        external_attr: kani::any(),
        zip64_sizes,
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn a_central_header_with_zip64_sizes_keeps_its_values() {
    assert_central_header_keeps_its_values(&any_record(true));
}

#[kani::proof]
#[kani::unwind(5)]
fn a_central_header_with_short_sizes_keeps_its_values() {
    assert_central_header_keeps_its_values(&any_record(false));
}

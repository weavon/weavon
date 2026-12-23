use super::super::directory::proofs::any_entry;
use super::*;

#[kani::proof]
fn a_buffer_step_never_grows_past_the_declared_size_or_the_read_cap() {
    let (len, needed): (usize, usize) = (kani::any(), kani::any());
    let (declared, read_cap): (u64, u64) = (kani::any(), kani::any());
    if let Some(extra) = next_zip_buffer_extra(len, needed, declared, read_cap) {
        assert!(extra >= needed);
        let end = len as u128 + extra as u128;
        assert!(extra == 0 || end <= u128::from(declared.min(read_cap)));
    }
}

const RECORD: usize = 40;

#[kani::proof]
#[kani::unwind(6)]
fn a_local_record_stays_between_its_header_and_the_next_entry() {
    let bytes: [u8; RECORD] = kani::any();
    let name: [u8; 2] = kani::any();
    let entry = any_entry(&name);
    let Ok(record) = local_record(&bytes, &entry) else {
        return;
    };
    let (start, end) = (entry.header_start as usize, entry.end as usize);
    assert!(start <= end && end <= RECORD);
    assert!(record.data.len() as u64 == entry.compressed);
    let base = bytes.as_ptr() as usize;
    assert!(record.header.as_ptr() as usize == base + start);
    let data = record.data.as_ptr() as usize;
    assert!(data == base + start + record.header.len());
    assert!(record.after_data.as_ptr() as usize == data + record.data.len());
    assert!(record.header.len() + record.data.len() + record.after_data.len() == end - start);
}

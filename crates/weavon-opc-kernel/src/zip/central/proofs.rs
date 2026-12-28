use super::*;

const NAME: usize = 2;
const PLAIN: usize = FIXED + NAME;

/// A header with any fields, and a name and an extra field of a fixed length.
fn any_header<const LEN: usize>() -> [u8; LEN] {
    let mut header: [u8; LEN] = kani::any();
    let extra_len = (LEN - PLAIN) as u8;
    header[28..34].copy_from_slice(&[NAME as u8, 0, extra_len, 0, 0, 0]);
    header
}

/// The byte at `at` of the full header, without a copy of the parts.
fn byte(header: &MovedHeader<'_>, mut at: usize) -> Option<u8> {
    for part in header.parts() {
        if at < part.len() {
            return Some(part[at]);
        }
        at -= part.len();
    }
    None
}

#[kani::proof]
#[kani::unwind(7)]
fn a_zip64_offset_is_eight_bytes_inside_the_extra_field() {
    let header: [u8; PLAIN + 24] = any_header();
    let sentinel = u32le(&header, OFFSET) == u32::MAX;
    match CentralHeader::parse(&header) {
        Some(CentralHeader { wide: None, .. }) => assert!(!sentinel),
        Some(CentralHeader { wide: Some(at), .. }) => {
            assert!(sentinel && at >= PLAIN + 4 && at + 8 <= header.len());
        }
        None => assert!(sentinel),
    }
}

fn assert_only_the_slot_changes(old: CentralHeader<'_>, changed: Range<usize>, offset: u64) {
    let Some(new) = old.at(offset) else {
        unreachable!("the slot is inside the header");
    };
    let at: usize = kani::any_where(|at| *at <= old.bytes.len());
    let expected = if changed.contains(&at) {
        Some(offset.to_le_bytes()[at - changed.start])
    } else {
        old.bytes.get(at).copied()
    };
    assert!(byte(&new, at) == expected);
}

#[kani::proof]
#[kani::unwind(7)]
fn a_fixed_offset_changes_only_its_four_bytes() {
    let header: [u8; PLAIN + 12] = kani::any();
    let old = CentralHeader {
        bytes: &header,
        extra_start: PLAIN,
        extra_end: PLAIN + 12,
        sizes: 0,
        wide: None,
    };
    let offset = kani::any_where(|offset| *offset < u64::from(u32::MAX));
    assert_only_the_slot_changes(old, OFFSET..OFFSET + 4, offset);
}

#[kani::proof]
#[kani::unwind(7)]
fn a_zip64_offset_changes_only_its_eight_bytes() {
    let header: [u8; PLAIN + 12] = kani::any();
    let at = kani::any_where(|at| (PLAIN..=PLAIN + 4).contains(at));
    let old = CentralHeader {
        bytes: &header,
        extra_start: PLAIN,
        extra_end: PLAIN + 12,
        sizes: 0,
        wide: Some(at),
    };
    assert_only_the_slot_changes(old, at..at + 8, kani::any());
}

/// The two sizes are zero, because the solver does not finish on any sizes.
#[kani::proof]
#[kani::unwind(7)]
fn a_new_zip64_offset_keeps_the_name_and_the_other_fields() {
    let mut header: [u8; PLAIN] = any_header();
    header[PACKED_SIZE..SIZE + 4].fill(0);
    header[OFFSET..].fill(0);
    let offset = kani::any_where(|offset| *offset >= u64::from(u32::MAX));
    let Some(new) = CentralHeader::parse(&header).and_then(|old| old.at(offset)) else {
        unreachable!("the header has room for the field");
    };
    let at: usize = kani::any_where(|at| *at < PLAIN + 12);
    let version = u16::from_le_bytes([header[6], header[7]]).max(45);
    let expected = match at {
        6 | 7 => version.to_le_bytes()[at - 6],
        EXTRA_LENGTH => 12,
        31 => 0,
        OFFSET..=45 => 0xFF,
        ..PLAIN => header[at],
        _ if at < PLAIN + 4 => [1, 0, 8, 0][at - PLAIN],
        _ => offset.to_le_bytes()[at - PLAIN - 4],
    };
    assert!(byte(&new, at) == Some(expected));
    assert!(byte(&new, PLAIN + 12).is_none());
}

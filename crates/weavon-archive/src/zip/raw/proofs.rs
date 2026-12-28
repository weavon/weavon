use std::ops::Range;

use super::*;

const NAME: usize = 2;
const PLAIN: usize = CENTRAL_LEN + NAME;

/// A central header with any fields, and a name and an extra field of a fixed
/// length.
fn any_central<const LEN: usize>() -> [u8; LEN] {
    let mut central: [u8; LEN] = kani::any();
    let extra_len = (LEN - PLAIN) as u8;
    central[28..34].copy_from_slice(&[NAME as u8, 0, extra_len, 0, 0, 0]);
    central
}

fn raw_entry(central_header: &[u8], offset_slot: OffsetSlot) -> RawEntry<'_> {
    RawEntry {
        name: &[],
        local_header: &[],
        data: &[],
        data_descriptor: None,
        central_header,
        local_header_offset: 0,
        flags: 0,
        method: STORED,
        uncompressed: 0,
        offset_slot,
    }
}

#[kani::proof]
#[kani::unwind(7)]
fn a_zip64_offset_slot_is_eight_bytes_inside_the_extra_field() {
    let central: [u8; PLAIN + 24] = any_central();
    let sentinel = le_u32(&central, LOCAL_HEADER_OFFSET_AT) == Some(u32::MAX);
    assert!(match offset_slot(&central) {
        Some(OffsetSlot::Fixed) => !sentinel,
        Some(OffsetSlot::Zip64At(at)) => {
            sentinel && at >= PLAIN + 4 && at + 8 <= central.len()
        }
        None => sentinel,
    });
}

fn assert_copy_changes_only(slot: OffsetSlot, changed: Range<usize>, offset: u64) {
    let central: [u8; PLAIN + 12] = kani::any();
    let Ok(copy) = raw_entry(&central, slot).central_header_at(offset) else {
        unreachable!("the slot is inside the header");
    };
    assert!(copy.len() == central.len());
    let at: usize = kani::any_where(|at| *at < central.len());
    if changed.contains(&at) {
        assert!(copy[at] == offset.to_le_bytes()[at - changed.start]);
    } else {
        assert!(copy[at] == central[at]);
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn a_fixed_offset_changes_only_its_four_bytes() {
    let offset = kani::any_where(|offset| *offset < SENTINEL32);
    let at = LOCAL_HEADER_OFFSET_AT;
    assert_copy_changes_only(OffsetSlot::Fixed, at..at + 4, offset);
}

#[kani::proof]
#[kani::unwind(5)]
fn a_zip64_offset_changes_only_its_eight_bytes() {
    let at = kani::any_where(|at| (PLAIN..=PLAIN + 4).contains(at));
    assert_copy_changes_only(OffsetSlot::Zip64At(at), at..at + 8, kani::any());
}

/// The two sizes are zero, because the solver does not finish on any sizes.
#[kani::proof]
#[kani::unwind(5)]
fn a_new_zip64_offset_keeps_the_name_and_the_other_fields() {
    let mut central: [u8; PLAIN] = any_central();
    central[SIZES_AT..SIZES_AT + 8].fill(0);
    let offset: u64 = kani::any();
    let Some(copy) = raw_entry(&central, OffsetSlot::Fixed).with_zip64_offset(offset) else {
        unreachable!("the header has room for the field");
    };
    assert!(copy.len() == PLAIN + 12);
    let at: usize = kani::any_where(|at| *at < copy.len());
    let version_needed = u16::from_le_bytes([central[6], central[7]]).max(45);
    let field = [1, 0, 8, 0];
    let expected = match at {
        VERSION_NEEDED_AT | 7 => version_needed.to_le_bytes()[at - VERSION_NEEDED_AT],
        EXTRA_LEN_AT => 12,
        31 => 0,
        LOCAL_HEADER_OFFSET_AT..=45 => 0xFF,
        ..PLAIN => central[at],
        _ if at < PLAIN + 4 => field[at - PLAIN],
        _ => offset.to_le_bytes()[at - PLAIN - 4],
    };
    assert!(copy[at] == expected);
}

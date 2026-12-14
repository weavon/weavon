use super::*;

const NAME: &[u8] = b"a.xml";

fn extra_field(id: u16, data: &[u8]) -> Vec<u8> {
    let len = u16::try_from(data.len()).unwrap();
    [&id.to_le_bytes()[..], &len.to_le_bytes(), data].concat()
}

/// A central header with the version needed 20, the sizes `sizes`, the
/// offset `offset`, the extra field `extra`, and the comment `comment`.
fn header(sizes: [u32; 2], offset: u32, extra: &[u8], comment: &[u8]) -> Vec<u8> {
    let len = |bytes: &[u8]| u16::try_from(bytes.len()).unwrap().to_le_bytes();
    [
        &0x0201_4b50u32.to_le_bytes()[..],
        &20u16.to_le_bytes(),
        &20u16.to_le_bytes(),
        &[0; 12],
        &sizes[0].to_le_bytes(),
        &sizes[1].to_le_bytes(),
        &len(NAME),
        &len(extra),
        &len(comment),
        &[0; 8],
        &offset.to_le_bytes(),
        NAME,
        extra,
        comment,
    ]
    .concat()
}

#[test]
fn a_four_byte_offset_changes_and_a_comment_with_the_same_bytes_stays() {
    let comment = 0x10u64.to_le_bytes();
    let old = header([4, 4], 0x10, &[], &comment);
    assert_eq!(moved(&old, 0x20), Some(header([4, 4], 0x20, &[], &comment)));
}

#[test]
fn an_offset_in_the_zip64_field_changes_after_the_sizes_it_holds() {
    let zip64 = |offset: u64| {
        let values = [&7u64.to_le_bytes()[..], &offset.to_le_bytes(), &[0; 4]].concat();
        extra_field(ZIP64_ID, &values)
    };
    let old = header([4, SENTINEL], SENTINEL, &zip64(0x10), b"");
    assert_eq!(
        moved(&old, 0x20),
        Some(header([4, SENTINEL], SENTINEL, &zip64(0x20), b""))
    );
}

#[test]
fn an_offset_past_four_gigabytes_moves_into_a_new_zip64_field() {
    let time = extra_field(0x5455, &[1, 2, 3, 4, 5]);
    let old = header([4, 4], 0x10, &time, b"note");
    let offset = 5u64 << 32;
    let mut expected = header(
        [4, 4],
        SENTINEL,
        &[time, extra_field(ZIP64_ID, &offset.to_le_bytes())].concat(),
        b"note",
    );
    expected
        .get_mut(VERSION_NEEDED_AT..VERSION_NEEDED_AT + 2)
        .unwrap()
        .copy_from_slice(&ZIP64_VERSION.to_le_bytes());
    assert_eq!(moved(&old, offset), Some(expected));
}

#[test]
fn an_offset_past_four_gigabytes_joins_a_zip64_field_after_its_sizes() {
    let size = 6u64 << 32;
    let old = header(
        [4, SENTINEL],
        0x10,
        &extra_field(ZIP64_ID, &size.to_le_bytes()),
        b"",
    );
    let offset = 5u64 << 32;
    let values = [size.to_le_bytes(), offset.to_le_bytes()].concat();
    let mut expected = header(
        [4, SENTINEL],
        SENTINEL,
        &extra_field(ZIP64_ID, &values),
        b"",
    );
    expected
        .get_mut(VERSION_NEEDED_AT..VERSION_NEEDED_AT + 2)
        .unwrap()
        .copy_from_slice(&ZIP64_VERSION.to_le_bytes());
    assert_eq!(moved(&old, offset), Some(expected));
}

#[test]
fn a_zip64_offset_with_no_room_in_the_field_is_not_a_header() {
    let old = header([4, 4], SENTINEL, &extra_field(ZIP64_ID, &[0; 4]), b"");
    assert_eq!(moved(&old, 0x20), None);
    assert_eq!(moved(&old[..40], 0x20), None);
}

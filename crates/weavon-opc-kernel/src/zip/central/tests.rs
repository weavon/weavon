use super::*;
use alloc::vec::Vec;

const NAME: &[u8] = b"a.xml";
const SENTINEL: u32 = u32::MAX;
const TIME: &[u8] = &[0x55, 0x54, 5, 0, 1, 2, 3, 4, 5];

fn zip64(values: &[u64]) -> Vec<u8> {
    let mut field = [1, 0, 8 * values.len() as u8, 0].to_vec();
    field.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    field
}

/// `sizes` has the compressed size and then the uncompressed size, as in the header.
fn header(version: u16, sizes: [u32; 2], offset: u32, extra: &[u8], comment: &[u8]) -> Vec<u8> {
    let len = |bytes: &[u8]| (bytes.len() as u16).to_le_bytes();
    [
        &b"PK\x01\x02\x14\x03"[..],
        &version.to_le_bytes(),
        &[8, 8, 8, 0, 1, 2, 3, 4, 5, 6, 7, 8],
        &sizes[0].to_le_bytes(),
        &sizes[1].to_le_bytes(),
        &len(NAME),
        &len(extra),
        &len(comment),
        &[0, 0, 1, 0, 9, 0, 0xA4, 0x81],
        &offset.to_le_bytes(),
        NAME,
        extra,
        comment,
    ]
    .concat()
}

fn moved(old: &[u8], offset: u64) -> Option<Vec<u8>> {
    Some(CentralHeader::parse(old)?.at(offset)?.parts().concat())
}

fn is_copy(old: &[u8], new: &[u8]) -> bool {
    let (Some(old), Some(new)) = (CentralHeader::parse(old), CentralHeader::parse(new)) else {
        return false;
    };
    old.is_copied_by(&new)
}

/// Each case has a header, an offset, and the header that a writer must give.
fn cases() -> Vec<(Vec<u8>, u64, Vec<u8>)> {
    let far = 5u64 << 32;
    let size = 6u64 << 32;
    let comment = 0x10u64.to_le_bytes();
    let old = |extra: &[u8]| header(20, [4, 4], 0x10, extra, b"note");
    let new = |extra: &[&[u8]]| header(45, [4, 4], SENTINEL, &extra.concat(), b"note");
    let limit = u64::from(SENTINEL);
    [
        (
            header(20, [4, 4], 0x10, b"", &comment),
            0x20,
            header(20, [4, 4], 0x20, b"", &comment),
        ),
        (
            old(TIME),
            limit - 1,
            header(20, [4, 4], SENTINEL - 1, TIME, b"note"),
        ),
        (old(b""), limit, new(&[&zip64(&[limit])])),
        (old(TIME), limit + 1, new(&[TIME, &zip64(&[limit + 1])])),
        (old(TIME), far, new(&[TIME, &zip64(&[far])])),
        (
            old(&[&zip64(&[]), TIME].concat()),
            far,
            new(&[&zip64(&[far]), TIME]),
        ),
        (
            header(20, [4, SENTINEL], 0x10, &zip64(&[size]), b""),
            far,
            header(45, [4, SENTINEL], SENTINEL, &zip64(&[size, far]), b""),
        ),
        (
            header(
                63,
                [SENTINEL; 2],
                0x10,
                &[TIME, &zip64(&[size, 7]), TIME].concat(),
                b"",
            ),
            far,
            header(
                63,
                [SENTINEL; 2],
                SENTINEL,
                &[TIME, &zip64(&[size, 7, far]), TIME].concat(),
                b"",
            ),
        ),
        (
            header(45, [SENTINEL, 4], SENTINEL, &zip64(&[7, far]), b"note"),
            0x20,
            header(45, [SENTINEL, 4], SENTINEL, &zip64(&[7, 0x20]), b"note"),
        ),
    ]
    .to_vec()
}

#[test]
fn a_new_offset_gives_the_expected_header() {
    for (i, (old, offset, new)) in cases().into_iter().enumerate() {
        assert_eq!(moved(&old, offset), Some(new), "case {i}");
    }
}

#[test]
fn an_offset_goes_after_the_sizes_and_before_the_disk_number() {
    let far = 5u64 << 32;
    let with_disk = |values: &[u64]| {
        let mut field = zip64(values);
        field[2] += 4;
        [field, [0; 4].to_vec()].concat()
    };
    let disk = |mut header: Vec<u8>| {
        header[34..36].fill(0xFF);
        header
    };
    let old = disk(header(20, [4, SENTINEL], 0x10, &with_disk(&[7]), b""));
    let new = disk(header(
        45,
        [4, SENTINEL],
        SENTINEL,
        &with_disk(&[7, far]),
        b"",
    ));
    assert_eq!(moved(&old, far).as_ref(), Some(&new));
    assert!(is_copy(&old, &new));
    let near = disk(header(
        45,
        [4, SENTINEL],
        SENTINEL,
        &with_disk(&[7, 0x20]),
        b"",
    ));
    assert_eq!(moved(&new, 0x20), Some(near));
}

#[test]
fn the_comparison_accepts_only_another_offset() {
    for (i, (old, _, new)) in cases().into_iter().enumerate() {
        assert!(is_copy(&old, &new), "case {i}");
        assert!(is_copy(&old, &old), "case {i}");
        let slot = CentralHeader::parse(&new).unwrap();
        let slot = slot.wide.map_or(OFFSET..OFFSET + 4, |at| at..at + 8);
        for at in 0..new.len() {
            let mut other = new.clone();
            other[at] ^= 0x40;
            let expected = slot.contains(&at);
            assert_eq!(is_copy(&old, &other), expected, "case {i}, byte {at}");
        }
        for end in 0..new.len() {
            assert!(!is_copy(&old, &new[..end]), "case {i}, end {end}");
        }
    }
}

#[test]
fn a_copy_cannot_lose_its_zip64_offset_or_raise_its_version() {
    let wide = header(45, [4, 4], SENTINEL, &zip64(&[0x10]), b"");
    let narrow = header(45, [4, 4], 0x10, b"", b"");
    assert!(!is_copy(&wide, &narrow));
    assert!(is_copy(&narrow, &wide));
    let old = header(20, [4, 4], 0x10, b"", b"");
    let raised = header(45, [4, 4], 0x10, b"", b"");
    assert!(!is_copy(&old, &raised));
    let not_raised = header(20, [4, 4], SENTINEL, &zip64(&[0x10]), b"");
    assert!(!is_copy(&old, &not_raised));
}

#[test]
fn a_header_with_no_room_for_the_offset_does_not_move() {
    let far = 5u64 << 32;
    let short = [1, 0, 4, 0, 0, 0, 0, 0];
    assert!(CentralHeader::parse(&header(45, [4, 4], SENTINEL, &short, b"")).is_none());
    assert!(CentralHeader::parse(&header(45, [4, 4], SENTINEL, TIME, b"")).is_none());
    let old = header(20, [4, 4], 0x10, TIME, b"");
    for end in 0..FIXED + NAME.len() + TIME.len() {
        assert!(CentralHeader::parse(&old[..end]).is_none(), "{end}");
    }
    for extra in [
        &header(20, [4, SENTINEL], 0x10, b"", b""),
        &header(20, [4, SENTINEL], 0x10, &short, b"a comment"),
        &header(20, [4, 4], 0x10, &[0x55, 0x54, 9, 0, 1], b""),
        &header(20, [4, 4], 0x10, &[0x55], b""),
    ] {
        assert!(moved(extra, 0x20).is_some());
        assert!(moved(extra, far).is_none());
    }
    let mut full = [0x55, 0x54, 0, 0].to_vec();
    full.resize(usize::from(u16::MAX) - 11, 0);
    let len = (full.len() - 4) as u16;
    full[2..4].copy_from_slice(&len.to_le_bytes());
    let largest = header(20, [4, 4], 0x10, &full[..], b"");
    assert!(moved(&largest, 0x20).is_some());
    assert!(moved(&largest, far).is_none());
}

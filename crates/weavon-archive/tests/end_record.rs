//! Which end record describes an archive, and what [`Archive::open`] does
//! when the records at the end of the file disagree.

#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]

use std::ops::Range;

use flate2::Crc;
use weavon_archive::zip::{Archive, ArchiveError, ArchiveLimits, ArchiveOverlay, ArchiveWriter};

const END_LEN: usize = 22;
const LOCATOR_LEN: usize = 20;
const RECORD_LEN: usize = 56;

fn little_endian(fields: &[(usize, u64)]) -> Vec<u8> {
    fields
        .iter()
        .flat_map(|&(len, value)| value.to_le_bytes().into_iter().take(len))
        .collect()
}

#[derive(Clone, Copy)]
struct Directory {
    count: u64,
    size: u64,
    offset: u64,
}

const SENTINELS: Directory = Directory {
    count: 0xFFFF,
    size: 0xFFFF_FFFF,
    offset: 0xFFFF_FFFF,
};

fn end_record(directory: Directory, comment: &[u8]) -> Vec<u8> {
    let Directory {
        count,
        size,
        offset,
    } = directory;
    let mut out = b"PK\x05\x06".to_vec();
    out.extend(little_endian(&[
        (2, 0),
        (2, 0),
        (2, count),
        (2, count),
        (4, size),
        (4, offset),
        (2, comment.len() as u64),
    ]));
    out.extend(comment);
    out
}

fn zip64_record(directory: Directory) -> Vec<u8> {
    let Directory {
        count,
        size,
        offset,
    } = directory;
    let mut out = b"PK\x06\x06".to_vec();
    out.extend(little_endian(&[
        (8, 44),
        (2, 45),
        (2, 45),
        (4, 0),
        (4, 0),
        (8, count),
        (8, count),
        (8, size),
        (8, offset),
    ]));
    out
}

fn zip64_locator(record: usize) -> Vec<u8> {
    let mut out = b"PK\x06\x07".to_vec();
    out.extend(little_endian(&[(4, 0), (8, record as u64), (4, 1)]));
    out
}

fn header(signature: &[u8; 4], name: &str, data: &[u8]) -> Vec<u8> {
    let mut crc = Crc::new();
    crc.update(data);
    let len = data.len() as u64;
    let mut out = signature.to_vec();
    if signature == b"PK\x01\x02" {
        out.extend(little_endian(&[(2, 10)]));
    }
    out.extend(little_endian(&[
        (2, 10),
        (2, 0),
        (2, 0),
        (2, 0),
        (2, 33),
        (4, u64::from(crc.sum())),
        (4, len),
        (4, len),
        (2, name.len() as u64),
        (2, 0),
    ]));
    out
}

fn local_record(name: &str, data: &[u8]) -> Vec<u8> {
    let header = header(b"PK\x03\x04", name, data);
    [&header, name.as_bytes(), data].concat()
}

fn central_header(name: &str, data: &[u8], offset: usize, comment: &[u8]) -> Vec<u8> {
    let mut out = header(b"PK\x01\x02", name, data);
    out.extend(little_endian(&[
        (2, comment.len() as u64),
        (2, 0),
        (2, 0),
        (4, 0),
        (4, offset as u64),
    ]));
    [&out, name.as_bytes(), comment].concat()
}

struct TwoDirectories {
    prefix: &'static [u8],
    inner_count: u64,
    end: fn(Directory) -> Vec<u8>,
}

impl TwoDirectories {
    fn build(&self) -> Vec<u8> {
        let data_at = self.prefix.len() + local_record("outer.txt", b"").len();
        let inner_local = local_record("inner.txt", b"inner");
        let inner_central = central_header("inner.txt", b"inner", data_at, b"");
        let inner = Directory {
            count: self.inner_count,
            size: inner_central.len() as u64,
            offset: (data_at + inner_local.len()) as u64,
        };
        let data = [inner_local, inner_central, zip64_record(inner)].concat();
        let locator = zip64_locator(data_at + data.len() - RECORD_LEN);
        let local = local_record("outer.txt", &data);
        let central = central_header("outer.txt", &data, 0, &locator);
        let outer = Directory {
            count: 1,
            size: central.len() as u64,
            offset: local.len() as u64,
        };
        [self.prefix, &local, &central, &(self.end)(outer)].concat()
    }
}

fn limits(max_entries: usize) -> ArchiveLimits {
    ArchiveLimits {
        max_entries,
        ..ArchiveLimits::default()
    }
}

fn names(bytes: &[u8], limits: ArchiveLimits) -> Result<Vec<String>, ArchiveError> {
    let archive = Archive::open(bytes, limits)?;
    Ok(archive.entry_names().into_iter().map(Into::into).collect())
}

fn changed(bytes: &[u8], at: usize, new: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[at..at + new.len()].copy_from_slice(new);
    out
}

const PLAIN: TwoDirectories = TwoDirectories {
    prefix: b"",
    inner_count: 1,
    end: |outer| end_record(outer, b""),
};

#[test]
fn an_archive_with_two_directories_does_not_open() {
    let sentinels_after_an_own_zip64_record = TwoDirectories {
        end: |outer| {
            let central_end = (outer.offset + outer.size) as usize;
            let inner_record = central_end - outer.size as usize - RECORD_LEN;
            [
                zip64_record(outer),
                zip64_locator(inner_record),
                end_record(SENTINELS, b""),
            ]
            .concat()
        },
        ..PLAIN
    };
    for (case, archive) in [
        ("same count", PLAIN),
        (
            "larger count",
            TwoDirectories {
                inner_count: 500,
                ..PLAIN
            },
        ),
        (
            "no entries",
            TwoDirectories {
                prefix: b"#!stub",
                inner_count: 0,
                ..PLAIN
            },
        ),
        ("sentinels", sentinels_after_an_own_zip64_record),
    ] {
        assert_eq!(
            names(&archive.build(), limits(100)),
            Err(ArchiveError::NoCentralDirectory),
            "{case}"
        );
    }
}

#[test]
fn a_locator_with_wrong_disks_and_a_record_with_a_wrong_size_do_not_open() {
    let bytes = PLAIN.build();
    let locator = bytes.len() - END_LEN - LOCATOR_LEN;
    let bytes = changed(&bytes, locator + 4, &5u32.to_le_bytes());
    let bytes = changed(&bytes, locator + 16, &99u32.to_le_bytes());
    let record = bytes.windows(4).position(|w| w == b"PK\x06\x06").unwrap();
    let bytes = changed(&bytes, record + 4, &[0; 8]);
    assert_eq!(
        names(&bytes, limits(100)),
        Err(ArchiveError::NoCentralDirectory)
    );
}

#[test]
fn a_nested_archive_does_not_replace_an_archive_with_two_directories() {
    let bytes = PLAIN.build();
    let nested = {
        let mut writer = ArchiveWriter::new();
        writer.write_stored("nested.txt", b"nested").unwrap();
        writer.finish().unwrap()
    };
    let bytes = [nested, bytes].concat();
    let locator = bytes.len() - END_LEN - LOCATOR_LEN;
    let record = bytes.windows(4).position(|w| w == b"PK\x06\x06").unwrap();
    let bytes = changed(&bytes, locator + 8, &(record as u64).to_le_bytes());
    assert_eq!(
        names(&bytes, limits(100)),
        Err(ArchiveError::NoCentralDirectory)
    );
}

#[test]
fn a_comment_that_names_no_zip64_record_is_only_a_comment() {
    let bytes = PLAIN.build();
    let locator = bytes.len() - END_LEN - LOCATOR_LEN;
    for target in [0, 1, bytes.len() as u64, u64::MAX] {
        let bytes = changed(&bytes, locator + 8, &target.to_le_bytes());
        assert_eq!(
            names(&bytes, limits(100)),
            Ok(vec!["outer.txt".into()]),
            "{target}"
        );
    }
}

const NAME_LIKE_A_LOCATOR: &str = "PK\u{6}\u{7}0123456789abcdef";

fn with_a_zip64_tail() -> Vec<u8> {
    let mut writer = ArchiveWriter::new();
    writer.write_stored(NAME_LIKE_A_LOCATOR, b"data").unwrap();
    writer.finish().unwrap()
}

#[test]
fn each_field_of_a_zip64_tail_must_describe_one_archive_on_one_disk() {
    let bytes = with_a_zip64_tail();
    assert_eq!(names(&bytes, limits(1)).unwrap().len(), 1);
    let end = bytes.len() - END_LEN;
    let locator = end - LOCATOR_LEN;
    let record = locator - RECORD_LEN;
    let field = |start: usize, len: usize| start..start + len;
    let refused: [(&str, Range<usize>, u64); 18] = [
        ("record size of zero", field(record + 4, 8), 0),
        ("short record", field(record + 4, 8), 43),
        (
            "record that goes past the locator",
            field(record + 4, 8),
            45,
        ),
        ("largest record size", field(record + 4, 8), u64::MAX),
        ("disk of the record", field(record + 16, 4), 99),
        ("disk of the directory", field(record + 20, 4), 77),
        ("record count", field(record + 32, 8), 0),
        ("locator disk", field(locator + 4, 4), 55),
        ("locator offset", field(locator + 8, 8), 0),
        ("largest locator offset", field(locator + 8, 8), u64::MAX),
        ("two disks", field(locator + 16, 4), 2),
        ("many disks", field(locator + 16, 4), 88),
        ("end disk", field(end + 4, 2), 1),
        ("end directory disk", field(end + 6, 2), 1),
        ("end count on the disk", field(end + 8, 2), 0),
        ("end count", field(end + 10, 2), 0),
        ("end size", field(end + 12, 4), 1),
        ("end offset", field(end + 16, 4), 1),
    ];
    for (case, range, value) in refused {
        let value = &value.to_le_bytes()[..range.len()];
        assert_eq!(
            names(&changed(&bytes, range.start, value), limits(100)),
            Err(ArchiveError::NoCentralDirectory),
            "{case}"
        );
    }

    let mut sentinels = changed(&bytes, locator + 16, &[0; 4]);
    for range in [4..6, 6..8, 8..10, 10..12, 12..16, 16..20] {
        sentinels = changed(&sentinels, end + range.start, &vec![0xFF; range.len()]);
        assert_eq!(names(&sentinels, limits(1)).unwrap().len(), 1, "{range:?}");
    }
}

#[test]
fn an_overlay_copies_an_archive_with_a_zip64_tail() {
    let bytes = with_a_zip64_tail();
    let overlay = ArchiveOverlay::open(&bytes, limits(1)).unwrap();
    assert_eq!(overlay.write().unwrap().bytes, bytes);
}

fn stored_parts(count: usize) -> Vec<u8> {
    let mut writer = ArchiveWriter::new();
    for idx in 0..count {
        writer.write_stored(&idx.to_string(), b"").unwrap();
    }
    writer.finish().unwrap()
}

fn with_comment(bytes: &[u8], comment: &[u8]) -> Vec<u8> {
    let len = (comment.len() as u16).to_le_bytes();
    let bytes = changed(bytes, bytes.len() - 2, &len);
    [&bytes, comment].concat()
}

fn too_many(count: usize, limit: usize) -> Result<Vec<String>, ArchiveError> {
    Err(ArchiveError::TooManyEntries { count, limit })
}

const NO_DIRECTORY: Directory = Directory {
    count: 60_000,
    size: 0,
    offset: 0,
};

#[test]
fn an_end_record_in_the_archive_comment_does_not_count_toward_the_entry_limit() {
    let comment = end_record(NO_DIRECTORY, b"");
    let bytes = with_comment(&stored_parts(1), &comment);
    let archive = Archive::open(&bytes, limits(100)).unwrap();
    assert_eq!(archive.entry_names(), ["0"]);
    assert_eq!(archive.comment(), Some(&comment[..]));

    let bytes = with_comment(&stored_parts(3), &comment);
    assert_eq!(names(&bytes, limits(3)).unwrap().len(), 3);
    assert_eq!(names(&bytes, limits(2)), too_many(3, 2));
}

#[test]
fn a_nested_archive_does_not_replace_an_archive_above_the_entry_limit() {
    let nested = stored_parts(1);
    for tail in [&b""[..], b"#"] {
        let bytes = [&nested, &end_record(NO_DIRECTORY, b"")[..], tail].concat();
        assert_eq!(names(&bytes, limits(100)), too_many(60_000, 100));
    }
}

#[test]
fn the_entry_limit_applies_to_each_count_of_the_end_record() {
    let empty = stored_parts(0);
    assert_eq!(names(&empty, limits(0)), Ok(Vec::new()));
    let one = stored_parts(1);
    assert_eq!(names(&one, limits(0)), too_many(1, 0));

    let two = stored_parts(2);
    let count_on_disk = two.len() - END_LEN + 8;
    let two = changed(&two, count_on_disk, &[0, 0]);
    assert_eq!(names(&two, limits(1)), too_many(2, 1));
    assert_eq!(names(&two, limits(2)).unwrap().len(), 2);
}

#[test]
fn the_entry_limit_applies_at_the_first_count_that_needs_a_zip64_record() {
    for (count, tail_len) in [
        (65_534, END_LEN),
        (65_535, RECORD_LEN + LOCATOR_LEN + END_LEN),
    ] {
        let bytes = stored_parts(count);
        assert_eq!(names(&bytes, limits(count)).unwrap().len(), count);
        assert_eq!(names(&bytes, limits(count - 1)), too_many(count, count - 1));
        let tail = bytes.len() - tail_len;
        let signature = if tail_len == END_LEN {
            b"PK\x05\x06"
        } else {
            b"PK\x06\x06"
        };
        assert_eq!(&bytes[tail..tail + 4], signature, "{count}");
    }
}

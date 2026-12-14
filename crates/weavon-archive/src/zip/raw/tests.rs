use weavon_core::CompatMode;

use super::super::writer::deflate_into;
use super::super::{
    ArchiveLimits, ArchiveWriter, CENTRAL_SIG, DEFLATED, EOCD_SIG, HOST_UNIX, LOCAL_SIG,
    crc32_bytes, put16, put32, put64,
};
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Descriptor {
    None,
    Signed,
    Unsigned,
}

/// A hand-built entry, for layouts that [`ArchiveWriter`] does not make.
#[derive(Clone, Copy)]
struct Spec<'a> {
    name: &'a str,
    payload: &'a [u8],
    deflate: bool,
    descriptor: Descriptor,
    /// A ZIP64 extra field in the local header, so a data descriptor has
    /// 8-byte sizes.
    local_zip64: bool,
    /// The central offset is in a ZIP64 extra field.
    central_zip64: bool,
}

fn spec<'a>(name: &'a str, payload: &'a [u8]) -> Spec<'a> {
    Spec {
        name,
        payload,
        deflate: false,
        descriptor: Descriptor::None,
        local_zip64: false,
        central_zip64: false,
    }
}

fn build(prefix: &[u8], entries: &[Spec<'_>]) -> Vec<u8> {
    let mut out = prefix.to_vec();
    let mut central = Vec::new();
    for entry in entries {
        let mut data = Vec::new();
        if entry.deflate {
            deflate_into(&mut data, entry.payload).unwrap();
        } else {
            data.extend_from_slice(entry.payload);
        }
        let crc = crc32_bytes(entry.payload);
        let (compressed, size) = (data.len() as u64, entry.payload.len() as u64);
        let flags = if entry.descriptor == Descriptor::None {
            0
        } else {
            FLAG_DESCRIPTOR
        };
        let method = if entry.deflate { DEFLATED } else { 0 };
        let offset = (out.len() - prefix.len()) as u64;
        let local_values = if flags == 0 {
            [crc, compressed as u32, size as u32]
        } else {
            [0; 3]
        };
        put32(&mut out, LOCAL_SIG);
        for value in [45, flags, method, 0, 33] {
            put16(&mut out, value);
        }
        local_values
            .iter()
            .for_each(|&value| put32(&mut out, value));
        put16(&mut out, entry.name.len() as u16);
        put16(&mut out, if entry.local_zip64 { 20 } else { 0 });
        out.extend_from_slice(entry.name.as_bytes());
        if entry.local_zip64 {
            put16(&mut out, ZIP64_EXTRA_ID);
            put16(&mut out, 16);
            put64(&mut out, 0);
            put64(&mut out, 0);
        }
        out.extend_from_slice(&data);
        if entry.descriptor == Descriptor::Signed {
            put32(&mut out, DESCRIPTOR_SIG);
        }
        if entry.descriptor != Descriptor::None {
            put32(&mut out, crc);
            if entry.local_zip64 {
                put64(&mut out, compressed);
                put64(&mut out, size);
            } else {
                put32(&mut out, compressed as u32);
                put32(&mut out, size as u32);
            }
        }
        put32(&mut central, CENTRAL_SIG);
        for value in [HOST_UNIX | 45, 45, flags, method, 0, 33] {
            put16(&mut central, value);
        }
        for value in [crc, compressed as u32, size as u32] {
            put32(&mut central, value);
        }
        put16(&mut central, entry.name.len() as u16);
        put16(&mut central, if entry.central_zip64 { 12 } else { 0 });
        central.extend_from_slice(&[0; 10]);
        put32(
            &mut central,
            if entry.central_zip64 {
                u32::MAX
            } else {
                offset as u32
            },
        );
        central.extend_from_slice(entry.name.as_bytes());
        if entry.central_zip64 {
            put16(&mut central, ZIP64_EXTRA_ID);
            put16(&mut central, 8);
            put64(&mut central, offset);
        }
    }
    let offset = (out.len() - prefix.len()) as u32;
    out.extend_from_slice(&central);
    put32(&mut out, EOCD_SIG);
    put32(&mut out, 0);
    put16(&mut out, entries.len() as u16);
    put16(&mut out, entries.len() as u16);
    put32(&mut out, central.len() as u32);
    put32(&mut out, offset);
    put16(&mut out, 0);
    out
}

fn open(bytes: &[u8]) -> Archive<'_> {
    Archive::open(bytes, ArchiveLimits::default()).unwrap()
}

fn copy_all(bytes: &[u8]) -> Vec<u8> {
    let mut writer = ArchiveWriter::new();
    for entry in open(bytes).raw_entries() {
        writer.copy_raw(&entry.unwrap()).unwrap();
    }
    writer.finish().unwrap()
}

/// Copies each entry of `bytes` and checks that the copy has the same local
/// records, the same central headers apart from the offset, and the same
/// content.
fn assert_copy_keeps_each_record(bytes: &[u8]) -> Vec<u8> {
    let copy = copy_all(bytes);
    let mut source = open(bytes);
    let mut copied = open(&copy);
    assert_eq!(copied.len(), source.len());
    let pairs: Vec<_> = source.raw_entries().zip(copied.raw_entries()).collect();
    for (before, after) in pairs {
        let (before, after) = (before.unwrap(), after.unwrap());
        assert_eq!(after.local_record(), before.local_record());
        assert_eq!(
            after.central_header_at(0).unwrap(),
            before.central_header_at(0).unwrap()
        );
    }
    for idx in 0..source.len() {
        assert_eq!(copied.read_index(idx), source.read_index(idx));
    }
    copy
}

#[test]
fn copying_each_entry_of_a_written_archive_gives_the_same_bytes() {
    let mut writer = ArchiveWriter::new();
    writer
        .write_stored("mimetype", b"application/epub+zip")
        .unwrap();
    writer
        .write_deflated_with_time("café.xml", &b"<r>x</r>".repeat(50), Some(1_700_000_000))
        .unwrap();
    writer.write_smallest_with_time("empty", b"", None).unwrap();
    let bytes = writer.finish().unwrap();
    assert_eq!(assert_copy_keeps_each_record(&bytes), bytes);
}

#[test]
fn a_copy_keeps_each_kind_of_data_descriptor() {
    let text = b"descriptor payload, repeated, repeated, repeated";
    let entries = [
        Spec {
            deflate: true,
            descriptor: Descriptor::Signed,
            ..spec("signed.txt", text)
        },
        Spec {
            descriptor: Descriptor::Unsigned,
            ..spec("unsigned.txt", text)
        },
        Spec {
            deflate: true,
            descriptor: Descriptor::Signed,
            local_zip64: true,
            ..spec("zip64.txt", text)
        },
        Spec {
            descriptor: Descriptor::Unsigned,
            local_zip64: true,
            ..spec("zip64-unsigned.txt", b"")
        },
        spec("plain.txt", text),
    ];
    let bytes = build(b"", &entries);
    let archive = open(&bytes);
    let lengths: Vec<_> = archive
        .raw_entries()
        .map(|entry| entry.unwrap().data_descriptor().map(<[u8]>::len))
        .collect();
    assert_eq!(lengths, [Some(16), Some(12), Some(24), Some(20), None]);
    assert_eq!(assert_copy_keeps_each_record(&bytes), bytes);
}

#[test]
fn a_copy_drops_bytes_in_front_of_the_archive() {
    let entries = [spec("a.txt", b"one"), spec("b.txt", b"two")];
    let bytes = build(b"#!/bin/sh stub\n", &entries);
    let entry = open(&bytes).raw_entry(0).unwrap();
    assert_eq!(entry.local_header_offset(), 15);
    assert_eq!(assert_copy_keeps_each_record(&bytes), build(b"", &entries));
}

#[test]
fn a_copy_writes_the_new_offset_into_a_zip64_extra_field() {
    let entries = [
        spec("first.txt", b"first"),
        Spec {
            central_zip64: true,
            ..spec("second.txt", b"second")
        },
    ];
    let bytes = build(b"", &entries);
    let archive = open(&bytes);
    let second = archive.raw_entry(1).unwrap();
    let mut writer = ArchiveWriter::new();
    writer.copy_raw(&second).unwrap();
    writer.copy_raw(&archive.raw_entry(0).unwrap()).unwrap();
    let copy = writer.finish().unwrap();
    let mut copied = open(&copy);
    assert_eq!(
        copied.read("second.txt").unwrap().as_deref(),
        Some(&b"second"[..])
    );
    assert_eq!(
        copied.read("first.txt").unwrap().as_deref(),
        Some(&b"first"[..])
    );
    let header = copied.raw_entry(0).unwrap().central_header();
    assert_eq!(le_u32(header, CENTRAL_OFFSET_AT), Some(u32::MAX));
    assert_eq!(&header[header.len() - 8..], &0u64.to_le_bytes());

    let far = 1 << 33;
    let patched = second.central_header_at(far).unwrap();
    assert_eq!(&patched[patched.len() - 8..], &far.to_le_bytes());
    assert!(matches!(
        archive.raw_entry(0).unwrap().central_header_at(far),
        Err(ArchiveError::Write { .. })
    ));
    assert!(matches!(
        archive.raw_entry(0).unwrap().central_header_at(SENTINEL32),
        Err(ArchiveError::Write { .. })
    ));
}

#[test]
fn raw_entries_with_a_bad_record_or_layout_are_corrupt() {
    let corrupt_entry = |bytes: &[u8], idx: usize| {
        assert!(
            matches!(
                open(bytes).raw_entry(idx),
                Err(ArchiveError::Corrupt { .. })
            ),
            "entry {idx}"
        );
    };
    let descriptor = Spec {
        descriptor: Descriptor::Signed,
        ..spec("a.txt", b"payload")
    };
    let bytes = build(b"", &[descriptor, spec("b.txt", b"two")]);
    corrupt_entry(&bytes, 2);

    let descriptor_at = 30 + 5 + 7;
    let mut wrong_crc = bytes.clone();
    wrong_crc[descriptor_at + 4] ^= 0xFF;
    corrupt_entry(&wrong_crc, 0);

    // Flag bit 3 with no room for a descriptor before the next entry.
    let missing = build(
        b"",
        &[
            Spec {
                descriptor: Descriptor::Unsigned,
                ..spec("a.txt", b"payload")
            },
            spec("b.txt", b"two"),
        ],
    );
    let central = missing.len() - 22 - 2 * (CENTRAL_LEN + 5);
    let mut shrunk = missing.clone();
    shrunk.drain(descriptor_at..descriptor_at + 12);
    let second_offset = central - 12 + CENTRAL_LEN + 5 + CENTRAL_OFFSET_AT;
    let moved = (descriptor_at as u32).to_le_bytes();
    shrunk[second_offset..second_offset + 4].copy_from_slice(&moved);
    let eocd = shrunk.len() - 22;
    let start = ((central - 12) as u32).to_le_bytes();
    shrunk[eocd + 16..eocd + 20].copy_from_slice(&start);
    assert!(open(&shrunk).raw_entry(1).is_ok());
    corrupt_entry(&shrunk, 0);

    // Two central entries that name one local header.
    let mut shared = build(b"", &[spec("a.txt", b"one"), spec("b.txt", b"two")]);
    let central = shared.len() - 22 - 2 * (CENTRAL_LEN + 5);
    let second_offset = central + CENTRAL_LEN + 5 + CENTRAL_OFFSET_AT;
    shared[second_offset..second_offset + 4].fill(0);
    corrupt_entry(&shared, 0);
    corrupt_entry(&shared, 1);

    let compat =
        Archive::open_in_mode(&bytes, ArchiveLimits::default(), CompatMode::Pandoc3_14).unwrap();
    assert!(matches!(
        compat.raw_entry(0),
        Err(ArchiveError::Corrupt { .. })
    ));
}

#[test]
fn a_failed_copy_leaves_the_writer_unchanged() {
    let bytes = build(b"", &[spec("a.txt", b"payload")]);
    let entry = open(&bytes).raw_entry(0).unwrap();
    let mut writer = ArchiveWriter::new();
    writer.copy_raw(&entry).unwrap();
    let written = writer.written_len();
    assert!(matches!(
        writer.copy_raw(&entry),
        Err(ArchiveError::Write { .. })
    ));
    assert!(matches!(
        writer.write_stored("a.txt", b""),
        Err(ArchiveError::Write { .. })
    ));
    assert_eq!(writer.written_len(), written);
    assert_eq!(open(&writer.finish().unwrap()).len(), 1);

    let mut limited = ArchiveWriter::with_input_limit(6);
    assert!(matches!(
        limited.copy_raw(&entry),
        Err(ArchiveError::Write { .. })
    ));
    assert_eq!(limited.written_len(), 0);
}

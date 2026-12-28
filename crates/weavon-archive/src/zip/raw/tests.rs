use weavon_core::CompatMode;

use super::super::deflater::Deflater;
use super::super::directory::{EndRecord, parse_directory};
use super::super::{
    ArchiveLimits, ArchiveOpenError, ArchiveWriter, CENTRAL_LEN, CENTRAL_SIG, DEFLATED, EOCD_LEN,
    EOCD_SIG, HOST_UNIX, LOCAL_SIG, Malformed, crc32_bytes, put16, put32, put64,
};
use super::*;

const VERSION_NEEDED_AT: usize = 6;
const LOCAL_HEADER_OFFSET_AT: usize = 42;
const ZIP64_VERSION: u16 = 45;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Descriptor {
    None,
    Signed,
    Unsigned,
}

#[derive(Clone, Copy)]
struct Spec<'a> {
    name: &'a str,
    payload: &'a [u8],
    deflate: bool,
    descriptor: Descriptor,
    /// A ZIP64 extra field in the local header, so a data descriptor has
    /// 8-byte sizes.
    local_zip64: bool,
    central_zip64: bool,
    central_version_needed: u16,
    declared_size: Option<u64>,
}

fn spec<'a>(name: &'a str, payload: &'a [u8]) -> Spec<'a> {
    Spec {
        name,
        payload,
        deflate: false,
        descriptor: Descriptor::None,
        local_zip64: false,
        central_zip64: false,
        central_version_needed: 45,
        declared_size: None,
    }
}

fn build(prefix: &[u8], entries: &[Spec<'_>]) -> Vec<u8> {
    let mut out = prefix.to_vec();
    let mut central = Vec::new();
    for entry in entries {
        let mut data = Vec::new();
        if entry.deflate {
            Deflater::new()
                .append(&mut data, entry.payload, &mut || false)
                .unwrap();
        } else {
            data.extend_from_slice(entry.payload);
        }
        let crc = crc32_bytes(entry.payload);
        let compressed = data.len() as u64;
        let size = entry.declared_size.unwrap_or(entry.payload.len() as u64);
        let size_zip64 = size >= SENTINEL32;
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
            if entry.local_zip64 || size_zip64 {
                put64(&mut out, compressed);
                put64(&mut out, size);
            } else {
                put32(&mut out, compressed as u32);
                put32(&mut out, size as u32);
            }
        }
        put32(&mut central, CENTRAL_SIG);
        for value in [
            HOST_UNIX | 45,
            entry.central_version_needed,
            flags,
            method,
            0,
            33,
        ] {
            put16(&mut central, value);
        }
        let central_size = if size_zip64 { u32::MAX } else { size as u32 };
        for value in [crc, compressed as u32, central_size] {
            put32(&mut central, value);
        }
        let zip64_values: Vec<u64> = [
            size_zip64.then_some(size),
            entry.central_zip64.then_some(offset),
        ]
        .into_iter()
        .flatten()
        .collect();
        put16(&mut central, entry.name.len() as u16);
        put16(
            &mut central,
            if zip64_values.is_empty() {
                0
            } else {
                4 + 8 * zip64_values.len() as u16
            },
        );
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
        if !zip64_values.is_empty() {
            put16(&mut central, ZIP64_EXTRA_ID);
            put16(&mut central, 8 * zip64_values.len() as u16);
            for value in zip64_values {
                put64(&mut central, value);
            }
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

fn assert_copy_keeps_each_record(bytes: &[u8]) -> Vec<u8> {
    let copy = copy_all(bytes);
    let mut source = open(bytes);
    let mut copied = open(&copy);
    assert_eq!(copied.len(), source.len());
    let pairs: Vec<_> = source.raw_entries().zip(copied.raw_entries()).collect();
    for (before, after) in pairs {
        let (before, after) = (before.unwrap(), after.unwrap());
        assert_eq!(after.local_record(), before.local_record());
        assert!(before.is_copied_by(&after));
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
fn an_entry_with_a_changed_byte_is_not_a_copy() {
    let entry = Spec {
        descriptor: Descriptor::Signed,
        local_zip64: true,
        ..spec("a.bin", b"payload")
    };
    let bytes = build(b"", &[entry]);
    let archive = open(&bytes);
    let source = archive.raw_entry(0).unwrap();
    let [header, data, descriptor] = source.local_record().map(<[u8]>::len);
    let central = header + data + descriptor;
    let mut changed_parts = [false; 3];
    for at in 0..bytes.len() - EOCD_LEN {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        let Ok(archive) = Archive::open(&changed, ArchiveLimits::default()) else {
            continue;
        };
        let Ok(entry) = archive.raw_entry(0) else {
            continue;
        };
        assert!(!source.is_copied_by(&entry), "byte {at}");
        let part = [header, central].partition_point(|&end| end <= at);
        changed_parts[part] = true;
    }
    assert_eq!(changed_parts, [true; 3]);
}

#[test]
fn local_signatures_in_listed_data_are_not_extra_entries() {
    for descriptor in [Descriptor::None, Descriptor::Signed, Descriptor::Unsigned] {
        let mut entry = spec("part", b"inside PK\x03\x04 stored data");
        entry.descriptor = descriptor;
        let bytes = build(b"", &[entry]);
        assert!(!open(&bytes).has_unlisted_local_header().unwrap());
    }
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
    assert_eq!(le_u32(header, LOCAL_HEADER_OFFSET_AT), Some(u32::MAX));
    assert_eq!(&header[header.len() - 8..], &0u64.to_le_bytes());

    let far = 1 << 33;
    let patched = second.central_header_at(far).unwrap();
    assert_eq!(&patched[patched.len() - 8..], &far.to_le_bytes());
}

#[test]
fn only_native_mode_reads_a_local_header_offset_from_the_zip64_extra_field() {
    // The oracle refuses a central version needed above 2.0 before it looks
    // for the data.
    let entries = [
        spec("first.txt", b"first"),
        Spec {
            central_zip64: true,
            ..spec("second.txt", b"second")
        },
    ]
    .map(|entry| Spec {
        central_version_needed: 20,
        ..entry
    });
    let bytes = build(b"", &entries);
    assert_eq!(
        open(&bytes).read("second.txt").unwrap().as_deref(),
        Some(&b"second"[..])
    );
    let compat = Archive::open_in_mode(&bytes, ArchiveLimits::default(), CompatMode::Pandoc).err();
    assert_eq!(
        compat,
        Some(ArchiveOpenError::Malformed(Malformed::NoDataAtOffset(
            SENTINEL32
        )))
    );
}

fn read_central(header: &[u8]) -> (u64, u64, Vec<u8>) {
    let mut bytes = header.to_vec();
    put32(&mut bytes, EOCD_SIG);
    put32(&mut bytes, 0);
    put16(&mut bytes, 1);
    put16(&mut bytes, 1);
    put32(&mut bytes, header.len() as u32);
    put32(&mut bytes, 0);
    put16(&mut bytes, 0);
    let record = EndRecord::read(&bytes, header.len()).unwrap();
    let directory = parse_directory(&bytes, &record).unwrap();
    let entry = directory.entries[0];
    (entry.header_start, entry.uncompressed, entry.raw.to_vec())
}

#[test]
fn a_copy_past_four_gibibytes_gets_a_zip64_offset() {
    let big = 1 << 32;
    let bytes = build(
        b"",
        &[
            spec("plain.txt", b"plain"),
            Spec {
                deflate: true,
                descriptor: Descriptor::Signed,
                declared_size: Some(big),
                ..spec("big.txt", b"big")
            },
        ],
    );
    let archive = open(&bytes);
    for (idx, name, size) in [(0, "plain.txt", 5), (1, "big.txt", big)] {
        let entry = archive.raw_entry(idx).unwrap();
        for offset in [SENTINEL32, 1 << 33] {
            let header = entry.central_header_at(offset).unwrap();
            assert_eq!(
                read_central(&header),
                (offset, size, name.as_bytes().to_vec())
            );
            assert_eq!(le_u32(&header, LOCAL_HEADER_OFFSET_AT), Some(u32::MAX));
            assert_eq!(le_u16(&header, VERSION_NEEDED_AT), Some(ZIP64_VERSION));
        }
        let near = entry.central_header_at(SENTINEL32 - 1).unwrap();
        assert_eq!(near.len(), entry.central_header().len());
        assert_eq!(read_central(&near).0, SENTINEL32 - 1);
    }
}

#[test]
fn a_streaming_entry_with_a_size_past_32_bits_has_a_zip64_data_descriptor() {
    let bytes = build(
        b"",
        &[Spec {
            deflate: true,
            descriptor: Descriptor::Signed,
            declared_size: Some(1 << 32),
            ..spec("big.txt", b"payload")
        }],
    );
    let entry = open(&bytes).raw_entry(0).unwrap();
    assert_eq!(entry.data_descriptor().map(<[u8]>::len), Some(24));
    assert_eq!(copy_all(&bytes), bytes);
}

#[test]
fn a_copy_counts_the_larger_of_the_size_and_the_compressed_size() {
    let stored = build(
        b"",
        &[Spec {
            declared_size: Some(0),
            ..spec("a.txt", b"payload")
        }],
    );
    assert!(matches!(
        open(&stored).raw_entry(0),
        Err(ArchiveError::Corrupt { .. })
    ));

    let payload = [b'x'; 4096];
    let deflated = build(
        b"",
        &[Spec {
            deflate: true,
            declared_size: Some(0),
            ..spec("a.txt", &payload)
        }],
    );
    let entry = open(&deflated).raw_entry(0).unwrap();
    let compressed = entry.data().len() as u64;
    let mut limited = ArchiveWriter::with_input_limit(compressed - 1);
    assert_eq!(
        limited.copy_raw(&entry),
        Err(ArchiveError::TotalTooLarge {
            limit: compressed - 1
        })
    );
    ArchiveWriter::with_input_limit(compressed)
        .copy_raw(&entry)
        .unwrap();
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

    let unsigned = build(
        b"",
        &[
            Spec {
                descriptor: Descriptor::Unsigned,
                ..spec("a.txt", b"payload")
            },
            spec("b.txt", b"two"),
        ],
    );
    let central = unsigned.len() - 22 - 2 * (CENTRAL_LEN + 5);
    let mut no_descriptor = unsigned.clone();
    no_descriptor.drain(descriptor_at..descriptor_at + 12);
    let second_offset = central - 12 + CENTRAL_LEN + 5 + LOCAL_HEADER_OFFSET_AT;
    let moved = (descriptor_at as u32).to_le_bytes();
    no_descriptor[second_offset..second_offset + 4].copy_from_slice(&moved);
    let eocd = no_descriptor.len() - 22;
    let start = ((central - 12) as u32).to_le_bytes();
    no_descriptor[eocd + 16..eocd + 20].copy_from_slice(&start);
    assert!(open(&no_descriptor).raw_entry(1).is_ok());
    corrupt_entry(&no_descriptor, 0);

    let mut shared_local_header = build(b"", &[spec("a.txt", b"one"), spec("b.txt", b"two")]);
    let central = shared_local_header.len() - 22 - 2 * (CENTRAL_LEN + 5);
    let second_offset = central + CENTRAL_LEN + 5 + LOCAL_HEADER_OFFSET_AT;
    shared_local_header[second_offset..second_offset + 4].fill(0);
    corrupt_entry(&shared_local_header, 0);
    corrupt_entry(&shared_local_header, 1);

    let readable = build(
        b"",
        &[descriptor, spec("b.txt", b"two")].map(|entry| Spec {
            central_version_needed: 20,
            ..entry
        }),
    );
    let compat =
        Archive::open_in_mode(&readable, ArchiveLimits::default(), CompatMode::Pandoc).unwrap();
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
        Err(ArchiveError::TotalTooLarge { limit: 6 })
    ));
    assert_eq!(limited.written_len(), 0);
}

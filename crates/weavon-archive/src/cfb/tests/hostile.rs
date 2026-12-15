use std::io;
use std::sync::Mutex;

use weavon_core::byte_source::ByteSource;

use super::builder::{
    self, Built, CHILD, END, FAT_MARK, FREE, LEFT, Node, RIGHT, SIZE, START, Spec, storage, stream,
};
use crate::cfb::{CfbArchive, CfbError, CfbFault, CfbLimits, CfbVersion};

fn v3(children: Vec<Node>) -> Built {
    builder::build(&Spec::new(CfbVersion::V3, children))
}

fn open_error(bytes: &[u8], limits: CfbLimits) -> CfbError {
    match CfbArchive::open_slice(bytes, limits) {
        Ok(archive) => panic!("the file opened: {archive:?}"),
        Err(error) => error,
    }
}

fn read_error(bytes: &[u8], path: &str) -> CfbError {
    let archive = CfbArchive::open_slice(bytes, CfbLimits::default()).unwrap();
    let mut out = Vec::new();
    let error = archive.read_stream_to_writer(path, &mut out).unwrap_err();
    assert!(out.is_empty(), "the writer got {} bytes", out.len());
    error
}

fn malformed(fault: CfbFault) -> CfbError {
    CfbError::Malformed(fault)
}

fn three_streams() -> Built {
    v3(vec![
        stream("A", vec![1; 10]),
        stream("B", vec![2; 10]),
        stream("C", vec![3; 10]),
    ])
}

#[test]
fn input_without_the_signature_is_not_a_compound_file() {
    let mut bytes = v3(vec![stream("S", vec![1])]).bytes;
    bytes[0] = b'P';
    assert_eq!(
        open_error(&bytes, CfbLimits::default()),
        CfbError::NotCompoundFile
    );
    assert_eq!(
        open_error(b"", CfbLimits::default()),
        CfbError::NotCompoundFile
    );
    assert_eq!(
        open_error(b"PK\x03\x04", CfbLimits::default()),
        CfbError::NotCompoundFile
    );
}

#[test]
fn a_header_cut_short_after_the_signature_is_truncated() {
    let bytes = v3(vec![stream("S", vec![1])]).bytes;
    assert_eq!(
        open_error(&bytes[..100], CfbLimits::default()),
        malformed(CfbFault::Truncated)
    );
}

#[test]
fn a_sector_shift_that_does_not_match_the_version_is_unsupported() {
    let mut bytes = v3(vec![stream("S", vec![1])]).bytes;
    bytes[0x1E] = 12;
    assert_eq!(
        open_error(&bytes, CfbLimits::default()),
        CfbError::UnsupportedVersion {
            major: 3,
            sector_shift: 12
        }
    );
    bytes[0x1A] = 5;
    assert!(matches!(
        open_error(&bytes, CfbLimits::default()),
        CfbError::UnsupportedVersion { major: 5, .. }
    ));
}

#[test]
fn header_fields_with_one_valid_value_are_checked() {
    let good = v3(vec![stream("S", vec![1])]).bytes;
    for (at, value, fault) in [
        (0x1C, 0xFF, CfbFault::ByteOrder),
        (0x20, 7, CfbFault::MiniSectorShift),
        (0x39, 0x20, CfbFault::MiniStreamCutoff),
    ] {
        let mut bytes = good.clone();
        bytes[at] = value;
        assert_eq!(open_error(&bytes, CfbLimits::default()), malformed(fault));
    }
}

#[test]
fn a_huge_fat_sector_count_fails_before_any_allocation() {
    let mut built = v3(vec![stream("S", vec![1])]);
    built.put_u32(0x2C, u32::MAX);
    assert!(matches!(
        open_error(&built.bytes, CfbLimits::default()),
        CfbError::TooManyFatSectors { .. }
    ));
    let roomy = CfbLimits {
        max_fat_sectors: usize::MAX,
        ..CfbLimits::default()
    };
    assert_eq!(
        open_error(&built.bytes, roomy),
        malformed(CfbFault::FatCount)
    );
}

#[test]
fn a_fat_chain_loop_fails_the_read_and_writes_nothing() {
    let mut built = v3(vec![stream("S", vec![9; 5000])]);
    let start = built.entry_u32("S", START);
    built.set_fat(start + 1, start);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::ChainLoop { sector: start })
    );
}

#[test]
fn a_mini_fat_chain_loop_fails_the_read() {
    let mut built = v3(vec![stream("S", vec![9; 300])]);
    built.set_mini_fat(2, 0);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::ChainLoop { sector: 0 })
    );
}

#[test]
fn a_difat_chain_loop_fails_the_open() {
    let mut spec = Spec::new(CfbVersion::V3, vec![stream("S", vec![1])]);
    spec.extra_fat_sectors = 300;
    let mut built = builder::build(&spec);
    let first = built.difat_sectors[0];
    let next_at = built.sector_offset(first) + built.sector_len - 4;
    built.put_u32(next_at, first);
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::ChainLoop { sector: first })
    );
}

#[test]
fn a_difat_chain_that_ends_early_fails_the_open() {
    let mut spec = Spec::new(CfbVersion::V3, vec![stream("S", vec![1])]);
    spec.extra_fat_sectors = 300;
    let mut built = builder::build(&spec);
    let next_at = built.sector_offset(built.difat_sectors[0]) + built.sector_len - 4;
    built.put_u32(next_at, END);
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::FatCount)
    );
}

#[test]
fn a_directory_chain_loop_fails_the_open() {
    let mut built = v3(["A", "B", "C", "D", "E", "F"]
        .into_iter()
        .map(|name| stream(name, vec![1]))
        .collect());
    let [first, second, ..] = built.directory_sectors[..] else {
        panic!("one directory sector");
    };
    built.set_fat(second, first);
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::ChainLoop { sector: first })
    );
}

#[test]
fn a_sibling_link_back_to_the_tree_root_is_a_revisit() {
    let mut built = three_streams();
    let middle = built.ids["B"];
    built.set_entry_u32("A", LEFT, middle);
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::EntryRevisited { id: middle })
    );
}

#[test]
fn a_sibling_that_links_to_itself_is_a_revisit() {
    let mut built = three_streams();
    let id = built.ids["C"];
    built.set_entry_u32("C", RIGHT, id);
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::EntryRevisited { id })
    );
}

#[test]
fn a_child_link_back_to_an_ancestor_is_a_revisit() {
    let mut built = v3(vec![storage("Outer", vec![storage("Inner", vec![])])]);
    let outer = built.ids["Outer"];
    built.set_entry_u32("Outer/Inner", CHILD, outer);
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::EntryRevisited { id: outer })
    );
}

#[test]
fn a_child_shared_by_two_storages_is_a_revisit() {
    let mut built = v3(vec![
        storage("One", vec![stream("X", vec![1])]),
        storage("Two", vec![stream("Y", vec![2])]),
    ]);
    let shared = built.ids["One/X"];
    built.set_entry_u32("Two", CHILD, shared);
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::EntryRevisited { id: shared })
    );
}

#[test]
fn links_to_missing_or_unused_entries_fail_the_open() {
    let mut built = three_streams();
    built.set_entry_u32("A", LEFT, 4000);
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::EntryOutOfRange { id: 4000 })
    );
    let mut built = v3(vec![stream("A", vec![1]), stream("B", vec![2])]);
    built.set_entry_u32("A", LEFT, 3);
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::EntryKind { id: 3 })
    );
}

#[test]
fn a_first_entry_that_is_not_the_root_fails_the_open() {
    let mut built = three_streams();
    let at = built.entry_offset("") + 0x42;
    built.bytes[at] = 1;
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::RootEntry)
    );
}

#[test]
fn a_reachable_entry_of_an_unknown_type_fails_the_open() {
    let mut built = three_streams();
    let at = built.entry_offset("C") + 0x42;
    built.bytes[at] = 3;
    let id = built.ids["C"];
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::EntryKind { id })
    );
}

#[test]
fn a_cut_into_the_stream_bytes_is_truncated_and_a_cut_into_padding_is_not() {
    let built = v3(vec![stream("S", vec![7; 5000])]);
    let padding = 512 - 5000 % 512;
    let in_padding = &built.bytes[..built.bytes.len() - padding];
    let archive = CfbArchive::open_slice(in_padding, CfbLimits::default()).unwrap();
    assert_eq!(archive.read_stream("S").unwrap(), vec![7; 5000]);
    let in_data = &built.bytes[..built.bytes.len() - padding - 1];
    assert_eq!(read_error(in_data, "S"), malformed(CfbFault::Truncated));
}

#[test]
fn a_chain_that_ends_before_the_stream_size_is_too_short() {
    let mut built = v3(vec![stream("S", vec![7; 5000])]);
    let start = built.entry_u32("S", START);
    built.set_fat(start, END);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::ChainTooShort)
    );
}

#[test]
fn a_chain_link_to_the_free_marker_is_out_of_range() {
    let mut built = v3(vec![stream("S", vec![7; 5000])]);
    let start = built.entry_u32("S", START);
    assert_ne!(built.fat(start), FREE);
    built.set_fat(start, FREE);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::SectorOutOfRange { sector: FREE })
    );
}

#[test]
fn a_size_claim_larger_than_the_file_fails_without_allocating_it() {
    let mut built = builder::build(&Spec::new(CfbVersion::V4, vec![stream("S", vec![7; 5000])]));
    built.set_entry_u32("S", SIZE + 4, 2);
    let archive = CfbArchive::open_slice(&built.bytes, CfbLimits::default()).unwrap();
    assert!(matches!(
        archive.read_stream("S"),
        Err(CfbError::StreamTooLarge { size, .. }) if size == (2 << 32) + 5000
    ));
    let roomy = CfbLimits {
        max_stream_bytes: u64::MAX,
        max_total_bytes: u64::MAX,
        ..CfbLimits::default()
    };
    let archive = CfbArchive::open_slice(&built.bytes, roomy).unwrap();
    assert_eq!(
        archive.read_stream("S"),
        Err(malformed(CfbFault::ChainTooShort))
    );
}

#[test]
fn bad_name_lengths_and_names_fail_the_open() {
    for (len, slash) in [(7, false), (66, false), (2, false), (4, true)] {
        let mut built = three_streams();
        let at = built.entry_offset("B");
        built.bytes[at + 0x40..at + 0x42].copy_from_slice(&u16::to_le_bytes(len));
        if slash {
            built.bytes[at..at + 2].copy_from_slice(&u16::to_le_bytes(u16::from(b'/')));
        }
        let id = built.ids["B"];
        assert_eq!(
            open_error(&built.bytes, CfbLimits::default()),
            malformed(CfbFault::EntryName { id }),
            "length {len}"
        );
    }
    let mut built = three_streams();
    let at = built.entry_offset("B");
    built.bytes[at + 2] = b'x';
    let id = built.ids["B"];
    assert_eq!(
        open_error(&built.bytes, CfbLimits::default()),
        malformed(CfbFault::EntryName { id })
    );
}

#[test]
fn an_unpaired_surrogate_in_a_name_becomes_a_replacement_character() {
    let mut built = three_streams();
    let at = built.entry_offset("B");
    built.bytes[at..at + 2].copy_from_slice(&0xD800u16.to_le_bytes());
    let archive = CfbArchive::open_slice(&built.bytes, CfbLimits::default()).unwrap();
    assert_eq!(archive.read_stream("\u{FFFD}").unwrap(), vec![2; 10]);
}

#[test]
fn more_entries_than_the_limit_fail_the_open() {
    let bytes = three_streams().bytes;
    let limits = |max_entries| CfbLimits {
        max_entries,
        ..CfbLimits::default()
    };
    assert!(CfbArchive::open_slice(&bytes, limits(4)).is_ok());
    assert_eq!(
        open_error(&bytes, limits(3)),
        CfbError::TooManyEntries { limit: 3 }
    );
    let wide = v3(vec![
        stream("A", vec![1]),
        stream("B", vec![1]),
        stream("C", vec![1]),
        stream("D", vec![1]),
        stream("E", vec![1]),
    ])
    .bytes;
    assert_eq!(
        open_error(&wide, limits(4)),
        CfbError::TooManyEntries { limit: 4 }
    );
}

#[test]
fn storages_deeper_than_the_limit_fail_the_open() {
    let bytes = v3(vec![storage(
        "A",
        vec![storage("B", vec![storage("C", vec![stream("D", vec![1])])])],
    )])
    .bytes;
    let limits = |max_depth| CfbLimits {
        max_depth,
        ..CfbLimits::default()
    };
    assert!(CfbArchive::open_slice(&bytes, limits(4)).is_ok());
    assert_eq!(
        open_error(&bytes, limits(3)),
        CfbError::TooDeep { limit: 3 }
    );
}

#[test]
fn a_stream_larger_than_the_stream_limit_fails_the_read() {
    let bytes = v3(vec![stream("S", vec![1; 100])]).bytes;
    let limits = CfbLimits {
        max_stream_bytes: 99,
        ..CfbLimits::default()
    };
    let archive = CfbArchive::open_slice(&bytes, limits).unwrap();
    assert_eq!(
        archive.read_stream("S"),
        Err(CfbError::StreamTooLarge {
            path: "S".into(),
            size: 100,
            limit: 99
        })
    );
}

#[test]
fn an_input_larger_than_the_input_limit_fails_the_open() {
    let bytes = v3(vec![stream("S", vec![1])]).bytes;
    let limits = CfbLimits {
        max_input_bytes: 1000,
        ..CfbLimits::default()
    };
    assert_eq!(
        open_error(&bytes, limits),
        CfbError::InputTooLarge {
            size: bytes.len() as u64,
            limit: 1000
        }
    );
}

struct Failing(Vec<u8>);

impl ByteSource for Failing {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= 512 {
            return Err(io::Error::other("disk gone"));
        }
        let rest = &self.0[offset as usize..];
        let count = rest.len().min(buf.len());
        buf[..count].copy_from_slice(&rest[..count]);
        Ok(count)
    }
}

#[test]
fn a_failing_source_gives_an_io_error() {
    let source = Failing(v3(vec![stream("S", vec![1])]).bytes);
    let error = CfbArchive::open(&source, CfbLimits::default()).unwrap_err();
    assert!(matches!(error, CfbError::Io { detail } if detail.contains("disk gone")));
}

fn v4(children: Vec<Node>) -> Built {
    builder::build(&Spec::new(CfbVersion::V4, children))
}

#[test]
fn the_last_link_of_a_regular_stream_must_end_the_chain_or_name_a_new_sector() {
    let mut built = v4(vec![stream("S", vec![7; 4096])]);
    let start = built.entry_u32("S", START);
    built.set_fat(start, FAT_MARK);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::SectorOutOfRange { sector: FAT_MARK })
    );
    built.set_fat(start, start);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::ChainLoop { sector: start })
    );
}

#[test]
fn a_chain_that_closes_into_a_cycle_at_the_stream_size_is_a_loop() {
    let mut built = v3(vec![stream("S", vec![7; 5120])]);
    let start = built.entry_u32("S", START);
    built.set_fat(start + 9, start);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::ChainLoop { sector: start })
    );
}

#[test]
fn the_last_link_of_a_mini_stream_must_end_the_chain() {
    let mut built = v3(vec![stream("S", vec![7; 10])]);
    let start = built.entry_u32("S", START);
    built.set_mini_fat(start, FREE);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::SectorOutOfRange { sector: FREE })
    );
}

#[test]
fn the_last_link_of_the_mini_stream_host_chain_must_end_the_chain() {
    let mut built = v3(vec![stream("S", vec![7; 10])]);
    let root_start = built.entry_u32("", START);
    built.set_fat(root_start, FAT_MARK);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::SectorOutOfRange { sector: FAT_MARK })
    );
    built.set_fat(root_start, root_start);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::ChainLoop { sector: root_start })
    );
}

#[test]
fn a_mini_stream_cannot_read_past_the_size_of_the_root_entry() {
    let mut built = v3(vec![stream("S", vec![7; 50])]);
    built.set_entry_u32("", SIZE, 10);
    assert_eq!(
        read_error(&built.bytes, "S"),
        malformed(CfbFault::SectorOutOfRange { sector: 0 })
    );
}

#[test]
fn sibling_names_that_match_without_case_fail_the_open() {
    for (children, names) in [
        (
            vec![
                stream("WordDocument", vec![1]),
                stream("worddocument", vec![2]),
            ],
            ["WordDocument", "worddocument"],
        ),
        (
            vec![storage("Data", vec![]), stream("data", vec![2])],
            ["Data", "data"],
        ),
    ] {
        let built = v3(children);
        let ids = names.map(|name| built.ids[name]);
        let error = open_error(&built.bytes, CfbLimits::default());
        assert!(
            matches!(error, CfbError::Malformed(CfbFault::DuplicateName { id }) if ids.contains(&id)),
            "{error:?}"
        );
    }
    let built = v3(vec![
        storage("One", vec![stream("Same", vec![1])]),
        storage("Two", vec![stream("same", vec![2])]),
    ]);
    let archive = CfbArchive::open_slice(&built.bytes, CfbLimits::default()).unwrap();
    assert_eq!(archive.read_stream("Two/SAME").unwrap(), vec![2]);
}

#[test]
fn a_null_character_inside_a_name_fails_the_open() {
    for units in [
        vec![0u16, 0, 0],
        vec![u16::from(b'A'), 0, u16::from(b'B'), 0],
    ] {
        let mut built = three_streams();
        let at = built.entry_offset("B");
        built.bytes[at..at + 64].fill(0);
        for (index, unit) in units.iter().enumerate() {
            built.bytes[at + index * 2..at + index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        let len = (units.len() * 2) as u16;
        built.bytes[at + 0x40..at + 0x42].copy_from_slice(&len.to_le_bytes());
        let id = built.ids["B"];
        assert_eq!(
            open_error(&built.bytes, CfbLimits::default()),
            malformed(CfbFault::EntryName { id }),
            "{units:?}"
        );
    }
}

struct Recording {
    bytes: Vec<u8>,
    offsets: Mutex<Vec<u64>>,
}

impl ByteSource for Recording {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.offsets.lock().unwrap().push(offset);
        let rest = self.bytes.get(offset as usize..).unwrap_or_default();
        let count = rest.len().min(buf.len());
        buf[..count].copy_from_slice(&rest[..count]);
        Ok(count)
    }
}

#[test]
fn a_fat_sector_number_outside_the_file_fails_the_open_before_any_fat_read() {
    let mut spec = Spec::new(CfbVersion::V3, vec![stream("S", vec![1])]);
    spec.extra_fat_sectors = 2;
    let mut built = builder::build(&spec);
    let last = built.fat_sectors.len() - 1;
    built.put_u32(0x4C + last * 4, FREE);
    let source = Recording {
        bytes: built.bytes.clone(),
        offsets: Mutex::new(Vec::new()),
    };
    assert_eq!(
        CfbArchive::open(&source, CfbLimits::default()).unwrap_err(),
        malformed(CfbFault::SectorOutOfRange { sector: FREE })
    );
    let fat_offsets: Vec<u64> = built
        .fat_sectors
        .iter()
        .map(|&sector| built.sector_offset(sector) as u64)
        .collect();
    let offsets = source.offsets.lock().unwrap();
    assert!(
        offsets.iter().all(|offset| !fat_offsets.contains(offset)),
        "{offsets:?}"
    );
}

#[test]
fn free_directory_entries_do_not_count_toward_the_entry_limit() {
    let mut built = v3(vec![
        stream("A", vec![1]),
        stream("B", vec![2]),
        stream("C", vec![3]),
        stream("D", vec![4]),
    ]);
    assert_eq!(built.directory_sectors.len(), 2);
    let removed = built.ids["A"];
    assert_eq!(built.entry_u32("B", LEFT), removed);
    built.set_entry_u32("B", LEFT, FREE);
    let at = built.entry_offset("A");
    built.bytes[at..at + 128].fill(0);
    let limits = |max_entries| CfbLimits {
        max_entries,
        ..CfbLimits::default()
    };
    let archive = CfbArchive::open_slice(&built.bytes, limits(4)).unwrap();
    assert_eq!(archive.entries().len(), 4);
    assert!(archive.entry("A").is_none());
    assert_eq!(archive.read_stream("D").unwrap(), vec![4]);
    assert_eq!(
        open_error(&built.bytes, limits(3)),
        CfbError::TooManyEntries { limit: 3 }
    );
}

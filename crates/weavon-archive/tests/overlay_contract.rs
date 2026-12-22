//! What a caller of [`ArchiveOverlay`] can rely on. The copy opens with the
//! limits of the source, and each part that no edit names keeps its bytes.

#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]

use std::io::Write as _;

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use weavon_archive::zip::{
    Archive, ArchiveError, ArchiveLimits, ArchiveOverlay, ArchiveWriter, OverlayOutput,
};

const LIMITS: ArchiveLimits = ArchiveLimits {
    max_input: 64 << 20,
    max_entries: 256,
    max_total: 2 << 20,
    max_entry: 512 << 10,
    max_ratio: Some(1_000),
};

const FUZZ_INPUT: &[u8] = include_bytes!("../fuzz/seeds/zip_overlay/end-record-in-part.bin");

fn package(parts: usize, nested: &[u8]) -> Vec<u8> {
    let mut writer = ArchiveWriter::new();
    for idx in 0..parts {
        writer.write_stored(&format!("{idx}.xml"), b"<a/>").unwrap();
    }
    if !nested.is_empty() {
        writer.write_stored("nested.zip", nested).unwrap();
    }
    writer.finish().unwrap()
}

#[test]
fn the_copy_of_a_package_with_an_end_record_signature_in_a_part_opens() {
    let (_mode, source) = FUZZ_INPUT.split_first().unwrap();
    let mut overlay = ArchiveOverlay::open(source, LIMITS).unwrap();
    overlay
        .add("word/document.xml", b"<document/>".to_vec())
        .unwrap();
    let output = overlay.write().unwrap();
    assert_eq!(output.kept_count, 1);

    let before = Archive::open(source, LIMITS).unwrap().raw_entry(0).unwrap();
    let mut written = Archive::open(&output.bytes, LIMITS).unwrap();
    let after = written.raw_entry(0).unwrap();
    assert_eq!(after.name(), b"_rels/.rels");
    assert_eq!(after.local_header(), before.local_header());
    assert_eq!(after.data(), before.data());
    assert_eq!(
        written.read("word/document.xml").unwrap().as_deref(),
        Some(&b"<document/>"[..])
    );
}

#[test]
fn the_entry_limit_applies_to_the_package_and_not_to_a_nested_archive() {
    let large = package(300, &[]);
    let source = package(1, &large);
    let mut archive = Archive::open(&source, LIMITS).unwrap();
    assert_eq!(archive.entry_names(), ["0.xml", "nested.zip"]);
    assert_eq!(archive.read("nested.zip").unwrap(), Some(large));

    let small = package(1, &[]);
    assert_eq!(
        Archive::open(&package(300, &small), LIMITS).err(),
        Some(ArchiveError::TooManyEntries {
            count: 301,
            limit: 256
        })
    );
}

const CASES: u64 = 2_000;
const PLANTED_CASES: u64 = 20;
const DATA_BYTES_TO_CHANGE: usize = 100;
const MIMETYPE: &str = "mimetype";
const NAMES: [&str; 6] = [
    MIMETYPE,
    "[Content_Types].xml",
    "_rels/.rels",
    "word/document.xml",
    "word/media/image1.png",
    "docProps/app.xml",
];
const LOCAL_HEADER_LEN: usize = 30;
const CENTRAL_OFFSET: std::ops::Range<usize> = 42..46;
const END_LEN: usize = 22;
const LOCATOR_LEN: usize = 20;
const ZIP64_END_LEN: usize = 56 + LOCATOR_LEN + END_LEN;
const UNIX_HOST: u16 = 3 << 8;
const REGULAR_FILE: u32 = 0o100_644 << 16;
const SOURCE_TIME: [u16; 2] = [0x6000, 0x5821];
const DEFAULT_TIME: [u16; 2] = [0, 33];

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((mixed ^ (mixed >> 31)) % bound as u64) as usize
    }

    fn one_in(&mut self, bound: usize) -> bool {
        self.below(bound) == 0
    }

    fn bytes(&mut self, max: usize) -> Vec<u8> {
        (0..self.below(max + 1))
            .map(|_| self.below(256) as u8)
            .collect()
    }
}

fn u16s(out: &mut Vec<u8>, values: &[u16]) {
    values
        .iter()
        .for_each(|value| out.extend_from_slice(&value.to_le_bytes()));
}

fn u32s(out: &mut Vec<u8>, values: &[u32]) {
    values
        .iter()
        .for_each(|value| out.extend_from_slice(&value.to_le_bytes()));
}

fn end_record(count: u16, directory: Option<(u32, u32)>) -> Vec<u8> {
    let (size, offset) = directory.unwrap_or_default();
    let mut out = b"PK\x05\x06".to_vec();
    u16s(&mut out, &[0, 0, count, count]);
    u32s(&mut out, &[size, offset]);
    u16s(&mut out, &[0]);
    out
}

fn zip64_end_record(count: u32, directory: Option<(u32, u32)>) -> Vec<u8> {
    let (size, offset) = directory.unwrap_or_default();
    let mut out = b"PK\x06\x06".to_vec();
    u32s(&mut out, &[44, 0]);
    u16s(&mut out, &[UNIX_HOST | 45, 45]);
    u32s(&mut out, &[0, 0, count, 0, count, 0, size, 0, offset, 0]);
    out
}

fn zip64_locator(record: usize) -> Vec<u8> {
    let mut out = b"PK\x06\x07".to_vec();
    u32s(&mut out, &[0, record as u32, 0, 1]);
    out
}

struct Part {
    name: &'static str,
    stored: bool,
    start: usize,
    local: Vec<u8>,
    central_without_offset: Vec<u8>,
}

fn part(
    rng: &mut Rng,
    name: &'static str,
    start: usize,
    precedes_end_record: bool,
    nested: &[u8],
) -> Part {
    let mut stored = rng.one_in(2);
    let extra: &[u8] = if rng.one_in(3) {
        b"\x99\x99\x02\x00ab"
    } else {
        b""
    };
    let mut content = rng.bytes(40);
    let mut comment = Vec::new();
    match rng.below(5) {
        0 => content.extend(end_record(60_000, None)),
        1 => content.extend(&end_record(60_000, None)[..END_LEN - 2]),
        2 => content.extend(nested),
        3 if !precedes_end_record => {
            content.splice(0..0, zip64_end_record(60_000, None));
            comment = zip64_locator(start + LOCAL_HEADER_LEN + name.len() + extra.len());
            stored = true;
        }
        _ => {}
    }
    let data = if stored {
        content.clone()
    } else {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&content).unwrap();
        encoder.finish().unwrap()
    };
    let mut crc = Crc::new();
    crc.update(&content);
    let sizes = [crc.sum(), data.len() as u32, content.len() as u32];
    let descriptor = rng.one_in(3);
    let method = if stored { 0 } else { 8 };
    let [time, date] = SOURCE_TIME;
    let common = [20, u16::from(descriptor) << 3, method, time, date];
    let names = [name.len() as u16, extra.len() as u16];

    let mut local = b"PK\x03\x04".to_vec();
    u16s(&mut local, &common);
    u32s(&mut local, if descriptor { &[0; 3] } else { &sizes });
    u16s(&mut local, &names);
    local.extend([name.as_bytes(), extra, &data].concat());
    if descriptor {
        if rng.one_in(2) {
            local.extend(b"PK\x07\x08");
        }
        u32s(&mut local, &sizes);
    }
    let mut central = b"PK\x01\x02\x14\x03".to_vec();
    u16s(&mut central, &common);
    u32s(&mut central, &sizes);
    u16s(&mut central, &names);
    u16s(&mut central, &[comment.len() as u16, 0, 0, 0, 0, 0, 0]);
    central.extend([name.as_bytes(), extra, &comment].concat());
    Part {
        name,
        stored,
        start,
        local,
        central_without_offset: central,
    }
}

fn parts(rng: &mut Rng, nested: &[u8]) -> Vec<Part> {
    let mut names = NAMES.to_vec();
    let count = rng.below(names.len() + 1);
    let mut start = 9 * rng.below(2);
    (0..count)
        .map(|idx| {
            let name = names.remove(rng.below(names.len()));
            let part = part(rng, name, start, idx + 1 == count, nested);
            start += part.local.len() + rng.below(3);
            part
        })
        .collect()
}

fn source(parts: &[Part]) -> Vec<u8> {
    let prefix = parts.first().map_or(0, |part| part.start);
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for part in parts {
        let mut central = part.central_without_offset.clone();
        let offset = (part.start - prefix) as u32;
        central[CENTRAL_OFFSET].copy_from_slice(&offset.to_le_bytes());
        directory.extend(central);
        out.resize(part.start, b'#');
        out.extend(&part.local);
    }
    let place = (directory.len() as u32, (out.len() - prefix) as u32);
    out.extend(directory);
    out.extend(end_record(parts.len() as u16, Some(place)));
    out
}

fn new_headers(
    name: &str,
    stored: bool,
    time: [u16; 2],
    data: &[u8],
    bytes: &[u8],
) -> [Vec<u8>; 2] {
    let mut crc = Crc::new();
    crc.update(bytes);
    let (version, method) = if stored { (10, 0) } else { (20, 8) };
    let mut common = Vec::new();
    u16s(&mut common, &[version, 0, method, time[0], time[1]]);
    u32s(
        &mut common,
        &[crc.sum(), data.len() as u32, bytes.len() as u32],
    );
    u16s(&mut common, &[name.len() as u16, 0]);

    let local = [b"PK\x03\x04", &common[..], name.as_bytes()].concat();
    let mut central = b"PK\x01\x02".to_vec();
    u16s(&mut central, &[UNIX_HOST | version]);
    central.extend(common);
    u16s(&mut central, &[0, 0, 0]);
    u32s(&mut central, &[REGULAR_FILE, 0]);
    central.extend(name.as_bytes());
    [local, central]
}

fn tail(count: usize, directory: &[u8], start: usize) -> Vec<u8> {
    let place = Some((directory.len() as u32, start as u32));
    let end = end_record(count as u16, place);
    let last = directory.len().saturating_sub(LOCATOR_LEN);
    let ends_like_a_locator = directory[last..].starts_with(b"PK\x06\x07");
    if !ends_like_a_locator {
        return end;
    }
    let record = zip64_end_record(count as u32, place);
    let locator = zip64_locator(start + directory.len());
    [record, locator, end].concat()
}

#[derive(Debug, Clone)]
enum Edit {
    Replace(&'static str, Vec<u8>),
    Add(&'static str, Vec<u8>),
    Remove(&'static str),
}

fn edits(rng: &mut Rng) -> Vec<Edit> {
    (0..rng.below(7))
        .map(|_| {
            let name = NAMES[rng.below(NAMES.len())];
            match rng.below(3) {
                0 => Edit::Replace(name, rng.bytes(60)),
                1 => Edit::Add(name, rng.bytes(60)),
                _ => Edit::Remove(name),
            }
        })
        .collect()
}

#[derive(Clone)]
enum State {
    Kept,
    New(Vec<u8>),
    Removed,
}

struct Model<'a> {
    source: Vec<(&'a Part, State)>,
    added: Vec<(&'static str, Vec<u8>)>,
}

impl<'a> Model<'a> {
    fn new(parts: &'a [Part]) -> Self {
        Self {
            source: parts.iter().map(|part| (part, State::Kept)).collect(),
            added: Vec::new(),
        }
    }

    fn try_apply(&mut self, edit: &Edit) -> bool {
        let (Edit::Replace(name, _) | Edit::Add(name, _) | Edit::Remove(name)) = edit;
        let source = self.source.iter().position(|(part, _)| part.name == *name);
        let present = source.filter(|&idx| !matches!(self.source[idx].1, State::Removed));
        let added = self.added.iter().position(|(added, _)| added == name);
        match (edit, present, added) {
            (Edit::Replace(_, bytes), Some(idx), _) => {
                self.source[idx].1 = State::New(bytes.clone())
            }
            (Edit::Replace(_, bytes), None, Some(idx)) => self.added[idx].1 = bytes.clone(),
            (Edit::Remove(_), Some(idx), _) => self.source[idx].1 = State::Removed,
            (Edit::Remove(_), None, Some(idx)) => drop(self.added.remove(idx)),
            (Edit::Add(_, bytes), None, None) => match source {
                Some(idx) if *name != MIMETYPE || (idx == 0 && self.source[0].0.stored) => {
                    self.source[idx].1 = State::New(bytes.clone());
                }
                _ => self.added.push((name, bytes.clone())),
            },
            _ => return false,
        }
        true
    }

    fn check(&self, output: &OverlayOutput, limits: ArchiveLimits) -> Result<(), String> {
        let (first, last): (Vec<_>, Vec<_>) =
            self.added.iter().partition(|(name, _)| *name == MIMETYPE);
        let named = |wanted: fn(&State) -> bool| -> Vec<&str> {
            let parts = self.source.iter().filter(|(_, state)| wanted(state));
            parts.map(|(part, _)| part.name).collect()
        };
        let added: Vec<&str> = first.iter().chain(&last).map(|(name, _)| *name).collect();
        if output.changed_parts != named(|state| matches!(state, State::New(_)))
            || output.removed_parts != named(|state| matches!(state, State::Removed))
            || output.added_parts != added
            || output.kept_count != named(|state| matches!(state, State::Kept)).len()
        {
            return Err("the lists of the parts differ".into());
        }

        let new = |(name, bytes): &&(&'static str, Vec<u8>)| {
            (*name, *name == MIMETYPE, None, State::New(bytes.clone()))
        };
        let expected: Vec<_> = first
            .iter()
            .map(new)
            .chain(
                self.source
                    .iter()
                    .filter(|(_, state)| !matches!(state, State::Removed))
                    .map(|(part, state)| (part.name, part.stored, Some(*part), state.clone())),
            )
            .chain(last.iter().map(new))
            .collect();

        let fail = |error: ArchiveError| error.to_string();
        let mut archive = Archive::open(&output.bytes, limits).map_err(fail)?;
        if archive.entry_names() != expected.iter().map(|entry| entry.0).collect::<Vec<_>>() {
            return Err(format!("the parts are {:?}", archive.entry_names()));
        }
        let count = expected.len();
        let (mut at, mut directory) = (0, Vec::new());
        for (idx, (name, stored, part, state)) in expected.into_iter().enumerate() {
            let entry = archive.raw_entry(idx).map_err(fail)?;
            let local = &output.bytes[at..];
            let (mut central, len) = match (state, part) {
                (State::Kept, Some(part)) => {
                    if !local.starts_with(&part.local) {
                        return Err(format!("{name} does not keep its bytes"));
                    }
                    (part.central_without_offset.clone(), part.local.len())
                }
                (State::New(bytes), _) => {
                    let time = part.map_or(DEFAULT_TIME, |_| SOURCE_TIME);
                    let data = entry.data();
                    let [header, central_without_offset] =
                        new_headers(name, stored, time, data, &bytes);
                    if !local.starts_with(&[&header, data].concat()) {
                        return Err(format!("{name} has a wrong local header"));
                    }
                    if archive.read_index(idx).map_err(fail)? != bytes {
                        return Err(format!("{name} does not have its new bytes"));
                    }
                    (central_without_offset, header.len() + data.len())
                }
                _ => return Err(format!("{name} is not a part")),
            };
            central[CENTRAL_OFFSET].copy_from_slice(&(at as u32).to_le_bytes());
            directory.extend(central);
            at += len;
        }
        if output.bytes[at..] != [&directory[..], &tail(count, &directory, at)].concat() {
            return Err("the bytes after the last part differ".into());
        }
        Ok(())
    }
}

struct Case {
    parts: Vec<Part>,
    source: Vec<u8>,
    edits: Vec<Edit>,
}

impl Case {
    fn new(seed: u64, nested: &[u8]) -> Self {
        let mut rng = Rng(seed);
        let parts = parts(&mut rng, nested);
        let source = source(&parts);
        let edits = edits(&mut rng);
        Self {
            parts,
            source,
            edits,
        }
    }

    fn write(&self, limits: ArchiveLimits) -> (Model<'_>, Result<OverlayOutput, ArchiveError>) {
        let mut model = Model::new(&self.parts);
        let mut overlay = ArchiveOverlay::open(&self.source, limits).unwrap();
        for edit in &self.edits {
            let result = match edit.clone() {
                Edit::Replace(name, bytes) => overlay.replace(name, bytes),
                Edit::Add(name, bytes) => overlay.add(name, bytes),
                Edit::Remove(name) => overlay.remove(name),
            };
            assert_eq!(
                result.is_ok(),
                model.try_apply(edit),
                "{edit:?}: {result:?}"
            );
        }
        (model, overlay.write())
    }
}

fn names_a_zip64_record(bytes: &[u8], locator: &[u8]) -> bool {
    let target = u32::from_le_bytes(locator[8..12].try_into().unwrap());
    bytes
        .get(target as usize..)
        .is_some_and(|record| record.starts_with(b"PK\x06\x06"))
}

fn before_zip64_tail(bytes: &[u8]) -> Option<&[u8]> {
    let (package, tail) = bytes.split_at_checked(bytes.len().checked_sub(ZIP64_END_LEN)?)?;
    tail.starts_with(b"PK\x06\x06").then_some(package)
}

#[test]
fn each_locator_in_a_source_comment_names_the_record_in_its_part() {
    let mut later_parts = 0;
    for seed in 0..CASES {
        let case = Case::new(seed, &[]);
        for (idx, part) in case.parts.iter().enumerate() {
            let central = &part.central_without_offset;
            let comment = &central[central.len().saturating_sub(LOCATOR_LEN)..];
            if comment.starts_with(b"PK\x06\x07") {
                assert!(names_a_zip64_record(&case.source, comment), "seed {seed}");
                later_parts += usize::from(idx > 0);
            }
        }
    }
    assert!(later_parts > 0);
}

#[test]
fn random_edits_give_the_package_of_the_model() {
    let nested = package(257, &[]);
    let (mut fits, mut too_many) = (0, 0);
    let (mut zip64_tails, mut misleading_comments) = (0, 0);
    for seed in 0..CASES {
        let case = Case::new(seed, &nested);
        let (model, output) = case.write(LIMITS);
        let output = output.unwrap();
        if let Err(fault) = model.check(&output, LIMITS) {
            panic!("seed {seed}, {:?}: {fault}", case.edits);
        }
        if let Some(package) = before_zip64_tail(&output.bytes) {
            let comment = &package[package.len() - LOCATOR_LEN..];
            zip64_tails += 1;
            misleading_comments += usize::from(names_a_zip64_record(&output.bytes, comment));
        }

        let tight = ArchiveLimits {
            max_entries: case.parts.len(),
            ..LIMITS
        };
        match case.write(tight) {
            (model, Ok(output)) => {
                assert_eq!(model.check(&output, tight), Ok(()), "seed {seed}");
                fits += 1;
            }
            (_, Err(ArchiveError::TooManyEntries { count, limit })) => {
                let written = Archive::open(&output.bytes, LIMITS).unwrap().len();
                assert_eq!((count, limit), (written, tight.max_entries));
                assert!(count > limit, "seed {seed}");
                too_many += 1;
            }
            (_, Err(error)) => panic!("seed {seed}: {error}"),
        }
    }
    assert!(fits > 0 && too_many > 0);
    assert!(misleading_comments > 0 && zip64_tails > misleading_comments);
}

#[test]
fn the_model_finds_each_planted_fault() {
    let nested = package(257, &[]);
    let (mut changed_bytes, mut edited, mut zip64_tails) = (0, 0, 0);
    for seed in 0..CASES {
        let case = Case::new(seed, &nested);
        let (model, output) = case.write(LIMITS);
        let output = output.unwrap();
        let has_zip64_tail = before_zip64_tail(&output.bytes).is_some();
        if seed >= PLANTED_CASES && !has_zip64_tail {
            continue;
        }
        zip64_tails += usize::from(has_zip64_tail);
        assert_eq!(model.check(&output, LIMITS), Ok(()));
        let finds = |fault: &str, plant: &dyn Fn(&mut OverlayOutput)| {
            let mut faulty = output.clone();
            plant(&mut faulty);
            assert!(
                model.check(&faulty, LIMITS).is_err(),
                "seed {seed}: the model does not find {fault}"
            );
        };
        finds("a wrong count of kept parts", &|output| {
            output.kept_count += 1;
        });
        finds("a wrong list of changed parts", &|output| {
            output.changed_parts.push("x".into());
        });
        finds("a wrong list of added parts", &|output| {
            output.added_parts.push("x".into());
        });
        finds("a wrong list of removed parts", &|output| {
            output.removed_parts.push("x".into());
        });
        finds("a byte in front of the package", &|output| {
            output.bytes.insert(0, b'#');
        });
        finds("a byte after the package", &|output| {
            output.bytes.push(b'#');
        });
        finds("a lost end record", &|output| {
            output.bytes.truncate(output.bytes.len() - END_LEN);
        });

        if model.source.len() != output.kept_count || !output.added_parts.is_empty() {
            let copy = ArchiveOverlay::open(&case.source, LIMITS).unwrap();
            let copy = copy.write().unwrap().bytes;
            finds("a copy with no edit", &|output| {
                output.bytes.clone_from(&copy)
            });
            edited += 1;
        }

        let written = Archive::open(&output.bytes, LIMITS).unwrap();
        let mut at = 0;
        let mut checked = Vec::new();
        for entry in written.raw_entries() {
            let entry = entry.unwrap();
            let descriptor = entry.data_descriptor().unwrap_or_default();
            let data = at + entry.local_header().len();
            let end = data + entry.data().len();
            checked.extend(at..end.min(data + DATA_BYTES_TO_CHANGE));
            checked.extend(end..end + descriptor.len());
            at = end + descriptor.len();
        }
        checked.extend(at..output.bytes.len());
        for at in checked {
            finds("a changed byte", &|output| output.bytes[at] ^= 1);
            changed_bytes += 1;
        }
    }
    assert!(changed_bytes > 1_000 && edited > 10 && zip64_tails > 0);
}

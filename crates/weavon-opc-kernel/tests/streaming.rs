//! Reads and writes one chunk at a time, copies of unchanged entries, and edits that
//! stop in the middle.

use std::cell::RefCell;
use std::collections::BTreeMap;

use weavon_base::deflate::DeflateError;
use weavon_opc_kernel::opc::Package;
use weavon_opc_kernel::zip::{self, Index};
use weavon_opc_kernel::{
    BudgetError, Codec, Error, Fuel, Progress, ReadAt, Result, Session, Sink, Source,
};

mod support;
use support::{BaseCodec, Counter, Recorder, Spy, content, local_record, with};

const CHUNK: usize = 32 << 10;
const TYPES: &[u8] = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="bin" ContentType="application/octet-stream"/></Types>"#;
const TIME: &[u8] = &[0x55, 0x54, 5, 0, 1, 1, 2, 3, 4];

fn fuel() -> Fuel {
    Fuel::new(64 << 20, 300 << 20, 128)
}
fn session() -> Session<'static> {
    with(fuel())
}

/// An entry as another program writes it.
#[derive(Clone, Copy, Default)]
struct Raw<'a> {
    name: &'a str,
    data: &'a [u8],
    /// Zero bytes after `data`, which the CRC-32 does not count.
    zeros: u64,
    deflate: bool,
    extra: &'a [u8],
    /// A data descriptor, with or without a signature.
    descriptor: Option<bool>,
}

fn raw<'a>(name: &'a str, data: &'a [u8]) -> Raw<'a> {
    Raw {
        name,
        data,
        ..Raw::default()
    }
}

/// Writes the entries in this order, with a time, attributes and extra fields that the
/// crate does not write itself.
fn archive(entries: &[Raw<'_>], comment: &[u8], out: &mut dyn Sink) -> Result<()> {
    let mut at = 0u64;
    let mut central = Vec::new();
    for entry in entries {
        let codec = &mut BaseCodec::default();
        let crc = codec.crc32(entry.data).to_le_bytes();
        let mut packed = entry.data.to_vec();
        if entry.deflate {
            packed = vec![0; entry.data.len() + 64];
            codec.start_encode()?;
            let step = codec.encode(entry.data, &mut packed, &mut fuel())?;
            assert!(step.done);
            packed.truncate(step.written);
        }
        let size = |len: usize| ((len as u64 + entry.zeros) as u32).to_le_bytes();
        let sizes = [size(packed.len()), size(entry.data.len())].concat();
        let flags = if entry.descriptor.is_some() { 8 } else { 0 };
        let method = if entry.deflate { 8 } else { 0 };
        let version = [20, 0, flags, 0, method, 0, 7, 8, 9, 90].to_vec();
        let lengths = [entry.name.len() as u8, 0, entry.extra.len() as u8, 0];
        let known = entry.descriptor.is_none();
        let local = [
            &b"PK\x03\x04"[..],
            &version[..],
            if known { &crc[..] } else { &[0; 4] },
            if known { &sizes[..] } else { &[0; 8] },
            &lengths,
            entry.name.as_bytes(),
            entry.extra,
            &packed,
        ]
        .concat();
        central.extend_from_slice(
            &[
                &b"PK\x01\x02\x14\x03"[..],
                &version[..],
                &crc,
                &sizes,
                &lengths,
                &[0, 0, 0, 0, 1, 0, 0, 0, 0xA4, 0x81],
                &u32::try_from(at).map_err(|_| Error::Size)?.to_le_bytes(),
                entry.name.as_bytes(),
                entry.extra,
            ]
            .concat(),
        );
        let mut put = |chunk: &[u8]| {
            at += chunk.len() as u64;
            out.write_all(chunk)
        };
        put(&local)?;
        let mut left = entry.zeros;
        while left != 0 {
            let len = left.min(CHUNK as u64) as usize;
            put(&[0; CHUNK][..len])?;
            left -= len as u64;
        }
        if let Some(signed) = entry.descriptor {
            put(if signed { b"PK\x07\x08" } else { b"" })?;
            put(&crc)?;
            put(&sizes)?;
        }
    }
    let count = [entries.len() as u8, 0];
    out.write_all(&central)?;
    out.write_all(b"PK\x05\x06\0\0\0\0")?;
    out.write_all(&[count, count].concat())?;
    out.write_all(&(central.len() as u32).to_le_bytes())?;
    out.write_all(&u32::try_from(at).map_err(|_| Error::Size)?.to_le_bytes())?;
    out.write_all(&(comment.len() as u16).to_le_bytes())?;
    out.write_all(comment)
}

fn archive_bytes(entries: &[Raw<'_>], comment: &[u8]) -> Result<Vec<u8>> {
    let mut out = Recorder::default();
    archive(entries, comment, &mut out)?;
    Ok(out.bytes)
}

/// A package with entries out of order, each kind of data descriptor, a directory and
/// an archive comment.
fn foreign_package(sheet: &[u8]) -> Result<Vec<u8>> {
    let packed = |name, data| Raw {
        deflate: true,
        ..raw(name, data)
    };
    archive_bytes(
        &[
            Raw {
                extra: TIME,
                descriptor: Some(true),
                ..packed("xl/sheet.xml", sheet)
            },
            packed("[Content_Types].xml", TYPES),
            raw("xl/", b""),
            Raw {
                descriptor: Some(false),
                ..packed("b.bin", b"bbbbbbbbbbbbbbbbbbbbbbbb")
            },
            Raw {
                descriptor: Some(true),
                extra: TIME,
                ..raw("a.bin", b"stored")
            },
            raw("docProps/app.xml", b"<p>1</p>"),
        ],
        b"a comment",
    )
}

fn big_sheet() -> Vec<u8> {
    let rows: String = (0..20_000)
        .map(|i| format!("<c>{}</c>", i * 7919))
        .collect();
    format!("<s>{rows}</s>").into_bytes()
}

fn names(index: &Index<'_>) -> Vec<String> {
    index.members().map(|m| m.name().to_owned()).collect()
}

/// Checks that each entry has equal bytes in both archives, except the ones in `changed`.
fn assert_copies(old: &[u8], new: &[u8], changed: &[&str]) -> Result<()> {
    let s = &mut session();
    let (old, new) = (Index::open(old, s)?, Index::open(new, s)?);
    assert_eq!(names(&old), names(&new));
    for (old, new) in old.members().zip(new.members()) {
        if changed.contains(&old.name()) {
            continue;
        }
        assert_eq!(local_record(old, s)?, local_record(new, s)?, "{old:?}");
        let (old, new) = (old.central_header(), new.central_header());
        assert_eq!(old[..42], new[..42]);
        assert_eq!(old[46..], new[46..]);
    }
    Ok(())
}

#[test]
fn a_raw_edit_calls_the_codec_only_for_the_changed_entry() -> Result<()> {
    let input = foreign_package(&big_sheet())?;
    for from_reader in [false, true] {
        let spy = Spy::new(&input);
        let source = if from_reader {
            spy.source()
        } else {
            Source::from(&input)
        };
        let mut codec = Counter::default();
        let mut out = Recorder::default();
        let mut scope = Session::new(fuel(), &mut codec);
        let s = &mut scope;
        let index = Index::open(source, s)?;
        let edits: &[(&str, &[u8])] = &[("docProps/app.xml", b"<p>1111111111111111</p>")];
        index.write_replacing_to(edits, s, &mut out)?;
        assert_eq!(index.write_replacing(edits, s)?, out.bytes);
        drop(scope);
        assert_eq!((codec.decoded, codec.encoded), (0, 2));
        assert_copies(&input, &out.bytes, &["docProps/app.xml"])?;
        assert!(out.largest <= CHUNK, "{}", out.largest);
        assert_eq!(spy.reads.borrow().is_empty(), !from_reader);
        let end_record = 1;
        let reads = spy.reads.borrow();
        assert!(reads.iter().skip(end_record).all(|read| read.1 <= CHUNK));
    }
    Ok(())
}

#[test]
fn a_package_save_encodes_only_the_changed_parts() -> Result<()> {
    let input = foreign_package(&big_sheet())?;
    let mut codec = Counter::default();
    let mut out = Recorder::default();
    let mut scope = Session::new(fuel(), &mut codec);
    let s = &mut scope;
    let mut package = Package::open(&input, s)?;
    package.put_part("docProps/app.xml", "application/xml", b"<p>2</p>", s)?;
    package.write_to(s, &mut out)?;
    drop(scope);
    let deflated_entries = 3;
    assert_eq!((codec.decoded, codec.encoded), (deflated_entries, 1));
    assert_copies(&input, &out.bytes, &["docProps/app.xml"])
}

#[test]
fn a_save_without_an_edit_is_the_input_and_an_edit_keeps_the_order() -> Result<()> {
    let input = foreign_package(b"<s/>")?;
    let s = &mut session();
    let mut package = Package::open(&input, s)?;
    assert_eq!(package.write_bytes(s)?, input);
    assert_eq!(Index::open(&input, s)?.write_replacing(&[], s)?, input);
    package.replace_parts(&[("docProps/app.xml", b"<p>1</p>")], s)?;
    assert_eq!(package.write_bytes(s)?, input);

    package.replace_parts(&[("docProps/app.xml", b"<p>2</p>")], s)?;
    let output = package.write_bytes(s)?;
    assert_copies(&input, &output, &["docProps/app.xml"])?;
    assert!(output.ends_with(&[0, 0]));
    let pin = package.pin(s)?;
    let expected = weavon_opc_kernel::identity::DocumentPin::from_bytes(&output, &mut s.fuel)?;
    assert_eq!(pin, expected);

    package.put_part("z.bin", "application/octet-stream", b"new", s)?;
    package.put_part("aa.bin", "application/octet-stream", b"new", s)?;
    package.remove_part("b.bin", s)?;
    let output = package.write_bytes(s)?;
    assert_eq!(
        names(&Index::open(&output, s)?),
        [
            "xl/sheet.xml",
            "[Content_Types].xml",
            "xl/",
            "a.bin",
            "docProps/app.xml",
            "aa.bin",
            "z.bin"
        ]
    );
    package.put_part("B.bin", "application/octet-stream", b"back", s)?;
    let output = package.write_bytes(s)?;
    let saved = Package::open(&output, s)?;
    assert_eq!(names(&Index::open(&output, s)?)[3], "B.bin");
    assert_eq!(content(&saved, "b.bin", s)?, b"back");
    assert_eq!(saved.parts().count(), package.parts().count());
    Ok(())
}

#[test]
fn the_order_of_the_edits_does_not_change_the_output() -> Result<()> {
    let input = foreign_package(b"<s/>")?;
    let s = &mut session();
    let mut edits = [("a.bin", b"one".as_slice()), ("xl/sheet.xml", b"<s>2</s>")];
    let mut outputs = Vec::new();
    for _ in 0..2 {
        let mut package = Package::open(&input, s)?;
        for (name, data) in edits {
            package.replace_parts(&[(name, data)], s)?;
        }
        outputs.push(package.write_bytes(s)?);
        outputs.push(Index::open(&input, s)?.write_replacing(&edits, s)?);
        edits.reverse();
    }
    assert!(outputs.iter().all(|output| *output == outputs[0]));
    Ok(())
}

#[test]
fn a_strict_open_finds_a_bad_entry_that_a_raw_edit_copies() -> Result<()> {
    for name in ["xl/sheet.xml", "b.bin", "a.bin"] {
        let mut input = foreign_package(&big_sheet())?;
        let s = &mut session();
        let index = Index::open(&input, s)?;
        let range = index.member(name).ok_or(Error::Zip)?.local_range();
        let content_start = range.start as usize + 30 + name.len();
        let extra = if name == "b.bin" { 0 } else { TIME.len() };
        input[content_start + extra + 1] ^= 0x10;
        let index = Index::open(&input, s)?;
        let bad = index.member(name).ok_or(Error::Zip)?;
        assert!(bad.verify(s).is_err());
        assert!(Package::open(&input, s).is_err());
        if name == "a.bin" {
            assert_eq!(bad.read(s), Err(Error::Crc));
            assert_eq!(Package::open(&input, s).map(drop), Err(Error::Crc));
        }
        let output = index.write_replacing(&[("docProps/app.xml", b"<p>2</p>")], s)?;
        assert_copies(&input, &output, &["docProps/app.xml"])?;
    }
    Ok(())
}

#[test]
fn a_reader_and_a_slice_give_the_same_package() -> Result<()> {
    let input = foreign_package(&big_sheet())?;
    let spy = Spy::new(&input);
    let s = &mut session();
    let mut from_reader = Package::open(spy.source(), s)?;
    let mut from_slice = Package::open(&input, s)?;
    for package in [&mut from_reader, &mut from_slice] {
        package.remove_part("a.bin", s)?;
    }
    assert_eq!(from_reader.write_bytes(s)?, from_slice.write_bytes(s)?);
    assert_eq!(from_reader.pin(s)?, from_slice.pin(s)?);
    for (a, b) in from_reader.entries().zip(from_slice.entries()) {
        assert_eq!(a.name(), b.name());
        assert_eq!(a.digest_sha256(s)?, b.digest_sha256(s)?);
    }
    Ok(())
}

/// A source that has fewer bytes than it says, from a position on.
struct Short<'a>(&'a [u8], u64);
impl ReadAt for Short<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> Result<()> {
        if (offset..offset + dst.len() as u64).contains(&self.1) {
            return Err(Error::Source);
        }
        Spy::new(self.0).read_exact_at(offset, dst)
    }
}

#[test]
fn a_fault_of_the_source_or_the_sink_ends_the_operation() -> Result<()> {
    let input = foreign_package(b"<s/>")?;
    let s = &mut session();
    for at in 0..input.len() as u64 {
        let short = Short(&input, at);
        let reader: &dyn ReadAt = &short;
        assert_eq!(Package::open(reader, s).map(drop), Err(Error::Source));
    }
    let mut package = Package::open(&input, s)?;
    package.replace_parts(&[("a.bin", b"one")], s)?;
    let output = package.write_bytes(s)?;
    let mut complete = Recorder::default();
    package.write_to(s, &mut complete)?;
    assert_eq!(complete.bytes, output);
    for fail_at in 0..complete.chunks {
        let mut out = Recorder {
            fail_at: Some(fail_at),
            ..Recorder::default()
        };
        assert_eq!(package.write_to(s, &mut out), Err(Error::Sink));
        assert!(output.starts_with(&out.bytes));
    }
    assert_eq!(package.write_bytes(s)?, output);
    Ok(())
}

/// Opens, edits and saves a package in one operation.
fn edit(input: &[u8], s: &mut Session<'_>) -> Result<Vec<u8>> {
    let mut package = Package::open(input, s)?;
    package.put_part("new.xml", "application/xml", b"<new/>", s)?;
    package.remove_part("b.bin", s)?;
    package.write_bytes(s)
}

#[test]
fn a_stop_at_any_time_ends_the_operation() -> Result<()> {
    let input = foreign_package(b"<s/>")?;
    let complete = edit(&input, &mut session())?;
    let mut calls = 0;
    loop {
        let mut left = calls;
        let mut stop = || {
            left -= 1;
            left < 0
        };
        let codec = BaseCodec::default();
        match edit(
            &input,
            &mut Session::new(fuel(), codec).with_stop(&mut stop),
        ) {
            Err(Error::Stopped) => calls += 1,
            result => {
                assert_eq!(result?, complete);
                break;
            }
        }
    }
    assert!(calls > 20, "{calls}");
    Ok(())
}

#[test]
fn a_small_budget_ends_the_operation_and_a_large_one_gives_the_output() -> Result<()> {
    let input = foreign_package(b"<s>text</s>")?;
    let complete = edit(&input, &mut session())?;
    let mut finished = [false; 2];
    for limit in (0..1 << 17).step_by(131) {
        for (i, (bytes, steps, fault)) in [
            (limit, 1 << 24, BudgetError::BytesExhausted),
            (1 << 24, limit, BudgetError::StepsExhausted),
        ]
        .into_iter()
        .enumerate()
        {
            match edit(&input, &mut with(Fuel::new(bytes, steps, 16))) {
                Err(error) => assert_eq!(error, Error::Budget(fault)),
                Ok(output) => {
                    assert_eq!(output, complete);
                    finished[i] = true;
                }
            }
        }
    }
    assert_eq!(finished, [true; 2]);
    Ok(())
}

#[test]
fn an_edit_with_a_small_budget_leaves_the_package() -> Result<()> {
    let input = foreign_package(b"<s/>")?;
    let s = &mut session();
    let mut package = Package::open(&input, s)?;
    let mut failures = 0;
    for limit in (0..40_000).step_by(13) {
        match package.remove_part("b.bin", &mut with(Fuel::new(limit, 1 << 20, 16))) {
            Ok(removed) => {
                assert!(removed && failures > 5, "{failures}");
                assert!(package.part("b.bin").is_none());
                return Ok(());
            }
            Err(error) => {
                assert_eq!(error, Error::Budget(BudgetError::BytesExhausted));
                assert_eq!(package.write_bytes(s)?, input);
                failures += 1;
            }
        }
    }
    panic!("the edit never succeeds");
}

#[test]
fn entries_must_fill_the_archive() -> Result<()> {
    let entries = [raw("a", b"one"), raw("b", b"two")];
    let good = archive_bytes(&entries, b"")?;
    let (record, header) = (34, 47);
    let cd = 2 * record;
    let s = &mut session();
    Index::open(&good, s)?;
    let put = |bytes: &mut Vec<u8>, at: usize, value: usize| {
        bytes[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
    };
    for (gap, moved) in [(0, 2), (record, 1), (cd, 0)] {
        let mut bytes = good.clone();
        bytes.splice(gap..gap, *b"gap");
        let cd = cd + 3;
        for entry in 2 - moved..2 {
            put(&mut bytes, cd + entry * header + 42, entry * record + 3);
        }
        put(&mut bytes, cd + 2 * header + 16, cd);
        let error = Index::open(&bytes, s).map(drop);
        assert_eq!(error, Err(Error::EntryRange), "gap at {gap}");
        assert_eq!(Index::open(Spy::new(&bytes).source(), s).map(drop), error);
    }
    let mut overlap = good.clone();
    put(&mut overlap, cd + header + 42, record - 1);
    assert!(Index::open(&overlap, s).is_err());
    Ok(())
}

#[test]
fn a_directory_header_has_one_zip64_field_with_only_the_expected_values() -> Result<()> {
    let open = |bytes: &[u8]| Index::open(bytes, &mut session()).err();
    let unexpected = [&[1, 0, 8, 0][..], &[9; 8]].concat();
    for (extra, expected) in [
        (&[1, 0, 0, 0][..], None),
        (&unexpected, Some(Error::Directory)),
        (&[1, 0, 0, 0, 1, 0, 0, 0], Some(Error::Header)),
    ] {
        let entry = Raw {
            extra,
            ..raw("a", b"data")
        };
        assert_eq!(open(&archive_bytes(&[entry], b"")?), expected);
    }
    let mut bytes = archive_bytes(&[raw("a", b"data")], b"")?;
    let header = 30 + 1 + 4;
    bytes[header + 34] = 1;
    assert_eq!(open(&bytes), Some(Error::Directory));
    Ok(())
}

#[test]
fn a_false_entry_count_fails_before_a_reservation() -> Result<()> {
    let mut bytes = archive_bytes(&[raw("a", b"data")], b"")?;
    let end = bytes.len() - 22;
    for count in [end + 8, end + 10] {
        bytes[count..count + 2].copy_from_slice(&60_000u16.to_le_bytes());
    }
    let s = &mut with(Fuel::new(1000, 100_000, 8));
    assert_eq!(Index::open(&bytes, s).err(), Some(Error::Directory));
    Ok(())
}

#[test]
fn the_step_budget_pays_for_each_byte_and_each_entry() -> Result<()> {
    let steps = |run: &mut dyn FnMut(&mut Session<'_>) -> Result<()>| {
        let s = &mut session();
        let before = s.fuel.steps_left();
        run(s).map(|()| before - s.fuel.steps_left())
    };
    let data = big_sheet();
    let packed = |name, data| Raw {
        deflate: true,
        ..raw(name, data)
    };
    let input = archive_bytes(&[raw("a", &data), packed("b", &data)], b"")?;
    let index = Index::open(&input, &mut session())?;
    let sink = &mut Recorder::default();
    let copied = steps(&mut |s| index.write_replacing_to(&[], s, sink))?;
    assert!(copied >= input.len());
    for name in ["a", "b"] {
        let member = index.member(name).ok_or(Error::Zip)?;
        assert!(steps(&mut |s| member.verify(s))? >= data.len());
    }
    let names: Vec<_> = (100..200).map(|i| i.to_string()).collect();
    let empty = || names.iter().map(|name| (name.as_str(), &b""[..]));
    let written = steps(&mut |s| zip::write_to(empty(), s, sink))?;
    assert!(written >= names.len() * 46);
    Ok(())
}

#[test]
fn an_edit_must_name_one_file_of_the_archive() -> Result<()> {
    let input = foreign_package(b"<s/>")?;
    let s = &mut session();
    let index = Index::open(&input, s)?;
    for edits in [
        &[("missing", b"x".as_slice())][..],
        &[("xl/", b"x")],
        &[("a.bin", b"x"), ("A.BIN", b"y")],
    ] {
        assert_eq!(index.write_replacing(edits, s), Err(Error::InvalidEdit));
    }
    Ok(())
}

#[test]
fn a_size_that_deflate_cannot_give_fails_before_the_codec_starts() -> Result<()> {
    let mut input = archive_bytes(
        &[Raw {
            deflate: true,
            ..raw("a", &[7; 100])
        }],
        b"",
    )?;
    let cd = input.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    for at in [22, cd + 24] {
        input[at..at + 4].copy_from_slice(&(60u32 << 20).to_le_bytes());
    }
    let mut codec = Counter::default();
    let mut scope = Session::new(fuel(), &mut codec);
    let s = &mut scope;
    let index = Index::open(&input, s)?;
    let before = s.fuel.bytes_left();
    assert_eq!(index.member("a").unwrap().read(s), Err(Error::Size));
    assert_eq!(s.fuel.bytes_left(), before);
    drop(scope);
    assert_eq!(codec.decoded, 0);
    Ok(())
}

/// Returns the same step and the same CRC-32 each time.
#[derive(Clone, Copy, Debug)]
struct Fixed {
    read: usize,
    written: usize,
    done: bool,
    crc: u32,
}
impl Fixed {
    fn step(self) -> Result<Progress> {
        Ok(Progress {
            read: self.read,
            written: self.written,
            done: self.done,
        })
    }
}
impl Codec for Fixed {
    fn start_decode(&mut self, _: u64) -> Result<()> {
        Ok(())
    }
    fn decode(&mut self, _: &[u8], _: bool, _: &mut [u8], _: &mut Fuel) -> Result<Progress> {
        self.step()
    }
    fn start_encode(&mut self) -> Result<()> {
        Ok(())
    }
    fn encode(&mut self, _: &[u8], _: &mut [u8], _: &mut Fuel) -> Result<Progress> {
        self.step()
    }
    fn start_crc32(&mut self) {}
    fn crc32(&mut self, _: &[u8]) -> u32 {
        self.crc
    }
}

#[test]
fn a_faulty_codec_cannot_stop_the_checks() -> Result<()> {
    let input = archive_bytes(
        &[Raw {
            deflate: true,
            ..raw("a", &[7; 100])
        }],
        b"",
    )?;
    let index = Index::open(&input, &mut session())?;
    let member = index.member("a").unwrap();
    let packed = member.local_range().count() - 31;
    let codec = |read, written, done| Fixed {
        read,
        written,
        done,
        crc: member.crc32(),
    };
    let truncated = Error::Deflate(DeflateError::Truncated);
    for (codec, expected) in [
        (codec(packed, 100, true), Ok(())),
        (codec(packed, 99, true), Err(Error::Size)),
        (codec(packed + 1, 100, true), Err(Error::Size)),
        (
            codec(packed - 1, 100, true),
            Err(Error::Deflate(DeflateError::TrailingData)),
        ),
        (codec(0, 60, false), Err(Error::Size)),
        (codec(0, 1 << 20, false), Err(Error::Size)),
        (codec(0, 0, false), Err(truncated)),
    ] {
        let mut sink = Recorder::default();
        let s = &mut Session::new(fuel(), codec);
        assert_eq!(member.decode_to(s, &mut sink), expected, "{codec:?}");
        assert!(sink.bytes.len() <= 100, "{codec:?}");
        if expected.is_ok() {
            // This codec charges nothing itself.
            let steps = fuel().steps_left() - s.fuel.steps_left();
            assert!(steps >= packed + 100);
        }
    }

    let new = [1; 50];
    let crc = BaseCodec::default().crc32(&new);
    let codec = |read, written, done| Fixed {
        read,
        written,
        done,
        crc,
    };
    let edit = |codec| index.write_replacing(&[("a", &new)], &mut Session::new(fuel(), codec));
    for (read, written, expected) in [
        (0, 0, truncated),
        (51, 1, Error::Size),
        (1, 51, Error::Size),
    ] {
        assert_eq!(edit(codec(read, written, false)), Err(expected));
    }
    let stored = edit(codec(50, 50, true))?;
    let index = Index::open(&stored, &mut session())?;
    assert_eq!(index.member("a").unwrap().read(&mut session())?, new);
    Ok(())
}

#[test]
fn two_end_records_are_refused() -> Result<()> {
    let with_comment = |len: usize| {
        let len = (len as u16).to_le_bytes();
        let record = [&b"PK\x05\x06"[..], &[0; 16], &len].concat();
        archive_bytes(&[raw("a", &record)], b"")
    };
    let after = with_comment(0)?.len() - 31 - 22;
    for (len, expected) in [
        (after - 1, None),
        (after, Some(Error::Directory)),
        (after + 1, None),
    ] {
        let input = with_comment(len)?;
        assert_eq!(Index::open(&input, &mut session()).err(), expected);
    }
    Ok(())
}

/// An archive with long runs of zero bytes, which take no memory.
#[derive(Default)]
struct Sparse {
    len: u64,
    chunks: RefCell<BTreeMap<u64, Vec<u8>>>,
}
impl Sink for Sparse {
    fn write_all(&mut self, chunk: &[u8]) -> Result<()> {
        if *chunk != [0; CHUNK][..chunk.len()] {
            self.chunks.borrow_mut().insert(self.len, chunk.to_vec());
        }
        self.len += chunk.len() as u64;
        Ok(())
    }
}
impl ReadAt for Sparse {
    fn len(&self) -> u64 {
        self.len
    }
    fn read_exact_at(&self, offset: u64, dst: &mut [u8]) -> Result<()> {
        dst.fill(0);
        let end = offset + dst.len() as u64;
        let chunks = self.chunks.borrow();
        let first = offset.saturating_sub(CHUNK as u64);
        for (&at, chunk) in chunks.range(first..end) {
            for (i, &byte) in chunk.iter().enumerate() {
                let at = at + i as u64;
                if (offset..end).contains(&at) {
                    dst[(at - offset) as usize] = byte;
                }
            }
        }
        Ok(())
    }
}

#[test]
fn an_entry_that_moves_past_four_gibibytes_gets_a_zip64_offset() -> Result<()> {
    let sentinel = u64::from(u32::MAX);
    let tail_start = sentinel - 100;
    let first = 30 + 1 + 3;
    let second = 30 + 3;
    let mut input = Sparse::default();
    archive(
        &[
            raw("a", b"one"),
            Raw {
                zeros: tail_start - first - second,
                ..raw("big", b"")
            },
            Raw {
                extra: TIME,
                ..raw("tail", b"end")
            },
        ],
        b"",
        &mut input,
    )?;
    let s = &mut with(Fuel::new(4 << 20, usize::MAX, 16));
    let reader: &dyn ReadAt = &input;
    let index = Index::open(reader, s)?;
    let tail = index.member("tail").ok_or(Error::Zip)?;
    assert_eq!(tail.local_range().start, tail_start);
    let old = tail.central_header().to_vec();

    let mut grown = Sparse::default();
    let longer: Vec<u8> = (0..103).collect();
    index.write_replacing_to(&[("a", &longer)], s, &mut grown)?;
    let reader: &dyn ReadAt = &grown;
    let grown_index = Index::open(reader, s)?;
    let moved = grown_index.member("tail").ok_or(Error::Zip)?;
    assert_eq!(moved.local_range().start, sentinel);
    assert_eq!(moved.read(s)?, b"end");
    assert_eq!(local_record(moved, s)?, local_record(tail, s)?);
    let mut expected = old.clone();
    expected[6] = 45;
    expected[30] = 9 + 12;
    expected[42..46].fill(0xFF);
    expected.extend_from_slice(&[1, 0, 8, 0]);
    expected.extend_from_slice(&sentinel.to_le_bytes());
    assert_eq!(moved.central_header(), expected);

    let mut rewritten = Sparse::default();
    index.write_replacing_to(&[("a", &longer), ("tail", b"new")], s, &mut rewritten)?;
    let reader: &dyn ReadAt = &rewritten;
    let rewritten = Index::open(reader, s)?;
    let new = rewritten.member("tail").ok_or(Error::Zip)?;
    assert_eq!(new.local_range().start, sentinel);
    assert_eq!(new.read(s)?, b"new");

    let mut shrunk = Sparse::default();
    grown_index.write_replacing_to(&[("a", b"")], s, &mut shrunk)?;
    let reader: &dyn ReadAt = &shrunk;
    let shrunk_index = Index::open(reader, s)?;
    let back = shrunk_index.member("tail").ok_or(Error::Zip)?;
    assert_eq!(back.local_range().start, tail_start - 3);
    let at = expected.len() - 8;
    expected[at..].copy_from_slice(&(tail_start - 3).to_le_bytes());
    assert_eq!(back.central_header(), expected);
    Ok(())
}

#[test]
fn a_new_archive_has_the_same_bytes_in_a_sink() -> Result<()> {
    let sheet = big_sheet();
    let items = [("b", sheet.as_slice()), ("a", b"tiny")];
    let s = &mut session();
    let mut out = Recorder::default();
    zip::write_to(items, s, &mut out)?;
    assert_eq!(zip::write(items, s)?, out.bytes);
    assert!(out.bytes.len() < sheet.len());
    Ok(())
}

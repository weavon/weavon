//! `weavon-opc-kernel` over the `flate2` codec and a `ByteSource`. The reader of this
//! crate checks its results on the packages of the repository.
#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]

use std::io;
use std::path::{Path, PathBuf};

use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter, FlateCodec, KernelSource};
use weavon_core::byte_source::ByteSource;
use weavon_opc_kernel::opc::Package;
use weavon_opc_kernel::zip::{self, Index};
use weavon_opc_kernel::{Codec, Error, Fuel, Progress, ReadAt, Session, Sink, Source};

const EXTENSIONS: [&str; 7] = ["docx", "pptx", "xlsx", "odt", "ods", "odp", "epub"];
const TYPES: &str = "[Content_Types].xml";

fn session() -> Session<'static> {
    Session::new(Fuel::new(256 << 20, 256 << 20, 256), FlateCodec::default())
}

fn packages(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            packages(&path, out);
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| EXTENSIONS.contains(&ext))
        {
            out.push(path);
        }
    }
}

fn contents(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(String::from)
        .collect();
    names
        .into_iter()
        .map(|name| {
            let bytes = archive.read(&name).unwrap().unwrap();
            (name, bytes)
        })
        .collect()
}

/// Checks that `after` has new content for `name` and an exact copy of each other entry.
fn assert_only_change(before: &[u8], after: &[u8], name: &str, new: &[u8]) {
    let open = |bytes| Archive::open(bytes, ArchiveLimits::default()).unwrap();
    let (old_archive, new_archive) = (open(before), open(after));
    let old: Vec<_> = old_archive.raw_entries().map(Result::unwrap).collect();
    let copies: Vec<_> = new_archive.raw_entries().map(Result::unwrap).collect();
    assert_eq!(old.len(), copies.len());
    for (old, copy) in old.iter().zip(&copies) {
        assert_eq!(old.name(), copy.name());
        assert_eq!(old.is_copied_by(copy), old.name() != name.as_bytes());
    }
    let mut expected = contents(before);
    expected.iter_mut().find(|(n, _)| n == name).unwrap().1 = new.to_vec();
    assert_eq!(contents(after), expected);
}

fn check(bytes: &[u8]) -> Result<bool, Error> {
    let index = Index::open(bytes, &mut session())?;
    let read: Vec<_> = index
        .members()
        .map(|member| Ok((member.name().to_owned(), member.read(&mut session())?)))
        .collect::<Result<_, Error>>()?;
    assert_eq!(read, contents(bytes));
    assert_eq!(index.write_replacing(&[], &mut session())?, bytes);
    let Some((name, old)) = read
        .iter()
        .find(|(name, _)| name.ends_with(".xml") && name != TYPES)
    else {
        return Ok(false);
    };
    let new = [old, &b"\n<!-- changed -->\n"[..]].concat();
    let edited = index.write_replacing(&[(name, &new)], &mut session())?;
    assert_only_change(bytes, &edited, name, &new);
    if index.member(TYPES).is_none() {
        return Ok(false);
    }
    let mut package = Package::open(bytes, &mut session())?;
    assert_eq!(package.write_bytes(&mut session())?, bytes);
    package.replace_parts(&[(name, &new)], &mut session())?;
    assert_eq!(package.write_bytes(&mut session())?, edited);
    Ok(true)
}

#[test]
fn an_edit_of_each_package_copies_each_other_entry() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut paths = Vec::new();
    packages(&root.join("conformance/fixtures"), &mut paths);
    packages(&root.join("benchmarks/inputs"), &mut paths);
    packages(&root.join("crates"), &mut paths);
    paths.sort();
    let (mut raw, mut office) = (0, 0);
    let mut refused = Vec::new();
    for path in &paths {
        let bytes = std::fs::read(path).unwrap();
        match check(&bytes) {
            Ok(true) => office += 1,
            Ok(false) => raw += 1,
            Err(error) => refused.push(format!("{}: {error:?}", path.display())),
        }
    }
    eprintln!("{office} Office packages, {raw} other packages");
    assert_eq!(refused, [""; 0]);
    assert!(office >= 40, "only {office} Office packages");
    assert!(raw >= 5, "only {raw} other packages");
}

fn noise(len: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_u32;
    std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as u8
    })
    .take(len)
    .collect()
}

/// Contents around the sizes of the buffers, with and without repeats.
fn samples() -> Vec<Vec<u8>> {
    let text = b"<w:p><w:r><w:t>Weavon keeps each byte</w:t></w:r></w:p>".repeat(4000);
    let mut samples = vec![Vec::new(), b"a".to_vec(), noise(100_000)];
    for len in [1000, 32767, 32768, 32769, 65536, text.len()] {
        samples.push(text[..len].to_vec());
    }
    samples.push([noise(40_000), text].concat());
    samples
}

#[test]
fn the_kernel_deflates_as_the_archive_writer_does() {
    for sample in samples() {
        let kernel = zip::write([("part.xml", &sample[..])], &mut session()).unwrap();
        let mut writer = ArchiveWriter::new();
        writer
            .write_smallest_with_time("part.xml", &sample, None)
            .unwrap();
        let writer = writer.finish().unwrap();
        let open = |bytes| Archive::open(bytes, ArchiveLimits::default()).unwrap();
        let (kernel_archive, writer_archive) = (open(&kernel), open(&writer));
        let ours = kernel_archive.raw_entry(0).unwrap();
        let theirs = writer_archive.raw_entry(0).unwrap();
        assert_eq!(ours.method(), theirs.method(), "{} bytes", sample.len());
        assert!(ours.data() == theirs.data(), "{} bytes", sample.len());
        assert_eq!(contents(&kernel), [("part.xml".to_owned(), sample)]);
    }
}

#[test]
fn one_codec_reads_and_writes_many_entries() {
    let samples = samples();
    let names: Vec<_> = (0..samples.len()).map(|i| format!("{i:02}.xml")).collect();
    let items = || names.iter().map(String::as_str).zip(samples.iter());
    let mut s = session();
    let bytes = zip::write(items().map(|(n, d)| (n, &d[..])), &mut s).unwrap();
    let index = Index::open(&bytes, &mut s).unwrap();
    for (name, sample) in items().rev() {
        assert!(index.member(name).unwrap().read(&mut s).unwrap() == *sample);
    }
}

#[test]
fn changed_deflate_data_never_gives_other_content() {
    let text = &samples()[4];
    let bytes = zip::write([("part.xml", &text[..])], &mut session()).unwrap();
    let archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    let data = archive.raw_entry(0).unwrap().data();
    let start = data.as_ptr() as usize - bytes.as_ptr() as usize;
    let mut refused = 0;
    for at in start..start + data.len() {
        for bit in 0..8 {
            let mut changed = bytes.clone();
            changed[at] ^= 1 << bit;
            let index = Index::open(&changed, &mut session()).unwrap();
            let read = index.member("part.xml").unwrap().read(&mut session());
            match read {
                // Another distance or a padding bit can give the same bytes.
                Ok(content) => assert!(content == *text, "byte {at} bit {bit}"),
                Err(Error::Deflate(_) | Error::Size | Error::Crc) => refused += 1,
                Err(error) => panic!("byte {at} bit {bit} gives {error:?}"),
            }
        }
    }
    assert!(refused > data.len() * 7, "only {refused} refused");
}

#[test]
fn deflate_data_without_its_last_block_is_not_complete() {
    let mut packed = Vec::with_capacity(100);
    flate2::Compress::new(flate2::Compression::default(), false)
        .compress_vec(b"text", &mut packed, flate2::FlushCompress::Sync)
        .unwrap();
    let mut codec = FlateCodec::default();
    let mut fuel = Fuel::new(0, 0, 0);
    let mut output = [0; 100];
    codec.start_decode(4).unwrap();
    for (input, written) in [(&packed[..], 4), (&[], 0)] {
        let step = codec.decode(input, true, &mut output, &mut fuel).unwrap();
        let expected = Progress {
            read: input.len(),
            written,
            done: false,
        };
        assert_eq!(step, expected);
    }
}

/// Gives a few bytes at a time, and is interrupted before each of them. The reads after
/// `limit` fail.
struct Slow {
    bytes: Vec<u8>,
    limit: u64,
    interrupted: std::sync::atomic::AtomicBool,
}

impl ByteSource for Slow {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        if offset >= self.limit {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the disk is slow"));
        }
        if !self
            .interrupted
            .fetch_xor(true, std::sync::atomic::Ordering::Relaxed)
        {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let rest = &self.bytes[offset as usize..];
        let count = rest.len().min(buf.len()).min(777);
        buf[..count].copy_from_slice(&rest[..count]);
        Ok(count)
    }
}

struct Collect(Vec<u8>);

impl Sink for Collect {
    fn write_all(&mut self, chunk: &[u8]) -> Result<(), Error> {
        self.0.extend_from_slice(chunk);
        Ok(())
    }
}

#[test]
fn a_byte_source_gives_the_result_of_a_slice() {
    let samples = samples();
    let items = [("a.bin", &samples[2][..]), ("b.xml", &samples[8][..])];
    let bytes = zip::write(items, &mut session()).unwrap();
    let edits = [("b.xml", &b"<new/>"[..])];
    let expected = Index::open(&bytes, &mut session())
        .and_then(|index| index.write_replacing(&edits, &mut session()))
        .unwrap();

    let mut slow = Slow {
        limit: bytes.len() as u64,
        bytes,
        interrupted: false.into(),
    };
    let reader = KernelSource::new(&slow);
    let index = Index::open(&reader as &dyn ReadAt, &mut session()).unwrap();
    let mut out = Collect(Vec::new());
    index
        .write_replacing_to(&edits, &mut session(), &mut out)
        .unwrap();
    assert!(out.0 == expected);
    assert!(reader.take_error().is_none());

    slow.limit = 50_000;
    let reader = KernelSource::new(&slow);
    let source = Source::Reader(&reader);
    let error = Index::open(source, &mut session()).unwrap_err();
    assert_eq!(error, Error::Source);
    let cause = reader.take_error().unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::TimedOut);
    assert!(reader.take_error().is_none());
}

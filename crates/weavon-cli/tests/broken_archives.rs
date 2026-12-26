//! Compat mode gives the error text and the exit code of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> for each broken DOCX archive that
//! [`cases`] makes. `tests/data/broken-archives.tsv` holds the oracle results.
//! Run `record_the_oracle_results` with `WEAVON_ORACLE_PANDOC` set to record
//! them again.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed command or temp file operation stops the test"
)]

use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use weavon_archive::zip::ArchiveWriter;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const RESULTS: &str = "tests/data/broken-archives.tsv";
const LOCAL_SIG: &[u8; 4] = b"PK\x03\x04";
const CENTRAL_SIG: &[u8; 4] = b"PK\x01\x02";
const EOCD_SIG: &[u8; 4] = b"PK\x05\x06";

/// The parts of the base package. The document part comes last, so that a
/// cut in its data keeps the other parts whole.
fn parts() -> [(&'static str, String); 3] {
    [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_owned(),
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned(),
        ),
        ("word/document.xml", document("Hello")),
    ]
}

fn document(text: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>"#
    )
}

fn package(parts: &[(&str, String)], stored: bool) -> Vec<u8> {
    let mut zip = ArchiveWriter::new();
    for (name, text) in parts {
        if stored {
            zip.write_stored(name, text.as_bytes()).unwrap();
        } else {
            zip.write_deflated(name, text.as_bytes()).unwrap();
        }
    }
    zip.finish().unwrap()
}

fn u16_at(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

/// The structure borders of an archive that [`package`] wrote.
struct Layout {
    /// For each entry: the local header start, the name end, the data end.
    locals: Vec<(usize, usize, usize)>,
    /// The start of each central directory entry.
    centrals: Vec<usize>,
    central_start: usize,
    eocd: usize,
}

fn layout(bytes: &[u8]) -> Layout {
    let eocd = bytes.len() - 22;
    assert_eq!(&bytes[eocd..eocd + 4], EOCD_SIG);
    let central_start = u32_at(bytes, eocd + 16);
    let mut centrals = Vec::new();
    let mut locals = Vec::new();
    let mut at = central_start;
    while at < eocd {
        assert_eq!(&bytes[at..at + 4], CENTRAL_SIG);
        centrals.push(at);
        let local = u32_at(bytes, at + 42);
        let compressed = u32_at(bytes, at + 20);
        let name_end = local + 30 + u16_at(bytes, local + 26);
        let data_start = name_end + u16_at(bytes, local + 28);
        locals.push((local, name_end, data_start + compressed));
        at += 46 + u16_at(bytes, at + 28) + u16_at(bytes, at + 30) + u16_at(bytes, at + 32);
    }
    Layout {
        locals,
        centrals,
        central_start,
        eocd,
    }
}

fn with_u16(bytes: &[u8], at: usize, value: u16) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[at..at + 2].copy_from_slice(&value.to_le_bytes());
    out
}

fn with_u32(bytes: &[u8], at: usize, value: u32) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    out
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[derive(Clone, Copy, PartialEq)]
enum Descriptor {
    None,
    Signed,
    Unsigned,
    /// Flag bit 3 with no descriptor after the data.
    FlagOnly,
}

/// A change that puts a fault in one entry of a handmade archive.
type Change = fn(&mut Part);

/// One entry of a handmade archive, with the faults to write.
#[derive(Clone)]
struct Part {
    name: &'static str,
    data: Vec<u8>,
    deflated: bool,
    descriptor: Descriptor,
    descriptor_sizes: Option<(u32, u32)>,
    descriptor_uncompressed_delta: u32,
    local_sizes: bool,
    local_crc_xor: u32,
    local_name: Option<&'static str>,
    local_method: Option<u16>,
    method_override: Option<u16>,
    local_uncompressed: Option<u32>,
    local_extra: Vec<u8>,
    flags: u16,
    central_compressed_delta: u32,
    central_uncompressed_delta: i64,
    central_comment: Vec<u8>,
    skip_central: bool,
}

impl Part {
    fn new(name: &'static str, data: &str) -> Self {
        Part {
            name,
            data: data.as_bytes().to_vec(),
            deflated: false,
            descriptor: Descriptor::None,
            descriptor_sizes: None,
            descriptor_uncompressed_delta: 0,
            local_sizes: false,
            local_crc_xor: 0,
            local_name: None,
            local_method: None,
            method_override: None,
            local_uncompressed: None,
            local_extra: Vec::new(),
            flags: 0,
            central_compressed_delta: 0,
            central_uncompressed_delta: 0,
            central_comment: Vec::new(),
            skip_central: false,
        }
    }
}

fn raw_deflate(data: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(data);
    crc.sum()
}

fn handmade(parts: &[Part]) -> Vec<u8> {
    handmade_with_comment(parts, b"", 0)
}

fn handmade_with_comment(parts: &[Part], comment: &[u8], comment_len: u16) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let mut count = 0u16;
    for part in parts {
        let method: u16 = if part.deflated { 8 } else { 0 };
        let stored = part.data.clone();
        let compressed = if part.deflated {
            raw_deflate(&part.data)
        } else {
            stored
        };
        let crc = crc32(&part.data);
        let descriptor = part.descriptor != Descriptor::None;
        let flags = part.flags | if descriptor { 8 } else { 0 };
        let local_name = part.local_name.unwrap_or(part.name);
        let (local_crc, local_compressed, local_uncompressed) = if descriptor && !part.local_sizes {
            (0, 0, 0)
        } else {
            (
                crc ^ part.local_crc_xor,
                compressed.len() as u32,
                part.data.len() as u32,
            )
        };
        let offset = out.len() as u32;
        out.extend(LOCAL_SIG);
        for value in [
            20,
            flags,
            part.local_method.or(part.method_override).unwrap_or(method),
            0,
            0x21,
        ] {
            out.extend(value.to_le_bytes());
        }
        for value in [
            local_crc,
            local_compressed,
            part.local_uncompressed.unwrap_or(local_uncompressed),
        ] {
            out.extend(value.to_le_bytes());
        }
        out.extend((local_name.len() as u16).to_le_bytes());
        out.extend((part.local_extra.len() as u16).to_le_bytes());
        out.extend(local_name.as_bytes());
        out.extend(&part.local_extra);
        out.extend(&compressed);
        let (descriptor_compressed, descriptor_uncompressed) = part.descriptor_sizes.unwrap_or((
            compressed.len() as u32,
            part.data.len() as u32 + part.descriptor_uncompressed_delta,
        ));
        if part.descriptor == Descriptor::Signed {
            out.extend(b"PK\x07\x08");
        }
        if matches!(part.descriptor, Descriptor::Signed | Descriptor::Unsigned) {
            for value in [crc, descriptor_compressed, descriptor_uncompressed] {
                out.extend(value.to_le_bytes());
            }
        }
        if part.skip_central {
            continue;
        }
        count += 1;
        central.extend(CENTRAL_SIG);
        for value in [
            20u16,
            20,
            flags,
            part.method_override.unwrap_or(method),
            0,
            0x21,
        ] {
            central.extend(value.to_le_bytes());
        }
        let uncompressed = i64::from(part.data.len() as u32) + part.central_uncompressed_delta;
        for value in [
            crc,
            compressed.len() as u32 + part.central_compressed_delta,
            uncompressed as u32,
        ] {
            central.extend(value.to_le_bytes());
        }
        for value in [
            part.name.len() as u16,
            0,
            part.central_comment.len() as u16,
            0,
            0,
        ] {
            central.extend(value.to_le_bytes());
        }
        central.extend(0u32.to_le_bytes());
        central.extend(offset.to_le_bytes());
        central.extend(part.name.as_bytes());
        central.extend(&part.central_comment);
    }
    let central_start = out.len() as u32;
    out.extend(&central);
    out.extend(EOCD_SIG);
    for value in [0u16, 0, count, count] {
        out.extend(value.to_le_bytes());
    }
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(central_start.to_le_bytes());
    out.extend(comment_len.to_le_bytes());
    out.extend(comment);
    out
}

/// Returns the broken archives, each with a unique name.
fn cases() -> Vec<(String, Vec<u8>)> {
    let mut cases: Vec<(String, Vec<u8>)> = Vec::new();
    let mut add = |name: String, bytes: Vec<u8>| cases.push((name, bytes));
    for (kind, stored) in [("stored", true), ("deflated", false)] {
        let base = package(&parts(), stored);
        let shape = layout(&base);
        let last = shape.locals.len() - 1;
        let (doc_start, doc_name_end, doc_end) = shape.locals[last];
        let doc_central = shape.centrals[last];
        let total = base.len();
        // A cut at each structure border.
        let mut cuts = vec![
            ("local-1", shape.locals[1].0),
            ("local-1-signature", shape.locals[1].0 + 4),
            ("local-1-fields", shape.locals[1].0 + 30),
            ("document-local", doc_start),
            ("document-signature", doc_start + 4),
            ("document-fields", doc_start + 30),
            ("document-name", doc_name_end),
            ("document-data", (doc_name_end + doc_end) / 2),
            ("central", shape.central_start),
            ("central-signature", shape.central_start + 4),
            ("central-fields", shape.central_start + 46),
            ("central-last", doc_central),
            ("eocd", shape.eocd),
            ("eocd-signature", shape.eocd + 4),
            ("eocd-counts", shape.eocd + 10),
            ("eocd-offset", shape.eocd + 20),
            ("last-byte", total - 1),
        ];
        cuts.dedup_by_key(|(_, at)| *at);
        for (border, at) in cuts {
            add(format!("{kind}-cut-{border}"), base[..at].to_vec());
        }
        // Wrong signatures.
        add(
            format!("{kind}-signature-local-0"),
            with_u32(&base, 0, 0x0403_4b51),
        );
        add(
            format!("{kind}-signature-document-local"),
            with_u32(&base, doc_start, 0),
        );
        add(
            format!("{kind}-signature-central-0"),
            with_u32(&base, shape.central_start, 0x0201_4b51),
        );
        add(
            format!("{kind}-signature-eocd"),
            with_u32(&base, shape.eocd, 0x0605_4b51),
        );
        // Wrong offsets.
        let central_offset = shape.central_start as u32;
        for (label, value) in [
            ("plus-1", central_offset + 1),
            ("minus-1", central_offset - 1),
            ("zero", 0),
            ("huge", u32::MAX),
        ] {
            add(
                format!("{kind}-eocd-offset-{label}"),
                with_u32(&base, shape.eocd + 16, value),
            );
        }
        for (label, value) in [
            ("plus-1", doc_start as u32 + 1),
            ("zero", 0),
            ("huge", u32::MAX),
        ] {
            add(
                format!("{kind}-document-offset-{label}"),
                with_u32(&base, doc_central + 42, value),
            );
        }
        // Wrong sizes.
        let compressed = (doc_end - doc_name_end) as u32;
        for (label, value) in [
            ("plus-1", compressed + 1),
            ("minus-1", compressed - 1),
            ("zero", 0),
            ("huge", u32::MAX),
        ] {
            add(
                format!("{kind}-central-compressed-{label}"),
                with_u32(&base, doc_central + 20, value),
            );
            add(
                format!("{kind}-local-compressed-{label}"),
                with_u32(&base, doc_start + 18, value),
            );
        }
        let uncompressed = u32_at(&base, doc_central + 24) as u32;
        add(
            format!("{kind}-central-uncompressed-plus-1"),
            with_u32(&base, doc_central + 24, uncompressed + 1),
        );
        add(
            format!("{kind}-central-crc"),
            with_u32(
                &base,
                doc_central + 16,
                u32_at(&base, doc_central + 16) as u32 ^ 1,
            ),
        );
        let central_size = (shape.eocd - shape.central_start) as u32;
        for (label, value) in [("plus-1", central_size + 1), ("minus-1", central_size - 1)] {
            add(
                format!("{kind}-eocd-size-{label}"),
                with_u32(&base, shape.eocd + 12, value),
            );
        }
        let count = shape.centrals.len() as u16;
        for (label, value) in [("plus-1", count + 1), ("zero", 0), ("max", u16::MAX)] {
            add(
                format!("{kind}-eocd-count-{label}"),
                with_u16(
                    &with_u16(&base, shape.eocd + 8, value),
                    shape.eocd + 10,
                    value,
                ),
            );
        }
        // Unknown compression methods.
        for method in [12u16, 14, 99] {
            add(
                format!("{kind}-method-{method}-central"),
                with_u16(&base, doc_central + 10, method),
            );
            add(
                format!("{kind}-method-{method}-both"),
                with_u16(
                    &with_u16(&base, doc_central + 10, method),
                    doc_start + 8,
                    method,
                ),
            );
        }
        add(
            format!("{kind}-method-99-local"),
            with_u16(&base, doc_start + 8, 99),
        );
        // Bytes around the archive.
        add(format!("{kind}-prefix-1"), cat(&[b"\0", &base]));
        add(format!("{kind}-prefix-junk"), cat(&[&[b'J'; 100], &base]));
        add(format!("{kind}-suffix"), cat(&[&base, b"TRAILING"]));
        let mut gap = cat(&[
            &base[..shape.central_start],
            &[b'G'; 64],
            &base[shape.central_start..],
        ]);
        gap = with_u32(&gap, shape.eocd + 64 + 16, central_offset + 64);
        add(format!("{kind}-gap-before-central"), gap);
    }
    // A signature inside a stored payload, then a cut before the real end
    // record.
    for (label, payload) in [
        ("zero-fields", cat(&[EOCD_SIG, &[0; 18]])),
        (
            "bogus-fields",
            cat(&[
                EOCD_SIG,
                &[1, 0, 1, 0, 9, 0, 9, 0],
                &[0x40, 0, 0, 0, 0x10, 0, 0, 0, 0, 0],
            ]),
        ),
        ("central-signature", cat(&[CENTRAL_SIG, &[0; 42]])),
        ("local-signature", cat(&[LOCAL_SIG, &[0; 26]])),
    ] {
        let placeholder = "X".repeat(payload.len());
        let mut with_payload = parts();
        with_payload[2].1 = document(&placeholder);
        let mut bytes = package(&with_payload, true);
        let shape = layout(&bytes);
        let at = bytes
            .windows(payload.len())
            .position(|window| window == placeholder.as_bytes())
            .unwrap();
        bytes[at..at + payload.len()].copy_from_slice(&payload);
        add(
            format!("stored-payload-{label}-cut"),
            bytes[..shape.eocd].to_vec(),
        );
    }
    // Handmade archives for the fields that `ArchiveWriter` always sets.
    let document_part = |change: Change| {
        let mut entries = vec![
            Part::new("[Content_Types].xml", &parts()[0].1),
            Part::new("_rels/.rels", &parts()[1].1),
            Part::new("word/document.xml", &document("Hello")),
        ];
        change(&mut entries[2]);
        handmade(&entries)
    };
    let handmade_cases: [(&str, Change); 25] = [
        ("descriptor-signed-stored", |p| {
            p.descriptor = Descriptor::Signed
        }),
        ("descriptor-signed-deflated", |p| {
            p.deflated = true;
            p.descriptor = Descriptor::Signed;
        }),
        ("descriptor-unsigned-stored", |p| {
            p.descriptor = Descriptor::Unsigned
        }),
        ("descriptor-unsigned-deflated", |p| {
            p.deflated = true;
            p.descriptor = Descriptor::Unsigned;
        }),
        ("descriptor-missing-deflated", |p| {
            p.deflated = true;
            p.descriptor = Descriptor::FlagOnly;
        }),
        ("descriptor-signature-in-stored-data", |p| {
            p.data = document("PK\x07\x08Hello").into_bytes();
            p.descriptor = Descriptor::Signed;
        }),
        ("descriptor-compressed-size-wrong", |p| {
            p.deflated = true;
            p.descriptor = Descriptor::Signed;
            p.descriptor_sizes = Some((1, 2));
        }),
        ("descriptor-uncompressed-size-wrong", |p| {
            p.deflated = true;
            p.descriptor = Descriptor::Signed;
            p.descriptor_uncompressed_delta = 1;
        }),
        ("descriptor-stored-central-size-wrong", |p| {
            p.descriptor = Descriptor::Signed;
            p.central_compressed_delta = 5;
        }),
        ("descriptor-with-local-sizes-stored", |p| {
            p.descriptor = Descriptor::Signed;
            p.local_sizes = true;
        }),
        ("descriptor-with-local-sizes-deflated", |p| {
            p.deflated = true;
            p.descriptor = Descriptor::Signed;
            p.local_sizes = true;
        }),
        ("descriptor-missing-stored", |p| {
            p.descriptor = Descriptor::FlagOnly
        }),
        ("descriptor-missing-with-local-sizes", |p| {
            p.descriptor = Descriptor::FlagOnly;
            p.local_sizes = true;
        }),
        ("descriptor-size-wrong-with-local-sizes", |p| {
            p.descriptor = Descriptor::Signed;
            p.local_sizes = true;
            p.descriptor_sizes = Some((3, 4));
        }),
        ("local-crc-wrong-stored", |p| p.local_crc_xor = 1),
        ("local-crc-wrong-deflated", |p| {
            p.deflated = true;
            p.local_crc_xor = 1;
        }),
        ("local-name-differs", |p| {
            p.local_name = Some("word/other.xml")
        }),
        ("local-deflated-central-stored", |p| {
            p.local_method = Some(8)
        }),
        ("encryption-flag", |p| p.flags = 1),
        ("deflate-stream-corrupt", |p| {
            p.method_override = Some(8);
        }),
        ("local-uncompressed-huge", |p| {
            p.local_uncompressed = Some(u32::MAX)
        }),
        ("central-uncompressed-minus-1", |p| {
            p.central_uncompressed_delta = -1
        }),
        ("local-without-central-entry", |p| p.skip_central = true),
        ("local-extra-field", |p| {
            p.local_extra = b"\x99\x99\x04\x00abcd".to_vec()
        }),
        ("central-comment", |p| p.central_comment = b"note".to_vec()),
    ];
    for (label, change) in handmade_cases {
        add(format!("handmade-{label}"), document_part(change));
    }
    let mut duplicate = vec![
        Part::new("[Content_Types].xml", &parts()[0].1),
        Part::new("_rels/.rels", &parts()[1].1),
        Part::new("word/document.xml", &document("First")),
        Part::new("word/document.xml", &document("Second")),
    ];
    add("handmade-duplicate-name".to_owned(), handmade(&duplicate));
    duplicate.truncate(3);
    for (label, comment, length) in [
        ("comment", b"hello".to_vec(), 5u16),
        ("comment-length-too-long", Vec::new(), 10),
        ("comment-length-short", b"hello world".to_vec(), 3),
    ] {
        add(
            format!("handmade-{label}"),
            handmade_with_comment(&duplicate, &comment, length),
        );
    }
    // Short inputs.
    for (label, bytes) in [
        ("empty", Vec::new()),
        ("pk-3", b"PK\x03".to_vec()),
        ("local-signature-only", LOCAL_SIG.to_vec()),
        ("local-signature-garbage", cat(&[LOCAL_SIG, &[b'x'; 100]])),
        ("central-signature-only", CENTRAL_SIG.to_vec()),
        ("eocd-only", cat(&[EOCD_SIG, &[0; 18]])),
        ("random", vec![b'x'; 100]),
    ] {
        add(format!("short-{label}"), bytes);
    }
    cases
}

struct Outcome {
    code: i32,
    stdout: String,
    stderr: String,
}

/// The longest run of one conversion. A longer run stops with the code -1.
const RUN_LIMIT: Duration = Duration::from_secs(60);

fn run(program: &Path, compat: bool, input: &Path) -> Outcome {
    let mut command = Command::new(program);
    if compat {
        command.arg("--compat=pandoc-3.14");
    }
    let mut child = command
        .args(["-f", "docx", "-t", "plain"])
        .arg(input)
        .env("GHCRTS", "-M3g")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = read_in_thread(child.stdout.take().unwrap());
    let stderr = read_in_thread(child.stderr.take().unwrap());
    let started = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code().unwrap_or(-1);
        }
        if started.elapsed() >= RUN_LIMIT {
            child.kill().unwrap();
            child.wait().unwrap();
            break -1;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    Outcome {
        code,
        stdout: lf_lines(&stdout.join().unwrap()),
        stderr: String::from_utf8_lossy(&stderr.join().unwrap()).into_owned(),
    }
}

fn read_in_thread(mut pipe: impl Read + Send + 'static) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).unwrap();
        bytes
    })
}

/// Returns `stdout` with LF line ends, as the oracle results store it. On
/// Windows each line of the standard output must end in CRLF.
fn lf_lines(stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(stdout);
    if cfg!(windows) {
        assert!(
            !text.replace("\r\n", "").contains('\n'),
            "a line without CRLF: {text:?}"
        );
        text.replace("\r\n", "\n")
    } else {
        text.into_owned()
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

fn line(name: &str, result: &Outcome) -> String {
    format!(
        "{name}\t{}\t{}\t{}",
        result.code,
        escape(&result.stdout),
        escape(&result.stderr)
    )
}

struct Work(PathBuf);

impl Work {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-broken-archives-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Work(dir)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn results(program: &Path, compat: bool, label: &str) -> Vec<String> {
    let work = Work::new(label);
    cases()
        .iter()
        .map(|(name, bytes)| {
            let input = work.0.join(format!("{name}.docx"));
            fs::write(&input, bytes).unwrap();
            line(name, &run(program, compat, &input))
        })
        .collect()
}

#[test]
fn the_generator_makes_at_least_60_distinct_archives() {
    let cases = cases();
    let mut names: Vec<&str> = cases.iter().map(|(name, _)| name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), cases.len(), "each case has a unique name");
    assert!(cases.len() >= 60, "{} cases", cases.len());
}

#[test]
fn compat_mode_matches_the_oracle_for_each_broken_archive() {
    let expected = fs::read_to_string(RESULTS).unwrap();
    let expected: Vec<&str> = expected.lines().filter(|l| !l.starts_with('#')).collect();
    let actual = results(Path::new(WEAVON), true, "compat");
    let mut report = String::new();
    for (want, got) in expected.iter().zip(&actual) {
        // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> crashes with a backtrace on a corrupt deflate stream.
        // Compat mode refuses the file as a DOCX that does not parse.
        let crash = want.contains("HasCallStack backtrace");
        let refused = got.ends_with("\t63\t\tcouldn't parse docx file: DocxError\\n");
        if want != got && !(crash && refused) {
            let _ = writeln!(report, "oracle: {want}\nweavon: {got}\n");
        }
    }
    assert_eq!(
        expected.len(),
        actual.len(),
        "record the oracle results again"
    );
    assert!(report.is_empty(), "{report}");
}

#[test]
#[ignore = "needs WEAVON_ORACLE_PANDOC; writes tests/data/broken-archives.tsv"]
fn record_the_oracle_results() {
    let oracle = PathBuf::from(std::env::var_os("WEAVON_ORACLE_PANDOC").unwrap());
    let version = Command::new(&oracle).arg("--version").output().unwrap();
    let version = String::from_utf8_lossy(&version.stdout);
    let first = version.lines().next().unwrap_or_default();
    let mut text = format!("# {first}\n");
    for row in results(&oracle, false, "oracle") {
        text.push_str(&row);
        text.push('\n');
    }
    fs::write(RESULTS, text).unwrap();
}

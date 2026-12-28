//! Helpers of the tests of a plugin. These are a short text outline of the
//! Pandoc JSON output, and a run of the release WebAssembly module in the plugin host
//! of Weavon, `weavon_wasm_filter`, with `PluginLimits::restricted()`.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a test helper stops the test at a failed step"
)]

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use flate2::Crc;
use weavon_ast::json::{from_json, parse_value, write_json};
use weavon_ast::{Attr, Block, Inline, MetaValue};
use weavon_core::byte_source::SliceSource;
use weavon_core::pack::{
    PackBuilder, PackIndex, PackKind, PackLimits, PackName, PluginDescriptor, RootKeyRing,
    SigningKey, verify_pack,
};
use weavon_core::{Context, PureHost};
use weavon_plugin_sdk::{Entry, Failure, run_on_bytes, run_on_bytes_with_fuel};
use weavon_wasm_filter::{PluginError, PluginLimits, run_plugin_to_writer_with_context};

use crate::zip::LOCAL;

/// Raw deflate data with no content. Each type of block has a string that ends
/// at the end of a byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyBlock {
    /// One stored block.
    Stored,
    /// Four blocks with the fixed codes.
    Fixed,
    /// One block with its own codes for 286 literals and 16 distances, and one
    /// stored block.
    Dynamic,
}

impl EmptyBlock {
    const fn bytes(self) -> &'static [u8] {
        match self {
            EmptyBlock::Stored => &[0, 0, 0, 0xFF, 0xFF],
            EmptyBlock::Fixed => &[0x02, 0x08, 0x20, 0x80, 0],
            EmptyBlock::Dynamic => &[
                0xEC, 0x0F, 0x05, 0x40, 0x10, 0x00, 0xC8, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
                0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x9F, 0xFE, 0xFF,
                0xFF, 0xFF, 0x7F, 0xF9, 0x9F, 0x47, 0x00, 0x00, 0x00, 0xFF, 0xFF,
            ],
        }
    }

    /// Deflate data with `count` strings of this block, and a last block.
    pub fn repeat(self, count: usize) -> Vec<u8> {
        let mut data = self.bytes().repeat(count);
        data.extend([1, 0, 0, 0xFF, 0xFF]);
        data
    }
}

/// Deflate data that has `count` matches of the smallest length in one block
/// with the fixed codes, and the content of the data.
pub fn short_matches(count: usize) -> (Vec<u8>, Vec<u8>) {
    let mut bits = String::from("110");
    bits.push_str("10101000");
    bits.push_str(&"000000100000".repeat(count));
    bits.push_str("0000000");
    (bytes_of(&bits), vec![b'x'; 1 + 3 * count])
}

/// The bytes of the digits `bits`. The first digit is the lowest bit.
fn bytes_of(bits: &str) -> Vec<u8> {
    let bytes = bits.as_bytes().chunks(8).map(|bits| {
        let bits = bits.iter().rev();
        bits.fold(0, |byte, bit| byte << 1 | (bit & 1))
    });
    bytes.collect()
}

/// Deflate data that has `count` matches of the smallest length in one block,
/// and the content of the data. The length and the distance of a match have
/// the longest codes. Each match can have two literals before it, whose codes
/// have ten bits.
pub fn long_codes(count: usize, has_literals: bool) -> (Vec<u8>, Vec<u8>) {
    const FIRST: u8 = b'a';
    const TENTH: u8 = b'j';
    const LAST: u8 = b'n';
    // One code for each length from 1 to 14, and two codes of 15 bits. Each code
    // is a number of ones and a zero, and the last code has only ones.
    let code = |len: usize| "1".repeat(len - 1) + "0";
    let longest = "1".repeat(15);
    let literals = (0..=257_u16).map(|symbol| match u8::try_from(symbol) {
        Ok(byte @ FIRST..=LAST) => byte - FIRST + 1,
        Ok(_) => 0,
        Err(_) => 15,
    });
    let distances = (0..16).map(|symbol| if symbol == 0 { 15 } else { symbol });
    let mut bits = String::from("101");
    // The codes of the lengths from 0 to 15 have four bits each.
    bits.push_str("10000 11110 1111 000 000 000");
    bits.push_str(&" 001".repeat(16));
    for len in literals.chain(distances) {
        bits.push_str(&format!(" {len:04b}"));
    }
    bits.push_str(&code(1));
    let mut matched = longest + &code(15);
    let mut content = vec![TENTH; 2];
    if has_literals {
        matched.insert_str(0, &code(10).repeat(2));
        content.extend([TENTH; 3]);
    } else {
        content = vec![FIRST; 3];
    }
    bits.push_str(&matched.repeat(count));
    bits.push_str(&code(15));
    bits.retain(|bit| bit != ' ');
    let content = [vec![FIRST], content.repeat(count)].concat();
    (bytes_of(&bits), content)
}

/// An entry of [`raw_zip`]. A usual ZIP writer refuses a wrong name or a wrong
/// field.
#[derive(Debug, Clone)]
pub struct RawFile {
    /// The bytes of the name.
    pub name: Vec<u8>,
    /// The flags. Bit 11 tells that the name is UTF-8.
    pub flags: u16,
    /// The flags in the local header, or `None` for the same flags.
    pub local_flags: Option<u16>,
    /// The extra fields in the central directory.
    pub extra: Vec<u8>,
    /// The extra fields in the local header.
    pub local_extra: Vec<u8>,
    is_deflated: bool,
    data: Vec<u8>,
    len: usize,
    crc: u32,
}

impl RawFile {
    /// A file with no compression.
    pub fn stored(name: impl Into<Vec<u8>>, content: &[u8]) -> RawFile {
        let mut crc = Crc::new();
        crc.update(content);
        RawFile {
            name: name.into(),
            flags: 0,
            local_flags: None,
            extra: Vec::new(),
            local_extra: Vec::new(),
            is_deflated: false,
            data: content.to_vec(),
            len: content.len(),
            crc: crc.sum(),
        }
    }

    /// A file whose compressed data has `block`, and then the content with no
    /// compression.
    pub fn with_block(name: impl Into<Vec<u8>>, content: &[u8], block: EmptyBlock) -> RawFile {
        let len = (content.len() as u16).to_le_bytes();
        let last = [&[1], &len[..], &len.map(|byte| !byte)].concat();
        RawFile::deflated(name, content, [block.bytes(), &last, content].concat())
    }

    /// A file whose content the deflate data `data` gives.
    pub fn deflated(name: impl Into<Vec<u8>>, content: &[u8], data: Vec<u8>) -> RawFile {
        RawFile {
            is_deflated: true,
            data,
            ..RawFile::stored(name, content)
        }
    }

    /// An Info-ZIP Unicode Path field (APPNOTE 4.6.9) with `name` for this
    /// file.
    pub fn unicode_path(&self, name: impl AsRef<[u8]>) -> Vec<u8> {
        let name = name.as_ref();
        let mut crc = Crc::new();
        crc.update(&self.name);
        let len = (name.len() as u16 + 5).to_le_bytes();
        let crc = crc.sum().to_le_bytes();
        [&[0x75, 0x70][..], &len, &[1], &crc, name].concat()
    }
}

/// A ZIP archive of `files`, which are names and contents. The compressed data
/// of a file has `block`, and then the content with no compression.
pub fn zip_with_blocks(files: &[(Vec<u8>, Vec<u8>)], block: EmptyBlock) -> Vec<u8> {
    let files = files.iter();
    let files = files.map(|(name, content)| RawFile::with_block(name.clone(), content, block));
    raw_zip(&files.collect::<Vec<_>>())
}

/// A ZIP archive of `files`.
pub fn raw_zip(files: &[RawFile]) -> Vec<u8> {
    let le16 = |number: usize| (number as u16).to_le_bytes();
    let le32 = |number: usize| (number as u32).to_le_bytes();
    let (mut archive, mut directory) = (Vec::new(), Vec::new());
    for file in files {
        let method = if file.is_deflated { 8 } else { 0 };
        let fields = [
            &[method, 0][..],
            &[0; 4],
            &file.crc.to_le_bytes(),
            &le32(file.data.len()),
            &le32(file.len),
            &le16(file.name.len()),
        ];
        let fields = fields.concat();
        let local_flags = file.local_flags.unwrap_or(file.flags);
        directory.extend(
            [
                b"PK\x01\x02",
                &[20, 0][..],
                &[20, 0],
                &file.flags.to_le_bytes(),
                &fields,
                &le16(file.extra.len()),
                &[0; 10],
                &le32(archive.len()),
                &file.name,
                &file.extra,
            ]
            .concat(),
        );
        let extra = &file.local_extra;
        let extra_len = le16(extra.len());
        archive.extend(
            [
                LOCAL,
                &[20, 0][..],
                &local_flags.to_le_bytes(),
                &fields,
                &extra_len,
                &file.name,
                extra,
                &file.data,
            ]
            .concat(),
        );
    }
    let count = le16(files.len());
    let (start, len) = (le32(archive.len()), le32(directory.len()));
    archive.extend(directory);
    archive.extend(
        [
            b"PK\x05\x06",
            &[0; 4][..],
            &count,
            &count,
            &len,
            &start,
            &[0; 2],
        ]
        .concat(),
    );
    archive
}

fn attr_text(attr: &Attr) -> String {
    let mut text = String::new();
    for class in &attr.classes {
        text.push('.');
        text.push_str(class);
    }
    if !attr.id.is_empty() {
        text.push('#');
        text.push_str(&attr.id);
    }
    for (key, value) in &attr.attributes {
        text.push_str(&format!("[{key}={value}]"));
    }
    text
}

/// A short text of `inlines`. It has `[b:x]` for strong text, `[i:x]` for
/// emphasis, `[text](url)` for a link, and `<br>` for a line break.
pub fn inline_text(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Str(text) => text.to_string(),
            Inline::Space => " ".to_owned(),
            Inline::SoftBreak => "\\n".to_owned(),
            Inline::LineBreak => "<br>".to_owned(),
            Inline::Strong(inner) => format!("[b:{}]", inline_text(inner)),
            Inline::Emph(inner) => format!("[i:{}]", inline_text(inner)),
            Inline::Underline(inner) => format!("[u:{}]", inline_text(inner)),
            Inline::Strikeout(inner) => format!("[s:{}]", inline_text(inner)),
            Inline::Superscript(inner) => format!("[sup:{}]", inline_text(inner)),
            Inline::Subscript(inner) => format!("[sub:{}]", inline_text(inner)),
            Inline::Code(code) => format!("`{}`", code.1),
            Inline::Link(link) => format!("[{}]({})", inline_text(&link.1), link.2.url),
            Inline::Image(image) => format!("![{}]({})", inline_text(&image.1), image.2.url),
            Inline::Span(span) => format!("[span{}:{}]", attr_text(&span.0), inline_text(&span.1)),
            Inline::Note(blocks) => {
                let mut lines = Vec::new();
                block_lines(blocks, "", &mut lines);
                format!("[note:{}]", lines.join(" | "))
            }
            other => format!("{other:?}"),
        })
        .collect()
}

fn cells_text(cells: &[weavon_ast::Cell]) -> String {
    let cells: Vec<String> = cells
        .iter()
        .map(|cell| {
            let mut lines = Vec::new();
            block_lines(&cell.content, "", &mut lines);
            lines.join(" ").replace("plain: ", "")
        })
        .collect();
    cells.join(" | ")
}

fn block_lines(blocks: &[Block], prefix: &str, lines: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Para(inlines) => lines.push(format!("{prefix}para: {}", inline_text(inlines))),
            Block::Plain(inlines) => lines.push(format!("{prefix}plain: {}", inline_text(inlines))),
            Block::Header(header) => lines.push(format!(
                "{prefix}h{}{}: {}",
                header.0,
                attr_text(&header.1),
                inline_text(&header.2)
            )),
            Block::Div(div) => block_lines(
                &div.1,
                &format!("{prefix}div{}> ", attr_text(&div.0)),
                lines,
            ),
            Block::BlockQuote(inner) => block_lines(inner, &format!("{prefix}> "), lines),
            Block::BulletList(items) => {
                for item in items {
                    block_lines(item, &format!("{prefix}- "), lines);
                }
            }
            Block::OrderedList(list) => {
                for (number, item) in (list.0.start..).zip(&list.1) {
                    block_lines(item, &format!("{prefix}{number}. "), lines);
                }
            }
            Block::DefinitionList(entries) => {
                for (term, definitions) in entries {
                    lines.push(format!("{prefix}term: {}", inline_text(term)));
                    for definition in definitions {
                        block_lines(definition, &format!("{prefix}: "), lines);
                    }
                }
            }
            Block::Table(table) => {
                let rows = table.head.rows.iter().map(|row| ("th", row));
                let body = table.bodies.iter().flat_map(|body| &body.body);
                for (kind, row) in rows.chain(body.map(|row| ("td", row))) {
                    let line = format!("{prefix}{kind}: {}", cells_text(&row.cells));
                    lines.push(line.trim_end().to_owned());
                }
            }
            Block::CodeBlock(code) => {
                lines.push(format!("{prefix}code: {}", code.1.replace('\n', "\\n")));
            }
            Block::HorizontalRule => lines.push(format!("{prefix}hr")),
            other => lines.push(format!("{prefix}{other:?}")),
        }
    }
}

fn meta_text(value: &MetaValue) -> String {
    match value {
        MetaValue::MetaInlines(inlines) => inline_text(inlines),
        MetaValue::MetaString(text) => text.to_string(),
        MetaValue::MetaList(items) => {
            let items: Vec<String> = items.iter().map(meta_text).collect();
            format!("[{}]", items.join("; "))
        }
        other => format!("{other:?}"),
    }
}

/// The outline of a Pandoc JSON document, with one line for each metadata
/// field, and one line for each block, list item, or table row. The
/// output must be the canonical JSON of its document.
pub fn canonical_outline(output: &[u8]) -> String {
    let text = std::str::from_utf8(output).expect("the output is UTF-8");
    let doc = from_json(text).expect("the output is Pandoc JSON");
    let mut canonical = Vec::new();
    write_json(&doc, &mut canonical).expect("the document writes");
    assert_eq!(
        String::from_utf8_lossy(&canonical),
        text,
        "the output is the canonical JSON of its document"
    );
    let mut lines: Vec<String> = doc
        .meta
        .0
        .iter()
        .map(|(key, value)| format!("meta {key}: {}", meta_text(value)))
        .collect();
    block_lines(&doc.blocks, "", &mut lines);
    lines.join("\n")
}

/// The release WebAssembly module of a plugin.
pub struct Module {
    /// The file name of the module.
    pub file_name: String,
    /// The bytes of the module.
    pub bytes: Vec<u8>,
}

fn wasm_artifact(messages: &[u8]) -> PathBuf {
    let messages = std::str::from_utf8(messages).expect("Cargo prints UTF-8");
    let mut modules = messages
        .lines()
        .filter_map(|line| parse_value(line, 64).ok())
        .filter_map(|tape| {
            let root = tape.root();
            if root.lookup("reason")?.as_str()? != "compiler-artifact" {
                return None;
            }
            root.lookup("filenames")?
                .items()
                .filter_map(|file| file.as_str())
                .find(|file| file.ends_with(".wasm"))
                .map(PathBuf::from)
        });
    let module = modules.next().expect("Cargo builds a .wasm file");
    assert_eq!(modules.next(), None, "Cargo builds one .wasm file");
    module
}

/// Builds the release module of the package `package` for
/// `wasm32-unknown-unknown` once for each test program, in the target
/// folder of the test program.
pub fn module(package: &str) -> &'static Module {
    static MODULE: OnceLock<(String, Module)> = OnceLock::new();
    let (built, module) = MODULE.get_or_init(|| {
        let exe = std::env::current_exe().expect("the test knows its path");
        let target_dir: PathBuf = exe
            .ancestors()
            .nth(3)
            .expect("target/PROFILE/deps/TEST")
            .into();
        let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.toml");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let build = Command::new(cargo)
            .args([
                "build",
                "--release",
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                package,
                "--message-format=json-render-diagnostics",
            ])
            .arg("--manifest-path")
            .arg(manifest)
            .arg("--target-dir")
            .arg(&target_dir)
            .stderr(Stdio::inherit())
            .output()
            .expect("cargo starts");
        assert!(build.status.success(), "the release module builds");
        let path = wasm_artifact(&build.stdout);
        let module = Module {
            file_name: path
                .file_name()
                .and_then(|name| name.to_str())
                .expect("the module has a file name")
                .to_owned(),
            bytes: std::fs::read(&path).expect("the release module exists"),
        };
        (package.to_owned(), module)
    });
    assert_eq!(built, package, "one test program tests one package");
    module
}

/// The limits of `weavon` without `--sandbox`.
pub fn usual_limits() -> PluginLimits {
    let mut limits = PluginLimits::default();
    limits.max_fuel = 500_000_000;
    limits
}

/// Runs `module` on `input` with `limits`, and gives the fuel that the run used,
/// or its error, and the output.
pub fn run_with(
    module: &Module,
    input: &[u8],
    limits: &PluginLimits,
) -> (Result<u64, PluginError>, Vec<u8>) {
    let context = Context::new(Box::new(PureHost::sandboxed()));
    let mut output = Vec::new();
    let result = run_plugin_to_writer_with_context(
        &module.bytes,
        &SliceSource(input),
        &mut output,
        limits,
        &context,
    );
    (result.map(|stats| stats.fuel_used), output)
}

/// Runs `module` on `input` with `PluginLimits::restricted()`.
pub fn run(module: &Module, input: &[u8]) -> (Result<u64, PluginError>, Vec<u8>) {
    run_with(module, input, &PluginLimits::restricted())
}

/// The status that `module` gives for `input` with `limits`, and the output. The
/// run must end with a status, not with an error of the host.
pub fn status(module: &Module, input: &[u8], limits: &PluginLimits) -> (i32, Vec<u8>) {
    match run_with(module, input, limits) {
        (Ok(_), output) => (0, output),
        (Err(PluginError::PluginReturned(status)), output) => (status, output),
        (Err(error), _) => panic!("the plugin gives a status, not {error:?}"),
    }
}

/// The words "limit of one run." in Pandoc JSON.
const PARTIAL: &str = concat!(
    r#"{"t":"Str","c":"limit"},{"t":"Space"},{"t":"Str","c":"of"},{"t":"Space"},"#,
    r#"{"t":"Str","c":"one"},{"t":"Space"},{"t":"Str","c":"run."}"#
);

/// Runs `module` and its native `entry` on each of `files`, which are a name, an
/// input, and a status. The restricted limits, the default limits of the host, and
/// [`usual_limits`] must give this status and the output of the native entry.
///
/// Two differences are correct. A file with the status [`Failure::Limit`] must give it
/// only in a restricted run. The native entry counts no fuel, so the module can do
/// fewer checks, and its output then has the text `PARTIAL`.
pub fn check_statuses(module: &Module, entry: Entry, files: &[(&str, Vec<u8>, i32)]) {
    const LIMIT: i32 = Failure::Limit.status();
    let restricted = PluginLimits::restricted();
    let check = |limits: &PluginLimits| {
        let units = limits.max_fuel;
        for (name, input, expected) in files {
            let native = run_on_bytes_with_fuel(entry, input, units);
            let (status, output) = status(module, input, limits);
            if *expected != LIMIT || units == restricted.max_fuel {
                assert_eq!(status, *expected, "{name}, {units} units");
            }
            if status != LIMIT {
                assert_eq!(status, native.status, "{name}, {units} units");
                let is_partial = String::from_utf8_lossy(&output).contains(PARTIAL);
                let is_same = is_partial || output == native.output;
                assert!(is_same, "{name}, {units} units: the output is different");
            }
        }
    };
    in_each_limit(&check);
}

fn in_each_limit(check: &(dyn Fn(&PluginLimits) + Sync)) {
    let limits = [
        PluginLimits::restricted(),
        PluginLimits::default(),
        usual_limits(),
    ];
    with_limits(limits, check);
}

fn with_limits<const N: usize>(limits: [PluginLimits; N], check: &(dyn Fn(&PluginLimits) + Sync)) {
    std::thread::scope(|scope| {
        for limits in limits {
            scope.spawn(move || check(&limits));
        }
    });
}

/// Runs `module` on each of `files`, which are a name and an input, with the limits
/// of [`check_statuses`]. The run must succeed or end with [`Failure::Limit`]. It must
/// not use all the fuel or all the memory of the host.
pub fn check_no_host_error(module: &Module, files: &[(String, Vec<u8>)]) {
    in_each_limit(&|limits| no_host_error(module, files, limits));
}

/// Runs `module` on each of `files`, which are a name and an input, in hosts that have
/// less fuel than [`PluginLimits::restricted`]. The run must succeed or end with
/// [`Failure::Limit`].
pub fn check_low_fuel(module: &Module, files: &[(String, Vec<u8>)]) {
    let limits = [10_000, 100_000, 1_000_000].map(|fuel| {
        let mut limits = PluginLimits::restricted();
        limits.max_fuel = fuel;
        limits
    });
    with_limits(limits, &|limits| no_host_error(module, files, limits));
}

fn no_host_error(module: &Module, files: &[(String, Vec<u8>)], limits: &PluginLimits) {
    for (name, input) in files {
        let (result, _) = run_with(module, input, limits);
        let is_correct = match &result {
            Ok(_) => true,
            Err(PluginError::PluginReturned(status)) => *status == Failure::Limit.status(),
            Err(_) => false,
        };
        let (fuel, memory) = (limits.max_fuel, limits.max_memory_bytes);
        assert!(
            is_correct,
            "{name}, {fuel} units, {memory} bytes: {result:?}"
        );
    }
}

/// A file of about `len` bytes that has `part` again and again between `before` and
/// `after`. Each `#` in `part` becomes the number of the part.
pub fn repeat_part([before, part, after]: [&str; 3], len: usize) -> Vec<u8> {
    let mut file = before.to_owned();
    let mut number = 0;
    while file.len() < len {
        file.push_str(&part.replace('#', &number.to_string()));
        number += 1;
    }
    file.push_str(after);
    file.into_bytes()
}

/// Copies of `file` that end too early, and copies with some other bytes.
pub fn damaged_files(name: &str, file: &[u8]) -> Vec<(String, Vec<u8>)> {
    const CUTS: usize = 12;
    const CHANGES: u64 = 24;
    let cuts = (1..=CUTS).map(|cut| {
        let len = file.len() * cut / (CUTS + 1);
        (format!("{name}, cut to {len} bytes"), file[..len].to_vec())
    });
    let changes = (1..=CHANGES).map(|seed| {
        let mut number = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = || {
            number ^= number << 13;
            number ^= number >> 7;
            number ^= number << 17;
            number as usize
        };
        let mut file = file.to_vec();
        for _ in 0..=seed % 6 {
            let at = next() % file.len();
            file[at] = [0, 0xFF, next() as u8][next() % 3];
        }
        (format!("{name}, change {seed}"), file)
    });
    cuts.chain(changes).collect()
}

/// Runs `module` on each of `files`, which can be damaged, in hosts that have 25 different
/// amounts of fuel, from almost none to the fuel of [`PluginLimits::restricted`]. Each run
/// must end with a status, not with an error of the host. After the first host that has
/// sufficient fuel for a file, only the last host also gets the file.
pub fn check_each_fuel(module: &Module, files: &[(String, Vec<u8>)]) {
    const STEPS: u32 = 24;
    const THREADS: usize = 4;
    let restricted = PluginLimits::restricted();
    let first = 10_000_f64;
    let ratio = (restricted.max_fuel as f64 / first).powf(1.0 / f64::from(STEPS));
    let check_file = |(name, input): &(String, Vec<u8>)| {
        let is_limit = |step: u32| {
            let mut limits = restricted;
            limits.max_fuel = (first * ratio.powi(step as i32)).round() as u64;
            match run_with(module, input, &limits).0 {
                Ok(_) => false,
                Err(PluginError::PluginReturned(status)) => status == Failure::Limit.status(),
                Err(error) => panic!("{name}, {} units: {error:?}", limits.max_fuel),
            }
        };
        let is_limit_before = (0..STEPS).all(is_limit);
        let is_limit = is_limit(STEPS);
        assert!(is_limit_before || !is_limit, "{name}: more fuel is a limit");
    };
    std::thread::scope(|scope| {
        for thread in 0..THREADS {
            let files = files.iter().skip(thread).step_by(THREADS);
            scope.spawn(move || files.for_each(check_file));
        }
    });
}

/// Runs `module` on each of `files`, which are a name and an input, in hosts that have the
/// fuel of [`usual_limits`] and 22 different amounts of memory, up to the memory of
/// [`PluginLimits::default`]. The run must succeed or end with [`Failure::Limit`].
pub fn check_each_memory(module: &Module, files: &[(String, Vec<u8>)]) {
    const STEPS: usize = 22;
    const STEP_BYTES: usize = 5 << 18;
    let limits: [PluginLimits; STEPS] = std::array::from_fn(|step| {
        let mut limits = usual_limits();
        limits.max_memory_bytes -= step * STEP_BYTES;
        limits
    });
    with_limits(limits, &|limits| no_host_error(module, files, limits));
}

/// Runs `entry` and `module` 1,000 times each on `files`, which are a name, an input
/// and a status, and checks that the program then has the same number of bytes in use,
/// which `live` gives. The host has so little fuel that it stops each run of `module`.
pub fn check_memory(
    module: &Module,
    entry: Entry,
    files: &[(&str, Vec<u8>, i32)],
    live: impl Fn() -> usize,
) {
    const RUNS: usize = 1_000;
    let mut limits = PluginLimits::restricted();
    limits.max_fuel = 500;
    let run_times = |count| {
        for (name, input, _) in files.iter().cycle().take(count) {
            run_on_bytes(entry, input);
            let (result, _) = run_with(module, input, &limits);
            let is_stopped = matches!(result, Err(PluginError::OutOfFuel));
            assert!(is_stopped, "{name}: {result:?}");
        }
    };
    run_times(files.len());
    let before = live();
    run_times(RUNS);
    assert_eq!(live(), before, "the bytes in use after {RUNS} runs");
}

/// The outline of the output of `module` for `input`. The run must succeed.
pub fn convert(module: &Module, input: &[u8]) -> String {
    let (result, output) = run(module, input);
    result.expect("the plugin succeeds");
    canonical_outline(&output)
}

/// The status that `module` gives for `input` with `PluginLimits::restricted()`.
pub fn returned(module: &Module, input: &[u8]) -> i32 {
    status(module, input, &PluginLimits::restricted()).0
}

/// Puts `descriptor` and `module` in a signed pack named `name`, verifies
/// the pack, and checks that the descriptor names the module of each
/// format and the format names `formats` in their order.
pub fn check_pack(name: &str, descriptor: &[u8], module: &Module, formats: &[&str]) {
    const KEY_ID: &str = "plugin-test";
    const LICENCE: &str = "MIT OR Apache-2.0";
    let parsed = PluginDescriptor::parse(descriptor).expect("plugin.json parses");
    let names: Vec<&str> = parsed
        .formats()
        .iter()
        .map(|format| format.name())
        .collect();
    assert_eq!(names, formats);
    let signer = SigningKey::from_seed([7; 32]);
    let root = SigningKey::from_seed([1; 32]);
    let index = format!(
        r#"{{"sequence":1,"keys":[{{"key_id":"{KEY_ID}","public_key":"{}","valid_from":"2026-12-01"}}],"revoked_keys":[],"revoked_packs":[],"packs":[]}}"#,
        signer.public_key()
    );
    let signature = PackIndex::sign(index.as_bytes(), &root);
    let index = PackIndex::verify_update(
        &RootKeyRing::new(vec![root.public_key()]),
        None,
        index.as_bytes(),
        &signature.to_bytes(),
        &PackLimits::default(),
    )
    .expect("the index verifies");
    let mut pack = Vec::new();
    PackBuilder::new(
        PackName::new(name).expect("the pack name is valid"),
        "0.1.0",
        PackKind::Wasm,
        KEY_ID,
    )
    .file(
        PluginDescriptor::PATH,
        LICENCE,
        "",
        &SliceSource(descriptor),
    )
    .file(
        module.file_name.as_str(),
        LICENCE,
        "",
        &SliceSource(&module.bytes),
    )
    .write_to(&signer, &mut pack)
    .expect("the pack builds");
    let source = SliceSource(pack.as_slice());
    let verified =
        verify_pack(&source, &index, None, &PackLimits::default()).expect("the pack verifies");
    let read = verified
        .read_file(&source, PluginDescriptor::PATH, PluginDescriptor::MAX_BYTES)
        .expect("the pack has plugin.json");
    PluginDescriptor::parse(&read)
        .expect("plugin.json parses")
        .validate_against(verified.manifest())
        .expect("the pack has the module of each format");
}

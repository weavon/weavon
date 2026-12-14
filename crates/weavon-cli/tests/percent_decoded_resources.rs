//! Integration tests for percent-decoded local image and `file:` resource paths.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a broken fixture of the test stops the test"
)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use weavon_archive::zip::{Archive, ArchiveLimits};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

type Files = &'static [(&'static str, u32)];

const ISSUE_271: &str = "<./截图/Split Images_工单/1.png>";
const ISSUE_271_FILE: &str = "截图/Split Images_工单/1.png";

const EMBEDDING: &[(&str, &[&str])] = &[
    ("docx", &["-t", "docx", "-o", "out.docx"]),
    ("epub", &["-t", "epub", "-o", "out.epub"]),
    ("odt", &["-t", "odt", "-o", "out.odt"]),
    ("pptx", &["-t", "pptx", "-o", "out.pptx"]),
    (
        "html",
        &[
            "-t",
            "html",
            "-s",
            "--embed-resources",
            "-M",
            "title=t",
            "-o",
            "out.html",
        ],
    ),
    ("rtf", &["-t", "rtf", "-o", "out.rtf"]),
    ("fb2", &["-t", "fb2", "-o", "out.fb2"]),
    ("ipynb", &["-t", "ipynb", "-o", "out.ipynb"]),
    (
        "extract-media",
        &["-t", "markdown", "--extract-media=media", "-o", "out.md"],
    ),
];

#[derive(Clone, Copy, Debug)]
enum Mode {
    Compat,
    Native,
}

fn png(width: u32) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        let length = u32::try_from(data.len()).expect("a small chunk");
        out.extend_from_slice(&length.to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&crc.sum().to_be_bytes());
    }
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&[0, 0, 0, 1, 8, 2, 0, 0, 0]);
    let row = vec![0u8; 1 + 3 * width as usize];
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&row).expect("compress the row");
    let pixels = encoder.finish().expect("compress the row");
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &pixels);
    chunk(&mut out, b"IEND", b"");
    out
}

fn png_width(bytes: &[u8]) -> Option<u32> {
    let at = bytes.windows(4).position(|window| window == b"IHDR")?;
    Some(u32::from_be_bytes(
        bytes.get(at + 4..at + 8)?.try_into().ok()?,
    ))
}

struct Work {
    root: PathBuf,
    dir: PathBuf,
}

struct Run {
    code: Option<i32>,
    stderr: String,
}

impl Work {
    fn new(label: &str, files: &[(&str, u32)], target: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "weavon-percent-resources-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("work");
        std::fs::create_dir_all(&dir).expect("make the work folder");
        std::fs::write(root.join("secret.png"), png(30)).expect("write the secret image");
        for (name, width) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().expect("a file in a folder"))
                .expect("make the image folder");
            std::fs::write(path, png(*width)).expect("write an image");
        }
        let target = target.replace("{dir}", &dir.to_string_lossy());
        std::fs::write(dir.join("in.md"), format!("![]({target})\n")).expect("write the input");
        Self { root, dir }
    }

    fn run(&self, mode: Mode, args: &[&str]) -> Run {
        let _ = std::fs::remove_dir_all(self.dir.join("media"));
        let mut command = Command::new(WEAVON);
        command.current_dir(&self.dir).arg("in.md").args(args);
        match mode {
            Mode::Compat => command.env("WEAVON_COMPAT", "pandoc-3.14"),
            Mode::Native => command.env_remove("WEAVON_COMPAT"),
        };
        let output = command.output().expect("run weavon");
        Run {
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    fn embedded(&self, format: &str) -> Vec<u32> {
        let read = |name: &str| std::fs::read(self.dir.join(name)).unwrap_or_default();
        match format {
            "docx" => zip_widths(&read("out.docx"), "word/media/"),
            "epub" => zip_widths(&read("out.epub"), "EPUB/media/"),
            "odt" => zip_widths(&read("out.odt"), "Pictures/"),
            "pptx" => zip_widths(&read("out.pptx"), "ppt/media/"),
            "html" => base64_widths(&read("out.html"), "data:image/png;base64,", b'"'),
            "fb2" => base64_widths(&read("out.fb2"), "content-type=\"image/png\">", b'<'),
            "ipynb" => base64_widths(&read("out.ipynb"), "\"image/png\": \"", b'"'),
            "rtf" => rtf_widths(&read("out.rtf")),
            "extract-media" => folder_widths(&self.dir.join("media")),
            _ => panic!("no reader for {format}"),
        }
    }

    fn assert_embeds(&self, mode: Mode, widths: &[u32]) {
        self.assert_embeds_by(mode, |_| widths.to_vec());
    }

    fn assert_embeds_by(&self, mode: Mode, widths: impl Fn(&str) -> Vec<u32>) {
        for (format, args) in EMBEDDING {
            let run = self.run(mode, args);
            assert_eq!(
                self.embedded(format),
                widths(format),
                "{format} in {mode:?} mode, exit {:?}, stderr:\n{}",
                run.code,
                run.stderr
            );
        }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn zip_widths(bytes: &[u8], folder: &str) -> Vec<u32> {
    let Ok(mut archive) = Archive::open(bytes, ArchiveLimits::default()) else {
        return Vec::new();
    };
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .filter(|name| name.starts_with(folder))
        .map(str::to_owned)
        .collect();
    names
        .iter()
        .filter_map(|name| archive.read(name).ok().flatten())
        .filter_map(|bytes| png_width(&bytes))
        .collect()
}

fn base64_widths(bytes: &[u8], marker: &str, end: u8) -> Vec<u32> {
    let text = String::from_utf8_lossy(bytes);
    text.split(marker)
        .skip(1)
        .filter_map(|rest| {
            let payload = rest[..rest.bytes().position(|b| b == end)?].replace("\\n", "");
            let decoded = weavon_archive::media::base64_decode_lenient(&payload, 1 << 20)?;
            png_width(&decoded)
        })
        .collect()
}

fn rtf_widths(bytes: &[u8]) -> Vec<u32> {
    let text = String::from_utf8_lossy(bytes);
    text.split("\\pngblip")
        .skip(1)
        .filter_map(|rest| {
            let hex = rest.split_once(' ')?.1;
            let hex = &hex[..hex.bytes().take_while(u8::is_ascii_hexdigit).count()];
            let bytes: Option<Vec<u8>> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
                .collect();
            png_width(&bytes?)
        })
        .collect()
}

fn folder_widths(dir: &Path) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| std::fs::read(entry.ok()?.path()).ok())
        .filter_map(|bytes| png_width(&bytes))
        .collect()
}

#[test]
fn issue_271_a_folder_with_a_space_and_cjk_text_embeds_in_each_writer() {
    let work = Work::new("issue-271", &[(ISSUE_271_FILE, 11)], ISSUE_271);
    for mode in [Mode::Native, Mode::Compat] {
        work.assert_embeds(mode, &[11]);
        for (format, args) in EMBEDDING {
            let run = work.run(mode, args);
            assert!(
                !run.stderr.contains("Could not fetch"),
                "{format} in {mode:?} mode warns:\n{}",
                run.stderr
            );
        }
    }
}

#[test]
fn issue_271_writers_that_read_or_name_the_file_use_the_decoded_name() {
    let work = Work::new("issue-271-text", &[(ISSUE_271_FILE, 11)], ISSUE_271);
    for format in ["typst", "context", "texinfo", "latex"] {
        let run = work.run(Mode::Compat, &["-t", format, "-o", "out.txt"]);
        let text = std::fs::read_to_string(work.dir.join("out.txt")).expect("read the output");
        assert!(
            text.contains("./截图/Split Images_工单/1"),
            "{format} names the file:\n{text}\n{}",
            run.stderr
        );
    }
    for (mode, format) in [(Mode::Compat, "icml"), (Mode::Native, "pdf")] {
        let run = work.run(mode, &["-t", format, "-o", "out.bin"]);
        assert_eq!(run.code, Some(0), "{format}:\n{}", run.stderr);
        assert!(
            !run.stderr.contains("not found") && !run.stderr.contains("Could not fetch"),
            "{format} misses the image:\n{}",
            run.stderr
        );
    }
}

#[test]
fn the_decoded_name_wins_over_a_file_with_the_literal_escape() {
    let both = Work::new("both", &[("a b.png", 15), ("a%20b.png", 14)], "a%20b.png");
    both.assert_embeds(Mode::Compat, &[15]);
    both.assert_embeds(Mode::Native, &[15]);
    let literal = Work::new("literal", &[("a%20b.png", 14)], "<a b.png>");
    literal.assert_embeds(Mode::Compat, &[]);
    let run = literal.run(Mode::Compat, &["-t", "epub", "-o", "out.epub"]);
    assert!(
        run.stderr.contains(
            "[WARNING] Could not fetch resource a%20b.png: PandocResourceNotFound \"a b.png\""
        ),
        "{}",
        run.stderr
    );
}

#[test]
fn escapes_decode_as_pandoc_decodes_them() {
    let cases: &[(&str, Files, u32)] = &[
        ("a+b.png", &[("a+b.png", 21), ("a b.png", 15)], 21),
        ("a%2Bb.png", &[("a+b.png", 21), ("a b.png", 15)], 21),
        ("100%25.png", &[("100%.png", 17), ("100%25.png", 18)], 17),
        ("a%2520b.png", &[("a%20b.png", 14), ("a b.png", 15)], 14),
        ("<100%_done.png>", &[("100%_done.png", 22)], 22),
        ("%ZZ.png", &[("%ZZ.png", 23)], 23),
        ("%E6%88%AA%E5%9B%BE/1.png", &[("截图/1.png", 16)], 16),
        ("sub%2f1.png", &[("sub/1.png", 31)], 31),
        ("./a%20b/1.png", &[("a b/1.png", 13)], 13),
    ];
    for (index, (target, files, width)) in cases.iter().enumerate() {
        let work = Work::new(&format!("escape-{index}"), files, target);
        work.assert_embeds(Mode::Compat, &[*width]);
    }
}

#[test]
fn a_missing_image_is_named_by_its_decoded_name() {
    let missing = Work::new("missing", &[], "<nope here.png>");
    for format in ["epub", "odt", "rtf", "fb2", "icml"] {
        let run = missing.run(Mode::Compat, &["-t", format, "-o", "out.bin"]);
        assert!(
            run.stderr.contains(
                "Could not fetch resource nope%20here.png: PandocResourceNotFound \"nope here.png\""
            ),
            "{format}:\n{}",
            run.stderr
        );
    }
    for format in ["pptx", "ipynb"] {
        let run = missing.run(Mode::Compat, &["-t", format, "-o", "out.bin"]);
        assert_eq!(run.code, Some(99), "{format}:\n{}", run.stderr);
        assert!(
            run.stderr
                .contains("File 'nope here.png' not found in resource path"),
            "{format}:\n{}",
            run.stderr
        );
    }
    let invalid = Work::new("invalid-utf8", &[], "%FF.png");
    let run = invalid.run(Mode::Compat, &["-t", "epub", "-o", "out.epub"]);
    assert!(
        run.stderr
            .contains("PandocResourceNotFound \"\\65533.png\""),
        "{}",
        run.stderr
    );
    let nul = Work::new("nul-byte", &[("a b.png", 15)], "a%20b.png%00.png");
    for mode in [Mode::Compat, Mode::Native] {
        nul.assert_embeds(mode, &[]);
    }
    let run = nul.run(Mode::Compat, &["-t", "epub", "-o", "out.epub"]);
    assert!(
        run.stderr
            .contains("PandocResourceNotFound \"a b.png\\NUL.png\""),
        "{}",
        run.stderr
    );
}

#[test]
fn the_resource_path_is_searched_for_the_decoded_name() {
    let work = Work::new("resource-path", &[("res dir/a b.png", 28)], "a%20b.png");
    for (format, args) in EMBEDDING {
        let mut args = args.to_vec();
        args.push("--resource-path=res dir");
        work.run(Mode::Compat, &args);
        assert_eq!(work.embedded(format), [28], "{format}");
    }
}

#[test]
fn sandbox_refuses_an_encoded_traversal() {
    for (index, target) in [
        "%2e%2e%2fsecret.png",
        "..%2fsecret.png",
        "%2E%2E%2Fsecret.png",
        "%2e%2e%5csecret.png",
        "../secret.png",
    ]
    .iter()
    .enumerate()
    {
        let work = Work::new(&format!("sandbox-{index}"), &[], target);
        let docx = work.run(Mode::Compat, &["-t", "docx", "-o", "out.docx", "--sandbox"]);
        assert!(
            docx.stderr.contains(&format!(
                "[WARNING] Could not fetch resource {target}: PandocResourceNotFound \"..{}secret.png\"",
                if target.contains("5c") { "\\\\" } else { "/" }
            )),
            "{}",
            docx.stderr
        );
        for mode in [Mode::Compat, Mode::Native] {
            for (format, args) in EMBEDDING {
                let mut args = args.to_vec();
                args.push("--sandbox");
                let run = work.run(mode, &args);
                assert_eq!(
                    work.embedded(format),
                    Vec::<u32>::new(),
                    "{format} in {mode:?} mode reads {target} under --sandbox:\n{}",
                    run.stderr
                );
            }
        }
    }
}

/// Outside `--sandbox` <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads `../secret.png`. An encoded
/// name reads exactly the file of its literal form and no other file.
#[test]
fn an_encoded_traversal_reads_only_what_its_literal_form_reads() {
    let literal = Work::new("literal-parent", &[], "../secret.png");
    let encoded = Work::new("encoded-parent", &[], "%2e%2e%2fsecret.png");
    for (format, args) in EMBEDDING {
        literal.run(Mode::Compat, args);
        encoded.run(Mode::Compat, args);
        assert_eq!(literal.embedded(format), [30], "{format}");
        assert_eq!(encoded.embedded(format), [30], "{format}");
    }
}

/// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads the path of a `file:` URL with its escapes, so
/// `file:///w/a%20b/1.png` is the file `a%20b/1.png`. Native mode decodes the
/// path as RFC 8089 says. The ipynb writer leaves a URL with a scheme alone.
#[cfg(unix)]
#[test]
fn a_file_url_keeps_its_escapes_in_compat_mode_and_decodes_in_native_mode() {
    let unless_ipynb = |width: u32| {
        move |format: &str| {
            if format == "ipynb" {
                Vec::new()
            } else {
                vec![width]
            }
        }
    };
    let work = Work::new(
        "file-url",
        &[("a b/1.png", 13), ("a%20b/1.png", 35)],
        "file://{dir}/a%20b/1.png",
    );
    work.assert_embeds_by(Mode::Compat, unless_ipynb(35));
    work.assert_embeds_by(Mode::Native, unless_ipynb(13));
    let relative = Work::new(
        "file-url-relative",
        &[("a b.png", 15), ("a%20b.png", 14)],
        "file:a%20b.png",
    );
    relative.assert_embeds_by(Mode::Compat, unless_ipynb(14));
}

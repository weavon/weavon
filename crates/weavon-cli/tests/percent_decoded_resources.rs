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
        for stale in [
            "out.docx",
            "out.epub",
            "out.odt",
            "out.pptx",
            "out.html",
            "out.rtf",
            "out.fb2",
            "out.ipynb",
            "out.md",
            "out.txt",
            "out.bin",
        ] {
            let _ = std::fs::remove_file(self.dir.join(stale));
        }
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

    fn output_file(format: &str) -> &'static str {
        match format {
            "docx" => "out.docx",
            "epub" => "out.epub",
            "odt" => "out.odt",
            "pptx" => "out.pptx",
            "html" => "out.html",
            "fb2" => "out.fb2",
            "ipynb" => "out.ipynb",
            "rtf" => "out.rtf",
            "extract-media" => "out.md",
            _ => panic!("no output file for {format}"),
        }
    }

    fn embedded(&self, format: &str) -> Vec<u32> {
        let out_name = Self::output_file(format);
        let bytes = std::fs::read(self.dir.join(out_name))
            .unwrap_or_else(|err| panic!("missing {out_name} for {format}: {err}"));
        match format {
            "docx" => zip_widths(&bytes, "word/media/"),
            "epub" => zip_widths(&bytes, "EPUB/media/"),
            "odt" => zip_widths(&bytes, "Pictures/"),
            "pptx" => zip_widths(&bytes, "ppt/media/"),
            "html" => base64_widths(&bytes, "base64,", b'"'),
            "fb2" => base64_widths(&bytes, "content-type=\"image/png\">", b'<'),
            "ipynb" => base64_widths(&bytes, "\"image/png\": \"", b'"'),
            "rtf" => rtf_widths(&bytes),
            "extract-media" => folder_widths(&self.dir.join("media")),
            _ => panic!("no reader for {format}"),
        }
    }

    fn assert_embeds(&self, mode: Mode, widths: &[u32]) {
        self.assert_embeds_by(mode, |_| widths.to_vec());
    }

    fn assert_embeds_by(&self, mode: Mode, widths: impl Fn(&str) -> Vec<u32>) {
        for &(format, args) in EMBEDDING {
            let run = self.run(mode, args);
            let expected = widths(format);
            if expected.is_empty() && matches!(format, "pptx" | "ipynb") && run.code != Some(0) {
                assert!(
                    matches!(run.code, Some(99 | 61 | 1)),
                    "{format} in {mode:?} mode exited unexpectedly {:?}:\n{}",
                    run.code,
                    run.stderr
                );
                assert!(
                    !self.dir.join(Self::output_file(format)).exists(),
                    "{format} left output file after non-zero exit"
                );
                continue;
            }
            assert_eq!(
                run.code,
                Some(0),
                "{format} in {mode:?} mode failed:\n{}",
                run.stderr
            );
            assert_eq!(
                self.embedded(format),
                expected,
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

fn zip_entries(bytes: &[u8], folder: &str) -> Vec<(String, u32)> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).expect("open zip output");
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .filter(|name| name.starts_with(folder))
        .map(str::to_owned)
        .collect();
    names
        .into_iter()
        .filter_map(|name| {
            let data = archive.read(&name).ok().flatten()?;
            Some((name, png_width(&data)?))
        })
        .collect()
}

fn zip_widths(bytes: &[u8], folder: &str) -> Vec<u32> {
    zip_entries(bytes, folder)
        .into_iter()
        .map(|(_, width)| width)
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
            for &(format, args) in EMBEDDING {
                let mut args = args.to_vec();
                args.push("--sandbox");
                let run = work.run(mode, &args);
                if matches!(format, "pptx" | "ipynb") {
                    assert_eq!(
                        run.code,
                        Some(99),
                        "{format} in {mode:?} mode on {target}:\n{}",
                        run.stderr
                    );
                    assert!(
                        run.stderr.contains("not found in resource path"),
                        "{format} in {mode:?} mode missing diagnostic:\n{}",
                        run.stderr
                    );
                    assert!(
                        !work.dir.join(Work::output_file(format)).exists(),
                        "{format} left output file after sandbox refusal"
                    );
                } else {
                    assert_eq!(
                        run.code,
                        Some(0),
                        "{format} in {mode:?} mode on {target}:\n{}",
                        run.stderr
                    );
                    assert_eq!(
                        work.embedded(format),
                        Vec::<u32>::new(),
                        "{format} in {mode:?} mode reads {target} under --sandbox:\n{}",
                        run.stderr
                    );
                    if format != "extract-media" {
                        assert!(
                            run.stderr.contains("Could not fetch resource"),
                            "{format} in {mode:?} mode missing fetch warning:\n{}",
                            run.stderr
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn resource_path_takes_precedence_over_working_directory() {
    let work = Work::new(
        "resource-path-precedence",
        &[("a b.png", 11), ("res/a b.png", 21)],
        "a%20b.png",
    );
    for mode in [Mode::Compat, Mode::Native] {
        for (format, args) in EMBEDDING {
            let mut args = args.to_vec();
            args.push("--resource-path=res");
            let run = work.run(mode, &args);
            assert_eq!(run.code, Some(0), "{format} in {mode:?}:\n{}", run.stderr);
            assert_eq!(work.embedded(format), [21], "{format} in {mode:?}");
        }
    }
}

#[test]
fn encoded_extension_infers_image_mime_and_extension() {
    let work = Work::new("encoded-ext", &[("a.png", 12)], "a%2epng");
    for mode in [Mode::Compat, Mode::Native] {
        work.assert_embeds(mode, &[12]);

        let run = work.run(mode, &["-t", "docx", "-o", "out.docx"]);
        assert_eq!(run.code, Some(0), "docx in {mode:?}:\n{}", run.stderr);
        let docx = std::fs::read(work.dir.join("out.docx")).expect("read out.docx");
        let docx_entries = zip_entries(&docx, "word/media/");
        assert!(
            docx_entries
                .iter()
                .any(|(name, w)| name.ends_with(".png") && *w == 12),
            "docx in {mode:?}: {docx_entries:?}"
        );

        let run = work.run(mode, &["-t", "odt", "-o", "out.odt"]);
        assert_eq!(run.code, Some(0), "odt in {mode:?}:\n{}", run.stderr);
        let odt = std::fs::read(work.dir.join("out.odt")).expect("read out.odt");
        let odt_entries = zip_entries(&odt, "Pictures/");
        assert!(
            odt_entries
                .iter()
                .any(|(name, w)| name.ends_with(".png") && *w == 12),
            "odt in {mode:?}: {odt_entries:?}"
        );

        let run = work.run(mode, &["-t", "epub", "-o", "out.epub"]);
        assert_eq!(run.code, Some(0), "epub in {mode:?}:\n{}", run.stderr);
        let epub = std::fs::read(work.dir.join("out.epub")).expect("read out.epub");
        let epub_entries = zip_entries(&epub, "EPUB/media/");
        assert!(
            epub_entries
                .iter()
                .any(|(name, w)| name.ends_with(".png") && *w == 12),
            "epub in {mode:?}: {epub_entries:?}"
        );
        let mut archive = Archive::open(&epub, ArchiveLimits::default()).expect("open epub");
        let opf = String::from_utf8(
            archive
                .read("EPUB/content.opf")
                .expect("read opf")
                .expect("opf exists"),
        )
        .expect("utf8 opf");
        assert!(
            opf.contains("media-type=\"image/png\""),
            "epub opf in {mode:?}:\n{opf}"
        );

        let run = work.run(mode, &["-t", "fb2", "-o", "out.fb2"]);
        assert_eq!(run.code, Some(0), "fb2 in {mode:?}:\n{}", run.stderr);
        let fb2 = std::fs::read_to_string(work.dir.join("out.fb2")).expect("read out.fb2");
        assert!(
            fb2.contains("content-type=\"image/png\""),
            "fb2 in {mode:?}:\n{fb2}"
        );
    }
}

#[cfg(unix)]
#[test]
fn file_uri_authority_malformed_escapes_and_unknown_schemes() {
    let unless_ipynb = |width: u32| {
        move |format: &str| {
            if format == "ipynb" {
                Vec::new()
            } else {
                vec![width]
            }
        }
    };

    let remote_host = Work::new(
        "file-remote-authority",
        &[("a%20b.png", 18), ("a b.png", 19)],
        "file://server.example{dir}/a%20b.png",
    );
    remote_host.assert_embeds_by(Mode::Compat, unless_ipynb(18));
    remote_host.assert_embeds(Mode::Native, &[]);

    let localhost = Work::new(
        "file-localhost-authority",
        &[("a%20b.png", 18), ("a b.png", 19)],
        "file://LOCALHOST{dir}/a%20b.png",
    );
    localhost.assert_embeds_by(Mode::Compat, unless_ipynb(18));
    localhost.assert_embeds_by(Mode::Native, unless_ipynb(19));

    let malformed = Work::new(
        "file-malformed-escape",
        &[("%ZZ.png", 25)],
        "file://{dir}/%ZZ.png",
    );
    for mode in [Mode::Compat, Mode::Native] {
        malformed.assert_embeds(mode, &[]);
        let pptx = malformed.run(mode, &["-t", "pptx", "-o", "out.pptx"]);
        assert_eq!(pptx.code, Some(99), "{mode:?}:\n{}", pptx.stderr);
        let epub = malformed.run(mode, &["-t", "epub", "-o", "out.epub"]);
        assert!(
            epub.stderr.contains("PandocResourceNotFound \"file://"),
            "{mode:?}:\n{}",
            epub.stderr
        );
    }

    let unknown_scheme = Work::new("unknown-scheme", &[("zzz:a b.png", 18)], "zzz:a%20b.png");
    for mode in [Mode::Compat, Mode::Native] {
        for &(format, args) in EMBEDDING {
            let run = unknown_scheme.run(mode, args);
            if matches!(format, "pptx" | "ipynb") {
                assert_eq!(run.code, Some(61), "{format} in {mode:?}:\n{}", run.stderr);
                assert!(
                    run.stderr
                        .contains("InvalidUrlException \"zzz:a%20b.png\" \"Invalid scheme\""),
                    "{format} in {mode:?}:\n{}",
                    run.stderr
                );
            } else {
                assert_eq!(run.code, Some(0), "{format} in {mode:?}:\n{}", run.stderr);
                assert_eq!(
                    unknown_scheme.embedded(format),
                    Vec::<u32>::new(),
                    "{format} in {mode:?} embedded zzz: file:\n{}",
                    run.stderr
                );
                assert!(
                    run.stderr.contains("Invalid scheme"),
                    "{format} in {mode:?} missing invalid-scheme warning:\n{}",
                    run.stderr
                );
            }
        }
    }

    let path_colon = Work::new("path-colon", &[("sub/a:b.png", 27)], "sub/a:b.png");
    path_colon.assert_embeds(Mode::Compat, &[27]);
    let one_char = Work::new("one-char-colon", &[("a:b.png", 28)], "a:b.png");
    one_char.assert_embeds(Mode::Compat, &[28]);
}

#[test]
fn html_embed_resources_prefers_exact_query_filename_then_falls_back() {
    let html_args = [
        "-t",
        "html",
        "-s",
        "--embed-resources",
        "-M",
        "title=t",
        "-o",
        "out.html",
    ];

    #[cfg(unix)]
    {
        let query_both = Work::new(
            "html-query-both",
            &[("a.png", 12), ("a.png?q#f", 13)],
            "a.png?q#f",
        );
        for mode in [Mode::Compat, Mode::Native] {
            let run = query_both.run(mode, &html_args);
            assert_eq!(run.code, Some(0), "{mode:?}:\n{}", run.stderr);
            assert_eq!(query_both.embedded("html"), [13], "{mode:?}");
        }
    }

    let fragment_both = Work::new(
        "html-fragment-both",
        &[("a.png", 12), ("a.png#f", 14)],
        "a.png#f",
    );
    for mode in [Mode::Compat, Mode::Native] {
        let run = fragment_both.run(mode, &html_args);
        assert_eq!(run.code, Some(0), "{mode:?}:\n{}", run.stderr);
        assert_eq!(fragment_both.embedded("html"), [14], "{mode:?}");
    }

    let only_base = Work::new("html-query-fallback", &[("a.png", 12)], "a.png?q#f");
    for mode in [Mode::Compat, Mode::Native] {
        let run = only_base.run(mode, &html_args);
        assert_eq!(run.code, Some(0), "{mode:?}:\n{}", run.stderr);
        assert_eq!(only_base.embedded("html"), [12], "{mode:?}");
    }

    let neither = Work::new("html-query-missing", &[], "a.png?q#f");
    for mode in [Mode::Compat, Mode::Native] {
        let run = neither.run(mode, &html_args);
        assert_eq!(run.code, Some(0), "{mode:?}:\n{}", run.stderr);
        assert_eq!(neither.embedded("html"), Vec::<u32>::new(), "{mode:?}");
        assert!(
            run.stderr
                .lines()
                .any(|line| line == "[WARNING] Could not fetch resource a.png"),
            "{mode:?}:\n{}",
            run.stderr
        );
    }
}

#[cfg(unix)]
#[test]
fn compat_file_uri_suffixes_and_missing_absolute_pptx_exit_code() {
    let work = Work::new(
        "file-query-suffix",
        &[("a%20b.png", 18), ("a b.png", 19)],
        "file://{dir}/a%20b.png?q#f",
    );
    let docx = work.run(Mode::Compat, &["-t", "docx", "-o", "out.docx"]);
    assert_eq!(docx.code, Some(0), "{}", docx.stderr);
    let docx_bytes = std::fs::read(work.dir.join("out.docx")).expect("read out.docx");
    assert!(
        zip_entries(&docx_bytes, "word/media/")
            .iter()
            .any(|(name, w)| name.ends_with(".so") && *w == 18)
    );

    let epub = work.run(Mode::Compat, &["-t", "epub", "-o", "out.epub"]);
    assert_eq!(epub.code, Some(0), "{}", epub.stderr);
    let epub_bytes = std::fs::read(work.dir.join("out.epub")).expect("read out.epub");
    assert!(
        zip_entries(&epub_bytes, "EPUB/media/")
            .iter()
            .any(|(name, w)| name.ends_with(".png") && *w == 18)
    );

    for fmt in ["rtf", "fb2"] {
        let out = format!("out.{fmt}");
        let run = work.run(Mode::Compat, &["-t", fmt, "-o", &out]);
        assert_eq!(run.code, Some(0), "{fmt}:\n{}", run.stderr);
        assert!(
            run.stderr
                .contains("Could not determine mime type for file://"),
            "{fmt}:\n{}",
            run.stderr
        );
        assert_eq!(work.embedded(fmt), Vec::<u32>::new(), "{fmt}");
    }

    let extract = work.run(
        Mode::Compat,
        &["-t", "markdown", "--extract-media=media", "-o", "out.md"],
    );
    assert_eq!(extract.code, Some(0), "{}", extract.stderr);
    let names: Vec<String> = std::fs::read_dir(work.dir.join("media"))
        .expect("read media")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(
        names.iter().any(|name| name.ends_with(".so")),
        "extract compat names: {names:?}"
    );

    let fb2_native = work.run(Mode::Native, &["-t", "fb2", "-o", "out.fb2"]);
    assert_eq!(fb2_native.code, Some(0), "{}", fb2_native.stderr);
    assert_eq!(work.embedded("fb2"), [19]);

    let missing_abs = Work::new("missing-abs-pptx", &[], "file://{dir}/missing.png");
    let unsandboxed = missing_abs.run(Mode::Compat, &["-t", "pptx", "-o", "out.pptx"]);
    assert_eq!(unsandboxed.code, Some(1), "{}", unsandboxed.stderr);
    assert!(
        unsandboxed
            .stderr
            .contains("withBinaryFile: does not exist"),
        "{}",
        unsandboxed.stderr
    );
    let sandboxed = missing_abs.run(Mode::Compat, &["-t", "pptx", "-o", "out.pptx", "--sandbox"]);
    assert_eq!(sandboxed.code, Some(99), "{}", sandboxed.stderr);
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

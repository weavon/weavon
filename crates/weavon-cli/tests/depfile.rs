//! Tests of the Make rule that `--depfile=FILE` writes.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed program start or file read stops the test"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

const PIXEL_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

const CSL: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<style xmlns="http://purl.org/net/xbiblio/csl" class="in-text" version="1.0">
  <info><title>T</title><id>t</id><updated>2020-01-01T00:00:00+00:00</updated></info>
  <citation><layout><text variable="title"/></layout></citation>
</style>
"#;

const SYNTAX: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<language name="Foo" section="Sources" extensions="*.foo" version="1" kateversion="5.0">
<highlighting><contexts><context name="Normal" attribute="Normal Text" lineEndContext="#stay"/></contexts>
<itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/></itemDatas></highlighting></language>
"##;

const TEMPLATE: &str = "<html>$for(css)$<link rel=\"stylesheet\" href=\"$css$\">$endfor$\
$header-includes$$include-before$$body$$include-after$${ partial() }</html>\n";

struct Work(PathBuf);

impl Work {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "weavon-depfile-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data")).unwrap();
        Self(dir)
    }

    fn with_every_input(label: &str) -> Self {
        let work = Self::new(label);
        work.write(
            "doc.md",
            "# Doc [@key]\n\n![A pixel](pic.png) ![Gone](missing.png)\n\n```foo\nx\n```\n",
        );
        work.write("inc.md", "Intro.\n\n::: {.include file=\"part.md\"}\n:::\n");
        work.write("part.md", "Included text.\n");
        work.write(
            "refs.bib",
            "@book{key, title={A}, author={B, C}, year={2000}, journal={Long Name}}\n",
        );
        work.write("style.csl", CSL);
        work.write(
            "abbrev.json",
            "{\"default\": {\"container-title\": {\"Long Name\": \"LN\"}}}\n",
        );
        work.write("foo.xml", SYNTAX);
        work.write("tmpl.html", TEMPLATE);
        work.write("partial.html", "PARTIAL\n");
        work.write("head.html", "<meta name=\"x\">\n");
        work.write("before.html", "BEFORE\n");
        work.write("after.html", "AFTER\n");
        work.write("meta.yaml", "subtitle: from-meta\n");
        work.write("defs.yaml", "metadata:\n  lang: en\n");
        work.write("f.lua", "function Str(s) return s end\n");
        work.write("style.css", "body { color: red; }\n");
        fs::write(work.0.join("pic.png"), PIXEL_PNG).unwrap();
        let theme = work.run(&["--print-highlight-style", "pygments"]);
        assert!(theme.status.success(), "{}", stderr(&theme));
        fs::write(work.0.join("my.theme"), theme.stdout).unwrap();
        work
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name))
            .unwrap()
            .replace("\r\n", "\n")
    }

    fn exists(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_in(&self.0, args, |_| {})
    }

    fn run_in(&self, dir: &Path, args: &[&str], setup: impl FnOnce(&mut Command)) -> Output {
        let mut command = Command::new(WEAVON);
        command
            .current_dir(dir)
            .args(["--data-dir", &self.0.join("data").to_string_lossy()])
            .args(args)
            .env("SOURCE_DATE_EPOCH", "1700000000")
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        setup(&mut command);
        command.output().unwrap()
    }

    fn rule(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(output.status.success(), "{args:?}: {}", stderr(&output));
        self.text("out.d")
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}

fn rule_path(dir: &Path) -> String {
    let real = fs::canonicalize(dir)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let real = real.strip_prefix(r"\\?\").unwrap_or(&real);
    if cfg!(windows) {
        real.replace('\\', "/")
    } else {
        real.to_owned()
    }
}

#[test]
fn the_rule_names_the_output_and_each_file_that_the_run_read() {
    let work = Work::with_every_input("all");
    let rule = work.rule(&[
        "doc.md",
        "inc.md",
        "-f",
        "markdown+x_include",
        "--defaults",
        "defs.yaml",
        "-s",
        "--template",
        "tmpl.html",
        "-H",
        "head.html",
        "-B",
        "before.html",
        "-A",
        "after.html",
        "--metadata-file",
        "meta.yaml",
        "--citeproc",
        "--bibliography",
        "refs.bib",
        "--csl",
        "style.csl",
        "--citation-abbreviations",
        "abbrev.json",
        "--syntax-definition",
        "foo.xml",
        "--highlight-style",
        "my.theme",
        "-L",
        "f.lua",
        "--css",
        "style.css",
        "--embed-resources",
        "-o",
        "out.html",
        "--depfile",
        "out.d",
    ]);
    assert_eq!(
        rule,
        "out.html: abbrev.json after.html before.html defs.yaml doc.md f.lua foo.xml \
         head.html inc.md meta.yaml my.theme part.md partial.html pic.png refs.bib \
         style.csl style.css tmpl.html\n"
    );
}

#[test]
fn the_sandbox_rule_names_only_the_files_that_the_sandbox_let_the_run_read() {
    let work = Work::with_every_input("sandbox");
    work.write(
        "cited.md",
        "---\nbibliography: refs.bib\ncsl: style.csl\n---\nText [@key]. ![A pixel](pic.png)\n",
    );
    let rule = work.rule(&[
        "cited.md",
        "--sandbox",
        "-s",
        "--template",
        "tmpl.html",
        "-H",
        "head.html",
        "--citeproc",
        "-L",
        "f.lua",
        "--embed-resources",
        "-o",
        "out.html",
        "--depfile=out.d",
    ]);
    assert_eq!(
        rule,
        "out.html: cited.md f.lua head.html partial.html refs.bib style.csl tmpl.html\n"
    );
}

#[test]
fn each_output_of_a_fan_out_is_a_target() {
    let work = Work::with_every_input("fan-out");
    let rule = work.rule(&[
        "doc.md",
        "-o",
        "a.html",
        "-o",
        "b.txt",
        "-o",
        "c.docx",
        "--depfile",
        "out.d",
    ]);
    assert_eq!(rule, "a.html b.txt c.docx: doc.md pic.png\n");
}

#[test]
fn a_file_in_the_working_folder_is_relative_and_another_file_is_absolute() {
    let work = Work::with_every_input("paths");
    let outside = Work::new("outside");
    outside.write("meta.yaml", "subtitle: outside\n");
    let meta = outside.0.join("meta.yaml").to_string_lossy().into_owned();
    let rule = work.rule(&[
        "./doc.md",
        "data/../doc.md",
        "--metadata-file",
        &meta,
        "-o",
        "out.html",
        "--depfile",
        "out.d",
    ]);
    assert_eq!(
        rule,
        format!("out.html: {}/meta.yaml doc.md\n", rule_path(&outside.0))
    );

    let sub = work.0.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let output = work.run_in(
        &sub,
        &["../doc.md", "-o", "out.html", "--depfile", "out.d"],
        |_| {},
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        work.text("sub/out.d"),
        format!("out.html: {}/doc.md\n", rule_path(&work.0))
    );
}

#[test]
fn the_project_config_is_a_prerequisite_when_the_run_uses_it() {
    let work = Work::new("config");
    work.write("weavon.yaml", "metadata:\n  lang: en\n");
    work.write("doc.md", "# Doc\n");
    assert_eq!(
        work.rule(&["doc.md", "-o", "out.html", "--depfile", "out.d"]),
        "out.html: doc.md weavon.yaml\n"
    );
    assert_eq!(
        work.rule(&[
            "doc.md",
            "--no-config",
            "-o",
            "out.html",
            "--depfile",
            "out.d"
        ]),
        "out.html: doc.md\n"
    );
}

#[test]
fn office_epub_and_pdf_files_that_the_writer_read_are_prerequisites() {
    let work = Work::with_every_input("formats");
    work.write("cover.md", "# Cover\n");
    for (input, output) in [
        ("cover.md", "cover.pdf"),
        ("cover.md", "back.pdf"),
        ("cover.md", "ref.docx"),
    ] {
        let made = work.run(&[input, "-o", output]);
        assert!(made.status.success(), "{}", stderr(&made));
    }
    work.write("epub.xml", "<dc:rights>x</dc:rights>\n");
    assert_eq!(
        work.rule(&[
            "cover.md",
            "--reference-doc",
            "ref.docx",
            "-o",
            "out.docx",
            "--depfile",
            "out.d"
        ]),
        "out.docx: cover.md ref.docx\n"
    );
    assert_eq!(
        work.rule(&[
            "cover.md",
            "--epub-cover-image",
            "pic.png",
            "--epub-metadata",
            "epub.xml",
            "-o",
            "out.epub",
            "--depfile",
            "out.d",
        ]),
        "out.epub: cover.md epub.xml pic.png\n"
    );
    assert_eq!(
        work.rule(&[
            "cover.md",
            "--pdf-prepend",
            "cover.pdf",
            "--pdf-append",
            "back.pdf",
            "--css",
            "style.css",
            "-o",
            "out.pdf",
            "--depfile",
            "out.d",
        ]),
        "out.pdf: back.pdf cover.md cover.pdf style.css\n"
    );
}

#[test]
fn the_system_fonts_and_their_index_cache_are_not_prerequisites() {
    let work = Work::new("fonts");
    work.write("doc.md", "# Doc\n");
    work.write(
        "fonts.css",
        "body { font-family: \"Helvetica\", \"DejaVu Sans\", sans-serif; }\n",
    );
    // The first run indexes the system fonts and the second reads the cache.
    for _ in 0..2 {
        let output = work.run_in(
            &work.0,
            &[
                "doc.md",
                "--css",
                "fonts.css",
                "-o",
                "out.pdf",
                "--depfile",
                "out.d",
            ],
            |command| {
                command.env("WEAVON_FONT_CACHE", work.0.join("index.bin"));
            },
        );
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(work.text("out.d"), "out.pdf: doc.md fonts.css\n");
    }
    assert!(work.exists("index.bin"));
}

#[test]
fn a_drawing_of_the_diagram_cache_is_not_a_prerequisite() {
    let work = Work::new("diagrams");
    work.write("doc.md", "```d2\na -> b\n```\n");
    for _ in 0..2 {
        assert_eq!(
            work.rule(&[
                "doc.md",
                "-f",
                "markdown+x_diagrams",
                "--diagram-cache",
                "cache",
                "-o",
                "out.html",
                "--depfile",
                "out.d",
            ]),
            "out.html: doc.md\n"
        );
    }
    assert_eq!(fs::read_dir(work.0.join("cache")).unwrap().count(), 1);
}

#[test]
fn the_depfile_never_replaces_another_file_of_the_run() {
    let work = Work::new("clash");
    work.write("doc.md", "# Doc\n");
    fs::create_dir_all(work.0.join("sub")).unwrap();
    for args in [
        &["--depfile", "doc.md", "-o", "out.html"][..],
        &["--depfile", "./sub/../doc.md", "-o", "out.html"],
        &["--depfile", "out.html", "-o", "out.html"],
        &["--depfile", "sub/../b.txt", "-o", "a.html", "-o", "b.txt"],
        &["--depfile", "run.log", "--log", "run.log", "-o", "out.html"],
        &[
            "--depfile",
            "loss.json",
            "--loss-report-file",
            "loss.json",
            "-o",
            "out.html",
        ],
    ] {
        let output = work.run(&[&["doc.md"][..], args].concat());
        assert_eq!(output.status.code(), Some(6), "{args:?}");
        let message = stderr(&output);
        assert!(
            message.contains("so the dependency file would overwrite it"),
            "{args:?}: {message}"
        );
    }
    let output = work.run(&[
        "doc.md",
        "--loss-report-file",
        "run.log",
        "--log",
        "run.log",
        "-o",
        "out.html",
    ]);
    assert!(
        stderr(&output).contains("so the report would overwrite it"),
        "{}",
        stderr(&output)
    );
    assert_eq!(work.text("doc.md"), "# Doc\n");
    for name in ["out.html", "a.html", "b.txt", "run.log", "loss.json"] {
        assert!(!work.exists(name), "{name}");
    }
}

#[test]
fn the_depfile_needs_a_file_output_and_native_mode() {
    let work = Work::new("refused");
    work.write("doc.md", "# Doc\n");
    work.write("two.md", "# Two\n");
    for (args, message) in [
        (
            &["doc.md", "--depfile", "out.d"][..],
            "needs an output file",
        ),
        (
            &["doc.md", "-o", "-", "--depfile", "out.d"],
            "needs an output file",
        ),
        (
            &["doc.md", "-o", "out.html", "--depfile="],
            "needs a file name",
        ),
        (
            &["doc.md", "-o", "out.html", "--depfile", "-"],
            "needs a file name",
        ),
        (
            &[
                "doc.md",
                "two.md",
                "--output-dir",
                "site",
                "--depfile",
                "out.d",
            ],
            "needs one conversion",
        ),
        (
            &[
                "--compat=pandoc",
                "doc.md",
                "-o",
                "out.html",
                "--depfile",
                "out.d",
            ],
            "--depfile",
        ),
    ] {
        let output = work.run(args);
        assert!(!output.status.success(), "{args:?}");
        assert!(
            stderr(&output).contains(message),
            "{args:?}: {}",
            stderr(&output)
        );
    }
    for name in ["out.d", "out.html", "site"] {
        assert!(!work.exists(name), "{name}");
    }
}

#[test]
fn a_run_that_fails_leaves_each_output_and_the_depfile_as_they_were() {
    let work = Work::new("unwritable");
    work.write("a=b.md", "# Equals\n");
    work.write("ok.md", "# Ok\n");
    for name in ["out.html", "a.html", "out.d"] {
        work.write(name, "old\n");
    }
    for args in [
        &["a=b.md", "-o", "out.html"][..],
        &["a=b.md", "-o", "a.html", "-o", "b.txt"],
        &["ok.md", "-o", "x;y.html"],
        &["ok.md", "-H", "missing.html", "-o", "out.html"],
    ] {
        let output = work.run(&[args, &["--depfile", "out.d"]].concat());
        assert!(!output.status.success(), "{args:?}");
        for name in ["out.html", "a.html", "out.d"] {
            assert_eq!(work.text(name), "old\n", "{args:?}: {name}");
        }
        for name in ["b.txt", "x;y.html"] {
            assert!(!work.exists(name), "{args:?}: {name}");
        }
    }
    let output = work.run(&["a=b.md", "-o", "out.html", "--depfile", "out.d"]);
    assert_eq!(output.status.code(), Some(6));
    assert!(
        stderr(&output).contains("cannot hold the character '='"),
        "{}",
        stderr(&output)
    );
}

#[cfg(unix)]
#[test]
fn a_filter_found_on_the_path_is_a_prerequisite() {
    use std::os::unix::fs::PermissionsExt as _;
    let work = Work::new("path-filter");
    work.write("doc.md", "# Doc\n");
    work.write("bin/passthrough", "#!/bin/sh\ncat\n");
    let filter = work.0.join("bin/passthrough");
    fs::set_permissions(&filter, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", work.0.join("bin").display());
    let output = work.run_in(
        &work.0,
        &[
            "doc.md",
            "--filter",
            "passthrough",
            "-o",
            "out.html",
            "--depfile",
            "out.d",
        ],
        |command| {
            command.env("PATH", &path);
        },
    );
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(work.text("out.d"), "out.html: bin/passthrough doc.md\n");
}

/// `make -q` exits 0 when the target is newer than each prerequisite, 1 when
/// a prerequisite is newer, and 2 when it cannot find a prerequisite.
#[cfg(unix)]
#[test]
fn gnu_make_reads_each_prerequisite_of_the_rule() {
    let has_make = Command::new("make")
        .arg("--version")
        .output()
        .is_ok_and(|output| String::from_utf8_lossy(&output.stdout).starts_with("GNU Make"));
    if !has_make {
        eprintln!("skipped: GNU Make is not installed");
        return;
    }
    let work = Work::new("make");
    let names = [
        "a b.md", "a#b.md", "a$b.md", "a\tb.md", r"a\b.md", r"a\ b.md", "100%.md",
    ];
    for name in names {
        work.write(name, "Text.\n");
    }
    work.write("Makefile", "include out.d\nout.html:\n\t@echo rebuild\n");
    let mut args = names.to_vec();
    args.extend(["-o", "out.html", "--depfile", "out.d"]);
    work.rule(&args);
    let built = fs::metadata(work.0.join("out.html"))
        .unwrap()
        .modified()
        .unwrap();
    let age = std::time::Duration::from_secs(60);
    let touch = |name: &str, time| {
        let file = fs::File::options()
            .write(true)
            .open(work.0.join(name))
            .unwrap();
        file.set_modified(time).unwrap();
    };
    let make = || {
        Command::new("make")
            .args(["-q", "out.html"])
            .current_dir(&work.0)
            .output()
            .unwrap()
    };
    for name in names {
        touch(name, built - age);
    }
    let fresh = make();
    assert_eq!(fresh.status.code(), Some(0), "{}", stderr(&fresh));
    for name in names {
        touch(name, built + age);
        let stale = make();
        assert_eq!(stale.status.code(), Some(1), "{name:?}: {}", stderr(&stale));
        touch(name, built - age);
    }
}

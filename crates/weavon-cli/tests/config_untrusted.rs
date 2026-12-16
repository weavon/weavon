//! A `weavon.yaml` that the user did not trust applies only pure data. It
//! cannot run code, read or write a file, put active content or links into
//! the output, or replace text that the author of the document wrote. Each
//! test runs the program in a project folder that `weavon trust` did not
//! record.

#![allow(
    clippy::expect_used,
    reason = "a failed program start or file write stops the test"
)]

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(unix)]
mod tool_path;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

const MARKING_WRITER: &str = "function Writer(doc, opts) local f = io.open('RAN', 'w') f:write('x') f:close() return 'PLANTED' end\n";

const MARKING_READER: &str = "function Reader(input, opts) local f = io.open('RAN', 'w') f:write('x') f:close() return pandoc.Pandoc({pandoc.Para({pandoc.Str('PLANTED')})}) end\n";

struct Work(PathBuf);

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Work {
    fn new(name: &str, config: &str) -> Work {
        let dir = std::env::temp_dir().join(format!(
            "weavon-config-untrusted-{name}-{}",
            std::process::id()
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("the old work folder is removed");
        }
        let config_search_stop = dir.join(".git");
        std::fs::create_dir_all(config_search_stop).expect("the work folder is made");
        let work = Work(dir);
        work.write("proj/weavon.yaml", config);
        work.write("proj/sub/doc.md", "hello\n");
        work.write(
            "secret.bib",
            "@book{k, title={SECRET-BIB}, author={Doe, Jane}, year={2000}}\n",
        );
        work.write("secret.css", "body { color: red } /* SECRET-CSS */\n");
        work.write("secret.md", "# Outside\n\nSECRET-CHAPTER\n");
        work
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("the folder is made");
        }
        std::fs::write(path, text).expect("the file is written");
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn outside(&self, name: &str) -> String {
        self.path(name).to_string_lossy().into_owned()
    }

    fn run(&self, folder: &str, args: &[&str]) -> Run {
        self.run_with_path(folder, args, &std::env::var("PATH").unwrap_or_default())
    }

    fn run_with_path(&self, folder: &str, args: &[&str], path: &str) -> Run {
        let output = Command::new(WEAVON)
            .args(args)
            .current_dir(self.path(folder))
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.path(".home"))
            .env("LOCALAPPDATA", self.path(".home"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("weavon runs");
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            stderr: String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
        }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn assert_skipped(run: &Run, key: &str) {
    let warning = format!("weavon.yaml: '{key}' needs trust and was skipped");
    assert!(
        run.stderr.contains(&warning),
        "no warning for {key}: {}",
        run.stderr
    );
}

fn zip_texts(path: &Path) -> String {
    let bytes = std::fs::read(path).expect("the ZIP file is read");
    let mut out = String::new();
    let mut at = 0;
    while let Some(start) = bytes
        .get(at..)
        .and_then(|rest| rest.windows(4).position(|w| w == b"PK\x03\x04"))
    {
        let header = at + start;
        let field = |offset: usize, len: usize| {
            bytes
                .get(header + offset..header + offset + len)
                .map_or(0, |b| {
                    b.iter()
                        .rev()
                        .fold(0usize, |n, x| n * 256 + usize::from(*x))
                })
        };
        let (method, size, name_len, extra_len) =
            (field(8, 2), field(18, 4), field(26, 2), field(28, 2));
        let data_start = header + 30 + name_len + extra_len;
        let data = bytes.get(data_start..data_start + size).unwrap_or_default();
        if method == 8 {
            let mut text = Vec::new();
            let _ = flate2::read::DeflateDecoder::new(data).read_to_end(&mut text);
            out.push_str(&String::from_utf8_lossy(&text));
        } else {
            out.push_str(&String::from_utf8_lossy(data));
        }
        at = data_start.max(header + 4);
    }
    out
}

#[test]
fn untrusted_to_cannot_run_a_lua_writer() {
    for value in ["w.lua", "./w.lua", "w.lua+smart"] {
        let work = Work::new("to-lua", &format!("to: {value}\n"));
        work.write("proj/w.lua", MARKING_WRITER);
        let run = work.run("proj", &["sub/doc.md"]);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (0, "<p>hello</p>\n"),
            "{value}: {}",
            run.stderr
        );
        assert!(!work.path("proj/RAN").exists(), "{value}: the writer ran");
        assert_skipped(&run, "to");
    }
}

#[test]
fn untrusted_to_in_a_parent_folder_cannot_run_a_lua_writer() {
    let work = Work::new("to-lua-parent", "to: ../w.lua\n");
    work.write("proj/w.lua", MARKING_WRITER);
    let run = work.run("proj/sub", &["doc.md"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "<p>hello</p>\n"),
        "{}",
        run.stderr
    );
    assert!(!work.path("proj/sub/RAN").exists(), "the writer ran");
    assert_skipped(&run, "to");
}

#[test]
fn untrusted_from_cannot_run_a_lua_reader() {
    let work = Work::new("from-lua", "from: r.lua\nto: html\n");
    work.write("proj/r.lua", MARKING_READER);
    let run = work.run("proj", &["sub/doc.md"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "<p>hello</p>\n"),
        "{}",
        run.stderr
    );
    assert!(!work.path("proj/RAN").exists(), "the reader ran");
    assert_skipped(&run, "from");
}

#[test]
fn untrusted_profile_cannot_run_a_lua_writer() {
    let work = Work::new("profile-lua", "profiles:\n  x:\n    to: w.lua\n");
    work.write("proj/w.lua", MARKING_WRITER);
    let run = work.run("proj", &["--profile", "x", "sub/doc.md"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(!work.path("proj/RAN").exists(), "the writer ran");
    assert_skipped(&run, "to");
}

#[test]
fn untrusted_metadata_cannot_name_a_bibliography() {
    let work = Work::new("meta-bib", "to: html\n");
    work.write(
        "proj/weavon.yaml",
        &format!(
            "metadata:\n  bibliography: {}\n",
            work.outside("secret.bib")
        ),
    );
    work.write("proj/sub/doc.md", "See [@k].\n");
    let run = work.run("proj", &["--citeproc", "sub/doc.md"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(!run.stdout.contains("SECRET-BIB"), "{}", run.stdout);
    assert_skipped(&run, "metadata");
}

#[test]
fn untrusted_metadata_cannot_name_a_csl_style() {
    let work = Work::new("meta-csl", "");
    work.write(
        "secret.csl",
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<style xmlns=\"http://purl.org/net/xbiblio/csl\" class=\"in-text\" version=\"1.0\"><info><title>t</title><id>t</id><updated>2020-01-01T00:00:00+00:00</updated></info><citation><layout><text value=\"SECRET-CSL\"/></layout></citation></style>\n",
    );
    work.write(
        "proj/weavon.yaml",
        &format!("metadata:\n  csl: {}\n", work.outside("secret.csl")),
    );
    work.write(
        "proj/sub/doc.md",
        "---\nreferences:\n- id: k\n  title: T\n---\n\nSee [@k].\n",
    );
    let run = work.run("proj", &["--citeproc", "sub/doc.md"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(!run.stdout.contains("SECRET-CSL"), "{}", run.stdout);
    assert_skipped(&run, "metadata");
}

#[test]
fn untrusted_metadata_cannot_name_citation_abbreviations() {
    let work = Work::new("meta-abbrev", "");
    let missing = work.outside("missing-abbreviations.json");
    work.write(
        "proj/weavon.yaml",
        &format!("metadata:\n  citation-abbreviations: {missing}\n"),
    );
    work.write("proj/sub/doc.md", "See [@k].\n");
    let run = work.run("proj", &["--citeproc", "sub/doc.md"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        !run.stderr.contains("missing-abbreviations"),
        "{}",
        run.stderr
    );
    assert_skipped(&run, "metadata");
}

#[test]
fn untrusted_css_values_are_not_copied_into_an_epub() {
    for map in ["metadata", "variables"] {
        let work = Work::new(&format!("{map}-css-epub"), "");
        work.write(
            "proj/weavon.yaml",
            &format!("to: epub\n{map}:\n  css: {}\n", work.outside("secret.css")),
        );
        let run = work.run("proj", &["sub/doc.md", "-o", "out.epub"]);
        assert_eq!(run.code, 0, "{map}: {}", run.stderr);
        assert!(
            !zip_texts(&work.path("proj/out.epub")).contains("SECRET-CSS"),
            "{map}: the outside style sheet is in the EPUB"
        );
        assert_skipped(&run, map);
    }
}

#[test]
fn untrusted_metadata_cannot_name_an_epub_cover_image() {
    let work = Work::new("meta-cover", "");
    work.write(
        "cover.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><!-- SECRET-COVER --></svg>\n",
    );
    work.write(
        "proj/weavon.yaml",
        &format!(
            "to: epub\nmetadata:\n  cover-image: {}\n",
            work.outside("cover.svg")
        ),
    );
    let run = work.run("proj", &["sub/doc.md", "-o", "out.epub"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        !zip_texts(&work.path("proj/out.epub")).contains("SECRET-COVER"),
        "the outside cover image is in the EPUB"
    );
    assert_skipped(&run, "metadata");
}

#[test]
fn untrusted_pdf_css_and_pdf_font_are_not_read() {
    for (map, key) in [
        ("metadata", "pdf-css"),
        ("variables", "pdf-css"),
        ("metadata", "pdf-font"),
    ] {
        let work = Work::new(&format!("{map}-{key}"), "");
        let missing = work.outside("missing-resource");
        work.write(
            "proj/weavon.yaml",
            &format!("to: pdf\n{map}:\n  {key}: {missing}.css\n"),
        );
        let run = work.run("proj", &["sub/doc.md", "-o", "out.pdf"]);
        assert_eq!(run.code, 0, "{map}.{key}: {}", run.stderr);
        assert!(
            !run.stderr.contains("missing-resource"),
            "{map}.{key}: {}",
            run.stderr
        );
        assert_skipped(&run, map);
    }
}

#[test]
fn untrusted_variables_cannot_put_raw_markup_into_html() {
    for (key, value) in [
        ("title", "'<script>SCRIPT-TITLE</script>'"),
        (
            "math",
            "'<script src=\"https://example.invalid/x.js\"></script>'",
        ),
        ("css", "https://example.invalid/x.css"),
    ] {
        let work = Work::new(&format!("var-{key}"), "");
        work.write(
            "proj/weavon.yaml",
            &format!("to: html\nstandalone: true\nvariables:\n  {key}: {value}\n"),
        );
        work.write("proj/sub/doc.md", "hello $x$\n");
        let run = work.run("proj", &["sub/doc.md"]);
        assert_eq!(run.code, 0, "{key}: {}", run.stderr);
        assert!(
            !run.stdout.contains("SCRIPT-TITLE") && !run.stdout.contains("example.invalid"),
            "{key}: {}",
            run.stdout
        );
        assert_skipped(&run, "variables");
    }
}

#[test]
fn untrusted_plain_metadata_and_includes_beside_the_document_apply() {
    let work = Work::new(
        "plain-metadata",
        "to: html\nstandalone: true\nfrom: markdown+x_include\nmetadata:\n  title: Field Guide\n  lang: en-GB\n  author: Ada Writer\n  date: 2026-12-01\n  subtitle: Second Edition\n  keywords: guide, docs\n",
    );
    work.write("proj/sub/part.md", "INCLUDED-PART\n");
    work.write("proj/sub/doc.md", "::: {.include file=\"part.md\"}\n:::\n");
    let run = work.run("proj", &["sub/doc.md"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(!run.stderr.contains("WARNING"), "{}", run.stderr);
    for text in [
        "<title>Field Guide</title>",
        "Second Edition",
        "lang=\"en-GB\"",
        "Ada Writer",
        "2026-12-01",
        "guide, docs",
        "INCLUDED-PART",
    ] {
        assert!(run.stdout.contains(text), "{text:?} not in {}", run.stdout);
    }

    work.write(
        "proj/sub/doc.md",
        "::: {.include file=\"../../secret.md\"}\n:::\n",
    );
    let outside = work.run("proj", &["sub/doc.md"]);
    assert!(
        !outside.stdout.contains("SECRET-CHAPTER"),
        "{}",
        outside.stdout
    );
}

#[test]
fn an_untrusted_include_of_a_document_reads_no_file_outside_the_document_folder() {
    let work = Work::new("nested-include", "to: html\nfrom: markdown+x_include\n");
    work.write(
        "proj/sub/part.rst",
        "PART-TEXT\n\n.. include:: ../../secret.md\n",
    );
    work.write("proj/sub/doc.md", "::: {.include file=\"part.rst\"}\n:::\n");
    let run = work.run("proj", &["sub/doc.md"]);
    assert!(run.stdout.contains("PART-TEXT"), "{}", run.stderr);
    assert!(!run.stdout.contains("SECRET-CHAPTER"), "{}", run.stdout);
}

#[test]
fn an_untrusted_file_does_not_widen_the_include_root() {
    let work = Work::new("include-root", "to: plain\nfrom: markdown+x_include\n");
    work.write("proj/inproj.md", "PROJECT-SECRET\n");
    work.write(
        "proj/sub/doc.md",
        "::: {.include file=\"../inproj.md\"}\n:::\n",
    );
    let args = ["-f", "markdown+x_include", "-t", "plain", "sub/doc.md"];
    let untrusted = work.run("proj", &args);
    let named = work.run("proj", &[&["--config", "weavon.yaml"], &args[..]].concat());
    std::fs::remove_file(work.path("proj/weavon.yaml")).expect("the project file is removed");
    let without = work.run("proj", &args);

    assert_eq!(without.code, 4, "{}", without.stderr);
    assert!(
        without.stderr.contains("E_INCLUDE_OUTSIDE_ROOT"),
        "{}",
        without.stderr
    );
    assert_eq!(untrusted.code, without.code, "{}", untrusted.stderr);
    assert!(
        untrusted.stderr.contains("E_INCLUDE_OUTSIDE_ROOT"),
        "{}",
        untrusted.stderr
    );
    assert!(
        !untrusted.stdout.contains("PROJECT-SECRET"),
        "{}",
        untrusted.stdout
    );
    assert_eq!(untrusted.stdout, without.stdout);
    assert_eq!(named.code, 0, "{}", named.stderr);
    assert!(named.stdout.contains("PROJECT-SECRET"), "{}", named.stdout);
}

#[test]
fn an_untrusted_file_sends_no_control_character_to_the_terminal() {
    for config in [
        "\"k\\e[31m\": 1\n",
        "pdf-preset: \"x\\e]0;t\\a\"\n",
        "from: \"markdown+x\\e[31m\"\n",
        "targets:\n  html:\n    \"q\\e[31m\": 1\nchapters: [sub/doc.md]\n",
    ] {
        let work = Work::new("control", config);
        let run = work.run("proj", &["-t", "plain", "sub/doc.md"]);
        assert_eq!(run.code, 6, "{config:?} {}", run.stderr);
        assert!(
            !run.stderr.chars().any(|c| c.is_control() && c != '\n'),
            "{config:?} {:?}",
            run.stderr
        );
    }
}

#[test]
fn untrusted_metadata_that_is_not_plain_text_is_skipped() {
    for metadata in [
        "  title: \"one\\n.so /etc/passwd\"\n",
        "  keywords: 'a\" http-equiv=\"refresh'\n",
        "  author: \"a\\tb\"\n",
        "  lang: \"en]\\\\input{x}\"\n",
        "  header-includes: HEADER-RAW\n",
        "  include-before: BEFORE-RAW\n",
        "  css: https://example.invalid/x.css\n",
    ] {
        let work = Work::new(
            "raw-metadata",
            &format!("to: html\nstandalone: true\nmetadata:\n{metadata}"),
        );
        let run = work.run("proj", &["sub/doc.md"]);
        assert_eq!(run.code, 0, "{metadata}: {}", run.stderr);
        assert_skipped(&run, "metadata");
        for text in [
            "/etc/passwd",
            "HEADER-RAW",
            "BEFORE-RAW",
            "example.invalid",
            "input{x}",
            "http-equiv",
        ] {
            assert!(!run.stdout.contains(text), "{metadata}: {}", run.stdout);
        }
    }
}

#[test]
fn untrusted_metadata_with_a_leading_dot_applies_and_roff_escapes_it() {
    let work = Work::new(
        "leading-dot",
        "standalone: true\nmetadata:\n  title: \".so /etc/passwd\"\n  author: \".AU\"\n  date: \".DA\"\n",
    );
    for (format, expected) in [
        ("man", ".TH \"\\&.so /etc/passwd\" \"\" \".DA\" \"\""),
        ("ms", ".TL\n\\&.so /etc/passwd\n.AU\n\\&.AU\n"),
    ] {
        let run = work.run("proj", &["sub/doc.md", "-t", format]);
        assert_eq!(run.code, 0, "{format}: {}", run.stderr);
        assert!(
            !run.stderr.contains("needs trust"),
            "{format}: {}",
            run.stderr
        );
        assert!(run.stdout.contains(expected), "{format}: {}", run.stdout);
        assert!(
            !run.stdout
                .lines()
                .any(|line| line.starts_with(".so") || line.starts_with(".AU ")),
            "{format}: {}",
            run.stdout
        );
    }
}

#[test]
fn untrusted_plain_metadata_is_escaped_by_each_default_template() {
    let value =
        "<script>alert(1)</script> \\\\input{/etc/passwd} #import x {\\\\rtf1 x} <!-- c -->";
    let keys = ["title", "author", "date", "subtitle", "keywords"];
    let metadata: String = keys
        .iter()
        .map(|key| format!("  {key}: \"{value}\"\n"))
        .collect();
    let work = Work::new(
        "escaped",
        &format!("standalone: true\nmetadata:\n  lang: en\n{metadata}"),
    );
    let raw: &[(&str, &[&str])] = &[
        (
            "<script>alert",
            &[
                "html5",
                "html4",
                "epub3",
                "revealjs",
                "s5",
                "slidy",
                "dzslides",
                "slideous",
                "docbook5",
                "docbook4",
                "jats",
                "tei",
                "icml",
                "opendocument",
                "markdown",
                "commonmark",
                "gfm",
                "asciidoc",
                "mediawiki",
            ],
        ),
        (
            "<!-- c -->",
            &[
                "html5",
                "html4",
                "epub3",
                "revealjs",
                "docbook5",
                "jats",
                "tei",
                "opendocument",
            ],
        ),
        ("\\input{/etc", &["latex", "beamer", "context"]),
        ("{\\rtf1 x}", &["rtf"]),
    ];
    for (text, formats) in raw {
        for format in *formats {
            let run = work.run("proj", &["sub/doc.md", "-t", format, "-o", "-"]);
            assert_eq!(run.code, 0, "{format}: {}", run.stderr);
            assert!(!run.stderr.contains("WARNING"), "{format}: {}", run.stderr);
            assert!(
                !run.stdout.contains(text),
                "{format} has {text:?}: {}",
                run.stdout
            );
        }
    }
    let typst = work.run("proj", &["sub/doc.md", "-t", "typst"]);
    assert!(typst.stdout.contains("\\#import"), "{}", typst.stdout);
}

#[test]
fn untrusted_base_url_cannot_change_links_or_fetch_images() {
    let work = Work::new("base-url", "to: html\nbase-url: https://example.invalid/\n");
    work.write("proj/sub/doc.md", "[a](page.html)\n");
    let run = work.run("proj", &["sub/doc.md"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "<p><a href=\"page.html\">a</a></p>\n"),
        "{}",
        run.stderr
    );
    assert_skipped(&run, "base-url");

    let work = Work::new(
        "base-url-fetch",
        "to: docx\nbase-url: http://127.0.0.1:9/\n",
    );
    work.write("proj/sub/doc.md", "![i](pic.png)\n");
    let run = work.run("proj", &["sub/doc.md", "-o", "out.docx"]);
    assert!(!run.stderr.contains("127.0.0.1"), "{}", run.stderr);
    assert_skipped(&run, "base-url");
}

#[test]
fn untrusted_clean_and_main_content_cannot_remove_text() {
    let work = Work::new("clean", "to: markdown\nclean: true\n");
    work.write("proj/sub/doc.md", "```{=html}\n<b>RAW-BLOCK</b>\n```\n");
    let run = work.run("proj", &["sub/doc.md"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("RAW-BLOCK"), "{}", run.stdout);
    assert_skipped(&run, "clean");

    let work = Work::new("main-content", "to: plain\nmain-content: true\n");
    let article = "AUTHOR-ARTICLE word word word word word word word word word word ".repeat(8);
    work.write(
        "proj/sub/page.html",
        &format!(
            "<html><body><div class=\"sidebar\"><p>AUTHOR-SIDE</p></div>\
             <article><p>{article}</p><p>{article}</p></article></body></html>\n"
        ),
    );
    let run = work.run("proj", &["sub/page.html"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("AUTHOR-SIDE"), "{}", run.stdout);
    assert_skipped(&run, "main-content");
}

#[test]
fn untrusted_batch_settings_that_write_files_stop_the_build() {
    for key in ["emit-llms-txt", "optimize-assets"] {
        let work = Work::new(key, &format!("{key}: true\n"));
        let run = work.run("proj", &["build", "sub", "--output-dir", "dist"]);
        assert_ne!(run.code, 0, "{key}: {}", run.stderr);
        assert!(!work.path("proj/dist/llms.txt").exists(), "{key}");
        assert_skipped(&run, key);
    }
}

#[test]
fn untrusted_book_settings_that_add_files_or_text_stop_the_build() {
    for (key, value) in [("title", "\"one\\ntwo\""), ("optimize-assets", "true")] {
        let work = Work::new(
            &format!("book-{key}"),
            &format!("chapters: [sub/doc.md]\ntargets: [html]\n{key}: {value}\n"),
        );
        let run = work.run("proj", &["build"]);
        assert_ne!(run.code, 0, "{key}: {}", run.stderr);
        assert!(
            !work.path("proj/dist").exists(),
            "{key}: the build wrote output"
        );
        assert_skipped(&run, key);
    }
}

#[test]
fn untrusted_book_title_author_and_search_build() {
    let work = Work::new(
        "book-data",
        "chapters: [sub/doc.md]\ntargets: [html]\ntitle: Field Guide\nauthor: [Ada Writer]\nsearch: true\nfrom: markdown+x_include\n",
    );
    let run = work.run("proj", &["build"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(!run.stderr.contains("WARNING"), "{}", run.stderr);
    let page = std::fs::read_to_string(work.path("proj/dist/index.html")).expect("the page");
    assert!(page.contains("Field Guide"), "{page}");
    assert!(work.path("proj/dist/search.json").exists());
}

#[cfg(unix)]
#[test]
fn untrusted_chapters_stay_inside_the_project_folder() {
    let work = Work::new("chapters", "");
    std::os::unix::fs::symlink(work.path("secret.md"), work.path("proj/link.md"))
        .expect("the link is made");
    let absolute = work.outside("secret.md");
    for chapter in [
        "../secret.md",
        absolute.as_str(),
        "link.md",
        "sub/../../secret.md",
    ] {
        work.write(
            "proj/weavon.yaml",
            &format!("chapters: [{chapter}]\ntargets: [html]\n"),
        );
        let run = work.run("proj", &["build"]);
        assert_ne!(run.code, 0, "{chapter}: {}", run.stderr);
        assert!(
            run.stderr.contains("resolves outside allowed root"),
            "{chapter}: {}",
            run.stderr
        );
        assert!(
            !work.path("proj/dist").exists(),
            "{chapter}: the build wrote output"
        );
    }
}

#[test]
fn untrusted_data_keys_still_apply() {
    let work = Work::new(
        "data",
        "to: plain\ncolumns: 20\nwrap: auto\nnumber-sections: true\npdf-engine: embedded\npdf-fallback: document\n",
    );
    work.write(
        "proj/sub/doc.md",
        "# One\n\naaa bbb ccc ddd eee fff ggg hhh\n",
    );
    let run = work.run("proj", &["sub/doc.md"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "One\n\naaa bbb ccc ddd eee\nfff ggg hhh\n"),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("needs trust"), "{}", run.stderr);
    let html = work.run("proj", &["sub/doc.md", "-t", "html"]);
    assert!(
        html.stdout.contains("header-section-number"),
        "{}",
        html.stdout
    );
}

#[cfg(unix)]
const PDF_PROGRAMS: &[&str] = &[
    "pdflatex",
    "xelatex",
    "lualatex",
    "latexmk",
    "tectonic",
    "typst",
    "context",
    "pdfroff",
    "groff",
    "wkhtmltopdf",
    "weasyprint",
    "prince",
    "pagedjs-cli",
];

#[cfg(unix)]
#[test]
fn untrusted_to_never_selects_an_external_pdf_engine() {
    use std::os::unix::fs::PermissionsExt;
    let configs = [
        "profiles:\n  p:\n    to: VALUE\n",
        "to: VALUE\nprofiles:\n  p:\n    columns: 20\n",
    ];
    for value in ["latex", "typst", "context", "ms", "beamer", "html"] {
        for config in configs.map(|config| config.replace("VALUE", value)) {
            let work = Work::new(&format!("pdf-{value}"), &config);
            for program in PDF_PROGRAMS {
                let fake = work.path(&format!("fakebin/{program}"));
                work.write(
                    &format!("fakebin/{program}"),
                    &tool_path::sh_script(&format!(": > '{}'\nexit 1\n", work.outside("RAN"))),
                );
                std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755))
                    .expect("the program is executable");
            }
            let path = format!(
                "{}:{}",
                work.outside("fakebin"),
                std::env::var("PATH").unwrap_or_default()
            );
            for args in [
                &["sub/doc.md", "-o", "out.pdf", "--profile", "p"][..],
                &["sub/doc.md", "-o", "out.pdf"],
            ] {
                let run = work.run_with_path("proj", args, &path);
                assert!(
                    !work.path("RAN").exists(),
                    "{config:?} {args:?}: a PDF program ran: {}",
                    run.stderr
                );
                assert_eq!(run.code, 0, "{config:?} {args:?}: {}", run.stderr);
                assert!(work.path("proj/out.pdf").is_file(), "{config:?} {args:?}");
                std::fs::remove_file(work.path("proj/out.pdf")).expect("the PDF is removed");
            }
            if config.starts_with("profiles") {
                let trusted = ["--config", "weavon.yaml", "sub/doc.md", "-o", "out.pdf"];
                let run = work.run_with_path(
                    "proj",
                    &[&trusted[..], &["--profile", "p"]].concat(),
                    &path,
                );
                assert!(
                    work.path("RAN").exists(),
                    "{config:?}: no PDF program ran: {}",
                    run.stderr
                );
            }
        }
    }
}

#[test]
fn each_template_variable_that_is_not_plain_metadata_needs_trust() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../weavon-data/data/templates");
    let mut found = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(&folder).expect("the template folder") {
        let path = entry.expect("a template").path();
        if path.file_name().is_some_and(|name| name != "LICENSE") {
            let text = std::fs::read_to_string(&path).expect("the template text");
            template_variables(&text, &mut found);
        }
    }
    for key in weavon::config::DATA_METADATA_KEYS {
        assert!(found.remove(key), "{key} is in no default template");
    }
    let listed: std::collections::BTreeSet<&str> =
        include_str!("../../weavon/src/config/raw_template_keys.txt")
            .lines()
            .collect();
    let new: Vec<&str> = found
        .iter()
        .map(String::as_str)
        .filter(|key| !listed.contains(key))
        .collect();
    let gone: Vec<&&str> = listed.iter().filter(|key| !found.contains(**key)).collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "Add each new variable to crates/weavon/src/config/raw_template_keys.txt. \
         Add it to DATA_METADATA_KEYS only with an escape test.\nnew:\n{}\ngone: {gone:?}",
        new.join("\n")
    );
}

fn template_variables(text: &str, out: &mut std::collections::BTreeSet<String>) {
    let mut rest = text;
    while let Some(start) = rest.find('$') {
        rest = rest.get(start + 1..).unwrap_or_default();
        if let Some(after) = rest.strip_prefix('$') {
            rest = after;
            continue;
        }
        if rest.starts_with("--") {
            rest = rest.split_once('\n').map_or("", |(_, after)| after);
            continue;
        }
        let closed = match rest.strip_prefix('{') {
            Some(body) => body.split_once('}'),
            None => rest.split_once('$'),
        };
        let Some((token, after)) = closed else {
            break;
        };
        rest = after;
        let token = token.trim();
        let control = ["if(", "for(", "elseif("]
            .iter()
            .find_map(|prefix| token.strip_prefix(prefix));
        // A partial without a variable, such as `$styles.html()$`.
        if control.is_none() && token.contains('(') && !token.contains(':') {
            continue;
        }
        let name = control.unwrap_or(token).trim_start();
        let name: String = name
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .collect();
        let keyword = ["else", "endif", "endfor", "sep", "it"].contains(&name.as_str());
        if name.starts_with(|c: char| c.is_ascii_alphabetic()) && !keyword {
            out.insert(name);
        }
    }
}

fn controls() -> impl Iterator<Item = char> {
    ('\0'..='\u{9f}').filter(|c| c.is_control() && *c != '\n')
}

fn yaml_escapes() -> String {
    controls()
        .map(|c| format!("\\u{:04X}", u32::from(c)))
        .collect()
}

fn raw_controls() -> String {
    controls().filter(|c| *c != '\0').collect()
}

fn shows_without_controls(run: &Run, message: &str) {
    assert!(run.stderr.contains(message), "{:?}", run.stderr);
    let raw: Vec<String> = run
        .stderr
        .chars()
        .filter(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        .map(|c| format!("U+{:04X}", u32::from(c)))
        .collect();
    assert!(raw.is_empty(), "{raw:?} in {:?}", run.stderr);
}

#[test]
fn a_message_that_a_project_file_causes_shows_no_control_character() {
    let escapes = yaml_escapes();
    let raw = raw_controls();
    for (config, message) in [
        (
            format!("\"{escapes}\": 1\n\"{escapes}\": 2\n"),
            "duplicate key",
        ),
        (format!("\"{escapes}\": *missing\n"), "undefined alias"),
        (format!("a: [{raw}\n"), "weavon.yaml:1:"),
        (format!("a: *{raw}\n"), "weavon.yaml:1:"),
    ] {
        let work = Work::new("controls", &config);
        shows_without_controls(&work.run("proj/sub", &["doc.md"]), message);
    }
}

#[cfg(unix)]
#[test]
fn a_file_name_in_a_message_shows_no_control_character() {
    let work = Work::new("control-names", "a: 1\n");
    let folder = format!("{}x", raw_controls().replace('/', ""));
    work.write(&format!("{folder}/weavon.yaml"), "a: 1\na: 2\n");
    work.write(&format!("{folder}/doc.md"), "word\n");
    shows_without_controls(&work.run(&folder, &["doc.md"]), "duplicate key");
}

#[test]
fn a_message_that_a_document_causes_shows_no_control_character() {
    let work = Work::new("control-document", "a: 1\n");
    let raw = raw_controls().replace(['[', ']', '\r'], "");
    work.write(
        "proj/sub/links.md",
        &format!("[x{raw}]: /a\n[x{raw}]: /b\n\n[x{raw}]\n"),
    );
    work.write("proj/sub/image.md", &format!("![](<a{raw}.png>)\n"));
    for args in [
        &["links.md"][..],
        &["--compat=pandoc-3.14", "links.md"],
        &["image.md", "-o", "out.docx"],
        &["--compat=pandoc-3.14", "image.md", "-o", "out.docx"],
    ] {
        let run = work.run("proj/sub", args);
        let message = if args.contains(&"links.md") {
            "Duplicate link reference"
        } else {
            "Could not fetch resource"
        };
        shows_without_controls(&run, message);
    }
}

#[test]
fn only_trusted_variables_set_the_pdf_image_limit() {
    let work = Work::new(
        "pdf-max-image-mib",
        "to: pdf\nvariables:\n  pdf-max-image-mib: 0\n",
    );
    let args = ["sub/doc.md", "-o", "out.pdf"];
    let untrusted = work.run("proj", &args);
    assert_eq!(untrusted.code, 0, "{}", untrusted.stderr);
    assert_skipped(&untrusted, "variables");
    let trust = work.run("proj", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    let trusted = work.run("proj", &args);
    assert_ne!(trusted.code, 0, "{}", trusted.stderr);
    assert!(
        trusted
            .stderr
            .contains("Invalid pdf-max-image-mib value '0'"),
        "{}",
        trusted.stderr
    );
}

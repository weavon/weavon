//! The file rules of Pandoc in the `weavon` program: `file:` URIs, the
//! user data folder, the output folder of `chunkedhtml`, the cover image, the
//! title prefix and the messages of failed file operations.

#![allow(clippy::expect_used, reason = "a failed setup step stops the test")]

use std::path::PathBuf;
use std::process::{Command, Stdio};

const COMPAT: &str = "--compat=pandoc";
const MISSING: &str = "does not exist (No such file or directory)";

struct Work(PathBuf);

impl Work {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let dir =
            std::env::temp_dir().join(format!("weavon-3-15-files-{name}-{}", std::process::id()));
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("make a folder");
            std::fs::write(path, text).expect("write a file");
        }
        Self(dir)
    }

    fn run_with(&self, variables: &[(&str, &str)], args: &[&str]) -> (Option<i32>, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("PANDOC_USER_DATA_DIR")
            .env_remove("PANDOC_DATA_DIRS")
            .env_remove("APPDATA")
            .env_remove("USERPROFILE")
            .env_remove("XDG_DATA_HOME")
            .env("HOME", self.0.join("home"))
            .envs(variables.iter().copied())
            .stdin(Stdio::null())
            .output()
            .expect("run weavon");
        let text = |bytes| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
        (
            output.status.code(),
            text(&output.stdout),
            text(&output.stderr),
        )
    }

    fn run(&self, args: &[&str]) -> (Option<i32>, String, String) {
        self.run_with(&[], args)
    }

    fn fails(&self, args: &[&str], code: i32, message: &str) {
        let expected = (Some(code), String::new(), format!("{message}\n"));
        assert_eq!(self.run(args), expected, "{args:?}");
    }

    fn prints(&self, args: &[&str], text: &str) {
        let expected = (Some(0), text.to_owned(), String::new());
        assert_eq!(self.run(args), expected, "{args:?}");
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn an_input_uri_names_the_decoded_path() {
    let work = Work::new(
        "input",
        &[
            ("a b.md", "*x*\n"),
            ("t.html", "$sourcefile$:$body$"),
            ("p.yaml", "input-files: ['file:a%20b.md']\n"),
        ],
    );
    for args in [
        &["file:a%20b.md"][..],
        &["FILE:./a%20b.md?q=1#f"],
        &["--sandbox", "file:a%20b.md"],
        &["-d", "p.yaml"],
    ] {
        work.prints(&[&[COMPAT], args].concat(), "<p><em>x</em></p>\n");
    }
    work.prints(&["-t", "html", "file:a%20b.md"], "<p><em>x</em></p>\n");
    work.prints(
        &[COMPAT, "--template=t.html", "file:a%20b.md"],
        "file:a%20b.md:<p><em>x</em></p>",
    );
    for (input, path) in [
        ("file:no%20file.md", "no file.md"),
        ("file://host/no%20file.md", "/no file.md"),
        ("file:a b.md", "file:a b.md"),
        ("file:a%2", "file:a%2"),
    ] {
        let message = format!("{path}: withBinaryFile: {MISSING}");
        work.fails(&[COMPAT, "-f", "markdown", input], 1, &message);
    }
}

#[test]
fn includes_and_templates_read_decoded_names() {
    let work = Work::new(
        "include",
        &[
            ("in.md", "x\n"),
            ("i j.html", "<hr />\n"),
            ("t t.html", "[$include-before$]$body$"),
        ],
    );
    for template in ["--template=t%20t.html", "--template=file:t%20t.html"] {
        for include in ["i%20j.html", "file:i%20j.html"] {
            for sandbox in [None, Some("--sandbox")] {
                let args = [COMPAT, template, "-B", include, "in.md"];
                let args: Vec<_> = args.into_iter().chain(sandbox).collect();
                work.prints(&args, "[<hr />]<p>x</p>");
            }
        }
    }
    work.fails(
        &[COMPAT, "-B", "file:no%20file", "in.md"],
        99,
        "File 'no file' not found in resource path",
    );
    work.fails(
        &["-t", "html", "-B", "i%20j.html", "in.md"],
        99,
        "File 'i%20j.html' not found in resource path",
    );
}

#[test]
fn an_empty_user_data_variable_means_no_folder() {
    let work = Work::new(
        "data",
        &[
            ("in.md", "x\n"),
            ("templates/t.html", "working folder"),
            ("ud/templates/t.html", "variable"),
            ("xdg/pandoc/templates/t.html", "xdg"),
            ("ud/defaults/d.yaml", "to: native\n"),
            ("defaults/d.yaml", "to: plain\n"),
        ],
    );
    let xdg = work.0.join("xdg");
    let xdg = ("XDG_DATA_HOME", xdg.to_str().expect("a UTF-8 path"));
    let user = |value| ("PANDOC_USER_DATA_DIR", value);
    let template = [COMPAT, "--template=t", "in.md"];
    for (variables, text) in [
        (&[xdg][..], "xdg"),
        (&[user("ud"), xdg], "variable"),
        (&[user("./ud//"), xdg], "variable"),
        (&[user("."), xdg], "working folder"),
    ] {
        let expected = (Some(0), text.to_owned(), String::new());
        assert_eq!(work.run_with(variables, &template), expected);
    }
    for value in ["", "nosuch"] {
        let (code, ..) = work.run_with(&[user(value), xdg], &template);
        assert_eq!(code, Some(97), "{value:?}");
    }
    let defaults = [COMPAT, "-d", "d", "in.md"];
    let (_, native, _) = work.run_with(&[user("ud")], &defaults);
    assert_eq!(native, "[ Para [ Str \"x\" ] ]\n");
    assert_eq!(work.run_with(&[user(""), xdg], &defaults).0, Some(1));
    for value in ["", "nosuch", "./ud//"] {
        let (_, version, _) = work.run_with(&[user(value)], &[COMPAT, "--version"]);
        let line = format!("User data directory: {value}\n");
        assert!(version.contains(&line), "{version}");
    }
}

#[test]
fn chunked_html_refuses_an_existing_folder() {
    let work = Work::new("chunked", &[("in.md", "x\n"), ("dir/x", "1"), ("f", "1")]);
    let args = |output| [COMPAT, "in.md", "-t", "chunkedhtml", "-o", output];
    for name in ["dir", "./dir/"] {
        let message = format!("Output directory '{name}' already exists.");
        work.fails(&args(name), 4, &message);
    }
    work.fails(
        &args("f"),
        1,
        "f: createDirectory: already exists (File exists)",
    );
    assert_eq!(work.run(&args("new")).0, Some(0));
    assert!(work.0.join("new/index.html").is_file());
}

#[test]
fn the_cover_is_a_plain_path() {
    let work = Work::new("cover", &[("in.md", "x\n"), ("dir/c.png", "x")]);
    let missing = |path: &str| format!("{path}: openBinaryFile: {MISSING}");
    for option in [
        "--epub-cover-image=c.png",
        "--variable=epub-cover-image:c.png",
        "--metadata=cover-image:c.png",
    ] {
        let args = [
            COMPAT,
            "in.md",
            "-o",
            "x.epub",
            "--resource-path=dir",
            option,
        ];
        work.fails(&args, 1, &missing("c.png"));
    }
    let path_error = if cfg!(windows) {
        "invalid argument (Invalid argument)"
    } else {
        MISSING
    };
    work.fails(
        &[
            COMPAT,
            "in.md",
            "-o",
            "x.epub",
            "--epub-cover-image=file:dir/c.png",
        ],
        1,
        &format!("file:dir/c.png: openBinaryFile: {path_error}"),
    );
    work.fails(
        &[COMPAT, "in.md", "--sandbox", "--epub-cover-image=c.png"],
        1,
        &format!("c.png: withBinaryFile: {MISSING}"),
    );
    work.prints(&[COMPAT, "in.md", "--epub-cover-image=c.png"], "<p>x</p>\n");
}

#[test]
fn a_failed_write_gives_a_plain_message() {
    let work = Work::new("write", &[("in.md", "x\n"), ("in.json", "")]);
    std::fs::create_dir(work.0.join("dir")).expect("make a folder");
    let log = format!("no/log: withBinaryFile: {MISSING}");
    work.fails(&[COMPAT, "in.md", "--log=no/log"], 1, &log);
    for to in ["html", "json"] {
        work.fails(
            &[COMPAT, "in.md", "-t", to, "-o", "dir"],
            1,
            "dir: withFile: inappropriate type (Is a directory)",
        );
    }
}

#[test]
fn a_definition_file_that_is_not_utf_8_names_the_position() {
    let work = Work::new("syntax", &[("in.md", "x\n")]);
    let file = work.0.join("bad.xml");
    std::fs::write(file, b"\xef\xbb\xbf<a>\r\n\xc3\xa9\r<\xff").expect("write a file");
    let bad = [COMPAT, "in.md", "--syntax-definition=bad.xml"];
    work.fails(&bad, 67, "2:3: invalid UTF-8 byte sequence");
    work.fails(
        &[COMPAT, "in.md", "--syntax-definition=no.xml"],
        1,
        &format!("no.xml: withBinaryFile: {MISSING}"),
    );
}

#[test]
fn a_definition_file_can_be_utf_16_or_iso_8859_1() {
    let work = Work::new("encodings", &[("in.md", "```tiny\ncafé x\n```\n")]);
    let source = |encoding: &str| {
        format!(
            r##"<?xml version="1.0" encoding="{encoding}"?>
<language name="Tiny" extensions="*.tiny"><highlighting>
<list name="words"><item>café</item></list>
<contexts><context name="Normal" attribute="Normal Text">
<keyword attribute="Keyword" context="#stay" String="words"/></context></contexts>
<itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/>
<itemData name="Keyword" defStyleNum="dsKeyword"/></itemDatas>
</highlighting></language>"##
        )
    };
    let utf_16 = |bytes: fn(u16) -> [u8; 2]| -> Vec<u8> {
        let text = format!("\u{feff}{}", source("UTF-16"));
        text.encode_utf16().flat_map(bytes).collect()
    };
    let latin_1: Result<Vec<u8>, _> = source("ISO-8859-1").chars().map(u8::try_from).collect();
    let files = [
        source("UTF-8").into_bytes(),
        utf_16(u16::to_le_bytes),
        utf_16(u16::to_be_bytes),
        latin_1.expect("the source is ISO-8859-1"),
    ];
    for to in ["html", "latex", "typst", "ms", "docx", "odt", "pptx", "rtf"] {
        let outputs = files.each_ref().map(|file| {
            std::fs::write(work.0.join("tiny.xml"), file).expect("write a file");
            let options = ["--syntax-definition=tiny.xml", "-t", to, "-o", "out"];
            let args = [&[COMPAT, "in.md"], &options[..]].concat();
            let done = (Some(0), String::new(), String::new());
            assert_eq!(
                work.run_with(&[("SOURCE_DATE_EPOCH", "0")], &args),
                done,
                "{to}"
            );
            std::fs::read(work.0.join("out")).expect("read the output")
        });
        assert!(outputs.iter().all(|output| *output == outputs[0]), "{to}");
        if to == "html" {
            let html = String::from_utf8_lossy(&outputs[0]);
            assert!(html.contains(r#"<span class="kw">café</span> x"#), "{html}");
        }
    }
}

#[test]
fn a_title_prefix_variable_replaces_the_option() {
    let work = Work::new(
        "prefix",
        &[
            ("in.md", "x\n"),
            (
                "t.html",
                "$for(title-prefix)$$title-prefix$$sep$,$endfor$\n",
            ),
            ("null.yaml", "title-prefix: null\n"),
            ("key.yaml", "title-prefix: D\n"),
        ],
    );
    for (options, text) in [
        (&["--title-prefix=A", "--title-prefix=B"][..], "B\n"),
        (&["--title-prefix=A", "-V", "title-prefix=V"], "V\n"),
        (
            &["-Vtitle-prefix=V", "-Vtitle-prefix=W", "--title-prefix=A"],
            "V,W\n",
        ),
        (&["-d", "key.yaml", "--title-prefix=A"], "A\n"),
        (&["--title-prefix=A", "-d", "key.yaml"], "D\n"),
        (&["--title-prefix=A", "-d", "null.yaml"], ""),
    ] {
        let args = [&[COMPAT, "in.md", "--template=t.html"], options].concat();
        work.prints(&args, text);
    }
}

#[test]
fn the_sandbox_has_the_time_of_the_run() {
    let work = Work::new("clock", &[("in.rst", ".. |d| date:: %Y\n\n|d|\n")]);
    let args = [COMPAT, "--sandbox", "-t", "plain", "in.rst"];
    let run = |epoch| work.run_with(&[("SOURCE_DATE_EPOCH", epoch)], &args).1;
    assert_eq!(run("1700000000"), "2023\n");
    assert!(run("x").trim().parse::<u32>().is_ok_and(|year| year > 2023));

    let args = [
        "--sandbox",
        "--pdf-engine=embedded",
        "in.rst",
        "-o",
        "out.pdf",
    ];
    let done = (Some(0), String::new(), String::new());
    assert_eq!(
        work.run_with(&[("SOURCE_DATE_EPOCH", "1700000000")], &args),
        done
    );
    let pdf = std::fs::read(work.0.join("out.pdf")).expect("read the PDF");
    let date = b"/CreationDate (D:20231114221320Z)";
    assert!(pdf.windows(date.len()).any(|bytes| bytes == date));
}

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> keeps up to 8191 bytes in a buffer and does not report a
/// failed write of that buffer at its end. A larger output stops with code 1.
#[cfg(unix)]
#[test]
fn an_output_to_a_closed_pipe_fails_from_8192_bytes() {
    let words = |bytes: usize| format!("{}\n", "x".repeat(bytes - 1));
    let work = Work::new(
        "closed-pipe",
        &[("small.md", &words(8191)), ("large.md", &words(8192))],
    );
    let run = |mode: &str, input: &str, to: &str| {
        let (reader, writer) = std::io::pipe().expect("make a pipe");
        drop(reader);
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args([mode, input, "-t", to])
            .current_dir(&work.0)
            .env("HOME", work.0.join("home"))
            .stdin(Stdio::null())
            .stdout(writer)
            .stderr(Stdio::piped())
            .output()
            .expect("run weavon");
        let message = String::from_utf8_lossy(&output.stderr).into_owned();
        (output.status.code(), message)
    };
    let silent = (Some(0), String::new());
    let broken = (
        Some(1),
        "<stdout>: hPutBuf: resource vanished (Broken pipe)\n".to_owned(),
    );
    assert_eq!(run(COMPAT, "small.md", "plain"), silent);
    for to in ["plain", "html", "json", "native", "pptx"] {
        assert_eq!(run(COMPAT, "large.md", to), broken, "{to}");
        assert_eq!(run("--compat=native", "large.md", to), silent, "{to}");
    }
}

#[test]
fn default_bibliography_matches_the_oracle_for_serials() {
    let source = r#"---
references:
- id: sample
  type: article-journal
  title: Ocean currents
  container-title: Journal of Water
  volume: 30
  issue: 2
  page: 113-129
  issued: 2024
  author:
  - {family: Allen, given: Anne}
  - {family: Boyd, given: Bea}
  - {family: Carr, given: Cal}
  - {family: Dunn, given: Dan}
  - {family: Earp, given: Eve}
  - {family: Fox, given: Fran}
  - {family: Gale, given: Gwen}
  - {family: Hope, given: Hal}
---

See [@sample].
"#;
    let expected = "See (Allen et al. 2024).\n\nAllen, Anne, Bea Boyd, Cal Carr, et al. 2024. “Ocean Currents.” Journal of Water 30 (2): 113–29.\n";
    let seven = source.replace("  - {family: Hope, given: Hal}\n", "");
    let six = seven.replace("  - {family: Gale, given: Gwen}\n", "");
    for (kind, input, expected) in [
        (
            "six",
            six,
            expected.replace(
                "Cal Carr, et al.",
                "Cal Carr, Dan Dunn, Eve Earp, and Fran Fox.",
            ),
        ),
        ("seven", seven, expected.to_owned()),
        ("journal", source.to_owned(), expected.to_owned()),
        (
            "journal-place",
            source.replace("  volume:", "  publisher-place: Oxford\n  volume:"),
            expected.replace("Water 30", "Water (Oxford) 30"),
        ),
        (
            "book-volume",
            source.replace("article-journal", "book").replace(
                "  container-title: Journal of Water\n  volume: 30\n  issue: 2\n  page: 113-129\n",
                "  volume: 2\n  publisher: Press\n",
            ),
            expected.replace(
                "“Ocean Currents.” Journal of Water 30 (2): 113–29.",
                "Ocean Currents. Vol. 2. Press.",
            ),
        ),
        (
            "edited-conference",
            source
                .replace("article-journal", "paper-conference")
                .replace(
                    "  volume:",
                    "  editor:\n  - {family: King, given: Kim}\n  volume:",
                ),
            expected.replace(
                "Journal of Water 30 (2): 113–29.",
                "In Journal of Water, edited by Kim King, vol. 30. no. 2.",
            ),
        ),
        (
            "conference",
            source
                .replace("article-journal", "paper-conference")
                .replace("  issue: 2\n  page: 113-129\n", ""),
            expected.replace(" (2): 113–29", ""),
        ),
    ] {
        let work = Work::new(kind, &[("paper.md", &input)]);
        let args = [
            COMPAT,
            "--citeproc",
            "-t",
            "plain",
            "--wrap=none",
            "paper.md",
        ];
        if let Some(oracle) = std::env::var_os("WEAVON_ORACLE_PANDOC") {
            let output = Command::new(oracle)
                .current_dir(&work.0)
                .args(&args[1..])
                .output()
                .expect("run the oracle");
            assert!(output.status.success(), "{output:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
                expected
            );
        }
        work.prints(&args, &expected);
        work.prints(&args[1..], &expected);
    }
}

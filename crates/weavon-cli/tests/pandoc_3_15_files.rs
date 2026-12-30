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
fn migration_scans_references_without_running_a_job() {
    let work = Work::new(
        "migration",
        &[
            (
                "src/recipe.sh",
                "pandoc --chapters --lua-filter=old.lua --filter=old.py -o output.html\n",
            ),
            (
                "src/old.lua",
                "-- function Doc()\nfunction Doc() io.open('ran', 'w') end\n",
            ),
            (
                "src/old.py",
                "open('ran', 'w')\nfrom pandocfilters import Table\nTable(caption, aligns, widths, headers, rows)\n",
            ),
            ("src/outer.yaml", "defaults: [inner.yaml]\n"),
            ("src/inner.yaml", "atx-headers: true\n"),
        ],
    );
    let flags = [
        "doctor",
        "--migrate",
        "--json",
        "--from=2.9",
        "src/recipe.sh",
        "src/outer.yaml",
        "--",
        "pandoc",
        "--help",
        "--version",
        "--smart",
        "-o",
        "ran",
    ];
    let result = work.run(&flags);
    assert_eq!(result.0, Some(1), "{result:?}");
    assert_eq!(result, work.run(&flags));
    let json: serde_json::Value = serde_json::from_str(&result.1).expect("one JSON object");
    assert_eq!(json["schema"], "weavon.migration");
    assert_eq!(json["schema_version"], "1.0");
    let reports = json["reports"].as_array().expect("report list");
    let names: Vec<_> = reports
        .iter()
        .map(|r| r["file"].as_str().expect("file"))
        .collect();
    assert_eq!(
        names,
        [
            "argv",
            "src/inner.yaml",
            "src/old.lua",
            "src/old.py",
            "src/outer.yaml",
            "src/recipe.sh"
        ]
    );
    for rule in ["M01", "M05", "M15", "M17", "M32"] {
        assert!(result.1.contains(rule), "{result:?}");
    }
    let human = work.run(&["doctor", "--migrate", "src/recipe.sh"]);
    assert_eq!(human.0, Some(1), "{human:?}");
    assert!(
        human.1.contains("src/old.lua:2:") && human.1.contains("[M15]"),
        "{human:?}"
    );
    assert!(!work.0.join("ran").exists());
    assert!(!work.0.join("output.html").exists());
}

#[test]
fn migration_distinguishes_clean_incomplete_and_invalid() {
    let work = Work::new(
        "migration-bound",
        &[
            (
                "clean.lua",
                "-- pandoc.Null()\nlocal comment = 'pandoc.Null()'",
            ),
            ("cycle.yaml", "defaults: cycle.yaml"),
            ("dynamic.sh", "pandoc -F \"$FILTER\""),
            ("bad.yaml", "filters: [missing.py]"),
        ],
    );
    let scan = |file| work.run(&["doctor", "--migrate", "--json", file]);
    assert_eq!(scan("clean.lua").0, Some(0));
    assert_eq!(scan("cycle.yaml").1.matches("cycle.yaml").count(), 1);
    for file in [
        "cycle.yaml",
        "dynamic.sh",
        "missing.py",
        "bad.yaml",
        "../secret",
    ] {
        let result = scan(file);
        assert_eq!(result.0, Some(2), "{file}: {result:?}");
        assert!(result.1.contains("\"complete\":false"));
    }
    for bytes in [vec![b' '; 1 << 20], vec![b' '; (1 << 20) + 1], vec![255]] {
        std::fs::write(work.0.join("bounded.lua"), &bytes).expect("filter");
        let result = scan("bounded.lua");
        assert_eq!(
            result.0,
            Some(if bytes.len() == 1 << 20 { 0 } else { 2 }),
            "{result:?}"
        );
    }
    assert_eq!(
        work.run(&["doctor", "--migrate", "--from=3.2", "clean.lua"])
            .0,
        Some(6)
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("clean.lua", work.0.join("link.lua")).expect("link");
        assert_eq!(scan("link.lua").0, Some(2));
    }
}

#[test]
fn presets_guard_option_boundaries_and_use_plain_math_only_as_a_fallback() {
    let work = Work::new(
        "legacy",
        &[
            ("a.md", "$x^2$\n"),
            ("math.yaml", "defaults: [math-inner.yaml]\n"),
            ("math-inner.yaml", "math-method: mathml\n"),
            ("other.yaml", "top-level-division: section\n"),
            ("chapters.yaml", "chapters: true\n"),
            ("--legacy-preset=2.19", "hello\n"),
        ],
    );
    let plain = work.run(&[COMPAT, "-t", "html", "--math-method=plain", "a.md"]);
    let mathml = work.run(&[COMPAT, "-t", "html", "--math-method=mathml", "a.md"]);
    assert_eq!(plain.0, Some(0));
    assert_ne!(plain.1, mathml.1);
    for p in ["--legacy-preset=2.19", "--legacy-preset=3.1"] {
        assert_eq!(work.run(&[p, "-t", "html", "a.md"]), plain);
        assert_eq!(work.run(&["--mathml", p, "-t", "html", "a.md"]), mathml);
        assert_eq!(
            work.run(&[p, "-d", "math.yaml", "-t", "html", "a.md"]),
            mathml
        );
        assert_eq!(
            work.run(&[p, "-d", "chapters.yaml", "-t", "html", "a.md"]),
            plain
        );
        assert_eq!(
            work.run(&[p, "--chapters", "-d", "other.yaml", "a.md"]).0,
            Some(6)
        );
        assert_eq!(work.run(&["--compat=native", p, "a.md"]).0, Some(6));
        assert_eq!(work.run(&["--compat=weavon", p, COMPAT, "a.md"]).0, Some(6));
        assert_eq!(
            work.run_with(&[("WEAVON_COMPAT", "native")], &[p, "a.md"])
                .0,
            Some(6)
        );
        assert_eq!(
            work.run_with(
                &[("WEAVON_COMPAT", "native")],
                &[COMPAT, p, "-t", "html", "a.md"]
            ),
            plain
        );
    }
    assert_eq!(
        work.run(&["--legacy-preset=3.1", "--legacy-preset=2.19"]).0,
        Some(6)
    );
    assert_eq!(work.run(&["--legacy-preset=3.10"]).0, Some(6));
    assert_eq!(
        work.run(&[COMPAT, "-M", "--legacy-preset=bogus", "a.md"]).0,
        Some(0)
    );
    assert_eq!(work.run(&[COMPAT, "--", "--legacy-preset=2.19"]).0, Some(0));
}

#[cfg(unix)]
#[test]
fn only_the_selected_external_json_protocol_changes() {
    let work = Work::new(
        "legacy-echo",
        &[
            ("a.md", "Hello.\n"),
            (
                "echo.sh",
                "#!/bin/sh\nprintf '%s|%s' \"$PANDOC_VERSION\" \"$PANDOC_API_VERSION\" > versions\ncat > input.json\ncat input.json\n",
            ),
        ],
    );
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(
        work.0.join("echo.sh"),
        std::fs::Permissions::from_mode(0o755),
    )
    .expect("executable");
    for (flag, api, versions) in [
        (COMPAT, serde_json::json!([1, 24]), "3.15|"),
        (
            "--legacy-preset=2.19",
            serde_json::json!([1, 22, 2, 1]),
            "3.15|",
        ),
        ("--legacy-preset=3.1", serde_json::json!([1, 24]), "3.15|"),
        (
            "--filter-api=1.22",
            serde_json::json!([1, 22, 2, 1]),
            "2.19.2|1.22.2.1",
        ),
    ] {
        let result = work.run(&[flag, "-F", "./echo.sh", "-t", "plain", "a.md"]);
        assert_eq!(result.0, Some(0), "{flag}: {result:?}");
        assert_eq!(result.1, "Hello.\n");
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(work.0.join("input.json")).expect("input"))
                .expect("filter JSON");
        assert_eq!(json["pandoc-api-version"], api);
        assert_eq!(
            std::fs::read_to_string(work.0.join("versions")).expect("versions"),
            versions
        );
    }
}

#[test]
fn a_citeproc_warning_depends_on_the_original_basename() {
    let work = Work::new(
        "warning",
        &[("job.yaml", "filters: [./pandoc-citeproc.py]\n")],
    );
    let warning = weavon_migrate_rules::filter_scan::CITEPROC_WARNING;
    for (path, warn) in [
        ("./pandoc-citeproc", true),
        ("./pandoc-citeproc.bak", true),
        ("./pandoc-citeproc.py.old", false),
        ("./PANDOC-CITEPROC", false),
    ] {
        let (_, _, stderr) = work.run(&[COMPAT, "-F", path]);
        assert_eq!(
            stderr.matches(warning).count(),
            usize::from(warn),
            "{stderr}"
        );
    }
    let (_, _, stderr) = work.run(&[COMPAT, "-d", "job.yaml"]);
    assert_eq!(stderr.matches(warning).count(), 1, "{stderr}");
    assert!(
        !work
            .run(&[COMPAT, "--quiet", "-d", "job.yaml"])
            .2
            .contains(warning)
    );
}

#[test]
fn migration_cli_reaches_m24_handles_uppercase_and_complete_incomplete_schema() {
    let work = Work::new(
        "migrate-regressions",
        &[
            ("h2.md", "## Second level\n\nBody.\n"),
            ("h1.md", "# First level\n\nBody.\n"),
            ("UPPER.LUA", "function Doc (d) return pandoc.Null() end\n"),
            ("UPPER.YAML", "chapters: true\n"),
        ],
    );
    let m24 = work.run(&[
        "doctor",
        "--migrate",
        "--json",
        "--from=3.1",
        "--",
        "pandoc",
        "-N",
        "h2.md",
    ]);
    assert_eq!(m24.0, Some(1), "{m24:?}");
    assert!(m24.1.contains("\"rule\":\"M24\""), "{m24:?}");

    let h1 = work.run(&[
        "doctor",
        "--migrate",
        "--json",
        "--from=3.1",
        "--",
        "pandoc",
        "-N",
        "h1.md",
    ]);
    assert_eq!(h1.0, Some(0), "{h1:?}");

    let lua = work.run(&["doctor", "--migrate", "--json", "UPPER.LUA"]);
    assert_eq!(lua.0, Some(1), "{lua:?}");
    assert!(lua.1.contains("M15") && lua.1.contains("M19"), "{lua:?}");

    let yaml = work.run(&["doctor", "--migrate", "--json", "UPPER.YAML"]);
    assert_eq!(yaml.0, Some(1), "{yaml:?}");
    assert!(yaml.1.contains("M05"), "{yaml:?}");

    let cite = work.run(&[
        "doctor",
        "--migrate",
        "--json",
        "--",
        "pandoc",
        "-F",
        "pandoc-citeproc.exe",
        "h1.md",
    ]);
    assert_eq!(cite.0, Some(1), "{cite:?}");
    let parsed: serde_json::Value = serde_json::from_str(&cite.1).expect("valid JSON");
    assert_eq!(parsed["reports"].as_array().expect("reports").len(), 1);
    assert_eq!(parsed["reports"][0]["complete"], true);

    let missing = work.run(&["doctor", "--migrate", "--json", "--from=2.19", "missing.sh"]);
    assert_eq!(missing.0, Some(2), "{missing:?}");
    let parsed: serde_json::Value = serde_json::from_str(&missing.1).expect("valid JSON");
    let report = &parsed["reports"][0];
    assert_eq!(report["complete"], false);
    assert_eq!(report["from"], "2.19");
    assert_eq!(report["schema"], "weavon.migration");
    assert_eq!(report["version"], 1);
}

#[test]
fn legacy_preset_rewrites_yaml_sequences_false_booleans_math_urls_and_mapping_filters() {
    let work = Work::new(
        "legacy-yaml-regressions",
        &[
            ("m.md", "$x^2$\n"),
            ("d_seq.yaml", "latex-engine-opt:\n  - -shell-escape\n"),
            (
                "d_false.yaml",
                "chapters: false\nno-highlight: false\natx-headers: false\nstrip-empty-paragraphs: false\n",
            ),
            ("d_url.yaml", "mathjax: \"https://example.com/mj.js\"\n"),
            ("d_obj_flt.yaml", "filters:\n  - path: pandoc-citeproc\n"),
        ],
    );
    for preset in ["--legacy-preset=2.19", "--legacy-preset=3.1"] {
        for file in ["d_seq.yaml", "d_false.yaml", "d_obj_flt.yaml"] {
            let res = work.run(&[preset, "-d", file, "-t", "html", "m.md"]);
            assert_eq!(res.0, Some(0), "{preset} {file}: {res:?}");
        }
        let cli_math = work.run(&[
            preset,
            "--mathjax=https://example.com/mj.js",
            "-s",
            "-t",
            "html",
            "m.md",
        ]);
        let yaml_math = work.run(&[preset, "-d", "d_url.yaml", "-s", "-t", "html", "m.md"]);
        assert_eq!(cli_math.0, Some(0), "{preset}: {cli_math:?}");
        assert_eq!(yaml_math, cli_math, "{preset}");
    }
}

#[test]
fn m24_ignores_markdown_bullets_and_rules_and_keeps_org_and_asciidoc_headings() {
    let work = Work::new(
        "m24-heading-markers",
        &[
            ("bullet.md", "* item\n\n## H\n"),
            ("rule.md", "* * *\n\n## H\n"),
            ("eq_md.md", "= not heading\n\n## H\n"),
            ("org_h1.org", "* Top\n\n** Sub\n"),
            ("org_h2.org", "** Sub\n"),
            ("adoc_h1.adoc", "= Top\n\n== Sub\n"),
            ("adoc_h2.adoc", "== Sub\n"),
        ],
    );
    for (file, want_m24) in [
        ("bullet.md", true),
        ("rule.md", true),
        ("eq_md.md", true),
        ("org_h1.org", false),
        ("org_h2.org", true),
        ("adoc_h1.adoc", false),
        ("adoc_h2.adoc", true),
    ] {
        let res = work.run(&[
            "doctor",
            "--migrate",
            "--json",
            "--from=3.1",
            "--",
            "pandoc",
            "-N",
            file,
        ]);
        let has_m24 = res.1.contains("\"rule\":\"M24\"");
        assert_eq!(has_m24, want_m24, "{file}: {res:?}");
    }
}

#[test]
fn migrate_workflow_yaml_shell_wrappers_and_legacy_quoted_string_values() {
    let work = Work::new(
        "migrate-workflow-and-yaml",
        &[
            ("m.md", "Hello.\n"),
            ("wf.yml", "- run: pandoc --smart a.md\n"),
            ("true", "placeholder"),
            ("d_true.yaml", "reference-docx: \"true\"\n"),
            ("d_tab.yaml", "reference-docx: \"a\\tb\"\n"),
        ],
    );
    let wf = work.run(&["doctor", "--migrate", "--json", "wf.yml"]);
    assert_eq!(wf.0, Some(1), "{wf:?}");
    assert!(wf.1.contains("\"rule\":\"M01\""), "{wf:?}");

    let quoted_true = work.run(&[
        "--legacy-preset=3.1",
        "-d",
        "d_true.yaml",
        "-t",
        "html",
        "m.md",
    ]);
    assert_eq!(quoted_true.0, Some(0), "{quoted_true:?}");

    let quoted_tab = work.run(&[
        "--legacy-preset=3.1",
        "-d",
        "d_tab.yaml",
        "-t",
        "html",
        "m.md",
    ]);
    assert_eq!(quoted_tab.0, Some(0), "{quoted_tab:?}");

    for raw in [
        "\"- a.docx\"",
        "\"null\"",
        "\"true\"",
        "\"!x.docx\"",
        "\"@x.docx\"",
        "\"%x.docx\"",
        "\"a\\\\b\"",
        "\"a\\\"b\"",
        "\"a\\tb\"",
    ] {
        let p = work.0.join("rt.yaml");
        std::fs::write(&p, format!("reference-docx: {raw}\n")).unwrap();
        let out = work.run(&["doctor", "--migrate", "--json", "rt.yaml"]);
        assert_eq!(out.0, Some(1), "{raw}: {out:?}");
        let parsed: serde_json::Value = serde_json::from_str(&out.1).unwrap();
        let repl = parsed["reports"][0]["findings"][0]["replacement"]
            .as_str()
            .unwrap();
        let orig = weavon_yaml::parse_single(
            &format!("reference-docx: {raw}\n"),
            weavon_yaml::Limits::default(),
        )
        .unwrap();
        let reparsed =
            weavon_yaml::parse_single(&format!("{repl}\n"), weavon_yaml::Limits::default())
                .unwrap();
        let orig_val = orig.get("reference-docx").unwrap().scalar_text().unwrap();
        let new_node = reparsed.get("reference-doc").unwrap();
        assert_eq!(new_node.scalar_text().unwrap(), orig_val, "{raw} -> {repl}");
        assert!(
            matches!(
                new_node.kind,
                weavon_yaml::Kind::Scalar {
                    style: weavon_yaml::Style::DoubleQuoted,
                    ..
                }
            ),
            "{raw} -> {repl}"
        );
    }

    for (name, body) in [
        (
            "circleci.yml",
            "version: 2.1\njobs:\n  build:\n    steps:\n      - run: pandoc --smart a.md\n",
        ),
        (
            "compose.yml",
            "version: \"3\"\nservices:\n  docs:\n    command: pandoc --smart a.md\n",
        ),
        (
            "compose_arr.yml",
            "version: \"3\"\nservices:\n  docs:\n    command: [\"pandoc\", \"--smart\", \"a.md\"]\n",
        ),
        (
            "gitlab.yml",
            "variables:\n  FOO: bar\nbuild:\n  script:\n    - pandoc --smart a.md\n",
        ),
        (
            "gitlab_inline.yml",
            "variables:\n  FOO: bar\nbuild:\n  script: [\"pandoc --smart a.md\"]\n",
        ),
        (
            "azure.yml",
            "variables:\n  FOO: bar\nsteps:\n  - script: pandoc --smart a.md\n",
        ),
        (
            "taskfile.yml",
            "version: '3'\ntasks:\n  build:\n    cmds:\n      - pandoc --smart a.md\n",
        ),
    ] {
        std::fs::write(work.0.join(name), body).unwrap();
        let out = work.run(&["doctor", "--migrate", "--json", name]);
        assert_eq!(out.0, Some(1), "{name}: {out:?}");
        assert!(out.1.contains("\"rule\":\"M01\""), "{name}: {out:?}");
        assert!(out.1.contains("\"complete\":true"), "{name}: {out:?}");
    }

    for (name, body, want_rc, want_complete) in [
        (
            "defaults_css.yaml",
            "to: html\ncss:\n- styles/pandoc/a.css\n",
            0,
            true,
        ),
        (
            "defaults_vars.yaml",
            "to: latex\nvariables:\n  classoption: pandoc\n",
            0,
            true,
        ),
        (
            "defaults_out.yaml",
            "to: html\noutput-file: build/pandoc/x.html\n",
            0,
            true,
        ),
        (
            "export_p.sh",
            "export P=pandoc\n$P --smart a.md\n",
            2,
            false,
        ),
        (
            "bash_and.sh",
            "bash <<EOF && echo ok\npandoc --smart a.md\nEOF\n",
            2,
            false,
        ),
        (
            "data_hd.sh",
            "cat <<'END' && echo ok\npandoc --smart a.md\nEND\n",
            0,
            true,
        ),
        (
            "benign_export.sh",
            "export DOCS_DIR=/var/www/pandoc/out\necho \"$DOCS_DIR\"\n",
            0,
            true,
        ),
        (
            "defaults_var_paths.yaml",
            "to: html\noutput-file: ${.}/x.html\nlog-file: ${.}/build.log\nepub-cover-image: ${.}/x.png\n",
            0,
            true,
        ),
        (
            "cat_pipe_bash.sh",
            "cat <<EOF | bash\npandoc --smart a.md\nEOF\n",
            2,
            false,
        ),
        (
            "export_subst.sh",
            "export P=/usr/bin/pandoc\nout=$($P --smart a.md)\n",
            2,
            false,
        ),
        (
            "export_find.sh",
            "export P=/usr/bin/pandoc\nfind . -exec $P --smart {} \\;\n",
            2,
            false,
        ),
        (
            "gitlab_export_next.yml",
            "build:\n  script:\n    - export PANDOC_BIN=/usr/bin/pandoc\n    - $PANDOC_BIN --smart a.md\n",
            2,
            false,
        ),
        (
            "flow_comment.yml",
            "build:\n  script: [ # build\n    \"pandoc --smart a.md\"\n  ]\n",
            1,
            true,
        ),
    ] {
        std::fs::write(work.0.join(name), body).unwrap();
        let out = work.run(&["doctor", "--migrate", "--json", name]);
        assert_eq!(out.0, Some(want_rc), "{name}: {out:?}");
        assert!(
            out.1.contains(&format!("\"complete\":{want_complete}")),
            "{name}: {out:?}"
        );
    }

    std::fs::write(
        work.0.join("ctrl.yaml"),
        "reference-docx: \"a\\x9fb.docx\"\n",
    )
    .unwrap();
    let ctrl = work.run(&["doctor", "--migrate", "--json", "ctrl.yaml"]);
    assert_eq!(ctrl.0, Some(1), "{ctrl:?}");
    let parsed: serde_json::Value = serde_json::from_str(&ctrl.1).unwrap();
    let repl = parsed["reports"][0]["findings"][0]["replacement"]
        .as_str()
        .unwrap();
    assert_eq!(repl, "reference-doc: \"a\\x9fb.docx\"");
    assert!(!repl.chars().any(char::is_control));
    let reparsed =
        weavon_yaml::parse_single(&format!("{repl}\n"), weavon_yaml::Limits::default()).unwrap();
    assert_eq!(
        reparsed
            .get("reference-doc")
            .unwrap()
            .scalar_text()
            .unwrap(),
        "a\u{9f}b.docx"
    );
}

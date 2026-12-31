//! End-to-end checks for the command registry and the public help screens.

use std::collections::BTreeSet;
use std::process::{Command, Output};

use weavon_cli::opts::{self, OPTIONS};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;
const PROGRAM: &str = env!("CARGO_BIN_EXE_weavon");

fn run(args: &[&str]) -> std::io::Result<Output> {
    Command::new(PROGRAM)
        .env_remove("WEAVON_COMPAT")
        .args(args)
        .output()
}

#[test]
fn the_catalogue_freezes_the_bare_word_overlaps() -> Result {
    let data = weavon_data::cold::COMMAND_ACTIONS;
    let mut paths = BTreeSet::new();
    let mut roots = BTreeSet::new();
    let mut words = BTreeSet::new();
    let mut groups = BTreeSet::new();
    for line in data.lines() {
        let mut fields = line.split('\t');
        let path = fields.nth(1).ok_or("path")?;
        let group = fields.next().ok_or("group")?;
        assert!(paths.insert(path));
        groups.insert(group);
        let parts: Vec<_> = path.split(' ').collect();
        assert!((1..=3).contains(&parts.len()));
        roots.insert(parts[0]);
        if matches!(parts[0], "build" | "index") {
            assert_eq!(parts.len(), 1);
        }
        for word in parts {
            assert!(
                !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()),
                "{path}"
            );
            words.insert(word);
        }
    }
    assert_eq!((roots.len(), paths.len()), (31, 122));
    assert_eq!(
        groups,
        BTreeSet::from([
            "reading",
            "changing",
            "checking",
            "building",
            "connecting",
            "installing"
        ])
    );
    let long: BTreeSet<_> = OPTIONS.iter().flat_map(|d| d.long_names()).collect();
    let short: BTreeSet<_> = OPTIONS.iter().flat_map(|d| d.short().chars()).collect();
    assert_eq!((short.len(), long.len()), (23, 114));
    let mut collisions = BTreeSet::new();
    for word in words {
        let candidates: Vec<_> = long.iter().filter(|name| name.starts_with(word)).collect();
        if long.contains(word) {
            collisions.insert((word, word));
        } else if let [name] = candidates[..] {
            collisions.insert((word, *name));
        }
    }
    assert_eq!(
        collisions,
        BTreeSet::from([
            ("help", "help"),
            ("read", "read"),
            ("extract", "extract-media"),
            ("link", "link-images"),
            ("lua", "lua-filter"),
            ("slide", "slide-level")
        ])
    );
    for (word, option) in collisions {
        let full = opts::parse(&[format!("--{option}"), "2".into()]);
        let abbreviated = opts::parse(&[format!("--{word}"), "2".into()]);
        assert!(
            full.unknown.is_empty() && full.errors.is_empty(),
            "{option}"
        );
        assert_eq!(abbreviated, full, "{word}");
        let bare = opts::parse(&[word.to_owned()]);
        assert_eq!(bare.positional, [word]);
    }
    for native in weavon_cli::native::native_options() {
        assert!(!long.contains(native.long), "{}", native.long);
        assert!(!native.short.is_some_and(|s| short.contains(&s)));
        assert_ne!(
            long.iter()
                .filter(|opt| opt.starts_with(native.long))
                .count(),
            1,
            "{}",
            native.long
        );
    }
    Ok(())
}

#[cfg(all(
    feature = "index",
    feature = "office-edit",
    feature = "pdf-edit",
    feature = "server"
))]
#[test]
fn first_screen_has_twelve_examples_and_six_topics() -> Result {
    let expected = r#"Weavon converts, reads, edits and checks documents.

  weavon report.docx -o report.pdf            Convert; file names give formats
  weavon read report.pdf --at p12             Read one part, here page 12
  weavon grep "net profit" reports            Find words in files and folders
  weavon extract tables report.pdf -o t.csv   Save the tables of a document
  weavon edit text a.docx Draft Final         Replace text in a copy
  weavon edit cell costs.xlsx Costs/B4 90     Set a cell and update the totals
  weavon fill form.pdf answers.json           Fill a PDF form or Word template
  weavon redact case.pdf                      Remove private data permanently
  weavon check access report.pdf              Find barriers for screen readers
  weavon diff old.docx new.docx -o d.docx     Show changes as tracked changes
  weavon pdf rotate scan.pdf 90               Rotate, crop, join or sign a PDF
  weavon mcp                                  Give these commands to an AI agent

A command that changes a document writes a copy, such as a.edited.docx.

More commands   weavon help reading | changing | checking
                weavon help building | connecting | installing
One command     weavon help edit cell
Everything      weavon help all           Turn off animation  WEAVON_MOTION=off
For AI agents   weavon help agent
Pandoc scripts  weavon setup pandoc
"#;
    let text = String::from_utf8(run(&["--help"])?.stdout)?.replace("\r\n", "\n");
    assert_eq!(text, expected);
    assert_eq!(text.lines().count(), 23);
    assert_eq!(text.lines().map(str::len).max(), Some(80));
    assert_eq!(
        text.lines().filter(|s| s.starts_with("  weavon ")).count(),
        12
    );
    for group in [
        "reading",
        "changing",
        "checking",
        "building",
        "connecting",
        "installing",
    ] {
        assert!(text.contains(group));
        let help = run(&["help", group])?;
        assert!(help.status.success() && !help.stdout.is_empty(), "{group}");
    }
    Ok(())
}

#[test]
fn manuals_and_completions_cover_the_enabled_tree() -> Result {
    let main = include_str!(concat!(env!("OUT_DIR"), "/man/weavon.1"));
    let manuals: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/manuals.rs"));
    assert!(main.contains("weavon report.docx \\-o report.pdf"));
    let json: serde_json::Value = serde_json::from_slice(&run(&["--help", "--json"])?.stdout)?;
    let mut paths = BTreeSet::new();
    for item in json["tree"].as_array().ok_or("tree")? {
        assert!(
            item["json_schema"]
                .as_str()
                .is_some_and(|s| s.starts_with("weavon.") || s == "weavon-clause-matrix/1")
        );
        let mut path = item["path"].as_str().ok_or("path")?;
        loop {
            paths.insert(path);
            let Some((parent, _)) = path.rsplit_once(' ') else {
                break;
            };
            path = parent;
        }
    }
    assert_eq!(paths, manuals.iter().map(|&(path, _)| path).collect());
    for (path, page) in manuals {
        assert!(
            page.starts_with(".TH WEAVON-") && page.contains(".SH SYNOPSIS"),
            "{path}"
        );
    }
    let complete = String::from_utf8(run(&["__complete", ""])?.stdout)?;
    assert_eq!(
        complete.lines().collect::<BTreeSet<_>>(),
        paths.into_iter().filter(|s| !s.contains(' ')).collect()
    );
    for prefix in ["--offline", "--json", "--sandbox", "--non-interactive"] {
        assert_eq!(
            run(&["__complete", prefix, ""])?.stdout,
            complete.as_bytes()
        );
    }
    let hostile = run(&["__complete", "--lua-filter", "$(echo BAD)", "--", "--help"])?;
    assert!(hostile.status.success() && hostile.stderr.is_empty() && hostile.stdout.is_empty());
    Ok(())
}

#[test]
fn command_selection_precedes_io_and_respects_arity() -> Result {
    let dir = std::env::temp_dir().join(format!("weavon-grammar-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let invoke = |args: &[&str]| {
        Command::new(PROGRAM)
            .env_remove("WEAVON_COMPAT")
            .current_dir(&dir)
            .args(args)
            .output()
    };
    std::fs::write(dir.join("extract"), "some text\n")?;
    let bad = invoke(&["extract", "-o", "unused"])?;
    assert_eq!(bad.status.code(), Some(6));
    assert!(String::from_utf8(bad.stderr)?.contains("Fix: weavon ./extract"));
    assert!(!dir.join("unused").exists());
    assert!(
        invoke(&["./extract", "-f", "markdown", "-t", "plain"])?
            .status
            .success()
    );
    std::fs::write(dir.join("--help"), "# Document\n")?;
    let expected = invoke(&["inspect", "--from", "markdown", "--json", "--", "--help"])?;
    assert!(expected.status.success(), "{expected:?}");
    let _: serde_json::Value = serde_json::from_slice(&expected.stdout)?;
    for option in ["-fmarkdown", "--from=markdown"] {
        let actual = invoke(&["inspect", option, "--json", "--", "--help"])?;
        assert_eq!(actual, expected);
    }
    for value in ["--json", "--help", "--offline"] {
        let bad = invoke(&["check", "--from", value, "extract"])?;
        assert!(!bad.status.success() && bad.stdout.is_empty());
        assert!(String::from_utf8(bad.stderr)?.contains(value), "{value}");
    }
    std::fs::write(dir.join("truth"), "some text\n")?;
    let file = invoke(&["check", "truth", "--from", "markdown"])?;
    assert!(file.status.success(), "{file:?}");
    let action = invoke(&["check", "truth", "another.md"])?;
    assert_eq!(action.status.code(), Some(6));
    assert!(String::from_utf8(action.stderr)?.contains("weavon check truth"));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn suggestions_never_execute_a_guessed_command() -> Result {
    for (name, suggestion) in [
        ("accessible", "convert FILE"),
        ("unplot", "help all"),
        ("again", "help all"),
        ("decompile", "convert FILE.pdf"),
        ("sign", "pdf sign"),
        ("translate", "help all"),
        ("xyzzy", "help all"),
        ("inspec", "inspect"),
    ] {
        let output = run(&[name])?;
        assert_eq!(output.status.code(), Some(6), "{name}");
        assert!(output.stdout.is_empty());
        assert!(
            String::from_utf8(output.stderr)?.contains(suggestion),
            "{name}"
        );
    }
    assert!(weavon_cli::native::hints::subcommand_hint("zz").is_none());
    Ok(())
}

#[test]
fn aliases_and_check_output_keep_their_dialects() -> Result {
    for (alias, canonical) in [
        (
            &["scan", "--json", "-"][..],
            &["check", "--checks=injection", "--json", "-"][..],
        ),
        (&["fmt", "--help"], &["help", "fmt"]),
    ] {
        let from = run(alias)?;
        let to = run(canonical)?;
        assert_eq!(from.status, to.status);
        assert_eq!(from.stdout, to.stdout);
        assert_eq!(from.stderr, to.stderr);
    }
    let rejected = run(&["diff", "missing", "missing", "--json", "-o", "-"])?;
    assert_eq!(rejected.status.code(), Some(6));
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8(rejected.stderr)?.contains("--output"));
    Ok(())
}

#[cfg(feature = "index")]
#[test]
fn literal_matches_exact_text_and_find_stays_silent() -> Result {
    let dir = std::env::temp_dir().join(format!("weavon-phrase-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    std::fs::write(dir.join("a.md"), "Net profit.\n")?;
    std::fs::write(dir.join("b.md"), "Net operating profit.\n")?;
    let path = dir.to_str().ok_or("folder")?;
    let grep = run(&["grep", "--literal", "Net profit", path])?;
    let find = run(&["find", "--literal", "Net profit", path])?;
    assert_eq!(grep.status.code(), Some(0));
    assert_eq!(grep.stdout, find.stdout);
    assert!(find.stderr.is_empty());
    let text = String::from_utf8(grep.stdout)?;
    assert!(text.contains("a.md") && !text.contains("b.md"));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn format_keeps_hook_stdout_and_json_collects_all_files() -> Result {
    let file = std::env::temp_dir().join(format!("weavon-fmt-{}.md", std::process::id()));
    std::fs::write(&file, "#   Heading\n")?;
    let name = file.to_str().ok_or("path")?;
    let plain = run(&["fmt", name])?;
    assert!(plain.status.success());
    let report = run(&["edit", "format", "--json", name, name])?;
    assert!(report.status.success(), "{:?}", report.stderr);
    let document: serde_json::Value = serde_json::from_slice(&report.stdout)?;
    assert_eq!(document["schema"], "weavon.edit.format");
    assert_eq!(document["schema_version"], "1.0");
    let files = document["files"].as_array().ok_or("files")?;
    assert_eq!(files.len(), 2);
    for input in files {
        assert_eq!(input["formatted"], std::str::from_utf8(&plain.stdout)?);
    }
    std::fs::remove_file(file)?;
    Ok(())
}

#[test]
fn the_help_flag_covers_each_enabled_path_and_stops_before_work() -> Result {
    let root: serde_json::Value = serde_json::from_slice(&run(&["--help", "--json"])?.stdout)?;
    for entry in root["tree"].as_array().ok_or("tree")? {
        let path = entry["path"].as_str().ok_or("path")?;
        let mut args = vec!["--offline", "--sandbox"];
        args.extend(path.split(' '));
        args.push("--help");
        let result = run(&args)?;
        assert!(
            result.status.success(),
            "{path}: {:?}",
            String::from_utf8(result.stderr)?
        );
        assert!(!result.stdout.is_empty(), "{path}");
        args.push("--json");
        let result = run(&args)?;
        assert!(
            result.status.success(),
            "{path}: {:?}",
            String::from_utf8(result.stderr)?
        );
        let _: serde_json::Value = serde_json::from_slice(&result.stdout)?;
    }
    Ok(())
}

#[test]
fn offline_overrides_a_network_grant_in_either_position() -> Result {
    for args in [
        [
            "--offline",
            "extract",
            "--allow-network",
            "https://example.invalid/input.pdf",
        ],
        [
            "extract",
            "https://example.invalid/input.pdf",
            "--allow-network",
            "--offline",
        ],
    ] {
        let reply = run(&args)?;
        assert_eq!(reply.status.code(), Some(6));
        assert!(reply.stdout.is_empty());
        assert!(String::from_utf8(reply.stderr)?.contains("disable offline mode"));
    }
    Ok(())
}

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(tag: &str) -> std::io::Result<Self> {
        let path =
            std::env::temp_dir().join(format!("weavon-grammar-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn run(&self, args: &[&str]) -> std::io::Result<Output> {
        Command::new(PROGRAM)
            .env_remove("WEAVON_COMPAT")
            .current_dir(&self.0)
            .args(args)
            .output()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(feature = "index")]
#[test]
fn extract_fields_handles_flags_in_any_position_and_never_overwrites_input() -> Result {
    let dir = TempDir::new("extract-fields")?;
    let original = "# Important Document\n\nTotal: 42\n";
    let schema = r#"{"type":"object","properties":{"total":{"type":"number"}}}"#;
    std::fs::write(dir.path().join("doc.md"), original)?;
    std::fs::write(dir.path().join("fields.schema"), schema)?;
    std::fs::write(dir.path().join("out.json"), schema)?;

    for (args, out_file) in [
        (
            &[
                "extract",
                "fields",
                "-o",
                "out.json",
                "doc.md",
                "fields.schema",
            ][..],
            "out.json",
        ),
        (
            &[
                "extract",
                "fields",
                "--output=out2.json",
                "doc.md",
                "fields.schema",
            ][..],
            "out2.json",
        ),
        (
            &[
                "extract",
                "fields",
                "doc.md",
                "-o",
                "out_mid.json",
                "fields.schema",
            ][..],
            "out_mid.json",
        ),
        (
            &[
                "extract",
                "fields",
                "-o",
                "out_exp.json",
                "doc.md",
                "--schema",
                "fields.schema",
            ][..],
            "out_exp.json",
        ),
    ] {
        let out = dir.run(args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("doc.md"))?,
            original
        );
        let parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(out_file))?)?;
        assert_eq!(parsed["schema"], "weavon.fields", "{args:?}");
    }

    for (target, expected_content) in [("doc.md", original), ("fields.schema", schema)] {
        let refused = dir.run(&["extract", "fields", "-o", target, "doc.md", "fields.schema"])?;
        assert_eq!(refused.status.code(), Some(6), "{target}");
        assert!(
            String::from_utf8(refused.stderr)?.contains("replace the input"),
            "{target}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(target))?,
            expected_content
        );
    }

    for args in [
        &["extract", "fields", "doc.md", "fields.schema", "--json"][..],
        &["--json", "extract", "fields", "doc.md", "fields.schema"][..],
        &["extract", "doc.md", "--schema", "fields.schema", "--json"][..],
    ] {
        let out = dir.run(args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let parsed: serde_json::Value = serde_json::from_slice(&out.stdout)?;
        assert_eq!(parsed["schema"], "weavon.fields", "{args:?}");
    }

    for args in [
        &["inspect", "citations", ".", "--json"][..],
        &["--json", "inspect", "citations", "."][..],
        &["inspect", ".", "--citations", "--json"][..],
    ] {
        let out = dir.run(args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let _: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    }
    Ok(())
}

#[cfg(feature = "office-edit")]
#[test]
fn edit_text_edit_cell_and_docx_fill_handle_flags_in_any_position() -> Result {
    let dir = TempDir::new("office-pos")?;
    std::fs::write(dir.path().join("tpl.md"), "Draft for {{Name}}.\n")?;
    assert!(dir.run(&["tpl.md", "-o", "tpl.docx"])?.status.success());
    std::fs::write(dir.path().join("answers.json"), r#"{"Name":"Alice"}"#)?;

    for (args, out_file) in [
        (
            &[
                "edit", "text", "-o", "et1.docx", "tpl.docx", "Draft", "Final",
            ][..],
            "et1.docx",
        ),
        (
            &[
                "edit", "text", "tpl.docx", "-o", "et2.docx", "Draft", "Final",
            ][..],
            "et2.docx",
        ),
        (
            &[
                "edit",
                "text",
                "--output=et3.docx",
                "tpl.docx",
                "Draft",
                "Final",
            ][..],
            "et3.docx",
        ),
        (
            &[
                "edit",
                "text",
                "-o",
                "et4.docx",
                "tpl.docx",
                "--find",
                "Draft",
                "--replace",
                "Final",
            ][..],
            "et4.docx",
        ),
    ] {
        let out = dir.run(args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let plain = dir.run(&[out_file, "-t", "plain"])?;
        assert!(
            String::from_utf8(plain.stdout)?.contains("Final"),
            "{args:?}"
        );
    }

    for (args, out_file) in [
        (
            &["fill", "-o", "fd1.docx", "tpl.docx", "answers.json"][..],
            "fd1.docx",
        ),
        (
            &["fill", "--output=fd2.docx", "tpl.docx", "answers.json"][..],
            "fd2.docx",
        ),
        (
            &["fill", "tpl.docx", "-o", "fd3.docx", "answers.json"][..],
            "fd3.docx",
        ),
        (
            &[
                "fill",
                "-o",
                "fd4.docx",
                "tpl.docx",
                "--data",
                "answers.json",
            ][..],
            "fd4.docx",
        ),
    ] {
        let out = dir.run(args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let plain = dir.run(&[out_file, "-t", "plain"])?;
        assert!(
            String::from_utf8(plain.stdout)?.contains("Alice"),
            "{args:?}"
        );
    }

    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let kind = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{kind}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{kind}.worksheet+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/workbook.xml",
            format!(
                r#"<workbook xmlns="{main}" xmlns:r="{rel}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
            ),
        ),
        (
            "xl/worksheets/sheet1.xml",
            format!(
                r#"<worksheet xmlns="{main}"><sheetData><row r="1"><c r="A1"><v>10</v></c></row></sheetData></worksheet>"#
            ),
        ),
    ];
    let mut zip = weavon_archive::zip::ArchiveWriter::new();
    for (name, xml) in parts {
        zip.write_deflated(name, xml.as_bytes())?;
    }
    std::fs::write(dir.path().join("costs.xlsx"), zip.finish()?)?;

    for (args, out_file, expected) in [
        (
            &[
                "edit",
                "cell",
                "-o",
                "ec1.xlsx",
                "costs.xlsx",
                "Sheet1/A1",
                "90",
            ][..],
            "ec1.xlsx",
            "90",
        ),
        (
            &[
                "edit",
                "cell",
                "costs.xlsx",
                "-o",
                "ec2.xlsx",
                "Sheet1/A1",
                "91",
            ][..],
            "ec2.xlsx",
            "91",
        ),
        (
            &[
                "edit",
                "cell",
                "--output=ec3.xlsx",
                "costs.xlsx",
                "Sheet1/A1",
                "-1.5",
            ][..],
            "ec3.xlsx",
            "-1.5",
        ),
        (
            &[
                "edit",
                "cell",
                "-o",
                "ec4.xlsx",
                "costs.xlsx",
                "--at",
                "Sheet1/A1",
                "--value",
                "92",
            ][..],
            "ec4.xlsx",
            "92",
        ),
    ] {
        let out = dir.run(args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let plain = dir.run(&[out_file, "-t", "plain"])?;
        assert!(
            String::from_utf8(plain.stdout)?.contains(expected),
            "{args:?}"
        );
    }
    Ok(())
}

#[cfg(feature = "pdf-edit")]
#[test]
fn pdf_fill_handles_leading_flags_and_explicit_data_or_set() -> Result {
    let dir = TempDir::new("pdf-fill-pos")?;
    let objects = [
        "<</Type /Catalog /Pages 2 0 R /AcroForm <</Fields [5 0 R] /DA (/Helv 0 Tf 0 g) /DR <</Font <</Helv 6 0 R>>>>>>>>",
        "<</Type /Pages /Kids [3 0 R] /Count 1>>",
        "<</Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Annots [5 0 R]>>",
        "<</Length 0>>\nstream\n\nendstream",
        "<</Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [72 700 272 720] /DA (/Helv 12 Tf 0 g) /P 3 0 R>>",
        "<</Type /Font /Subtype /Type1 /BaseFont /Helvetica>>",
    ];
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (num, body) in (1..).zip(objects) {
        offsets.push(pdf.len());
        pdf.extend(format!("{num} 0 obj\n{body}\nendobj\n").as_bytes());
    }
    let xref = pdf.len();
    pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        pdf.extend(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend(
        format!(
            "trailer\n<</Size {} /Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    std::fs::write(dir.path().join("form.pdf"), pdf)?;
    std::fs::write(dir.path().join("answers.json"), r#"{"name":"Alice"}"#)?;

    for (args, out_file) in [
        (
            &["fill", "-o", "pf1.pdf", "form.pdf", "answers.json"][..],
            "pf1.pdf",
        ),
        (
            &["fill", "--output=pf2.pdf", "form.pdf", "answers.json"][..],
            "pf2.pdf",
        ),
        (
            &["fill", "form.pdf", "-o", "pf3.pdf", "answers.json"][..],
            "pf3.pdf",
        ),
        (
            &[
                "fill",
                "form.pdf",
                "--data",
                "answers.json",
                "-o",
                "pf4.pdf",
            ][..],
            "pf4.pdf",
        ),
        (
            &["fill", "-o", "pf5.pdf", "form.pdf", "--set", "name=Alice"][..],
            "pf5.pdf",
        ),
    ] {
        let out = dir.run(args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let forms = dir.run(&["pdf", "forms", out_file, "--format", "json"])?;
        assert!(forms.status.success());
        assert!(
            String::from_utf8(forms.stdout)?.contains("Alice"),
            "{args:?}"
        );
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn canonical_watch_is_silent_on_a_terminal_while_legacy_watch_warns() -> Result {
    const RUNNER: &str = "import os, pty, select, subprocess, sys
master, slave = pty.openpty()
p = subprocess.Popen(sys.argv[1:], stdin=slave, stdout=slave, stderr=slave, close_fds=True)
os.close(slave)
out = bytearray()
while True:
    ended = p.poll() is not None
    while select.select([master], [], [], 0 if ended else 0.05)[0]:
        try:
            chunk = os.read(master, 4096)
        except OSError:
            chunk = b''
        if not chunk:
            break
        out.extend(chunk)
    if ended:
        break
os.close(master)
sys.stdout.buffer.write(out)
sys.exit(p.returncode)
";
    let dir = TempDir::new("watch-pty")?;
    std::fs::write(dir.path().join("doc.md"), "# Watch\n")?;
    let run_pty = |args: &[&str]| -> std::io::Result<Output> {
        Command::new("python3")
            .args(["-c", RUNNER, PROGRAM])
            .args(args)
            .current_dir(dir.path())
            .env_remove("WEAVON_COMPAT")
            .env_remove("CI")
            .output()
    };

    for args in [
        &["--watch", "--max-rebuilds=0", "doc.md", "-o", "w1.html"][..],
        &[
            "convert",
            "--watch",
            "--max-rebuilds=0",
            "doc.md",
            "-o",
            "w2.html",
        ][..],
    ] {
        let out = run_pty(args)?;
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{args:?}: {text}");
        assert!(
            !text.contains("Use weavon convert for weavon watch"),
            "{args:?}: {text}"
        );
    }

    let legacy = run_pty(&["watch", "--max-rebuilds=0", "doc.md", "-o", "w3.html"])?;
    let text = String::from_utf8_lossy(&legacy.stdout);
    assert!(legacy.status.success(), "{text}");
    assert!(
        text.contains("Use weavon convert for weavon watch"),
        "expected legacy notice: {text}"
    );
    Ok(())
}

#[cfg(feature = "lua")]
#[test]
fn leading_global_flags_before_lua_preserve_script_args_and_apply_policy() -> Result {
    let dir = TempDir::new("lua-policy")?;
    std::fs::write(
        dir.path().join("hello.lua"),
        "print('HI:' .. tostring(arg[1] or ''))\n",
    )?;
    std::fs::write(
        dir.path().join("cwd.lua"),
        "local ok = pcall(pandoc.system.get_working_directory)\nprint(ok and 'OPEN' or 'SANDBOXED')\n",
    )?;

    for prefix in [
        &["--offline"][..],
        &["--sandbox"][..],
        &["--json"][..],
        &["--compat=native"][..],
        &["--non-interactive"][..],
        &["--compat=pandoc"][..],
        &[
            "--offline",
            "--sandbox",
            "--json",
            "--compat=native",
            "--non-interactive",
        ][..],
    ] {
        let mut args = prefix.to_vec();
        args.extend(["lua", "hello.lua", "--json"]);
        let out = dir.run(&args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8(out.stdout)?.trim(),
            "HI:--json",
            "{args:?}"
        );
    }

    let open = dir.run(&["lua", "cwd.lua"])?;
    assert_eq!(String::from_utf8(open.stdout)?.trim(), "OPEN");
    let sandboxed = dir.run(&["--sandbox", "lua", "cwd.lua"])?;
    assert_eq!(String::from_utf8(sandboxed.stdout)?.trim(), "SANDBOXED");

    let missing = dir.run(&["--json", "lua", "missing.lua"])?;
    assert!(!missing.status.success());
    let _: serde_json::Value = serde_json::from_slice(&missing.stderr)?;
    Ok(())
}

#[test]
fn completions_keep_scoped_flags_error_format_choices_and_valued_arity() -> Result {
    let sg_bare = String::from_utf8(run(&["__complete", "setup", "git", "--"])?.stdout)?;
    let sg_flag =
        String::from_utf8(run(&["__complete", "setup", "git", "--dry-run", "--"])?.stdout)?;
    assert_eq!(sg_bare, sg_flag);
    assert!(sg_flag.contains("--pre-commit") && !sg_flag.contains("--fonts"));

    let ve = String::from_utf8(run(&["__complete", "verify", "evidence", "b.zip", "--"])?.stdout)?;
    assert!(
        ve.contains("--verify-key") && ve.contains("--format"),
        "{ve}"
    );

    let vef: BTreeSet<_> = String::from_utf8(
        run(&["__complete", "verify", "evidence", "b.zip", "--format", ""])?.stdout,
    )?
    .lines()
    .map(str::to_owned)
    .collect();
    assert_eq!(
        vef,
        BTreeSet::from(["human".into(), "json".into(), "sarif".into()])
    );

    let ef: BTreeSet<_> = String::from_utf8(run(&["__complete", "--error-format", ""])?.stdout)?
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(ef, BTreeSet::from(["json".into(), "text".into()]));

    let ef_inline: BTreeSet<_> =
        String::from_utf8(run(&["__complete", "--error-format="])?.stdout)?
            .lines()
            .map(str::to_owned)
            .collect();
    assert_eq!(
        ef_inline,
        BTreeSet::from(["--error-format=json".into(), "--error-format=text".into()])
    );

    for args in [
        &["__complete", "watch", "--interval", ""][..],
        &["__complete", "build", "--target", ""][..],
    ] {
        let out = String::from_utf8(run(args)?.stdout)?;
        assert!(out.is_empty(), "{args:?}: {out}");
    }

    #[cfg(feature = "pdf-edit")]
    {
        let pr_bare = String::from_utf8(run(&["__complete", "pdf", "rotate", "--"])?.stdout)?;
        let pr_file =
            String::from_utf8(run(&["__complete", "pdf", "rotate", "file.pdf", "--"])?.stdout)?;
        assert_eq!(pr_bare, pr_file);
        assert!(pr_file.contains("--pages") && !pr_file.contains("--set"));

        let vr_bare = String::from_utf8(run(&["__complete", "verify", "redaction", "--"])?.stdout)?;
        let vr_file = String::from_utf8(
            run(&["__complete", "verify", "redaction", "file.pdf", "--"])?.stdout,
        )?;
        assert_eq!(vr_bare, vr_file);
        assert!(vr_file.contains("--term") && vr_file.contains("--rect"));
    }

    #[cfg(feature = "server")]
    {
        let port = String::from_utf8(run(&["__complete", "server", "-p", ""])?.stdout)?;
        assert!(port.is_empty(), "{port}");
    }
    Ok(())
}

#[test]
fn reserved_refusals_multiword_hints_compat_complete_and_sandbox_guard() -> Result {
    let dir = TempDir::new("reserved-and-minor")?;
    std::fs::write(dir.path().join("doc.md"), "# Doc\n")?;
    std::fs::write(dir.path().join("__complete"), "hello compat\n")?;

    let mut reserved_count = 0;
    for line in weavon_data::cold::COMMAND_ACTIONS.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        if fields.get(3) == Some(&"reserved") {
            reserved_count += 1;
            let path = fields[1];
            let mut argv: Vec<&str> = path.split(' ').collect();
            argv.push("doc.md");
            let out = dir.run(&argv)?;
            let err = String::from_utf8(out.stderr)?;
            let expected = format!("The command 'weavon {path}' is unavailable in this build.");
            assert_eq!(out.status.code(), Some(6), "{path}: {err}");
            assert!(err.contains(&expected), "{path}: {err}");
        }
    }
    assert_eq!(reserved_count, 41);

    for args in [
        &["help", "destinations"][..],
        &["fix", "access"][..],
        &["review", "send"][..],
        &["verify", "proof"][..],
        &["link", "list"][..],
        &["pdf", "print"][..],
        &["edit", "checkout"][..],
        &["fix"][..],
        &["review"][..],
        &["pack"][..],
    ] {
        let out = dir.run(args)?;
        let err = String::from_utf8(out.stderr)?;
        let expected = format!(
            "The command 'weavon {}' is unavailable in this build.",
            args.join(" ")
        );
        assert_eq!(out.status.code(), Some(6), "{args:?}: {err}");
        assert!(err.contains(&expected), "{args:?}: {err}");
        assert!(!err.contains("did you mean"), "{args:?}: {err}");
    }

    let verify = dir.run(&["verify"])?;
    let verify_err = String::from_utf8(verify.stderr)?;
    assert_eq!(verify.status.code(), Some(6));
    assert!(
        verify_err.contains("Usage: weavon verify COMMAND"),
        "{verify_err}"
    );
    assert!(!verify_err.contains("did you mean"), "{verify_err}");

    let hint = dir.run(&["verify", "evidence", "--verif"])?;
    assert_eq!(hint.status.code(), Some(6));
    assert!(
        String::from_utf8(hint.stderr)?.contains("Did you mean '--verify-key'?"),
        "missing multi-word flag hint"
    );

    #[cfg(feature = "pdf-edit")]
    {
        let sign_hint = dir.run(&["pdf", "sign", "--allow-p25"])?;
        assert_eq!(sign_hint.status.code(), Some(6));
        assert!(
            String::from_utf8(sign_hint.stderr)?.contains("Did you mean '--allow-p256'?"),
            "missing pdf sign flag hint"
        );
    }

    let compat = Command::new(PROGRAM)
        .current_dir(dir.path())
        .env("WEAVON_COMPAT", "pandoc")
        .arg("__complete")
        .output()?;
    assert!(compat.status.success(), "{compat:?}");
    assert!(String::from_utf8(compat.stdout)?.contains("<p>hello compat</p>"));

    for args in [
        &["--sandbox", "inspect", "doc.md"][..],
        &["--sandbox", "extract", "doc.md"][..],
        &["--sandbox", "redact", "doc.md"][..],
        &["--sandbox", "edit", "format", "doc.md"][..],
        &["--sandbox", "pdf", "info", "doc.md"][..],
    ] {
        let out = dir.run(args)?;
        let err = String::from_utf8(out.stderr)?;
        assert_eq!(out.status.code(), Some(6), "{args:?}: {err}");
        assert!(
            err.contains("does not support --sandbox"),
            "{args:?}: {err}"
        );
    }
    assert!(dir.run(&["--sandbox", "check", "doc.md"])?.status.success());
    assert!(dir.run(&["--sandbox", "help"])?.status.success());
    assert!(dir.run(&["--sandbox", "selftest"])?.status.success());
    assert!(
        dir.run(&["--sandbox", "doctor", "selftest"])?
            .status
            .success()
    );
    assert!(
        dir.run(&["--sandbox", "inspect", "--help"])?
            .status
            .success()
    );
    Ok(())
}

#[test]
fn offline_flag_reaches_check_audit_and_preflight() -> Result {
    let dir = TempDir::new("offline-check-audit")?;
    std::fs::write(
        dir.path().join("doc.md"),
        "# A\n\n![x](http://127.0.0.1:9/x.png)\n",
    )?;
    for (args, expected_code) in [
        (&["audit", "doc.md", "--to", "pptx", "--offline"][..], 61),
        (&["--offline", "audit", "doc.md", "--to", "pptx"][..], 61),
        (&["audit", "doc.md", "--to", "pdf", "--offline"][..], 1),
        (
            &[
                "check",
                "doc.md",
                "--to",
                "pptx",
                "--checks",
                "audit",
                "--offline",
            ][..],
            2,
        ),
        (
            &[
                "check",
                "doc.md",
                "--to",
                "pdf",
                "--checks",
                "audit",
                "--offline",
            ][..],
            0,
        ),
        (
            &["check", "audit", "doc.md", "--to", "pdf", "--offline"][..],
            0,
        ),
        (
            &[
                "check",
                "doc.md",
                "--to",
                "pdf",
                "--checks",
                "all",
                "--offline",
            ][..],
            0,
        ),
        (
            &["check", "doc.md", "--to", "pdf", "--preflight", "--offline"][..],
            0,
        ),
        (&["preflight", "doc.md", "--offline"][..], 0),
        (&["--offline", "preflight", "doc.md"][..], 0),
    ] {
        let out = dir.run(args)?;
        let combined = format!(
            "{}\n{}",
            String::from_utf8(out.stdout)?,
            String::from_utf8(out.stderr)?
        );
        assert_eq!(
            out.status.code(),
            Some(expected_code),
            "{args:?}: {combined}"
        );
        assert!(
            combined.contains("network access is not available"),
            "{args:?}: {combined}"
        );
        assert!(
            !combined.contains("not a public address"),
            "{args:?}: {combined}"
        );
    }
    let env_out = Command::new(PROGRAM)
        .current_dir(dir.path())
        .env_remove("WEAVON_COMPAT")
        .env("WEAVON_OFFLINE", "1")
        .args(["audit", "doc.md", "--to", "pptx"])
        .output()?;
    let env_err = String::from_utf8(env_out.stderr)?;
    assert_eq!(env_out.status.code(), Some(61), "{env_err}");
    assert!(
        env_err.contains("network access is not available"),
        "{env_err}"
    );
    Ok(())
}

#[test]
fn overlay_flag_is_boolean_on_conversions_and_build_and_valued_on_check() -> Result {
    let dir = TempDir::new("overlay-arity")?;
    std::fs::write(dir.path().join("plain.md"), "# A\n")?;
    for args in [
        &[
            "plain.md",
            "-o",
            "p.png",
            "--contact-sheet",
            "--overlay",
            "--json",
        ][..],
        &[
            "plain.md",
            "-o",
            "p2.png",
            "--contact-sheet",
            "--overlay",
            "--compat=native",
        ][..],
        &[
            "convert",
            "plain.md",
            "-o",
            "p3.png",
            "--contact-sheet",
            "--overlay",
            "--json",
        ][..],
        &[
            "build",
            "plain.md",
            "--output-dir",
            "out",
            "--overlay",
            "--json",
        ][..],
    ] {
        let out = dir.run(args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(dir.path().join("p.png").is_file());
    assert!(dir.path().join("p.png.json").is_file());

    for args in [
        &[
            "check",
            "plain.md",
            "--preflight",
            "--overlay",
            "ov1.png",
            "--json",
        ][..],
        &["preflight", "plain.md", "--overlay", "ov2.png", "--json"][..],
    ] {
        let out = dir.run(args)?;
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(dir.path().join("ov1.png").is_file());
    assert!(dir.path().join("ov2.png").is_file());
    Ok(())
}

#[test]
fn minor_hints_reserved_help_folder_fix_and_docx_fill_set() -> Result {
    let dir = TempDir::new("minor-hints")?;
    std::fs::write(dir.path().join("doc.md"), "# Doc\n")?;
    std::fs::write(
        dir.path().join("s.json"),
        r#"{"type":"object","properties":{"title":{"type":"string"}}}"#,
    )?;

    #[cfg(feature = "index")]
    {
        let out = dir.run(&["extract", "fields", "doc.md", "s.json", "--format", "json"])?;
        let err = String::from_utf8(out.stderr)?;
        assert_eq!(out.status.code(), Some(6), "{err}");
        assert!(!err.contains("Did you mean '--format'?"), "{err}");
    }

    for args in [
        &["help", "fix"][..],
        &["help", "fix", "access"][..],
        &["help", "pack"][..],
    ] {
        let out = dir.run(args)?;
        let err = String::from_utf8(out.stderr)?;
        assert_eq!(out.status.code(), Some(6), "{args:?}: {err}");
        assert!(
            err.contains("is unavailable in this build."),
            "{args:?}: {err}"
        );
        assert!(!err.contains("weavon help fill"), "{args:?}: {err}");
    }

    std::fs::create_dir(dir.path().join("check"))?;
    let folder_err = String::from_utf8(dir.run(&["check", "--bogus"])?.stderr)?;
    assert!(!folder_err.contains("Fix: weavon ./check"), "{folder_err}");

    let dry_err = String::from_utf8(dir.run(&["setup", "git", "--dry"])?.stderr)?;
    assert!(dry_err.contains("Did you mean '--dry-run'?"), "{dry_err}");

    #[cfg(feature = "office-edit")]
    {
        std::fs::write(dir.path().join("tpl.md"), "Hello {{name}}.\n")?;
        assert!(dir.run(&["tpl.md", "-o", "tpl.docx"])?.status.success());
        let fill = dir.run(&[
            "fill",
            "tpl.docx",
            "--set",
            "name=Alice",
            "-o",
            "filled.docx",
        ])?;
        assert!(
            fill.status.success(),
            "{}",
            String::from_utf8_lossy(&fill.stderr)
        );
        let plain = dir.run(&["filled.docx", "-t", "plain"])?;
        assert_eq!(String::from_utf8(plain.stdout)?.trim(), "Hello Alice.");
    }
    Ok(())
}

#[test]
fn public_help_and_redirects_hide_all_reserved_commands_and_stay_compact() -> Result {
    let mut reserved = BTreeSet::new();
    for line in weavon_data::cold::COMMAND_ACTIONS.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        if fields.get(3) == Some(&"reserved") {
            reserved.insert(fields[1]);
        }
    }
    assert_eq!(reserved.len(), 41);

    let first = String::from_utf8(run(&["--help"])?.stdout)?.replace("\r\n", "\n");
    assert!(
        first.lines().count() <= 23,
        "lines: {}",
        first.lines().count()
    );
    assert!(
        first.lines().map(str::len).max().unwrap_or(0) <= 80,
        "width exceeded 80 columns"
    );

    let all = String::from_utf8(run(&["help", "all"])?.stdout)?.replace("\r\n", "\n");
    assert!(
        all.contains("\n\nCommands:\n"),
        "expected blank line before Commands section in help all"
    );
    let commands_section = all
        .split("\n\nCommands:\n")
        .nth(1)
        .and_then(|s| s.split("Native options:").next())
        .ok_or("missing Commands section")?;
    let mut listed = BTreeSet::new();
    for line in commands_section.lines() {
        if let Some(rest) = line.strip_prefix("    ") {
            let mut parts = rest.split("  ").filter(|p| !p.is_empty());
            let path = parts.next().ok_or("path")?.trim();
            let summary = parts.next().ok_or("summary")?.trim();
            assert!(
                !reserved.contains(path),
                "reserved command in help all: {path}"
            );
            assert!(!summary.is_empty(), "empty summary for {path}");
            assert!(
                !matches!(
                    summary,
                    "Inspect and edit PDF files" | "Edit DOCX, XLSX and PPTX files"
                ),
                "generic repeated summary for {path}: {summary}"
            );
            listed.insert(path.to_owned());
        }
    }
    assert!(!listed.is_empty());

    let json: serde_json::Value = serde_json::from_slice(&run(&["--help", "--json"])?.stdout)?;
    for entry in json["tree"].as_array().ok_or("tree")? {
        let path = entry["path"].as_str().ok_or("path")?;
        assert!(
            !reserved.contains(path),
            "reserved command in --help --json: {path}"
        );
        assert!(
            listed.contains(path),
            "tree command missing from help all: {path}"
        );
    }

    for group in [
        "reading",
        "changing",
        "checking",
        "building",
        "connecting",
        "installing",
    ] {
        let text = String::from_utf8(run(&["help", group])?.stdout)?;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("    ") {
                let path = rest.split("  ").next().unwrap_or_default().trim();
                assert!(
                    !reserved.contains(path),
                    "reserved command in help {group}: {path}"
                );
            }
        }
    }

    for word in ["unplot", "again"] {
        let out = run(&[word])?;
        assert_eq!(out.status.code(), Some(6), "{word}");
        let err = String::from_utf8(out.stderr)?;
        for stub in &reserved {
            assert!(
                !err.contains(&format!("weavon {stub}")),
                "redirect for {word} advertised reserved stub {stub}: {err}"
            );
        }
    }
    Ok(())
}

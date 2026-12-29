//! Checks error records on standard error, in batch results and in MCP.

use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const CLI: &str = env!("CARGO_BIN_EXE_weavon");

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("weavon-error-{name}-{}", std::process::id()));
        fs::create_dir(&path)?;
        fs::create_dir(path.join(".git"))?;
        Ok(Self(path))
    }

    fn run(&self, args: &[&str]) -> Result<Output> {
        Ok(Command::new(CLI)
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .args(args)
            .output()?)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn validate(record: &Value, code: &str) -> Result {
    assert_eq!(record["schema_version"], 1, "{record}");
    assert_eq!(record["code"], code, "{record}");
    assert!(
        !record["message"]
            .as_str()
            .ok_or("missing message")?
            .is_empty()
    );
    assert!(
        record
            .get("address")
            .is_some_and(|v| v.is_string() || v.is_null())
    );
    assert!(
        record
            .get("fix")
            .is_some_and(|v| v.is_null() || v.as_str().is_some_and(|s| !s.is_empty()))
    );
    Ok(())
}

#[test]
fn error_codes_on_stderr() -> Result {
    let work = Work::new("stderr")?;
    fs::write(work.0.join("notes.md"), "# Page\n\nOne.\n")?;
    fs::write(work.0.join("broken.json"), "broken")?;
    let encrypted = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../weavon-pdf/tests/fixtures/encrypted/rc4-128.pdf"
    );
    for (args, code, fix) in [
        (
            &["inspect", "missing.md"][..],
            "E_INPUT",
            "Give the path of an existing file.",
        ),
        (
            &["inspect", "note.md"],
            "E_INPUT",
            "Give the path of an existing file.",
        ),
        (&["-o", "."], "E_OUTPUT", "--output FILE"),
        (
            &["-t", "htlm"],
            "E_UNKNOWN_WRITER",
            "weavon --list-output-formats",
        ),
        (&["--unknown"], "E_USAGE", "weavon --help"),
        (&["-f", "json", "broken.json"], "E_PARSE", "--from FORMAT"),
        (&["-f", "+x"], "E_FORMAT", "weavon help convert"),
        (
            &["extract", "notes.md", "--ocr", "no-such-ocr-program"],
            "E_TOOL_MISSING",
            "--ocr PROGRAM",
        ),
        (
            &[encrypted, "--password", "not-a-password"],
            "E_PASSWORD",
            "--password-env NAME",
        ),
    ] {
        for flag in ["--json", "--error-format=json"] {
            let out = work.run(&[args, &[flag]].concat())?;
            assert!(!out.status.success(), "{args:?} {out:?}");
            assert!(out.stdout.is_empty(), "{out:?}");
            let record: Value = serde_json::from_slice(&out.stderr)?;
            validate(&record, code)?;
            assert_eq!(record["fix"], fix);
            assert!(!record.to_string().contains("not-a-password"));
        }
    }
    for command in ["inspect", "extract"] {
        let locked = work.run(&[command, encrypted, "--json"])?;
        let record: Value = serde_json::from_slice(&locked.stderr)?;
        validate(&record, "E_PASSWORD")?;
        let unlocked = Command::new(CLI)
            .current_dir(&work.0)
            .env("WEAVON_PDF_TEST_PASSWORD", "user128")
            .args([
                command,
                encrypted,
                "--password-env",
                "WEAVON_PDF_TEST_PASSWORD",
                "--json",
            ])
            .output()?;
        assert!(unlocked.status.success(), "{unlocked:?}");
        let _: Value = serde_json::from_slice(&unlocked.stdout)?;
    }
    let inspected: Value =
        serde_json::from_slice(&work.run(&["inspect", "notes.md", "--json"])?.stdout)?;
    assert_eq!(
        inspected["addresses"],
        json!(["notes.md#b1", "notes.md#b2"])
    );
    for flag in ["--json", "--error-format=json"] {
        let bad = work.run(&["inspect", "notes.md#b9", flag])?;
        assert!(!bad.status.success());
        let record: Value = serde_json::from_slice(&bad.stderr)?;
        validate(&record, "E_ADDRESS")?;
        assert_eq!(record["address"], "notes.md#b9");
        assert_eq!(record["fix"], Value::Null);
    }
    let good = work.run(&["inspect", "notes.md#b2", "--json"])?;
    assert!(good.status.success(), "{good:?}");
    fs::write(work.0.join("docs.7z"), b"7z\xbc\xaf\x27\x1c")?;
    let archive = Command::new(CLI)
        .current_dir(&work.0)
        .env("PATH", "")
        .args(["extract", "docs.7z", "--json"])
        .output()?;
    let record: Value = serde_json::from_slice(&archive.stderr)?;
    validate(&record, "E_TOOL_MISSING")?;
    assert!(record["message"].as_str().ok_or("message")?.contains("7z"));
    Ok(())
}

#[test]
fn folder_errors_match_stderr_and_keep_the_next_file() -> Result {
    let work = Work::new("folder")?;
    let dir = work.0.join("docs");
    fs::create_dir(&dir)?;
    fs::write(dir.join("a.md"), "not json")?;
    fs::write(
        dir.join("b.md"),
        r#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[]}"#,
    )?;
    fs::write(dir.join("c.md"), "also bad")?;
    let out = work.run(&[
        "build",
        "docs",
        "-f",
        "json",
        "--output-dir",
        "out",
        "-j1",
        "--keep-going",
        "--json",
    ])?;
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(work.0.join("out/b.html").is_file());
    let summary: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(summary["succeeded"], 1);
    assert_eq!(summary["failed"], 2);
    validate(&summary["error"], "E_PARTIAL")?;
    let stream: Vec<Value> = serde_json::Deserializer::from_slice(&out.stderr)
        .into_iter()
        .collect::<serde_json::Result<_>>()?;
    assert_eq!(stream.len(), 2);
    assert_eq!(summary["errors"].as_array(), Some(&stream));
    for (record, file) in stream.iter().zip(["a.md", "c.md"]) {
        validate(record, "E_PARSE")?;
        assert!(record["address"].as_str().ok_or("address")?.ends_with(file));
    }
    Ok(())
}

#[cfg(feature = "server")]
#[test]
fn mcp_returns_the_same_record_fields() -> Result {
    use std::io::Write;
    use std::process::Stdio;
    let work = Work::new("mcp")?;
    fs::write(work.0.join("notes.md"), "a\n\nb\n")?;
    let mut mcp = Command::new(CLI)
        .arg("mcp")
        .current_dir(&work.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = mcp.stdin.take().ok_or("stdin")?;
    for request in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read","arguments":{"address":"notes.md#b9"}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"convert","arguments":{"input":"abc","to":"htlm"}}}),
    ] {
        writeln!(stdin, "{request}")?;
    }
    drop(stdin);
    let out = mcp.wait_with_output()?;
    assert!(out.status.success());
    let replies: Vec<Value> = serde_json::Deserializer::from_slice(&out.stdout)
        .into_iter()
        .collect::<serde_json::Result<_>>()?;
    assert_eq!(replies.len(), 3, "{replies:?}");
    for (reply, args, code) in [
        (
            &replies[1],
            ["inspect", "notes.md#b9", "--json"],
            "E_ADDRESS",
        ),
        (&replies[2], ["-t", "htlm", "--json"], "E_UNKNOWN_WRITER"),
    ] {
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        let record = &reply["result"]["structuredContent"]["diagnostics"][0];
        validate(record, code)?;
        let cli: Value = serde_json::from_slice(&work.run(&args)?.stderr)?;
        for key in ["code", "schema_version", "address", "fix"] {
            assert_eq!(record[key], cli[key], "{record}");
        }
    }
    Ok(())
}

#[test]
fn merge_errors_retain_the_row_address_and_continue() -> Result {
    let work = Work::new("merge")?;
    fs::write(work.0.join("template.md"), "Dear {{name}}")?;
    fs::write(work.0.join("rows.csv"), "name\nfirst\nfirst\nsecond\n")?;
    for flag in ["--json", "--error-format=json"] {
        let out = work.run(&[
            "merge",
            "template.md",
            "--data",
            "rows.csv",
            "--output-dir",
            "letters",
            "--filename",
            "{{name}}.html",
            "--dry-run",
            "--keep-going",
            flag,
        ])?;
        assert_eq!(out.status.code(), Some(1));
        let error: Value = serde_json::from_slice(&out.stderr)?;
        validate(&error, "E_USAGE")?;
        assert!(
            error["address"]
                .as_str()
                .is_some_and(|path| path.ends_with("row-2"))
        );
        if flag == "--json" {
            let summary: Value = serde_json::from_slice(&out.stdout)?;
            assert_eq!(summary["rendered"], 2);
            assert_eq!(summary["failed"], 1);
            validate(&summary["error"], "E_PARTIAL")?;
            for key in ["schema_version", "code", "message", "address", "fix"] {
                assert_eq!(summary["errors"][0][key], error[key]);
            }
        }
    }
    Ok(())
}

#[test]
fn checks_report_the_failure_without_replacing_the_findings() -> Result {
    let work = Work::new("check")?;
    fs::write(work.0.join("a.md"), "# A\n\n### B\n")?;
    let out = work.run(&[
        "check",
        "a.md",
        "--checks",
        "lint",
        "--fail-on",
        "any",
        "--json",
    ])?;
    assert_eq!(out.status.code(), Some(1));
    let findings: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(findings["schema"], "weavon.check");
    assert_eq!(findings["schema_version"], "1.0");
    assert_eq!(findings["findings"][0]["code"], "W001");
    validate(&serde_json::from_slice(&out.stderr)?, "E_CHECK")
}

#[test]
fn pandoc_mode_keeps_its_exit_codes_and_rejects_native_flags() -> Result {
    let work = Work::new("pandoc")?;
    for (args, exit) in [
        (&["--json"][..], 6),
        (&["--error-format=json"], 6),
        (&["--help", "--json"], 6),
        (&["-f", "not-a-reader"], 21),
        (&["-t", "not-a-writer"], 22),
        (&["-f", "markdown+not-an-extension"], 23),
        (&["-f", "json"], 64),
    ] {
        let out = work.run(&[&["--compat=pandoc"][..], args].concat())?;
        assert_eq!(out.status.code(), Some(exit), "{args:?} {out:?}");
        assert!(!out.stderr.is_empty());
        assert!(serde_json::from_slice::<Value>(&out.stderr).is_err());
    }
    Ok(())
}

#[test]
fn json_flags_can_be_option_values_or_file_names() -> Result {
    let work = Work::new("literal")?;
    fs::write(work.0.join("a.md"), "Text")?;
    for option in ["-o", "--output"] {
        let out = work.run(&["a.md", option, "--json", "-t", "plain"])?;
        assert!(out.status.success(), "{out:?}");
        assert_eq!(fs::read_to_string(work.0.join("--json"))?.trim(), "Text");
    }
    let out = work.run(&["-f", "markdown", "-t", "plain", "--", "--json"])?;
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8(out.stdout)?.trim(), "Text");
    Ok(())
}

#[test]
fn a_subcommand_option_keeps_a_value_that_looks_like_a_json_flag() -> Result {
    let work = Work::new("values")?;
    fs::write(work.0.join("a.md"), "One `--json` two.\n")?;
    fs::write(work.0.join("b.md"), "One three.\n")?;
    let redact = |args: &[&str]| -> Result<String> {
        let mut line = vec!["redact", "a.md", "--profile", "pii"];
        line.extend(args);
        let out = work.run(&line)?;
        assert!(out.status.success(), "{out:?}");
        Ok(String::from_utf8(out.stdout)?)
    };
    assert_eq!(
        redact(&["--term", "--json", "--replacement", "X"])?,
        "One `X` two.\n"
    );
    assert_eq!(
        redact(&["--term", "two", "--replacement", "--error-format=json"])?,
        "One `--json` \\--error-format=json.\n"
    );
    let out = work.run(&["diff", "--author", "--json", "a.md", "b.md", "-t", "json"])?;
    assert!(String::from_utf8(out.stdout)?.contains("\"--json\""));
    if cfg!(feature = "office-edit") {
        assert!(work.run(&["a.md", "-o", "a.docx"])?.status.success());
        let out = work.run(&[
            "edit",
            "replace-text",
            "a.docx",
            "--find",
            "two",
            "--replace",
            "--json",
            "-o",
            "b.docx",
        ])?;
        assert!(out.status.success(), "{out:?}");
        let out = work.run(&["b.docx", "-t", "plain"])?;
        assert_eq!(String::from_utf8(out.stdout)?.trim(), "One --json --json.");
    }
    Ok(())
}

#[test]
fn a_json_flag_after_an_option_without_a_value_selects_json() -> Result {
    let work = Work::new("switches")?;
    fs::write(work.0.join("bad.md"), [0xFF])?;
    for args in [
        &["fmt", "-w", "--json", "bad.md"][..],
        &["fmt", "--write", "--json", "bad.md"],
        &["fmt", "--error-format", "json", "bad.md"],
        &["--error-format=json", "fmt", "bad.md"],
    ] {
        let out = work.run(args)?;
        assert!(
            serde_json::from_slice::<Value>(&out.stderr).is_ok(),
            "{args:?} {out:?}"
        );
    }
    Ok(())
}

#[test]
fn the_error_format_is_text_or_json() -> Result {
    let work = Work::new("format")?;
    fs::write(work.0.join("a.md"), "Text.\n")?;
    for command in [&[][..], &["lint"], &["inspect"]] {
        for form in [
            &["--error-format=yaml"][..],
            &["--error-format", "yaml"],
            &["--error-format="],
            &["--error-format"],
        ] {
            let args = [command, &["a.md"], form].concat();
            let out = work.run(&args)?;
            assert_eq!(out.status.code(), Some(6), "{args:?}");
            assert!(out.stdout.is_empty(), "{args:?}");
            let message = String::from_utf8(out.stderr)?;
            assert!(message.contains("text or json"), "{args:?} {message}");
        }
    }
    let out = work.run(&["--error-format=text", "a.md", "-t", "plain"])?;
    assert_eq!(String::from_utf8(out.stdout)?.trim(), "Text.");
    let out = work.run(&["--error-format=text", "missing.md"])?;
    assert!(out.stderr.starts_with(b"error: cannot read missing.md"));
    let out = work.run(&["--compat=pandoc", "--error-format=json", "a.md"])?;
    assert!(String::from_utf8(out.stderr)?.contains("Unknown option --error-format."));
    Ok(())
}

#[test]
fn json_selects_the_json_form_of_a_diff_and_keeps_a_given_format() -> Result {
    let work = Work::new("diff")?;
    fs::write(work.0.join("a.md"), "One two.\n")?;
    fs::write(work.0.join("b.md"), "One three.\n")?;
    let out = work.run(&["diff", "a.md", "b.md", "--json"])?;
    let doc: Value = serde_json::from_slice(&out.stdout)?;
    assert!(doc["blocks"].is_array(), "{doc}");
    let saved = work.run(&["diff", "a.md", "b.md", "--json", "-o", "changes.md"])?;
    assert!(saved.status.success());
    assert!(work.0.join("changes.md").is_file());
    let report: Value = serde_json::from_slice(&saved.stdout)?;
    assert_eq!(report["schema"], "weavon.diff");
    assert_eq!(report["schema_version"], "1.0");
    let out = work.run(&["diff", "a.md", "b.md", "--json", "-t", "criticmarkup"])?;
    assert_eq!(String::from_utf8(out.stdout)?, "One {~~two.~>three.~~}\n");
    Ok(())
}

#[test]
fn a_path_cannot_change_the_kind_of_a_file_error() -> Result {
    let work = Work::new("file")?;
    let input = "missing: permission denied: folder.md";
    let out = work.run(&["inspect", input, "--json"])?;
    let record: Value = serde_json::from_slice(&out.stderr)?;
    validate(&record, "E_INPUT")?;
    assert_eq!(record["address"], input);
    Ok(())
}

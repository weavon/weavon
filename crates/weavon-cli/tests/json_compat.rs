//! Verifies consistent JSON schema versioning, distinct status and error codes,
//! and backward compatibility with older v0.3.x clients that ignore additive
//! fields while relying on existing Pandoc JSON and NDJSON streaming formats.

#![cfg(all(feature = "index", feature = "office-edit", feature = "pdf-edit"))]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct Work(PathBuf);

impl Work {
    fn new(tag: &str) -> Result<Self> {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "weavon-json-compat-{}-{}-{id}",
            std::process::id(),
            tag
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs"))?;
        std::fs::create_dir_all(dir.join(".git"))?;
        std::fs::write(
            dir.join("notes.md"),
            "---\ntitle: Report\n---\n\n# 1 Intro\n\nContact ann@example.org about the plan.\n\n# 2 Details\n\nMore words for token truncation checks.\n",
        )?;
        std::fs::write(
            dir.join("docs/a.md"),
            "# Alpha\n\nValid document content.\n",
        )?;
        std::fs::write(
            dir.join("dup.md"),
            "# 1.1 Scope\n\nFirst scope.\n\n# 1.1 Scope\n\nSecond scope.\n",
        )?;
        std::fs::write(dir.join("letter.md"), "Hello {{name}}\n")?;
        std::fs::write(dir.join("rows.csv"), "name\nAnn\n")?;
        std::fs::write(dir.join("broken.json"), "{broken")?;
        let fixtures = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../weavon-c/tests/parity/addresses"
        );
        std::fs::copy(
            PathBuf::from(fixtures).join("report.pdf"),
            dir.join("report.pdf"),
        )?;
        Ok(Self(dir))
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_weavon"));
        cmd.current_dir(&self.0)
            .env("PATH", "")
            .env("HOME", &self.0)
            .env("XDG_DATA_HOME", &self.0)
            .env_remove("WEAVON_COMPAT");
        cmd
    }

    fn run(&self, args: &[&str]) -> Result<Output> {
        Ok(self.command().args(args).output()?)
    }

    fn stdout_json(&self, args: &[&str]) -> Result<(Output, Value)> {
        let out = self.run(args)?;
        let value = serde_json::from_slice(&out.stdout).map_err(|e| {
            format!(
                "{args:?}: invalid stdout JSON ({e}): stdout={} stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        })?;
        Ok((out, value))
    }

    fn stderr_json(&self, args: &[&str]) -> Result<(Output, Value)> {
        let out = self.run(args)?;
        let value = serde_json::from_slice(&out.stderr).map_err(|e| {
            format!(
                "{args:?}: invalid stderr JSON ({e}): stdout={} stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        })?;
        Ok((out, value))
    }

    fn make_docx(&self, name: &str, markdown: &str) -> Result {
        let md = self.0.join(format!("{name}.md"));
        let docx = self.0.join(name);
        std::fs::write(&md, markdown)?;
        let md_str = md.to_str().ok_or("non-utf8 md path")?;
        let docx_str = docx.to_str().ok_or("non-utf8 docx path")?;
        let out = self.run(&[md_str, "-t", "docx", "-o", docx_str])?;
        assert!(
            out.status.success(),
            "make docx failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(())
    }

    fn make_form_pdf(&self, name: &str) -> Result {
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
        std::fs::write(self.0.join(name), pdf)?;
        Ok(())
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Deserialize)]
struct OlderInspect {
    format: String,
    mode: String,
    counts: BTreeMap<String, u64>,
    extensions: Vec<String>,
    metadata: Vec<String>,
    outline: Vec<Value>,
}

#[derive(Deserialize)]
struct OlderDoctor {
    mode: String,
    version: String,
    lua: bool,
    server: bool,
    pdf_engines: BTreeMap<String, Option<String>>,
}

#[derive(Deserialize)]
struct OlderExtract {
    format: String,
    complete: bool,
    markdown: String,
    headings: Vec<Value>,
    tables: Vec<Value>,
    links: Vec<Value>,
    code_blocks: Vec<Value>,
    diagnostics: Vec<Value>,
}

#[derive(Deserialize)]
struct OlderRead {
    address: String,
    text: String,
    tokens: u64,
    complete: bool,
    omitted: Vec<Value>,
}

#[derive(Deserialize)]
struct OlderAudit {
    version: u64,
    source_format: String,
    target_format: String,
    summary: Value,
    events: Vec<Value>,
}

#[derive(Deserialize)]
struct OlderCheckBoth {
    findings: Vec<Value>,
    audit: OlderAudit,
}

#[derive(Deserialize)]
struct OlderRedact {
    counts: BTreeMap<String, u64>,
    metadata_keys: Vec<String>,
    comments: u64,
}

#[derive(Deserialize)]
struct OlderBuild {
    mode: String,
    succeeded: u64,
    total: u64,
    failed: u64,
    output_dir: String,
}

#[derive(Deserialize)]
struct OlderMerge {
    rendered: u64,
    failed: u64,
    total: u64,
    dry_run: bool,
    files: Vec<Value>,
}

#[derive(Deserialize)]
struct OlderChunkLine {
    index: u64,
    heading_path: Vec<String>,
    markdown: String,
    token_estimate: u64,
    char_count: u64,
    block_start: u64,
    block_end: u64,
    metadata: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct OlderErrorRecord {
    schema_version: u64,
    code: String,
    message: String,
    address: Option<String>,
    fix: Option<String>,
}

#[test]
fn native_json_outputs_include_additive_schema_and_version_while_preserving_streaming_and_pandoc_json()
-> Result {
    let work = Work::new("schemas")?;

    let (_, inspect) = work.stdout_json(&["inspect", "notes.md", "--json"])?;
    assert_eq!(inspect["schema"], "weavon.inspect");
    assert_eq!(inspect["schema_version"], "1.0");

    let (_, doctor) = work.stdout_json(&["doctor", "--json"])?;
    assert_eq!(doctor["schema"], "weavon.doctor");
    assert_eq!(doctor["schema_version"], "1.0");

    let (_, extract) = work.stdout_json(&["extract", "notes.md", "--format", "json"])?;
    assert_eq!(extract["schema"], "weavon.extract");
    assert_eq!(extract["schema_version"], "1.0");
    assert_eq!(extract["complete"], true);
    assert_eq!(extract["status"], "complete");

    let (_, read) = work.stdout_json(&["read", "notes.md", "--json"])?;
    assert_eq!(read["schema"], "weavon.read");
    assert_eq!(read["schema_version"], "1.0");
    assert_eq!(read["complete"], true);
    assert_eq!(read["status"], "complete");

    let (_, check_both) = work.stdout_json(&[
        "check",
        "notes.md",
        "--to",
        "html",
        "--format",
        "json",
        "--checks",
        "lint,audit",
    ])?;
    assert_eq!(check_both["schema"], "weavon.check");
    assert_eq!(check_both["schema_version"], "1.0");

    let (_, check_json) = work.stdout_json(&["check", "notes.md", "--to", "html", "--json"])?;
    assert_eq!(check_json["schema"], "weavon.check");
    assert_eq!(check_json["schema_version"], "1.0");

    let (_, audit) =
        work.stdout_json(&["audit", "notes.md", "--to", "html", "--format", "json"])?;
    assert_eq!(audit["schema"], "weavon.audit");
    assert_eq!(audit["schema_version"], "2.0");
    assert_eq!(audit["version"], 2);

    let (_, redact) = work.stdout_json(&["redact", "notes.md", "--report", "json", "--dry-run"])?;
    assert_eq!(redact["schema"], "weavon.redact");
    assert_eq!(redact["schema_version"], "1.0");

    let (_, build) = work.stdout_json(&["build", "docs", "--output-dir", "site", "--json"])?;
    assert_eq!(build["schema"], "weavon.batch");
    assert_eq!(build["schema_version"], "1.0");
    assert_eq!(build["status"], "complete");

    let (_, merge) = work.stdout_json(&[
        "merge",
        "letter.md",
        "--data",
        "rows.csv",
        "--output-dir",
        "letters",
        "--json",
    ])?;
    assert_eq!(merge["schema"], "weavon.merge");
    assert_eq!(merge["schema_version"], "1.0");
    assert_eq!(merge["status"], "complete");

    let (_, index) = work.stdout_json(&["index", "docs", "--json"])?;
    assert_eq!(index["schema"], "weavon.index");
    assert_eq!(index["schema_version"], "1.0");
    assert_eq!(index["status"], "complete");

    let (_, matrix) =
        work.stdout_json(&["diff", "--matrix", "notes.md", "docs/a.md", "-t", "json"])?;
    assert_eq!(matrix["schema"], "weavon-clause-matrix/1");
    assert_eq!(matrix["schema_version"], "1.0");

    let (_, pdf_info) = work.stdout_json(&["pdf", "info", "report.pdf", "--json"])?;
    assert_eq!(pdf_info["schema"], "weavon.pdf.info");
    assert_eq!(pdf_info["schema_version"], 1);

    let (_, pdf_forms) = work.stdout_json(&["pdf", "forms", "report.pdf", "--format", "json"])?;
    assert_eq!(pdf_forms["schema"], "weavon.pdf.forms");
    assert_eq!(pdf_forms["schema_version"], "1.0");

    let (_, pandoc_ast) = work.stdout_json(&["notes.md", "-t", "json"])?;
    assert!(pandoc_ast.get("pandoc-api-version").is_some());
    assert!(pandoc_ast.get("schema").is_none());
    assert!(pandoc_ast.get("schema_version").is_none());

    let (_, diff_ast) = work.stdout_json(&["diff", "notes.md", "docs/a.md", "-t", "json"])?;
    assert!(diff_ast.get("pandoc-api-version").is_some());
    assert!(diff_ast.get("schema").is_none());
    assert!(diff_ast.get("schema_version").is_none());

    let chunk_out = work.run(&["chunk", "notes.md"])?;
    assert!(chunk_out.status.success());
    let chunk_text = String::from_utf8(chunk_out.stdout)?;
    assert!(!chunk_text.trim().is_empty());
    for line in chunk_text.lines() {
        let parsed: Value = serde_json::from_str(line)?;
        assert!(parsed.get("schema_version").is_none());
        let chunk: OlderChunkLine = serde_json::from_value(parsed)?;
        assert!(!chunk.markdown.is_empty());
        assert!(chunk.token_estimate > 0);
        assert!(chunk.char_count > 0);
        assert!(chunk.block_end >= chunk.block_start);
        let _ = (chunk.index, chunk.heading_path, chunk.metadata);
    }

    let stream_out = work.run(&["extract", "report.pdf", "--stream"])?;
    assert!(stream_out.status.success());
    let stream_text = String::from_utf8(stream_out.stdout)?;
    let first_line = stream_text.lines().next().ok_or("empty stream output")?;
    let first_stream: Value = serde_json::from_str(first_line)?;
    assert_eq!(first_stream["schema_version"], 1);
    Ok(())
}

#[test]
fn missing_unclear_stale_and_incomplete_results_use_distinct_machine_codes() -> Result {
    let work = Work::new("codes")?;
    work.make_docx("body.docx", "Hello world.\n\nRepeat dup and dup here.\n")?;

    let (out, missing_edit) = work.stderr_json(&[
        "edit",
        "replace-text",
        "body.docx",
        "--find",
        "nonexistent-phrase",
        "--replace",
        "x",
        "-o",
        "out.docx",
        "--error-format=json",
    ])?;
    assert!(!out.status.success());
    assert_eq!(missing_edit["schema"], "weavon.error");
    assert_eq!(missing_edit["schema_version"], 1);
    assert_eq!(missing_edit["code"], "E_NO_MATCH");
    assert!(missing_edit["fix"].is_string());

    let (out, missing_file) =
        work.stderr_json(&["inspect", "missing.md", "--error-format=json"])?;
    assert!(!out.status.success());
    assert_eq!(missing_file["schema"], "weavon.error");
    assert_eq!(missing_file["code"], "E_INPUT");

    let (out, missing_addr) =
        work.stderr_json(&["inspect", "notes.md#b99", "--error-format=json"])?;
    assert!(!out.status.success());
    assert_eq!(missing_addr["schema"], "weavon.error");
    assert_eq!(missing_addr["code"], "E_ADDRESS");

    let (out, ambiguous_read) =
        work.stderr_json(&["read", "dup.md#h1.1", "--error-format=json"])?;
    assert!(!out.status.success());
    assert_eq!(ambiguous_read["schema"], "weavon.error");
    assert_eq!(ambiguous_read["code"], "E_AMBIGUOUS");
    assert_eq!(ambiguous_read["address"], "dup.md#h1.1");
    assert!(ambiguous_read["fix"].is_string());

    let (out, ambiguous_inspect) =
        work.stderr_json(&["inspect", "dup.md#h1.1", "--error-format=json"])?;
    assert!(!out.status.success());
    assert_eq!(ambiguous_inspect["schema"], "weavon.error");
    assert_eq!(ambiguous_inspect["code"], "E_AMBIGUOUS");
    assert_eq!(ambiguous_inspect["address"], "dup.md#h1.1");

    let (out, ambiguous_edit) = work.stderr_json(&[
        "edit",
        "replace-text",
        "body.docx",
        "--at",
        "b2",
        "--find",
        "dup",
        "--replace",
        "x",
        "-o",
        "out-ambig.docx",
        "--error-format=json",
    ])?;
    assert!(!out.status.success());
    assert_eq!(ambiguous_edit["schema"], "weavon.error");
    assert_eq!(ambiguous_edit["code"], "E_AMBIGUOUS");

    let (out, stale_edit) = work.stderr_json(&[
        "edit",
        "replace-text",
        "body.docx",
        "--find",
        "Hello",
        "--replace",
        "Hi",
        "--expect-sha256",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "-o",
        "out-stale.docx",
        "--error-format=json",
    ])?;
    assert!(!out.status.success());
    assert_eq!(stale_edit["schema"], "weavon.error");
    assert_eq!(stale_edit["code"], "E_ADDRESS_STALE");
    assert_eq!(stale_edit["address"], "body.docx");

    let (out, truncated_read) =
        work.stdout_json(&["read", "notes.md", "--json", "--max-tokens", "5"])?;
    assert!(out.status.success());
    assert_eq!(truncated_read["complete"], false);
    assert_eq!(truncated_read["status"], "incomplete");

    let (_, partial_build) = work.stdout_json(&[
        "build",
        "docs/a.md",
        "broken.json",
        "--keep-going",
        "--output-dir",
        "partial-out",
        "--json",
    ])?;
    assert_eq!(partial_build["schema"], "weavon.batch");
    assert_eq!(partial_build["schema_version"], "1.0");
    assert_eq!(partial_build["status"], "incomplete");
    assert_eq!(partial_build["error"]["code"], "E_PARTIAL");
    Ok(())
}

#[test]
fn older_client_parsers_read_all_json_responses_without_breaking() -> Result {
    let work = Work::new("older-client")?;

    let (_, raw) = work.stdout_json(&["inspect", "notes.md", "--json"])?;
    let inspect: OlderInspect = serde_json::from_value(raw)?;
    assert_eq!(inspect.format, "markdown");
    assert_eq!(inspect.mode, "native");
    assert!(!inspect.extensions.is_empty());
    assert_eq!(inspect.metadata, vec!["title"]);
    assert!(!inspect.outline.is_empty());
    assert!(inspect.counts["blocks"] > 0);

    let (_, raw) = work.stdout_json(&["doctor", "--json"])?;
    let doctor: OlderDoctor = serde_json::from_value(raw)?;
    assert_eq!(doctor.mode, "native");
    assert!(!doctor.version.is_empty());
    assert!(doctor.pdf_engines.contains_key("embedded"));
    let _ = (doctor.lua, doctor.server);

    let (_, raw) = work.stdout_json(&["extract", "notes.md", "--format", "json"])?;
    let extract: OlderExtract = serde_json::from_value(raw)?;
    assert_eq!(extract.format, "markdown");
    assert!(extract.complete);
    assert!(extract.markdown.contains("Intro"));
    assert!(!extract.headings.is_empty());
    let _ = (
        extract.tables,
        extract.links,
        extract.code_blocks,
        extract.diagnostics,
    );

    let (_, raw) = work.stdout_json(&["read", "notes.md", "--json", "--max-tokens", "20"])?;
    let read: OlderRead = serde_json::from_value(raw)?;
    assert_eq!(read.address, "notes.md");
    assert!(!read.text.is_empty());
    assert!(read.tokens > 0);
    let _ = (read.complete, read.omitted);

    let (_, raw) = work.stdout_json(&["audit", "notes.md", "--to", "html", "--format", "json"])?;
    let audit: OlderAudit = serde_json::from_value(raw)?;
    assert_eq!(audit.version, 2);
    assert_eq!(audit.source_format, "markdown");
    assert_eq!(audit.target_format, "html");
    let _ = (audit.summary, audit.events);

    let (_, raw) = work.stdout_json(&[
        "check",
        "notes.md",
        "--to",
        "html",
        "--format",
        "json",
        "--checks",
        "lint,audit",
    ])?;
    let check: OlderCheckBoth = serde_json::from_value(raw)?;
    assert_eq!(check.audit.version, 2);
    let _ = check.findings;

    let (_, lint) = work.stdout_json(&["lint", "notes.md", "--diagnostics", "json"])?;
    assert!(
        lint.is_array(),
        "lint JSON must remain an array for older clients"
    );

    let (_, raw) = work.stdout_json(&["redact", "notes.md", "--report", "json", "--dry-run"])?;
    let redact: OlderRedact = serde_json::from_value(raw)?;
    assert_eq!(redact.counts.get("email"), Some(&1));
    let _ = (redact.metadata_keys, redact.comments);

    let (_, raw) = work.stdout_json(&["build", "docs", "--output-dir", "older-site", "--json"])?;
    let build: OlderBuild = serde_json::from_value(raw)?;
    assert_eq!(build.failed, 0);
    assert!(build.succeeded > 0);
    assert_eq!(build.total, build.succeeded);
    let _ = (build.mode, build.output_dir);

    let (_, raw) = work.stdout_json(&[
        "merge",
        "letter.md",
        "--data",
        "rows.csv",
        "--output-dir",
        "older-letters",
        "--json",
    ])?;
    let merge: OlderMerge = serde_json::from_value(raw)?;
    assert_eq!(merge.rendered, 1);
    assert_eq!(merge.failed, 0);
    assert_eq!(merge.total, 1);
    assert!(!merge.dry_run);
    assert_eq!(merge.files.len(), 1);

    let (_, raw) = work.stderr_json(&["inspect", "missing.md", "--error-format=json"])?;
    let error: OlderErrorRecord = serde_json::from_value(raw)?;
    assert_eq!(error.schema_version, 1);
    assert_eq!(error.code, "E_INPUT");
    assert!(!error.message.is_empty());
    assert_eq!(error.address.as_deref(), Some("missing.md"));
    assert!(error.fix.is_some());
    Ok(())
}

#[test]
fn native_features_guide_names_match_live_json_schemas() -> Result {
    let guide = include_str!("../../../docs/NATIVE_FEATURES.md");
    let work = Work::new("guide-sync")?;
    work.make_form_pdf("form.pdf")?;
    work.make_docx("letter.docx", "Hello {{name}}\n")?;
    std::fs::write(work.0.join("answers.json"), r#"{"name":"Ann"}"#)?;
    let cases: &[(&[&str], &str)] = &[
        (&["inspect", "notes.md", "--json"], "weavon.inspect"),
        (&["doctor", "--json"], "weavon.doctor"),
        (
            &["extract", "notes.md", "--format", "json"],
            "weavon.extract",
        ),
        (&["read", "notes.md", "--json"], "weavon.read"),
        (
            &[
                "check",
                "notes.md",
                "--to",
                "html",
                "--format",
                "json",
                "--checks",
                "lint,audit",
            ],
            "weavon.check",
        ),
        (
            &["audit", "notes.md", "--to", "html", "--format", "json"],
            "weavon.audit",
        ),
        (
            &["redact", "notes.md", "--report", "json", "--dry-run"],
            "weavon.redact",
        ),
        (
            &["build", "docs", "--output-dir", "guide-site", "--json"],
            "weavon.batch",
        ),
        (
            &[
                "merge",
                "letter.md",
                "--data",
                "rows.csv",
                "--output-dir",
                "guide-letters",
                "--json",
            ],
            "weavon.merge",
        ),
        (&["index", "docs", "--json"], "weavon.index"),
        (&["grep", "Valid", "docs", "--json"], "weavon.grep"),
        (&["pdf", "info", "report.pdf", "--json"], "weavon.pdf.info"),
        (
            &["pdf", "forms", "report.pdf", "--format", "json"],
            "weavon.pdf.forms",
        ),
        (
            &[
                "fill",
                "form.pdf",
                "answers.json",
                "-o",
                "guide-filled.pdf",
                "--json",
            ],
            "weavon.fill",
        ),
        (
            &[
                "fill",
                "letter.docx",
                "answers.json",
                "-o",
                "guide-filled.docx",
                "--json",
            ],
            "weavon.edit",
        ),
    ];
    for (args, expected) in cases {
        let (_, json) = work.stdout_json(args)?;
        assert_eq!(json["schema"], *expected, "{args:?}");
        assert!(
            guide.contains(&format!("`{expected}`")),
            "docs/NATIVE_FEATURES.md must mention live schema `{expected}`"
        );
    }
    let (_, err_json) = work.stderr_json(&["inspect", "missing.md", "--error-format=json"])?;
    assert_eq!(err_json["schema"], "weavon.error");
    assert!(guide.contains("`weavon.error`"));
    Ok(())
}

#[test]
fn multi_operation_edit_apply_preserves_structured_error_codes() -> Result {
    let work = Work::new("batch-edit-codes")?;
    work.make_docx("body.docx", "Hello world.\n\nRepeat dup and dup here.\n")?;
    for (word, expected_code, expected_exit) in
        [("absent", "E_NO_MATCH", 4), ("dup", "E_AMBIGUOUS", 6)]
    {
        let ops = format!(
            r#"[{{"op":"replace-text","at":"b1","find":"Hello","replace":"Hi"}},{{"op":"replace-text","at":"b2","find":"{word}","replace":"x"}}]"#
        );
        std::fs::write(work.0.join("ops.json"), ops)?;
        let out_path = work.0.join("op.docx");
        let _ = std::fs::remove_file(&out_path);
        let (out, err) = work.stderr_json(&[
            "edit",
            "apply",
            "body.docx",
            "--ops",
            "ops.json",
            "-o",
            "op.docx",
            "--json",
        ])?;
        assert_eq!(out.status.code(), Some(expected_exit), "{word}: {err}");
        assert_eq!(err["schema"], "weavon.error");
        assert_eq!(err["schema_version"], 1);
        assert_eq!(err["code"], expected_code, "{word}: {err}");
        assert!(
            err["message"]
                .as_str()
                .is_some_and(|m| m.starts_with("Operation 2: ")),
            "{word}: {err}"
        );
        assert_eq!(err["address"].as_str(), Some("body.docx"), "{word}: {err}");
        assert!(
            err["fix"].as_str().is_some_and(|s| !s.is_empty()),
            "{word}: {err}"
        );
        assert!(
            !out_path.exists(),
            "{word}: output file must not be created"
        );
    }
    Ok(())
}

fn zip_with_document_xml(document_xml: &[u8]) -> Result<Vec<u8>> {
    let mut zip = weavon_archive::zip::ArchiveWriter::new();
    zip.write_stored(
        "_rels/.rels",
        br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
    )?;
    zip.write_stored("word/document.xml", document_xml)?;
    Ok(zip.finish()?)
}

#[test]
fn multi_operation_edit_apply_numbers_malformed_docx_errors_in_json_and_plain_text() -> Result {
    let work = Work::new("batch-edit-malformed-docx")?;
    let deep_xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{}{}</w:body></w:document>"#,
        "<a>".repeat(200),
        "</a>".repeat(200)
    );
    let fixtures: &[(&str, Vec<u8>, &str, i32)] = &[
        ("invalid.docx", b"invalid docx".to_vec(), "E_SOME", 63),
        (
            "badxml.docx",
            zip_with_document_xml(b"<w:document><unclosed")?,
            "E_SOME",
            63,
        ),
        (
            "deepxml.docx",
            zip_with_document_xml(deep_xml.as_bytes())?,
            "E_LIMIT",
            64,
        ),
        (
            "badutf8.docx",
            zip_with_document_xml(b"<w:document>\xff</w:document>")?,
            "E_FATAL",
            1,
        ),
    ];

    let op_block = r#"{"op":"replace-text","at":"b1","find":"Hello","replace":"Hi"}"#;
    let op_body = r#"{"op":"replace-text","find":"Absent","replace":"New"}"#;
    std::fs::write(
        work.0.join("order2.json"),
        format!("[{op_block},{op_body}]"),
    )?;
    std::fs::write(
        work.0.join("order1.json"),
        format!("[{op_body},{op_block}]"),
    )?;
    std::fs::write(work.0.join("single.json"), format!("[{op_body}]"))?;

    for (name, bytes, expected_code, expected_exit) in fixtures {
        std::fs::write(work.0.join(name), bytes)?;
        let out_path = work.0.join("new.docx");

        let _ = std::fs::remove_file(&out_path);
        let (single_json_out, single_json) = work.stderr_json(&[
            "edit",
            "apply",
            name,
            "--ops",
            "single.json",
            "-o",
            "new.docx",
            "--json",
        ])?;
        assert_eq!(
            single_json_out.status.code(),
            Some(*expected_exit),
            "{name}"
        );
        assert!(single_json_out.stdout.is_empty(), "{name}");
        assert!(!out_path.exists(), "{name}");
        assert_eq!(single_json["schema"], "weavon.error", "{name}");
        assert_eq!(single_json["schema_version"], 1, "{name}");
        assert_eq!(single_json["code"], *expected_code, "{name}");
        assert!(single_json["address"].is_null(), "{name}");
        let base_message = single_json["message"]
            .as_str()
            .ok_or("missing error message")?
            .to_owned();
        assert!(
            !base_message.starts_with("Operation 1: "),
            "{name} single JSON: {base_message}"
        );

        let single_plain = work.run(&[
            "edit",
            "apply",
            name,
            "--ops",
            "single.json",
            "-o",
            "new.docx",
        ])?;
        assert_eq!(single_plain.status.code(), Some(*expected_exit), "{name}");
        assert!(single_plain.stdout.is_empty(), "{name}");
        let single_plain_err = String::from_utf8(single_plain.stderr)?;
        assert_eq!(single_plain_err.trim(), base_message, "{name} single plain");

        for (ops_file, expected_prefix) in [
            ("order2.json", "Operation 2: "),
            ("order1.json", "Operation 1: "),
        ] {
            let _ = std::fs::remove_file(&out_path);
            let (json_out, json_err) = work.stderr_json(&[
                "edit", "apply", name, "--ops", ops_file, "-o", "new.docx", "--json",
            ])?;
            assert_eq!(
                json_out.status.code(),
                Some(*expected_exit),
                "{name} {ops_file}: {json_err}"
            );
            assert!(json_out.stdout.is_empty(), "{name} {ops_file}");
            assert!(!out_path.exists(), "{name} {ops_file}");
            assert_eq!(json_err["schema"], "weavon.error", "{name} {ops_file}");
            assert_eq!(json_err["schema_version"], 1, "{name} {ops_file}");
            assert_eq!(json_err["code"], *expected_code, "{name} {ops_file}");
            assert!(json_err["address"].is_null(), "{name} {ops_file}");
            assert_eq!(
                json_err["message"].as_str(),
                Some(format!("{expected_prefix}{base_message}").as_str()),
                "{name} {ops_file}: {json_err}"
            );

            let plain_out =
                work.run(&["edit", "apply", name, "--ops", ops_file, "-o", "new.docx"])?;
            assert_eq!(
                plain_out.status.code(),
                Some(*expected_exit),
                "{name} {ops_file} plain"
            );
            assert!(plain_out.stdout.is_empty(), "{name} {ops_file} plain");
            assert!(!out_path.exists(), "{name} {ops_file} plain");
            let plain_err = String::from_utf8(plain_out.stderr)?;
            assert_eq!(
                plain_err.trim(),
                format!("{expected_prefix}{base_message}"),
                "{name} {ops_file} plain"
            );
        }
    }
    Ok(())
}

#[test]
fn filename_substrings_do_not_misclassify_missing_addresses_as_ambiguous() -> Result {
    let work = Work::new("filename-address-code")?;
    let tricky_files = [
        "two headings or clauses with the number 9.md",
        "names more than one block.md",
    ];
    for name in tricky_files {
        std::fs::copy(work.0.join("notes.md"), work.0.join(name))?;
        let target = format!("{name}#h8");
        for cmd in ["read", "inspect"] {
            let (out, err) = work.stderr_json(&[cmd, &target, "--error-format=json"])?;
            assert_eq!(out.status.code(), Some(6), "{cmd} {target}: {err}");
            assert_eq!(err["code"], "E_ADDRESS", "{cmd} {target}: {err}");
        }
    }
    for cmd in ["read", "inspect"] {
        let (out, err) = work.stderr_json(&[cmd, "dup.md#h1.1", "--error-format=json"])?;
        assert_eq!(out.status.code(), Some(6), "{cmd} dup: {err}");
        assert_eq!(err["code"], "E_AMBIGUOUS", "{cmd} dup: {err}");
    }
    Ok(())
}

#[test]
fn json_responses_cover_config_verify_redaction_compliance_help_and_selftest() -> Result {
    let work = Work::new("json-coverage")?;
    let (out, cfg) = work.stdout_json(&["inspect", "config", "notes.md", "--json"])?;
    assert!(out.status.success());
    assert_eq!(cfg["schema"], "weavon.inspect.config");
    assert_eq!(cfg["schema_version"], "1.0");
    assert_eq!(cfg["settings"]["compat"], "native");
    assert_eq!(
        cfg["settings"]["input-files"],
        serde_json::json!(["notes.md"])
    );
    assert!(cfg["origins"].is_object());

    let (out, clean) = work.stdout_json(&[
        "verify",
        "redaction",
        "report.pdf",
        "--term",
        "absent",
        "--json",
    ])?;
    assert!(out.status.success(), "{clean}");
    assert_eq!(clean["schema"], "weavon.verify.redaction");
    assert_eq!(clean["schema_version"], "1.0");
    assert_eq!(clean["passed"], true);
    assert_eq!(clean["leaks"], serde_json::json!([]));

    let make_pdf = work.run(&["notes.md", "-o", "secret.pdf"])?;
    assert!(make_pdf.status.success());
    let (out, leaked) = work.stdout_json(&[
        "verify",
        "redaction",
        "secret.pdf",
        "--term",
        "ann@example.org",
        "--json",
    ])?;
    assert_eq!(out.status.code(), Some(1), "{leaked}");
    assert_eq!(leaked["schema"], "weavon.verify.redaction");
    assert_eq!(leaked["schema_version"], "1.0");
    assert_eq!(leaked["passed"], false);
    assert!(
        leaked["leaks"].as_array().is_some_and(|a| !a.is_empty()),
        "{leaked}"
    );

    for (args, expected_schema) in [
        (
            &["check", "access", "report.pdf", "--json"][..],
            "weavon.check.access",
        ),
        (
            &["check", "archive", "report.pdf", "--json"][..],
            "weavon.check.archive",
        ),
    ] {
        let (_, compliance) = work.stdout_json(args)?;
        assert_eq!(
            compliance["schema"], expected_schema,
            "{args:?}: {compliance}"
        );
        assert_eq!(
            compliance["schema_version"], "1.0",
            "{args:?}: {compliance}"
        );
        assert!(compliance["standard"].is_string());
        assert!(compliance["passed"].is_boolean());
        assert!(compliance["checks"].is_array());
    }

    let (out, licenses) = work.stdout_json(&["help", "licenses", "--json"])?;
    assert!(out.status.success());
    assert_eq!(licenses["schema"], "weavon.help.licenses");
    assert_eq!(licenses["schema_version"], "1.0");
    assert_eq!(licenses["name"], "weavon");
    assert!(licenses["crates"].is_array());

    for args in [
        &["--help", "--json"][..],
        &["help", "all", "--json"],
        &["help", "agent", "--json"],
        &["help", "codes", "--json"],
        &["help", "exits", "--json"],
        &["help", "old", "--json"],
    ] {
        let (out, help) = work.stdout_json(args)?;
        assert!(out.status.success(), "{args:?}");
        assert_eq!(help["schema"], "weavon.help", "{args:?}: {help}");
        assert_eq!(help["schema_version"], 1, "{args:?}: {help}");
    }

    for args in [
        &["selftest", "--json"][..],
        &["doctor", "selftest", "--json"],
    ] {
        let (out, selftest) = work.stdout_json(args)?;
        assert!(out.status.success(), "{args:?}");
        assert_eq!(
            selftest["schema"], "weavon.doctor.selftest",
            "{args:?}: {selftest}"
        );
        assert_eq!(selftest["schema_version"], 1, "{args:?}: {selftest}");
    }
    Ok(())
}

#[test]
fn help_json_advertised_schemas_match_live_command_output() -> Result {
    let work = Work::new("help-schema-parity")?;
    work.make_docx("body.docx", "Hello world.\n")?;
    work.make_docx("letter.docx", "Hello {{name}}\n")?;
    work.make_form_pdf("form.pdf")?;
    std::fs::write(work.0.join("answers.json"), r#"{"name":"Ann"}"#)?;
    std::fs::write(
        work.0.join("fields.json"),
        r#"{"type":"object","properties":{"amount":{"type":"string"}},"required":["amount"]}"#,
    )?;
    let (_, help) = work.stdout_json(&["--help", "--json"])?;
    let mut advertised = BTreeMap::new();
    for item in help["tree"].as_array().ok_or("tree array")? {
        let path = item["path"].as_str().ok_or("path")?.to_owned();
        let schema = item["json_schema"]
            .as_str()
            .ok_or("json_schema")?
            .to_owned();
        advertised.insert(path, schema);
    }

    let cases = [
        ("inspect", "inspect notes.md --json"),
        ("inspect meta", "inspect meta notes.md --json"),
        ("inspect tree", "inspect tree notes.md --json"),
        ("inspect extensions", "inspect extensions notes.md --json"),
        ("inspect forms", "inspect forms report.pdf --json"),
        ("inspect citations", "inspect citations docs --json"),
        ("inspect config", "inspect config notes.md --json"),
        ("read", "read notes.md --json"),
        ("grep", "grep Valid docs --json"),
        ("extract", "extract notes.md --json"),
        ("extract tables", "extract tables notes.md --json"),
        (
            "extract fields",
            "extract fields notes.md fields.json --json",
        ),
        (
            "extract pages",
            "extract pages report.pdf 1 -o p1.pdf --json",
        ),
        ("index", "index docs --json"),
        (
            "edit text",
            "edit text body.docx Hello Hi -o e1.docx --json",
        ),
        ("edit format", "edit format notes.md --check --json"),
        ("fill", "fill form.pdf answers.json -o filled.pdf --json"),
        (
            "redact",
            "redact notes.md --profile pii --dry-run --report json",
        ),
        ("pdf info", "pdf info report.pdf --json"),
        ("pdf forms", "pdf forms report.pdf --json"),
        ("pdf rotate", "pdf rotate report.pdf 90 -o rot.pdf --json"),
        (
            "pdf crop",
            "pdf crop report.pdf 0 0 100 100 -o crop.pdf --json",
        ),
        ("pdf extract", "pdf extract report.pdf 1 -o ext.pdf --json"),
        (
            "pdf reorder",
            "pdf reorder report.pdf 2,1 -o ord.pdf --json",
        ),
        (
            "pdf merge",
            "pdf merge report.pdf report.pdf -o mrg.pdf --json",
        ),
        ("pdf set", "pdf set report.pdf title Test -o set.pdf --json"),
        ("pdf repair", "pdf repair report.pdf -o rep.pdf --json"),
        (
            "pdf stamp",
            "pdf stamp report.pdf --text test -o stp.pdf --json",
        ),
        ("pdf optimize", "pdf optimize report.pdf -o opt.pdf --json"),
        (
            "pdf redact",
            "pdf redact report.pdf --term Money -o red.pdf --json",
        ),
        (
            "merge",
            "merge letter.md --data rows.csv --output-dir m-out --json",
        ),
        ("check", "check notes.md --to html --json"),
        ("check lint", "check lint notes.md --json"),
        ("check audit", "check audit notes.md --to html --json"),
        ("check fonts", "check fonts notes.md --json"),
        ("check injection", "check injection notes.md --json"),
        ("check citations", "check citations notes.md --json"),
        ("check access", "check access report.pdf --json"),
        ("check print", "check print report.pdf --json"),
        ("check archive", "check archive report.pdf --json"),
        ("check invoice", "check invoice report.pdf --json"),
        ("check pdf", "check pdf report.pdf --json"),
        ("verify signature", "verify signature report.pdf --json"),
        (
            "verify redaction",
            "verify redaction report.pdf --term absent --json",
        ),
        ("diff", "diff notes.md docs/a.md -o written.md --json"),
        ("diff matrix", "diff matrix notes.md docs/a.md --json"),
        ("build", "build docs --output-dir b-out --json"),
        ("doctor", "doctor --json"),
        ("doctor selftest", "doctor selftest --json"),
        ("help", "--help --json"),
        ("help all", "help all --json"),
        ("help agent", "help agent --json"),
        ("help codes", "help codes --json"),
        ("help exits", "help exits --json"),
        ("help licenses", "help licenses --json"),
        ("help old", "help old --json"),
    ];

    for (path, cmdline) in cases {
        let expected = advertised
            .get(path)
            .ok_or_else(|| format!("missing tree entry for {path}"))?;
        let args: Vec<&str> = cmdline.split_whitespace().collect();
        let (_, json) = work.stdout_json(&args)?;
        assert_eq!(
            json["schema"].as_str(),
            Some(expected.as_str()),
            "tree entry `{path}` advertises `{expected}`, but `{args:?}` emitted {:?}",
            json["schema"]
        );
    }

    let expected_fill_schemas = serde_json::json!({
        "docx": "weavon.edit",
        "pdf": "weavon.fill",
    });
    for help_args in [
        &["help", "--json"][..],
        &["help", "fill", "--json"][..],
        &["fill", "--help", "--json"][..],
    ] {
        let (out, help_doc) = work.stdout_json(help_args)?;
        assert!(out.status.success(), "{help_args:?}: {help_doc}");
        let fill_entry = help_doc["tree"]
            .as_array()
            .ok_or("tree array")?
            .iter()
            .find(|item| item["path"] == "fill")
            .ok_or("missing fill tree entry")?;
        assert_eq!(fill_entry["json_schema"], "weavon.fill", "{help_args:?}");
        assert_eq!(
            fill_entry["json_schemas"], expected_fill_schemas,
            "{help_args:?}"
        );
    }

    let fill_schemas = help["tree"]
        .as_array()
        .ok_or("tree array")?
        .iter()
        .find(|item| item["path"] == "fill")
        .and_then(|item| item["json_schemas"].as_object())
        .ok_or("fill json_schemas object")?;
    assert_eq!(fill_schemas.len(), 2);

    let (pdf_fill_out, pdf_fill) = work.stdout_json(&[
        "fill",
        "form.pdf",
        "answers.json",
        "-o",
        "filled-mapped.pdf",
        "--json",
    ])?;
    assert!(pdf_fill_out.status.success(), "{pdf_fill}");
    assert_eq!(
        pdf_fill["schema"].as_str(),
        fill_schemas.get("pdf").and_then(Value::as_str)
    );
    assert_eq!(pdf_fill["schema_version"], "1.0");

    let (docx_fill_out, docx_fill) = work.stdout_json(&[
        "fill",
        "letter.docx",
        "answers.json",
        "-o",
        "filled.docx",
        "--json",
    ])?;
    assert!(docx_fill_out.status.success(), "{docx_fill}");
    assert_eq!(
        docx_fill["schema"].as_str(),
        fill_schemas.get("docx").and_then(Value::as_str)
    );
    assert_eq!(docx_fill["schema_version"], "1.0");
    let plain = work.run(&["filled.docx", "-t", "plain"])?;
    assert!(plain.status.success());
    assert_eq!(String::from_utf8(plain.stdout)?.trim(), "Hello Ann");

    for help_args in [&["help", "fill"][..], &["fill", "--help"][..]] {
        let fill_help = work.run(help_args)?;
        assert!(fill_help.status.success(), "{help_args:?}");
        let fill_help_text = String::from_utf8(fill_help.stdout)?;
        let normalized = fill_help_text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            normalized.contains(
                "PDF forms emit schema weavon.fill and DOCX documents emit schema weavon.edit."
            ),
            "{help_args:?} must pair PDF->weavon.fill and DOCX->weavon.edit: {fill_help_text}"
        );
    }
    Ok(())
}

#[test]
fn partial_folder_reads_report_incomplete_diagnostics_for_grep_and_citations() -> Result {
    let work = Work::new("partial-folder")?;
    std::fs::create_dir_all(work.0.join("bad"))?;
    std::fs::write(work.0.join("bad/a.md"), "Valid text\n")?;
    std::fs::write(work.0.join("bad/b.pdf"), "not pdf")?;

    let (grep_ok_out, grep_ok) = work.stdout_json(&["grep", "Valid", "docs", "--json"])?;
    assert_eq!(grep_ok_out.status.code(), Some(0));
    assert_eq!(grep_ok["complete"], true);
    assert_eq!(grep_ok["status"], "complete");
    assert_eq!(grep_ok["failed"], serde_json::json!([]));
    assert!(grep_ok.get("error").is_none());

    let (cite_ok_out, cite_ok) = work.stdout_json(&["inspect", "--citations", "docs", "--json"])?;
    assert_eq!(cite_ok_out.status.code(), Some(0));
    assert_eq!(cite_ok["complete"], true);
    assert_eq!(cite_ok["status"], "complete");
    assert_eq!(cite_ok["failed"], serde_json::json!([]));
    assert!(cite_ok.get("error").is_none());

    for round in ["fresh", "indexed"] {
        if round == "indexed" {
            let (idx_out, idx) = work.stdout_json(&["index", "bad", "--json"])?;
            assert_eq!(idx_out.status.code(), Some(0));
            assert_eq!(idx["complete"], false);
            assert_eq!(idx["status"], "incomplete");
        }
        let (grep_out, grep) = work.stdout_json(&["grep", "Valid", "bad", "--json"])?;
        assert_eq!(grep_out.status.code(), Some(2), "{round}: {grep}");
        assert_eq!(grep["complete"], false, "{round}: {grep}");
        assert_eq!(grep["status"], "incomplete", "{round}: {grep}");
        assert_eq!(grep["error"]["code"], "E_PARTIAL", "{round}: {grep}");
        assert_eq!(grep["failed"][0]["path"], "bad/b.pdf", "{round}: {grep}");
        assert!(
            grep["failed"][0]["error"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{round}: {grep}"
        );

        let (cite_out, cite) = work.stdout_json(&["inspect", "--citations", "bad", "--json"])?;
        assert_eq!(cite_out.status.code(), Some(0), "{round}: {cite}");
        assert_eq!(cite["complete"], false, "{round}: {cite}");
        assert_eq!(cite["status"], "incomplete", "{round}: {cite}");
        assert_eq!(cite["error"]["code"], "E_PARTIAL", "{round}: {cite}");
        assert_eq!(cite["failed"][0]["path"], "bad/b.pdf", "{round}: {cite}");
        assert!(
            cite["failed"][0]["error"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "{round}: {cite}"
        );
    }
    Ok(())
}

#[test]
fn reference_doc_filenames_with_pdf_password_phrases_stay_parse_errors() -> Result {
    let work = Work::new("ref-doc-pdf-phrase")?;
    for name in [
        "ordinary.docx",
        "PDF: the file is encrypted.docx",
        "PDF: the password does not open.docx",
    ] {
        std::fs::write(work.0.join(name), b"bad")?;
        let ref_arg = format!("--reference-doc={name}");
        let (out, err) = work.stderr_json(&[
            "notes.md", "-f", "markdown", "-t", "docx", &ref_arg, "-o", "ref.docx", "--json",
        ])?;
        assert_eq!(out.status.code(), Some(64), "{name}: {err}");
        assert_eq!(err["schema"], "weavon.error", "{name}: {err}");
        assert_eq!(err["schema_version"], 1, "{name}: {err}");
        assert_eq!(err["code"], "E_PARSE", "{name}: {err}");
        assert_eq!(err["fix"], "--from FORMAT", "{name}: {err}");
    }
    Ok(())
}

//! End-to-end CLI, supervision, privacy, and real-converter 50-fault qualification tests for `weavon report`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests assert on concrete fixtures and process outputs"
)]

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_cli::subcommands::report::CliRedactVerifier;
use weavon_report_shrink::{Format, Format::*, MAX_INPUT, RedactVerifier};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "weavon-report-test-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn weavon_cmd() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_weavon"));
    cmd.env_remove("WEAVON_COMPAT")
        .env_remove("WEAVON_MCP_CONTEXT")
        .env_remove("WEAVON_WORKER_CHANNEL");
    cmd
}

fn run_weavon(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = weavon_cmd();
    cmd.args(args);
    for &(k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

fn unpack_zip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    names
        .into_iter()
        .map(|name| {
            let data = archive.read(&name).unwrap().unwrap();
            (name, data)
        })
        .collect()
}

#[test]
fn nested_mcp_refuses_with_e_local_only_before_opening_any_file() {
    let dir = TempDir::new("mcp-nested");
    let missing = dir.path("does-not-exist-and-must-not-open.docx");
    let out = dir.path("should-not-exist.zip");
    let existing = dir.path("existing.zip");
    std::fs::write(&existing, b"keep-untouched").unwrap();

    for (var, val) in [
        ("WEAVON_MCP_CONTEXT", "nested"),
        ("WEAVON_WORKER_CHANNEL", "12345 0011223344556677"),
    ] {
        let res = run_weavon(
            &[
                "report",
                missing.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
                "--json",
            ],
            &[(var, val)],
        );
        assert_eq!(res.status.code(), Some(4), "{var}: {res:?}");
        assert!(res.stdout.is_empty(), "{var}: {res:?}");
        let err: Value = serde_json::from_slice(&res.stderr).unwrap();
        assert_eq!(err["code"], "E_LOCAL_ONLY", "{err}");
        assert!(err["fix"].as_str().is_some_and(|s| !s.is_empty()), "{err}");
        assert!(!out.exists(), "{var}: output file must not be created");

        let res_existing = run_weavon(
            &[
                "report",
                missing.to_str().unwrap(),
                "-o",
                existing.to_str().unwrap(),
            ],
            &[(var, val)],
        );
        assert_eq!(res_existing.status.code(), Some(4));
        assert!(
            String::from_utf8_lossy(&res_existing.stderr).contains("E_LOCAL_ONLY"),
            "{res_existing:?}"
        );
        assert_eq!(
            std::fs::read(&existing).unwrap(),
            b"keep-untouched",
            "refusal must not alter existing target"
        );

        let res_no_args = run_weavon(&["report", "--json"], &[(var, val)]);
        assert_eq!(res_no_args.status.code(), Some(4), "{var}: {res_no_args:?}");
        let err_no_args: Value = serde_json::from_slice(&res_no_args.stderr).unwrap();
        assert_eq!(err_no_args["code"], "E_LOCAL_ONLY", "{err_no_args}");
    }
}

#[cfg(feature = "server")]
#[test]
fn direct_mcp_binary_refuses_report_with_e_local_only() {
    use std::process::Stdio;

    let dir = TempDir::new("mcp-direct");
    let missing = dir.path("never-opened.docx");
    let out = dir.path("never-written.zip");
    let init = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "initialize",
        "params": {"protocolVersion": "2025-06-18"}
    });
    let call = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "report",
            "arguments": {
                "path": missing.to_str().unwrap(),
                "output": out.to_str().unwrap()
            }
        }
    });
    let payload = format!("{init}\n{call}\n");
    let mut child = weavon_cmd()
        .args(["mcp", "--root", dir.0.to_str().unwrap(), "--allow-write"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let reply: Value = serde_json::from_str(stdout.lines().nth(1).unwrap()).unwrap();
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    assert_eq!(
        reply["result"]["structuredContent"]["diagnostics"][0]["code"], "E_LOCAL_ONLY",
        "{reply}"
    );
    assert!(!out.exists(), "direct MCP refusal must write zero bytes");
}

#[test]
fn refusals_return_exit_4_and_write_zero_bytes() {
    let dir = TempDir::new("refusals");

    let clean_md = dir.path("clean.md");
    std::fs::write(&clean_md, "# Clean Heading\n\nOrdinary paragraph.\n").unwrap();
    let out_clean = dir.path("clean.zip");
    let res = run_weavon(
        &[
            "report",
            clean_md.to_str().unwrap(),
            "-o",
            out_clean.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(res.status.code(), Some(4), "{res:?}");
    let err: Value = serde_json::from_slice(&res.stderr).unwrap();
    assert_eq!(err["code"], "E_REPORT_NOT_REPRODUCIBLE", "{err}");
    assert!(!out_clean.exists());

    let short_trials_out = dir.path("short-trials.zip");
    let res = run_weavon(
        &[
            "report",
            clean_md.to_str().unwrap(),
            "-o",
            short_trials_out.to_str().unwrap(),
            "--max-trials",
            "6",
            "--json",
        ],
        &[],
    );
    assert_eq!(res.status.code(), Some(4), "{res:?}");
    let err: Value = serde_json::from_slice(&res.stderr).unwrap();
    assert_eq!(err["code"], "E_REPORT_LIMIT", "{err}");
    assert!(!short_trials_out.exists());

    let huge = dir.path("over-64mib.json");
    let file = std::fs::File::create(&huge).unwrap();
    file.set_len((MAX_INPUT as u64) + 1).unwrap();
    drop(file);
    let out_huge = dir.path("huge.zip");
    let res = run_weavon(
        &[
            "report",
            huge.to_str().unwrap(),
            "-o",
            out_huge.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(res.status.code(), Some(4), "{res:?}");
    let err: Value = serde_json::from_slice(&res.stderr).unwrap();
    assert_eq!(err["code"], "E_REPORT_LIMIT", "{err}");
    assert!(!out_huge.exists());

    let corrupt_docx = dir.path("corrupt.docx");
    std::fs::write(&corrupt_docx, b"not a zip container at all").unwrap();
    let out_corrupt = dir.path("corrupt.zip");
    let res = run_weavon(
        &[
            "report",
            corrupt_docx.to_str().unwrap(),
            "-o",
            out_corrupt.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(res.status.code(), Some(4), "{res:?}");
    let err: Value = serde_json::from_slice(&res.stderr).unwrap();
    assert_eq!(err["code"], "E_REPORT_UNSAFE", "{err}");
    assert!(!out_corrupt.exists());
}

#[test]
fn input_io_errors_report_file_error_not_privacy_refusal() {
    let dir = TempDir::new("input-io");
    let existing = dir.path("preserve.zip");
    std::fs::write(&existing, b"untouched-bytes").unwrap();
    let nearby = dir.path("broken.docx");
    std::fs::write(&nearby, b"placeholder").unwrap();

    let missing = dir.path("brokn.docx");
    let res = run_weavon(
        &[
            "report",
            missing.to_str().unwrap(),
            "-o",
            existing.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(res.status.code(), Some(1), "{res:?}");
    let err: Value = serde_json::from_slice(&res.stderr).unwrap();
    assert_eq!(err["code"], "E_INPUT", "{err}");
    let msg = err["message"].as_str().unwrap();
    assert!(msg.contains("no such file"), "{err}");
    assert!(msg.contains("did you mean"), "{err}");
    assert_eq!(std::fs::read(&existing).unwrap(), b"untouched-bytes");

    let folder = dir.path("folder.md");
    std::fs::create_dir(&folder).unwrap();
    let res_dir = run_weavon(
        &[
            "report",
            folder.to_str().unwrap(),
            "-o",
            dir.path("dir.zip").to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(res_dir.status.code(), Some(1), "{res_dir:?}");
    let err_dir: Value = serde_json::from_slice(&res_dir.stderr).unwrap();
    assert_eq!(err_dir["code"], "E_INPUT", "{err_dir}");
    assert!(
        err_dir["message"]
            .as_str()
            .unwrap()
            .contains("is a directory"),
        "{err_dir}"
    );
    assert!(!dir.path("dir.zip").exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let target = dir.path("real.md");
        std::fs::write(&target, "---\ntitle: a: b\n---\n").unwrap();
        let link = dir.path("link.md");
        symlink(&target, &link).unwrap();
        let res_sym = run_weavon(
            &[
                "report",
                link.to_str().unwrap(),
                "-o",
                dir.path("sym.zip").to_str().unwrap(),
                "--json",
            ],
            &[],
        );
        assert_eq!(res_sym.status.code(), Some(1), "{res_sym:?}");
        let err_sym: Value = serde_json::from_slice(&res_sym.stderr).unwrap();
        assert_eq!(err_sym["code"], "E_INPUT", "{err_sym}");
        assert!(
            err_sym["message"]
                .as_str()
                .unwrap()
                .contains("symbolic link"),
            "{err_sym}"
        );
        assert!(!dir.path("sym.zip").exists());
    }
}

#[test]
fn timeout_overflow_long_format_names_and_minimal_inputs() {
    let dir = TempDir::new("minor-regressions");

    let ast = dir.path("ast.json");
    std::fs::write(
        &ast,
        r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":"x"}]}"#,
    )
    .unwrap();

    let overflow = run_weavon(
        &[
            "report",
            ast.to_str().unwrap(),
            "-o",
            dir.path("overflow.zip").to_str().unwrap(),
            "--timeout",
            "18446744073709551615",
        ],
        &[],
    );
    assert_eq!(overflow.status.code(), Some(6), "{overflow:?}");
    assert!(
        String::from_utf8_lossy(&overflow.stderr).contains("--timeout is too large"),
        "{overflow:?}"
    );
    assert!(!dir.path("overflow.zip").exists());

    let large_ok = run_weavon(
        &[
            "report",
            ast.to_str().unwrap(),
            "-o",
            dir.path("large-timeout.zip").to_str().unwrap(),
            "--timeout",
            "1000000000000000000",
            "--json",
        ],
        &[],
    );
    assert_eq!(large_ok.status.code(), Some(0), "{large_ok:?}");

    let clean_md = dir.path("clean.md");
    std::fs::write(&clean_md, "Hello world.\n").unwrap();
    let long_fmt = run_weavon(
        &[
            "report",
            clean_md.to_str().unwrap(),
            "-f",
            "markdown+smart+footnotes+pipe_tables+grid_tables+raw_html+tex_math_dollars",
            "-o",
            dir.path("long-fmt.zip").to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(long_fmt.status.code(), Some(4), "{long_fmt:?}");
    let err: Value = serde_json::from_slice(&long_fmt.stderr).unwrap();
    assert_eq!(err["code"], "E_REPORT_NOT_REPRODUCIBLE", "{err}");

    for (name, body) in [
        ("empty.json", "{}"),
        ("dup.json", r#"{"a":1,"a":2}"#),
        ("manifest-word.json", r#"{"k":"report.json"}"#),
    ] {
        let p = dir.path(name);
        let z = dir.path(&format!("{name}.zip"));
        std::fs::write(&p, body).unwrap();
        let res = run_weavon(
            &[
                "report",
                p.to_str().unwrap(),
                "-o",
                z.to_str().unwrap(),
                "--json",
            ],
            &[],
        );
        assert_eq!(res.status.code(), Some(0), "{name}: {res:?}");
        let entries = unpack_zip(&std::fs::read(&z).unwrap());
        assert_eq!(entries.len(), 2);
        let case = String::from_utf8(entries[0].1.clone()).unwrap();
        assert!(
            !case.contains("report.json") && !case.contains("\"a\""),
            "{name} -> {case}"
        );
    }

    let help = run_weavon(&["report", "--help"], &[]);
    assert_eq!(help.status.code(), Some(0));
    let help_text = String::from_utf8(help.stdout).unwrap();
    assert!(
        help_text.contains("failing conversion") && help_text.contains("exit code 0"),
        "{help_text}"
    );
}

#[test]
fn real_faults_in_yaml_csv_pandoc_json_and_latex_reproduce_with_exact_pin() {
    let dir = TempDir::new("real-fault-pins");

    for (name, body, expected_err_substr) in [
        (
            "notes.md",
            "---\ntitle: a: b\n---\n\nText.\n",
            "unexpected ':'",
        ),
        ("t.csv", "name,note\nw,\"a\"b\n", "unexpected 'w'"),
        (
            "ast.json",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":"Amberlyn"}]}"#,
            "expected Array, but encountered String",
        ),
        (
            "missing-blocks.json",
            r#"{"pandoc-api-version":[1,24],"meta":{}}"#,
            r#"key "blocks" not found"#,
        ),
        (
            "parbox.tex",
            "\\begin{document}\n|\\parbox| Amberlyn\n\\end{document}\n",
            "unexpected w",
        ),
        (
            "macro-loop.tex",
            "\\newcommand{\\secretLoop}{\\secretLoop}\\begin{document}\\secretLoop\\end{document}\n",
            "Loop encountered in expanding macro",
        ),
        (
            "def-loop.tex",
            "\\def\\secretDefLoop{\\secretDefLoop}\\begin{document}\\secretDefLoop\\end{document}\n",
            "Loop encountered in expanding macro",
        ),
        (
            "arg-macro-loop.tex",
            "\\newcommand{\\secretArg}[1]{\\secretArg{#1}}\\begin{document}\\secretArg{Amberlyn}\\end{document}\n",
            "Loop encountered in expanding macro",
        ),
        (
            "stray-param.tex",
            "\\documentclass{article}\n\\begin{document}\n{Amberlyn #5}\n\\end{document}\n",
            "unexpected #1",
        ),
    ] {
        let p = dir.path(name);
        let z = dir.path(&format!("{name}.zip"));
        std::fs::write(&p, body).unwrap();
        let res = run_weavon(
            &[
                "report",
                p.to_str().unwrap(),
                "-o",
                z.to_str().unwrap(),
                "--json",
            ],
            &[],
        );
        assert_eq!(
            res.status.code(),
            Some(0),
            "{name}: stderr={}",
            String::from_utf8_lossy(&res.stderr)
        );
        let entries = unpack_zip(&std::fs::read(&z).unwrap());
        let replay_path = dir.path(&format!("replay-{name}"));
        std::fs::write(&replay_path, &entries[0].1).unwrap();
        let replay = run_weavon(&[replay_path.to_str().unwrap(), "-t", "html"], &[]);
        assert!(!replay.status.success(), "{name}: replay must fail");
        let stderr = String::from_utf8_lossy(&replay.stderr);
        assert!(
            stderr.contains(expected_err_substr),
            "{name}: expected {expected_err_substr:?} in {stderr:?}"
        );
        let rebuilt = String::from_utf8_lossy(&entries[0].1);
        for leaked in ["Amberlyn", "secretLoop", "secretDefLoop", "secretArg", "#5"] {
            assert!(
                !rebuilt.contains(leaked),
                "{name}: leaked {leaked} in {rebuilt}"
            );
        }
    }

    let sample_payload = "ZEPHYRINE QUILLFEATHER 523-41-9087 +1 415 555 0134";
    let codes: Vec<String> = sample_payload.bytes().map(|b| b.to_string()).collect();
    let covert_json = format!(
        r#"{{"pandoc-api-version":[{}],"meta":{{}},"blocks":[]}}"#,
        codes.join(",")
    );
    let covert_in = dir.path("covert-version.json");
    let covert_zip = dir.path("covert-version.zip");
    std::fs::write(&covert_in, &covert_json).unwrap();
    let covert_res = run_weavon(
        &[
            "report",
            covert_in.to_str().unwrap(),
            "-o",
            covert_zip.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(
        covert_res.status.code(),
        Some(0),
        "covert-version.json: {}",
        String::from_utf8_lossy(&covert_res.stderr)
    );
    let covert_entries = unpack_zip(&std::fs::read(&covert_zip).unwrap());
    let covert_case = String::from_utf8(covert_entries[0].1.clone()).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&covert_case).unwrap();
    let version = parsed["pandoc-api-version"].as_array().unwrap();
    assert!(!version.is_empty(), "{covert_case}");
    assert!(
        version.iter().all(|v| v.as_i64() == Some(0)),
        "covert integers leaked into pandoc-api-version: {covert_case}"
    );
}

#[test]
fn supervised_child_memory_stop_maps_to_limit_never_reproduced() {
    let dir = TempDir::new("memory-limit");

    let big_json = dir.path("over-mem.json");
    let payload = format!(r#"{{"secret":"{}"}}"#, "x".repeat(2 << 20));
    std::fs::write(&big_json, &payload).unwrap();
    let out = dir.path("over-mem.zip");
    let res = run_weavon(
        &[
            "report",
            big_json.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
            "--max-memory",
            "1",
            "--json",
        ],
        &[],
    );
    assert_eq!(res.status.code(), Some(4), "{res:?}");
    let err: Value = serde_json::from_slice(&res.stderr).unwrap();
    assert_eq!(err["code"], "E_REPORT_LIMIT", "{err}");
    assert!(!out.exists());

    let spike_md = dir.path("heap-spike.md");
    let mut text = String::with_capacity(900_000);
    for i in 0..18_000 {
        let _ = std::fmt::Write::write_fmt(
            &mut text,
            format_args!("- **item {i}** [link {i}](https://example.invalid/{i})\n"),
        );
    }
    std::fs::write(&spike_md, &text).unwrap();
    let out_spike = dir.path("spike.zip");
    let res = run_weavon(
        &[
            "report",
            spike_md.to_str().unwrap(),
            "-o",
            out_spike.to_str().unwrap(),
            "--max-memory",
            "2",
            "--json",
        ],
        &[],
    );
    assert_eq!(res.status.code(), Some(4), "{res:?}");
    let err: Value = serde_json::from_slice(&res.stderr).unwrap();
    assert_eq!(
        err["code"], "E_REPORT_LIMIT",
        "memory stop must map to E_REPORT_LIMIT, never Reproduced: {err}"
    );
    assert!(!out_spike.exists());
}

#[test]
fn real_cli_reduces_failing_document_and_publishes_verified_zip() {
    let dir = TempDir::new("e2e-json");
    let input = dir.path("private-payroll-dump.json");
    let output = dir.path("bug.zip");

    let mut items = String::from(
        r#"{"employee":"Amberlyn Netherford","email":"amberlyn@northwind.invalid","ssn":"998-21-4167","path":"/home/violacove/payroll.xlsx","token":"ghp_1234567890abcdef1234567890abcdef1234","rows":["#,
    );
    for i in 0..1200 {
        if i > 0 {
            items.push(',');
        }
        let _ = std::fmt::Write::write_fmt(
            &mut items,
            format_args!(
                r#"{{"name":"Amberlyn Netherford {i}","mail":"amberlyn@northwind.invalid","ssn":"998-21-4167","file":"/home/violacove/offer-vault-{i}.docx"}}"#
            ),
        );
    }
    items.push_str("]}");
    assert!(items.len() >= 120_000);
    std::fs::write(&input, &items).unwrap();

    let res = run_weavon(
        &[
            "report",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
            "-t",
            "html",
            "--json",
        ],
        &[],
    );
    assert_eq!(
        res.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&res.stderr)
    );
    let summary: Value = serde_json::from_slice(&res.stdout).unwrap();
    assert_eq!(summary["schema"], "weavon.report");
    assert_eq!(summary["status"], "written");
    assert_eq!(summary["format"], "json");
    assert_eq!(summary["privacy_verified"], true);
    let summary_text = String::from_utf8_lossy(&res.stdout);
    for forbidden in [
        "private-payroll-dump",
        "Amberlyn",
        "northwind",
        "998-21-4167",
        "violacove",
        "ghp_1234567890",
        &items.len().to_string(),
    ] {
        assert!(
            !summary_text.contains(forbidden),
            "stdout leaked {forbidden}"
        );
    }

    let zip_bytes = std::fs::read(&output).unwrap();
    assert!(
        20 * zip_bytes.len() < items.len(),
        "zip {} not < 1/20 of input {}",
        zip_bytes.len(),
        items.len()
    );
    let entries = unpack_zip(&zip_bytes);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].0, "case.json");
    assert_eq!(entries[1].0, "report.json");

    let manifest: Value = serde_json::from_slice(&entries[1].1).unwrap();
    assert_eq!(manifest["schema_version"], 1);
    assert_eq!(manifest["format"], "json");
    assert_eq!(manifest["fault_code"], "E_PARSE");
    assert_eq!(manifest["rebuild"], "synthetic");
    assert_eq!(manifest["privacy_verified"], true);
    assert_eq!(manifest["case_bytes"], entries[0].1.len());
    assert!(manifest.get("trials").is_none());
    assert!(manifest.get("source_bytes").is_none());
    assert!(manifest.get("source_hash").is_none());

    let check_no_leaks = |blob: &[u8]| {
        for canary in [
            "Amberlyn",
            "Netherford",
            "northwind",
            "998-21-4167",
            "violacove",
            "payroll",
            "offer-vault",
            "ghp_1234567890",
            "private-payroll-dump",
            &items.len().to_string(),
        ] {
            assert!(
                !blob
                    .windows(canary.len())
                    .any(|w| w.eq_ignore_ascii_case(canary.as_bytes())),
                "leaked {canary}"
            );
        }
    };
    check_no_leaks(&zip_bytes);
    check_no_leaks(&entries[0].1);
    check_no_leaks(&entries[1].1);

    let reduced_case = dir.path("replayed.json");
    std::fs::write(&reduced_case, &entries[0].1).unwrap();
    let replay = run_weavon(
        &["-f", "json", "-t", "html", reduced_case.to_str().unwrap()],
        &[],
    );
    assert!(
        !replay.status.success(),
        "reopened case.json must still reproduce the parse failure"
    );
}

#[test]
fn cli_redact_verifier_blocks_private_content_and_passes_synthetic_tokens() {
    let mut verifier = CliRedactVerifier::new();
    for sensitive in [
        "Contact amberlyn@northwind.invalid immediately",
        "Encoded alice%40example.com link",
        "SSN 123-45-6789 on file",
        "Call +1 (415) 555-0199 now",
        "https://admin:SuperSecretPass123@db.internal/prod",
        "Token ghp_1234567890abcdef1234567890abcdef1234",
        "AWS key AKIAIOSFODNN7EXAMPLE",
    ] {
        let hit = verifier.scan(sensitive).unwrap();
        assert!(
            hit.count > 0 || hit.matched_tokens > 0,
            "CliRedactVerifier missed sensitive text: {sensitive}"
        );
    }
    for synthetic in [
        "a",
        "w",
        "https://example.invalid/0",
        r#"{"k0":"a","k1":1}"#,
        "<w:document><w:body><w:p><w:r><w:t>w</w:t></w:r></w:p></w:body></w:document>",
        "BT /F1 11 Tf (w) Tj ET",
    ] {
        let clean = verifier.scan(synthetic).unwrap();
        assert_eq!(
            (clean.count, clean.matched_tokens),
            (0, 0),
            "CliRedactVerifier false positive on synthetic text: {synthetic}"
        );
    }
}

const PRIVATE: &str = "Amberlyn Netherford amberlyn@northwind.invalid 998-21-4167 /home/violacove/offer-vault.bin +447700900481 ZXQ88419secret ghp_1234567890abcdef1234567890abcdef1234 Read the annual-report.bin document for CedarFalls.";
const SEEDS: &[&str] = &[
    "Amberlyn",
    "Netherford",
    "northwind",
    "998-21-4167",
    "/home/",
    "violacove",
    "offer-vault",
    "annual-report.bin",
    "447700900481",
    "ZXQ88419secret",
    "ghp_1234567890",
    "CedarFalls",
    "missingAnchor",
    "secretKey",
    "secretLoop",
    "AmberlynBlock",
    "SecretMeta",
];

#[derive(Clone, Copy)]
enum RealCaseKind {
    MdYaml(&'static str),
    CsvRow(&'static str),
    PandocJson(&'static str),
    RawJson(&'static str),
    LatexBody(&'static str),
    LatexPreamble(&'static str, &'static str),
    DocxNoBody,
    CleanDoc(Format),
    CorruptContainer(Format),
}

struct RealCase {
    format: Format,
    name: &'static str,
    kind: RealCaseKind,
    expected_refusal: Option<&'static str>,
}

const REAL_CASES: [RealCase; 50] = [
    RealCase {
        format: Markdown,
        name: "yaml-unquoted-colon",
        kind: RealCaseKind::MdYaml("title: Amberlyn: Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-unclosed-flow-seq",
        kind: RealCaseKind::MdYaml("tags: [Amberlyn, Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-unclosed-flow-map",
        kind: RealCaseKind::MdYaml("meta: {author: Amberlyn"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-unclosed-dquote",
        kind: RealCaseKind::MdYaml("title: \"Amberlyn Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-unclosed-squote",
        kind: RealCaseKind::MdYaml("title: 'Amberlyn Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-bad-escape",
        kind: RealCaseKind::MdYaml("title: \"Amberlyn\\qNetherford\""),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-bad-hex-escape",
        kind: RealCaseKind::MdYaml("title: \"Amberlyn\\xZZ\""),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-bad-unicode-escape",
        kind: RealCaseKind::MdYaml("title: \"Amberlyn\\u123\""),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-duplicate-key",
        kind: RealCaseKind::MdYaml("secretKey: Amberlyn\nsecretKey: Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-duplicate-quoted-key",
        kind: RealCaseKind::MdYaml("secretKey: Amberlyn\n\"secretKey\": Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-reserved-at",
        kind: RealCaseKind::MdYaml("author: @Amberlyn"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-reserved-backtick",
        kind: RealCaseKind::MdYaml("author: `Amberlyn"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-undefined-alias",
        kind: RealCaseKind::MdYaml("author: *missingAnchor"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-self-referential-anchor",
        kind: RealCaseKind::MdYaml("secretKey: &secretKey [*secretKey]"),
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "yaml-duplicate-merge-key",
        kind: RealCaseKind::MdYaml("<<: {a: Amberlyn}\n<<: {b: Netherford}"),
        expected_refusal: None,
    },
    RealCase {
        format: Csv,
        name: "csv-trailing-after-quote",
        kind: RealCaseKind::CsvRow("Amberlyn,\"Netherford\"x"),
        expected_refusal: None,
    },
    RealCase {
        format: Csv,
        name: "csv-unclosed-quote",
        kind: RealCaseKind::CsvRow("Amberlyn,\"Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Csv,
        name: "csv-space-after-quote-trailing",
        kind: RealCaseKind::CsvRow("\"Amberlyn\" Netherford,CedarFalls"),
        expected_refusal: None,
    },
    RealCase {
        format: Csv,
        name: "csv-unclosed-escaped-quote",
        kind: RealCaseKind::CsvRow("Amberlyn,\"CedarFalls\"\"Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-para-string-content",
        kind: RealCaseKind::PandocJson(
            r#""pandoc-api-version":[1,24],"meta":{},"blocks":[PAD,{"t":"Para","c":"Amberlyn"}]"#,
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-old-api-1-20",
        kind: RealCaseKind::PandocJson(r#""pandoc-api-version":[1,20],"meta":{},"blocks":[PAD]"#),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-future-api-2-0",
        kind: RealCaseKind::PandocJson(r#""pandoc-api-version":[2,0],"meta":{},"blocks":[PAD]"#),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-missing-meta",
        kind: RealCaseKind::PandocJson(r#""pandoc-api-version":[1,24],"blocks":[PAD]"#),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-missing-blocks",
        kind: RealCaseKind::PandocJson(
            r#""pandoc-api-version":[1,24],"meta":{"secret":{"t":"MetaString","c":"PADTEXT"}}"#,
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-unknown-block-tag",
        kind: RealCaseKind::PandocJson(
            r#""pandoc-api-version":[1,24],"meta":{},"blocks":[PAD,{"t":"AmberlynBlock","c":[]}]"#,
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-header-float-level",
        kind: RealCaseKind::PandocJson(
            r#""pandoc-api-version":[1,24],"meta":{},"blocks":[PAD,{"t":"Header","c":[1.5,["Amberlyn",[],[]],[]]}]"#,
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-header-wrong-arity",
        kind: RealCaseKind::PandocJson(
            r#""pandoc-api-version":[1,24],"meta":{},"blocks":[PAD,{"t":"Header","c":[1,["Amberlyn",[],[]]]}]"#,
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-metabool-string",
        kind: RealCaseKind::PandocJson(
            r#""pandoc-api-version":[1,24],"meta":{"secret":{"t":"MetaBool","c":"Amberlyn"}},"blocks":[PAD]"#,
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-unknown-metavalue-tag",
        kind: RealCaseKind::PandocJson(
            r#""pandoc-api-version":[1,24],"meta":{"secret":{"t":"SecretMeta","c":"Amberlyn"}},"blocks":[PAD]"#,
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-citation-missing-id",
        kind: RealCaseKind::PandocJson(
            r#""pandoc-api-version":[1,24],"meta":{},"blocks":[PAD,{"t":"Para","c":[{"t":"Cite","c":[[{"citationPrefix":[],"citationSuffix":[],"citationMode":{"t":"NormalCitation"},"citationNoteNum":1,"citationHash":0}],[]]}]}]"#,
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "pandoc-json-table-wrong-arity",
        kind: RealCaseKind::PandocJson(
            r#""pandoc-api-version":[1,24],"meta":{},"blocks":[PAD,{"t":"Table","c":[["Amberlyn",[],[]],[null,[]],[]]}]"#,
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "json-missing-api-version-obj",
        kind: RealCaseKind::RawJson(r#"{"secret":"PADTEXT","extra":[1,2,3]}"#),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "json-trailing-comma",
        kind: RealCaseKind::RawJson(r#"{"secret":"PADTEXT","items":[1,2,]}"#),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "json-unclosed-object",
        kind: RealCaseKind::RawJson(r#"{"secret":"PADTEXT","nested":{"k":"v"}"#),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "json-single-quoted-string",
        kind: RealCaseKind::RawJson(r#"{"secret":"PADTEXT",'bad':'Amberlyn'}"#),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "json-unterminated-string",
        kind: RealCaseKind::RawJson(r#"{"secret":"PADTEXT","bad":"Amberlyn"#),
        expected_refusal: None,
    },
    RealCase {
        format: Json,
        name: "json-bad-escape",
        kind: RealCaseKind::RawJson(r#"{"secret":"PADTEXT","bad":"Amberlyn\q"}"#),
        expected_refusal: None,
    },
    RealCase {
        format: Latex,
        name: "latex-parbox-shortverb-word",
        kind: RealCaseKind::LatexBody("|\\parbox| Amberlyn Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Latex,
        name: "latex-parbox-missing-second-arg",
        kind: RealCaseKind::LatexBody("\\parbox{1in}"),
        expected_refusal: None,
    },
    RealCase {
        format: Latex,
        name: "latex-verb-newline",
        kind: RealCaseKind::LatexBody("\\verb|Amberlyn\nNetherford|"),
        expected_refusal: None,
    },
    RealCase {
        format: Latex,
        name: "latex-verb-unclosed",
        kind: RealCaseKind::LatexBody("\\verb|Amberlyn Netherford"),
        expected_refusal: None,
    },
    RealCase {
        format: Latex,
        name: "latex-self-macro-loop",
        kind: RealCaseKind::LatexPreamble(
            "\\newcommand{\\secretLoop}{\\secretLoop}",
            "\\secretLoop",
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Latex,
        name: "latex-mutual-macro-loop",
        kind: RealCaseKind::LatexPreamble(
            "\\newcommand{\\secretLoop}{\\secretOther}\\newcommand{\\secretOther}{\\secretLoop}",
            "\\secretLoop",
        ),
        expected_refusal: None,
    },
    RealCase {
        format: Docx,
        name: "docx-missing-body-element",
        kind: RealCaseKind::DocxNoBody,
        expected_refusal: None,
    },
    RealCase {
        format: Markdown,
        name: "refusal-clean-markdown",
        kind: RealCaseKind::CleanDoc(Markdown),
        expected_refusal: Some("E_REPORT_NOT_REPRODUCIBLE"),
    },
    RealCase {
        format: Latex,
        name: "refusal-clean-latex",
        kind: RealCaseKind::CleanDoc(Latex),
        expected_refusal: Some("E_REPORT_NOT_REPRODUCIBLE"),
    },
    RealCase {
        format: Json,
        name: "refusal-clean-pandoc-json",
        kind: RealCaseKind::CleanDoc(Json),
        expected_refusal: Some("E_REPORT_NOT_REPRODUCIBLE"),
    },
    RealCase {
        format: Html,
        name: "refusal-clean-html",
        kind: RealCaseKind::CleanDoc(Html),
        expected_refusal: Some("E_REPORT_NOT_REPRODUCIBLE"),
    },
    RealCase {
        format: Docx,
        name: "refusal-corrupt-docx",
        kind: RealCaseKind::CorruptContainer(Docx),
        expected_refusal: Some("E_REPORT_UNSAFE"),
    },
    RealCase {
        format: Pdf,
        name: "refusal-corrupt-pdf",
        kind: RealCaseKind::CorruptContainer(Pdf),
        expected_refusal: Some("E_REPORT_UNSAFE"),
    },
];

fn build_docx_no_body_100kb() -> Vec<u8> {
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let rel_ns = "http://schemas.openxmlformats.org/package/2006/relationships";
    let ct_ns = "http://schemas.openxmlformats.org/package/2006/content-types";
    let prose = PRIVATE.repeat(120);

    let mut bmp = vec![0u8; 110_054];
    bmp[..2].copy_from_slice(b"BM");
    let mut state = 103_211u32;
    for (i, b) in bmp[54..].iter_mut().enumerate() {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *b = PRIVATE
            .as_bytes()
            .get(i % 2048)
            .copied()
            .unwrap_or((state >> 24) as u8);
    }

    let entries: Vec<(&str, Vec<u8>)> = vec![
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{ct_ns}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="bmp" ContentType="image/bmp"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#
            )
            .into_bytes(),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{rel_ns}"><Relationship Id="rId1" Type="{rel}/officeDocument" Target="word/document.xml"/></Relationships>"#
            )
            .into_bytes(),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{w}"><w:p><w:r><w:t>{prose}</w:t></w:r></w:p></w:document>"#
            )
            .into_bytes(),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{rel_ns}"><Relationship Id="rId1" Type="{rel}/hyperlink" Target="https://northwind.invalid/violacove" TargetMode="External"/><Relationship Id="rId2" Type="{rel}/image" Target="../media/photo.bmp"/></Relationships>"#
            )
            .into_bytes(),
        ),
        (
            "docProps/core.xml",
            format!(
                r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:creator>CedarFalls {PRIVATE}</dc:creator></cp:coreProperties>"#
            )
            .into_bytes(),
        ),
        (
            "customXml/item1.xml",
            format!("<hidden>{PRIVATE}</hidden>").into_bytes(),
        ),
        (
            "word/comments.xml",
            format!("<comments>{PRIVATE}</comments>").into_bytes(),
        ),
        ("media/photo.bmp", bmp),
    ];
    let mut writer = weavon_archive::zip::ArchiveWriter::new();
    for (name, data) in entries {
        writer.write_deflated(name, &data).unwrap();
    }
    writer.finish().unwrap()
}

fn build_real_case_bytes(case: &RealCase) -> Vec<u8> {
    let para_block = format!("{PRIVATE} ").repeat(12);
    match case.kind {
        RealCaseKind::MdYaml(yaml) => {
            let notes = format!("{para_block}\n\n").repeat(45);
            format!("---\n{yaml}\n---\n\n{notes}").into_bytes()
        }
        RealCaseKind::CsvRow(bad_row) => {
            let mut out = String::with_capacity(115_000);
            out.push_str("name,note\n");
            for i in 0..520 {
                let _ = std::fmt::Write::write_fmt(
                    &mut out,
                    format_args!("\"Amberlyn {i}\",\"{PRIVATE}\"\n"),
                );
            }
            out.push_str(bad_row);
            out.push('\n');
            out.into_bytes()
        }
        RealCaseKind::PandocJson(template) => {
            let mut pad_blocks = String::with_capacity(115_000);
            for i in 0..420 {
                if i > 0 {
                    pad_blocks.push(',');
                }
                let _ = std::fmt::Write::write_fmt(
                    &mut pad_blocks,
                    format_args!(r#"{{"t":"Para","c":[{{"t":"Str","c":"{PRIVATE} {i}"}}]}}"#),
                );
            }
            let pad_text = format!("{PRIVATE} ").repeat(520);
            let inner = template
                .replace("PADTEXT", &pad_text)
                .replace("PAD", &pad_blocks);
            format!("{{{inner}}}").into_bytes()
        }
        RealCaseKind::RawJson(template) => {
            let pad_text = format!("{PRIVATE} ").repeat(520);
            template.replace("PADTEXT", &pad_text).into_bytes()
        }
        RealCaseKind::LatexBody(body) => {
            let notes = format!("{para_block}\n\n").repeat(45);
            format!("\\documentclass{{article}}\n\\begin{{document}}\n% {PRIVATE}\n{notes}\n{body}\n\\end{{document}}\n").into_bytes()
        }
        RealCaseKind::LatexPreamble(preamble, body) => {
            let notes = format!("{para_block}\n\n").repeat(45);
            format!("\\documentclass{{article}}\n{preamble}\n\\begin{{document}}\n% {PRIVATE}\n{notes}\n{body}\n\\end{{document}}\n").into_bytes()
        }
        RealCaseKind::DocxNoBody => build_docx_no_body_100kb(),
        RealCaseKind::CleanDoc(fmt) => match fmt {
            Markdown => {
                format!("# Report\n\n{}", format!("{para_block}\n\n").repeat(45)).into_bytes()
            }
            Latex => format!(
                "\\documentclass{{article}}\n\\begin{{document}}\n{}\n\\end{{document}}\n",
                format!("{para_block}\n\n").repeat(45)
            )
            .into_bytes(),
            Json => {
                let mut blocks = String::with_capacity(115_000);
                for i in 0..420 {
                    if i > 0 {
                        blocks.push(',');
                    }
                    let _ = std::fmt::Write::write_fmt(
                        &mut blocks,
                        format_args!(r#"{{"t":"Para","c":[{{"t":"Str","c":"{PRIVATE} {i}"}}]}}"#),
                    );
                }
                format!(r#"{{"pandoc-api-version":[1,24],"meta":{{}},"blocks":[{blocks}]}}"#)
                    .into_bytes()
            }
            Html => format!(
                "<html><body>{}</body></html>",
                format!("<p>{para_block}</p>").repeat(45)
            )
            .into_bytes(),
            _ => unreachable!(),
        },
        RealCaseKind::CorruptContainer(fmt) => {
            let prefix = match fmt {
                Pdf => "%PDF-1.5\n",
                _ => "PK-not-a-valid-zip-",
            };
            format!("{prefix}{}", PRIVATE.repeat(520)).into_bytes()
        }
    }
}

fn assert_zero_canaries(name: &str, blob: &[u8], source_len: usize) {
    let size_str = source_len.to_string();
    for needle in SEEDS
        .iter()
        .copied()
        .chain(std::iter::once(size_str.as_str()))
    {
        assert!(
            !blob
                .windows(needle.len())
                .any(|w| w.eq_ignore_ascii_case(needle.as_bytes())),
            "{name} leaked canary {needle:?}"
        );
    }
}

#[test]
fn fifty_distinct_realistic_faults_cli_qualification_gate() {
    assert_eq!(REAL_CASES.len(), 50);
    assert_eq!(
        REAL_CASES
            .iter()
            .map(|c| c.name)
            .collect::<BTreeSet<_>>()
            .len(),
        50
    );

    let dir = TempDir::new("real-50-gate");
    let mut preserved = 0usize;
    let mut ratio_pass = 0usize;
    let mut refused = 0usize;
    let mut total_input = 0usize;
    let mut total_zip = 0usize;
    let mut min_input = usize::MAX;
    let mut max_zip = 0usize;
    let mut determinism_checked = 0usize;

    for (idx, case) in REAL_CASES.iter().enumerate() {
        let source = build_real_case_bytes(case);
        assert!(
            source.len() >= 100_000,
            "{} len={} < 100_000",
            case.name,
            source.len()
        );
        total_input += source.len();
        min_input = min_input.min(source.len());

        let ext = case.format.extension();
        let input_path = dir.path(&format!("{idx:02}-{}.{ext}", case.name));
        let zip_path = dir.path(&format!("{idx:02}-{}.zip", case.name));
        std::fs::write(&input_path, &source).unwrap();

        let orig_conv = run_weavon(&[input_path.to_str().unwrap(), "-t", "html"], &[]);
        let rep = run_weavon(
            &[
                "report",
                input_path.to_str().unwrap(),
                "-o",
                zip_path.to_str().unwrap(),
                "-t",
                "html",
                "--json",
            ],
            &[],
        );

        if let Some(expected_code) = case.expected_refusal {
            assert_eq!(
                rep.status.code(),
                Some(4),
                "{}: expected refusal {expected_code}, got {rep:?}",
                case.name
            );
            let err: Value = serde_json::from_slice(&rep.stderr).unwrap();
            assert_eq!(err["code"], expected_code, "{}: {err}", case.name);
            assert!(!zip_path.exists(), "{}: refusal wrote output", case.name);
            refused += 1;
            continue;
        }

        assert!(
            !orig_conv.status.success(),
            "{}: original document must genuinely fail in weavon",
            case.name
        );
        assert_eq!(
            rep.status.code(),
            Some(0),
            "{}: weavon report failed: stderr={}",
            case.name,
            String::from_utf8_lossy(&rep.stderr)
        );
        let zip_bytes = std::fs::read(&zip_path).unwrap();
        if idx % 7 == 0 {
            let zip_path_2 = dir.path(&format!("{idx:02}-{}-det.zip", case.name));
            let rep2 = run_weavon(
                &[
                    "report",
                    input_path.to_str().unwrap(),
                    "-o",
                    zip_path_2.to_str().unwrap(),
                    "-t",
                    "html",
                    "--json",
                ],
                &[],
            );
            assert_eq!(rep2.status.code(), Some(0), "{} det run", case.name);
            assert_eq!(
                zip_bytes,
                std::fs::read(&zip_path_2).unwrap(),
                "{} must be deterministic",
                case.name
            );
            determinism_checked += 1;
        }

        assert_zero_canaries(case.name, &zip_bytes, source.len());
        let entries = unpack_zip(&zip_bytes);
        assert_eq!(entries.len(), 2, "{}", case.name);
        assert_eq!(entries[0].0, format!("case.{ext}"), "{}", case.name);
        assert_eq!(entries[1].0, "report.json", "{}", case.name);
        let reduced = &entries[0].1;
        assert_zero_canaries(case.name, reduced, source.len());
        assert_zero_canaries(case.name, &entries[1].1, source.len());

        let manifest: Value = serde_json::from_slice(&entries[1].1).unwrap();
        assert_eq!(manifest["schema_version"], 1, "{}", case.name);
        assert_eq!(manifest["privacy_verified"], true, "{}", case.name);
        assert_eq!(manifest["rebuild"], "synthetic", "{}", case.name);
        assert_eq!(manifest["case_bytes"], reduced.len(), "{}", case.name);
        assert!(manifest.get("trials").is_none(), "{}", case.name);
        assert!(manifest.get("source_bytes").is_none(), "{}", case.name);
        assert!(manifest.get("source_hash").is_none(), "{}", case.name);

        if case.format == Docx {
            let mut inner = Archive::open(reduced, ArchiveLimits::default()).unwrap();
            let names: Vec<String> = inner.entry_names().into_iter().map(str::to_owned).collect();
            for part_name in names {
                assert!(
                    !["docProps", "customXml", "media", "comments"]
                        .iter()
                        .any(|bad| part_name.contains(bad)),
                    "{} retained private part {part_name}",
                    case.name
                );
                let data = inner.read(&part_name).unwrap().unwrap();
                assert_zero_canaries(case.name, &data, source.len());
            }
        }

        let replay_path = dir.path(&format!("{idx:02}-replay.{ext}"));
        std::fs::write(&replay_path, reduced).unwrap();
        let replay_conv = run_weavon(&[replay_path.to_str().unwrap(), "-t", "html"], &[]);
        assert_eq!(
            replay_conv.status.code(),
            orig_conv.status.code(),
            "{}: replay exit {:?} != original exit {:?}",
            case.name,
            replay_conv.status.code(),
            orig_conv.status.code()
        );
        assert!(
            !replay_conv.status.success(),
            "{}: replay must fail",
            case.name
        );

        preserved += 1;
        let zip_len = zip_bytes.len();
        total_zip += zip_len;
        max_zip = max_zip.max(zip_len);
        ratio_pass += usize::from(20 * zip_len < source.len());
    }

    assert_eq!(preserved + refused, 50);
    assert!(preserved >= 40, "preserved {preserved}/50 < 40");
    assert!(ratio_pass >= 40, "ratio_pass {ratio_pass}/50 < 40");
    assert_eq!(ratio_pass, preserved);
    assert!(determinism_checked >= 6);
    eprintln!(
        "real_cli_50_fault_gate: preserved={preserved}/50 ratio_pass={ratio_pass}/50 refused={refused} det_checked={determinism_checked} leaks=0 min_input={min_input} max_zip={max_zip} total_input={total_input} total_zip={total_zip}"
    );
}

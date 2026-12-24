//! Tests of `weavon check --citations`.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const LEASE: &str = "# Lease\n\nThe tenant pays the rent within 30 days after the end of the month.\n\n\
    The landlord repairs the roof before the winter.\n";
const DEED: &str = "The deed names the owner of the house and the garden.\n";
const META: &str = "---\nreferences:\n- id: lease\n  type: book\n  title: Lease\n- id: deed\n  type: book\n  title: Deed\n---\n\n";

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("citations-{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let work = Self(folder);
        work.write("lease.md", LEASE);
        work.write("deed.md", DEED);
        work
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_weavon"));
        command
            .args(args)
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        texts(self.command(args).output().unwrap())
    }

    fn report(&self, args: &[&str]) -> (i32, Value) {
        let args = [&["check", "memo.md", "--citations", "--json"], args].concat();
        let (code, stdout, _) = self.run(&args);
        (code, serde_json::from_str(&stdout).unwrap())
    }
}

fn texts(output: Output) -> (i32, String, String) {
    let text = |bytes| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
    let code = output.status.code().unwrap();
    (code, text(output.stdout), text(output.stderr))
}

fn findings(report: &Value) -> Vec<(&str, &str)> {
    let findings = report["findings"].as_array().unwrap().iter();
    findings
        .map(|one| {
            (
                one["code"].as_str().unwrap(),
                one["severity"].as_str().unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_document_with_correct_citations_passes() {
    let work = Work::new("correct");
    let body = "See [@lease] and @fig:plan.\n\n![Plan](plan.png){#fig:plan}\n";
    work.write("memo.md", &format!("{META}{body}"));
    let (code, text, _) = work.run(&["check", "memo.md", "--citations"]);
    assert_eq!(
        (code, text.as_str()),
        (0, "No findings (checked: citations).\n")
    );
    let (code, report) = work.report(&[]);
    assert_eq!(code, 0);
    assert_eq!(report["citations"]["schema"], "weavon-citations/1");
}

#[test]
fn an_unknown_key_and_a_reference_with_no_target_are_errors() {
    let work = Work::new("unknown");
    work.write(
        "memo.md",
        &format!("{META}See [@leese], @fig:none and ![a](none.png).\n"),
    );
    let (code, report) = work.report(&[]);
    assert_eq!(code, 1);
    assert_eq!(
        findings(&report),
        [("W009", "error"), ("W008", "error")],
        "{report}"
    );
    assert_eq!(report["findings"][0]["location"]["start_line"], 11);
    assert_eq!(report["findings"][0]["suggestion"], "@lease");

    let (code, text, _) = work.run(&["check", "memo.md", "--checks=lint"]);
    assert_eq!(code, 0, "{text}");
    let (code, report) = work.report(&["--checks=lint"]);
    assert_eq!(code, 1);
    assert!(findings(&report).contains(&("W008", "error")), "{report}");
    assert!(findings(&report).len() > 2, "{report}");
}

#[test]
fn citations_with_no_bibliography_are_an_error() {
    let work = Work::new("no-bibliography");
    work.write("memo.md", "See [@a; @b] and [@a].\n");
    let (code, report) = work.report(&[]);
    assert_eq!(code, 1);
    assert_eq!(findings(&report), [("W_CITATION_BIBLIOGRAPHY", "error")]);
    let message = report["findings"][0]["message"].as_str().unwrap();
    assert!(message.contains("@a, @b"), "{message}");

    work.write("a.bib", "@book{a, title={A}}\n@book{b, title={B}}\n");
    work.write(
        "memo.md",
        "---\nbibliography: a.bib\n---\n\nSee [@a; @b] and [@a].\n",
    );
    assert_eq!(work.report(&[]).0, 0);
    let (code, report) = work.report(&["--sandbox"]);
    assert_eq!(code, 0);
    assert_eq!(findings(&report), [("W_CITATION_BIBLIOGRAPHY", "warning")]);

    work.write("memo.md", "No citation and no bibliography.\n");
    assert_eq!(work.report(&[]).0, 0);
}

#[test]
fn the_quotes_of_a_document_must_have_the_text_of_their_source() {
    let work = Work::new("quotes");
    let body = "It says \"the tenant pays the rent within 30 days\" [@lease].\n\n\
        It says \"the tenant pays the rent within 60 days\" [@lease].\n\n\
        It says \"the deed names the owner of the house\" [@lease].\n\n\
        It says \"the cat sleeps on the warm stove all day\" [@lease].\n";
    work.write("memo.md", &format!("{META}{body}"));
    let sources = ["--source", "lease.md", "--source", "deed=deed.md"];
    let (code, report) = work.report(&sources);
    assert_eq!(code, 1);
    assert_eq!(
        findings(&report),
        [
            ("W_QUOTE_ALTERED", "error"),
            ("W_QUOTE_SOURCE", "error"),
            ("W_QUOTE_NOT_FOUND", "error")
        ]
    );
    let message = report["findings"][0]["message"].as_str().unwrap();
    assert!(
        message.ends_with("It has \"60\" and the source has \"30\"."),
        "{message}"
    );
    let quotes = report["citations"]["quotes"].as_array().unwrap();
    let verdicts: Vec<_> = quotes.iter().map(|quote| &quote["verdict"]).collect();
    assert_eq!(
        verdicts,
        ["same_words", "altered", "misattributed", "not_found"]
    );
}

#[test]
fn a_quote_with_no_source_file_gives_a_note() {
    let work = Work::new("no-source");
    let body = "It says \"the deed names the owner of the house\" [@deed].\n";
    work.write("memo.md", &format!("{META}{body}"));
    let (code, report) = work.report(&["--source", "lease.md"]);
    assert_eq!(code, 0);
    assert_eq!(findings(&report), [("W_QUOTE_UNCHECKED", "info")]);
}

#[test]
fn a_pdf_source_gives_the_page_of_a_quote() {
    let work = Work::new("pages");
    let filler = "Filler text of the lease.\n\n".repeat(80);
    work.write("long.md", &format!("{LEASE}\n{filler}{DEED}"));
    let args = [
        "long.md",
        "--pdf-engine=embedded",
        "--sandbox",
        "-o",
        "lease.pdf",
    ];
    assert_eq!(work.run(&args).0, 0);
    let body = "It says \"the deed names the owner of the house\" [@lease, p. 1].\n\n\
        It says \"the landlord repairs the roof before the winter\" [@lease, p. 1].\n";
    work.write("memo.md", &format!("{META}{body}"));
    let (code, report) = work.report(&["--source", "lease.pdf"]);
    assert_eq!(code, 0, "{report}");
    assert_eq!(findings(&report), [("W_QUOTE_PLACE", "warning")]);
    let quotes = &report["citations"]["quotes"];
    assert_eq!(quotes[0]["verdict"], "wrong_place");
    assert_eq!(quotes[1]["place"], "correct");
}

#[test]
fn the_check_reads_standard_input() {
    let work = Work::new("stdin");
    let mut child = work
        .command(&["check", "-", "--citations"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let text = format!("{META}See [@leese].\n");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let (code, stdout, _) = texts(child.wait_with_output().unwrap());
    assert_eq!(code, 1);
    assert!(
        stdout.contains("the citation @leese is not in the bibliography"),
        "{stdout}"
    );
}

#[test]
fn a_source_needs_the_citation_check_and_a_file() {
    let work = Work::new("options");
    work.write("memo.md", META);
    let (code, stdout, stderr) = work.run(&["check", "memo.md", "--source", "lease.md"]);
    assert_eq!((code, stdout.as_str()), (6, ""));
    assert_eq!(stderr, "--source needs --citations.\n");
    let args = ["check", "memo.md", "--citations", "--source", "none.md"];
    let (code, _, stderr) = work.run(&args);
    assert_eq!(code, 1);
    assert!(stderr.contains("none.md"), "{stderr}");
}

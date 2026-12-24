//! Tests of `weavon diff --matrix`.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const FIRST: &str = "# 1 Payment\n\nThe buyer pays within 30 days.\n\n# 2 Liability\n\n\
    The seller is liable for damage.\n\n# 3 Term\n\nThe contract ends in 2030.\n";

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("matrix-{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let work = Self(folder);
        fs::write(work.0.join("a.md"), FIRST).unwrap();
        fs::write(work.0.join("b.md"), FIRST.replace("30 days", "60 days")).unwrap();
        let term = FIRST.find("# 3").unwrap();
        fs::write(work.0.join("c.md"), &FIRST[..term]).unwrap();
        work
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(args)
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
        (
            output.status.code().unwrap(),
            text(output.stdout),
            text(output.stderr),
        )
    }

    fn convert(&self, input: &str, output: &str) {
        let (code, _, stderr) = self.run(&[input, "--sandbox", "-s", "-o", output]);
        assert_eq!(code, 0, "{stderr}");
    }

    fn json(&self, inputs: &[&str]) -> Value {
        let (code, stdout, stderr) = self.run(&[&["diff", "--matrix", "--json"], inputs].concat());
        assert_eq!(code, 0, "{stderr}");
        serde_json::from_str(&stdout).unwrap()
    }
}

#[test]
fn the_same_clause_of_each_format_is_in_one_row() {
    let work = Work::new("formats");
    work.convert("b.md", "b.docx");
    work.convert("c.md", "c.html");
    let (code, text, _) = work.run(&["diff", "--matrix", "a.md", "b.docx", "c.html"]);
    assert_eq!(code, 0);
    let rows: Vec<Vec<&str>> = text
        .lines()
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(rows[0], ["Clause", "a.md", "b.docx", "c.html"]);
    assert_eq!(rows[2][..4], ["1", "Payment", "1", "1"]);
    assert!(rows[2][4].starts_with('('), "{text}");
    assert_eq!(rows[3], ["2", "Liability", "2", "2", "2"]);
    assert_eq!(rows[4], ["3", "Term", "3", "3"]);

    let report = work.json(&["a.md", "b.docx", "c.html"]);
    assert_eq!(report["schema"], "weavon-clause-matrix/1");
    assert_eq!(report["documents"], json!(["a.md", "b.docx", "c.html"]));
    let status = |row: usize, cell: usize| &report["rows"][row]["cells"][cell]["status"];
    assert_eq!(status(0, 1), "changed");
    assert_eq!(status(0, 2), "same");
    assert_eq!(report["rows"][2]["cells"][2], Value::Null);
    assert_eq!(report["pages"], json!([]));
}

#[test]
fn the_pages_of_pdf_files_have_their_changed_boxes() {
    let work = Work::new("pages");
    for name in ["a", "b"] {
        work.convert(&format!("{name}.md"), &format!("{name}.pdf"));
    }
    let report = work.json(&["a.pdf", "b.pdf", "a.pdf"]);
    let pages = report["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[1]["changes"], json!([]));
    let boxes = pages[0]["changes"][0]["boxes"].as_array().unwrap();
    assert_eq!(boxes.len(), 1, "{boxes:?}");
    assert_eq!(boxes[0]["kind"], "text");
    assert_eq!(boxes[0]["edits"], json!(["content"]));
    assert_eq!(boxes[0]["old"]["text"], "The buyer pays within 30 days.");
    assert_eq!(boxes[0]["new"]["text"], "The buyer pays within 60 days.");

    let (_, text, _) = work.run(&["diff", "--matrix", "a.pdf", "b.pdf"]);
    assert!(
        text.contains(
            "The pages of b.pdf differ from the pages of a.pdf:\n\n- Page 1: 1 changed\n"
        ),
        "{text}"
    );
}

#[test]
fn the_exit_code_tells_if_a_document_differs() {
    let work = Work::new("exit-code");
    let code = |inputs: &[&str]| {
        work.run(&[&["diff", "--matrix", "--exit-code"], inputs].concat())
            .0
    };
    assert_eq!(code(&["a.md", "a.md"]), 0);
    assert_eq!(code(&["a.md", "b.md"]), 1);
    assert_eq!(code(&["a.md", "c.md"]), 1);
    assert_eq!(code(&["c.md", "a.md"]), 1);
}

#[test]
fn the_output_can_be_a_document() {
    let work = Work::new("output");
    let base = ["diff", "--matrix", "a.md", "b.md", "-o"];
    assert_eq!(work.run(&[&base[..], &["m.docx"]].concat()).0, 0);
    let (_, text, _) = work.run(&["m.docx", "-t", "plain"]);
    assert!(text.contains("2 Liability"), "{text}");
    assert_eq!(work.run(&[&base[..], &["m.html", "-s"]].concat()).0, 0);
    let page = fs::read_to_string(work.0.join("m.html")).unwrap();
    assert!(page.contains("<th>b.md</th>"), "{page}");

    let (code, _, stderr) = work.run(&[&base[..], &["a.md"]].concat());
    assert_eq!(code, 6);
    assert_eq!(stderr, "The output would replace the input.\n");
    assert_eq!(fs::read_to_string(work.0.join("a.md")).unwrap(), FIRST);
}

#[test]
fn options_of_a_diff_of_two_documents_are_refused() {
    let work = Work::new("options");
    for args in [
        &["diff", "--matrix", "a.md"][..],
        &["diff", "--matrix", "a.md", "b.md", "--stats"],
        &["diff", "--matrix", "a.md", "b.md", "--author", "Ann"],
        &["diff", "--matrix", "a.md", "b.md", "--from-old", "rst"],
        &["diff", "--matrix", "a.md", "b.md", "-t", "criticmarkup"],
        &["diff", "a.md", "b.md", "c.md"],
    ] {
        let (code, stdout, stderr) = work.run(args);
        assert_eq!((code, stdout.as_str()), (6, ""), "{args:?}: {stderr}");
    }
}

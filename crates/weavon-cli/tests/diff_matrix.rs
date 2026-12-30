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

#[test]
fn all_permutations_give_each_pdf_pair_once() {
    let w = Work::new("permutations");
    for s in ["a", "b", "c"] {
        w.convert(&format!("{s}.md"), &format!("{s}.pdf"));
    }
    let names = ["a.pdf", "b.pdf", "c.pdf"];
    let expected = w.json(&names);
    assert_eq!(expected["pages"].as_array().unwrap().len(), 3);
    for permutation in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let order = permutation.map(|index| names[index]);
        assert_eq!(w.json(&order), expected);
        let (code, report, _) = w.run(&[&["diff", "pages", "--json"], &order[..]].concat());
        assert_eq!(code, 0);
        assert_eq!(
            serde_json::from_str::<Value>(&report).unwrap()["pages"],
            expected["pages"]
        );
    }
}

#[test]
fn internal_modification_dates_are_annotations_only() {
    let w = Work::new("dates");
    for name in ["a.md", "b.md"] {
        fs::write(
            w.0.join(name),
            format!("---\nmodified: 2025-01-02T03:04:05Z\n---\n\n{FIRST}"),
        )
        .unwrap();
    }
    let report = w.json(&["c.md", "b.md", "a.md"]);
    let dates = &report["versions"];
    assert_eq!(dates[0]["modified"], "2025-01-02T03:04:05Z");
    assert_eq!(dates[1]["modified"], dates[0]["modified"]);
    assert!(dates[2]["modified"].is_null());
    fs::write(w.0.join("c.md"), "---\nmodified: unknown\n---\n\nHello").unwrap();
    assert!(w.json(&["a.md", "c.md"])["versions"][1]["modified"].is_null());
}

#[test]
fn diff_matrix_and_pages_handle_25_distinct_large_lossless_images() {
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    let build_pdf = |word: &str| -> Vec<u8> {
        let count = 25usize;
        let kids: String = (0..count)
            .map(|i| format!("{} 0 R", 5 + 2 * i))
            .collect::<Vec<_>>()
            .join(" ");
        let p1_content_id = 5 + 2 * count;
        let other_content = b"q 100 0 0 100 50 50 cm /I Do Q";
        let p1_content =
            format!("BT /F1 12 Tf 20 20 Td ({word}) Tj ET q 100 0 0 100 50 50 cm /I Do Q");
        let mut objs: Vec<Vec<u8>> = vec![
            b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
            format!("<</Type/Pages/Count {count}/Kids[{kids}]>>").into_bytes(),
            b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_vec(),
            [
                format!("<</Length {}>>stream\n", other_content.len()).into_bytes(),
                other_content.to_vec(),
                b"\nendstream".to_vec(),
            ]
            .concat(),
        ];
        for i in 0..count {
            let cid = if i == 0 { p1_content_id } else { 4 };
            let img_id = 6 + 2 * i;
            objs.push(
                format!(
                    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]/Contents {cid} 0 R/Resources<</Font<</F1 3 0 R>>/XObject<</I {img_id} 0 R>>>>>>"
                )
                .into_bytes(),
            );
            let mut raw = Vec::with_capacity(3 * 1_000_000);
            let rgb = [i as u8, 0, 0];
            for _ in 0..1_000_000 {
                raw.extend_from_slice(&rgb);
            }
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(&raw).unwrap();
            let compressed = enc.finish().unwrap();
            objs.push(
                [
                    format!(
                        "<</Type/XObject/Subtype/Image/Width 1000/Height 1000/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/FlateDecode/Length {}>>stream\n",
                        compressed.len()
                    )
                    .into_bytes(),
                    compressed,
                    b"\nendstream".to_vec(),
                ]
                .concat(),
            );
        }
        objs.push(
            [
                format!("<</Length {}>>stream\n", p1_content.len()).into_bytes(),
                p1_content.into_bytes(),
                b"\nendstream".to_vec(),
            ]
            .concat(),
        );
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::with_capacity(objs.len());
        for (i, obj) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(obj);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for off in offs {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    };

    let work = Work::new("distinct-25-images");
    fs::write(work.0.join("m25-a.pdf"), build_pdf("Hello")).unwrap();
    fs::write(work.0.join("m25-b.pdf"), build_pdf("World")).unwrap();
    for args in [
        &["diff", "--matrix", "m25-a.pdf", "m25-a.pdf", "--exit-code"][..],
        &["diff", "pages", "m25-a.pdf", "m25-a.pdf", "--exit-code"][..],
    ] {
        let (code, _, stderr) = work.run(args);
        assert_eq!(code, 0, "{args:?}: {stderr}");
    }
    let (code, stdout, stderr) =
        work.run(&["diff", "--matrix", "m25-a.pdf", "m25-b.pdf", "--exit-code"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stdout.contains("Page 1: 1 changed"), "{stdout}");
}

//! Local Word review and native conversion predicates.
#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

const SOURCE: &str = "The first clause.\n\nThe second clause.\n";

struct Work(PathBuf);
impl Work {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("exchange-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.md"), SOURCE).unwrap();
        Self(dir)
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env("WEAVON_REVIEW_HOME", self.0.join("private"))
            .args(args)
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> Vec<u8> {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }
    fn send(&self) {
        self.ok(&["review", "send", "a.md", "-o", "return.docx"]);
    }
    fn rewrite(&self, from: &str, to: &str) {
        let input = fs::read(self.0.join("return.docx")).unwrap();
        let mut doc = Archive::open(&input, ArchiveLimits::default()).unwrap();
        let names: Vec<_> = doc.entry_names().into_iter().map(str::to_owned).collect();
        let mut writer = ArchiveWriter::new();
        for (index, name) in names.iter().enumerate() {
            let mut data = doc.read_index(index).unwrap();
            if name == "word/document.xml" {
                let xml = String::from_utf8(data).unwrap();
                assert!(xml.contains(from));
                data = xml
                    .replacen(from, to, 1)
                    .replace("One more premise.", "Another fruit.")
                    .into_bytes();
            }
            writer.write_deflated(name, &data).unwrap();
        }
        fs::write(self.0.join("changed.docx"), writer.finish().unwrap()).unwrap();
    }
    fn refuses(&self, file: &str) {
        let output = self.run(&["review", "pull", file, "-o", "bad.md"]);
        assert!(!output.status.success());
        assert!(!self.0.join("bad.md").exists());
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn repeated_pull_and_canonical_import_preserve_the_local_source() {
    let work = Work::new("repeat");
    work.send();
    assert_eq!(
        work.ok(&["review", "pull", "return.docx"]),
        SOURCE.as_bytes()
    );
    work.rewrite("first", "amended");
    for command in [["review", "pull"], ["diff", "--import-review"]] {
        assert_eq!(
            work.ok(&[command[0], command[1], "changed.docx"]),
            SOURCE.replace("first", "amended").as_bytes()
        );
    }
    assert_eq!(fs::read(work.0.join("a.md")).unwrap(), SOURCE.as_bytes());
    work.ok(&["review", "remove", "changed.docx", "-o", "clean.docx"]);
    work.refuses("clean.docx");
}

#[test]
fn no_pull_from_a_stale_missing_or_modified_local_manifest() {
    let work = Work::new("manifest");
    work.send();
    let source = work.0.join("a.md");
    fs::write(&source, "Local revision").unwrap();
    work.refuses("return.docx");
    assert_eq!(fs::read(&source).unwrap(), b"Local revision");
    fs::write(&source, SOURCE).unwrap();
    let entry = fs::read_dir(work.0.join("private"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let manifest = entry.join("manifest.json");
    let mut bytes = fs::read(&manifest).unwrap();
    bytes.push(b' ');
    fs::write(&manifest, bytes).unwrap();
    work.refuses("return.docx");
    fs::remove_file(&manifest).unwrap();
    work.refuses("return.docx");
}

#[test]
fn source_math_labels_precede_destination_checks() {
    let work = Work::new("access");
    fs::write(work.0.join("formula.md"), "Let $x^2 + 1$ be positive.").unwrap();
    work.ok(&["--accessible", "formula.md", "-o", "math.html"]);
    let html = fs::read_to_string(work.0.join("math.html")).unwrap();
    assert!(html.contains("<math") && html.contains("aria-label=\"x squared plus 1\""));
    work.ok(&["--accessible", "formula.md", "-o", "math.pdf"]);
    let pdf = fs::read(work.0.join("math.pdf")).unwrap();
    work.ok(&["check", "access", "math.pdf"]);
    assert_eq!(fs::read(work.0.join("math.pdf")).unwrap(), pdf);
    for (policy, status) in [("kdp", 1), ("factur-x", 2), ("no-such-destination", 4)] {
        let run = work.run(&[
            "--accessible",
            "--for",
            policy,
            "formula.md",
            "-o",
            "out.pdf",
        ]);
        assert_eq!(
            run.status.code(),
            Some(status),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(!work.0.join("out.pdf").exists());
    }
}

#[test]
fn exported_numbers_and_checked_numbers_are_the_same_graph() {
    let work = Work::new("truth");
    fs::write(
        work.0.join("table.md"),
        "| Item | USD |\n|---|---:|\n| North | 10 |\n| South | 20 |\n| Total | 32 |\n",
    )
    .unwrap();
    let numbers = work.ok(&["extract", "numbers", "table.md"]);
    let checked = work.run(&["check", "truth", "table.md"]);
    assert_eq!(checked.stdout, numbers);
    let graph: serde_json::Value = serde_json::from_slice(&numbers).unwrap();
    assert_eq!(graph["quantities"].as_array().unwrap().len(), 3);
    let cells: serde_json::Value =
        serde_json::from_slice(&work.ok(&["extract", "--format", "json", "table.md"])).unwrap();
    assert!(
        cells["cells"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["quote"] == "10" && !v["unit"].is_null() && v["locator"].is_string())
    );
}

#[test]
fn unrelated_text_and_ambiguous_duplicates_cannot_replace_the_source() {
    for (name, source, from, to) in [
        (
            "unrelated",
            "A key premise.\n\nOne more premise.\n",
            "A key premise.",
            "An orange.",
        ),
        (
            "duplicate",
            "A repeated paragraph.\n\nA repeated paragraph.\n",
            "repeated",
            "different",
        ),
    ] {
        let work = Work::new(name);
        fs::write(work.0.join("a.md"), source).unwrap();
        work.send();
        work.rewrite(from, to);
        work.refuses("changed.docx");
        assert_eq!(fs::read(work.0.join("a.md")).unwrap(), source.as_bytes());
    }
}

#[test]
fn the_review_uses_a_free_part_and_removal_keeps_unrelated_custom_xml() {
    let work = Work::new("existing-xml");
    work.ok(&["a.md", "-o", "base.docx"]);
    let original = fs::read(work.0.join("base.docx")).unwrap();
    let mut doc = Archive::open(&original, ArchiveLimits::default()).unwrap();
    let names: Vec<_> = doc.entry_names().into_iter().map(str::to_owned).collect();
    let mut writer = ArchiveWriter::new();
    for (i, name) in names.iter().enumerate() {
        writer
            .write_deflated(name, &doc.read_index(i).unwrap())
            .unwrap();
    }
    let private = b"<record>keep this part</record>";
    writer
        .write_deflated("customXml/item1.xml", private)
        .unwrap();
    let word = writer.finish().unwrap();
    fs::write(work.0.join("input.docx"), &word).unwrap();
    work.ok(&["review", "send", "input.docx", "-o", "review.docx"]);
    work.ok(&["review", "list", "review.docx"]);
    assert_eq!(
        work.ok(&["review", "pull", "review.docx", "-o", "copy.docx"]),
        b""
    );
    assert_eq!(fs::read(work.0.join("copy.docx")).unwrap(), word);
    work.ok(&["review", "remove", "review.docx", "-o", "clean.docx"]);
    let clean = fs::read(work.0.join("clean.docx")).unwrap();
    let mut doc = Archive::open(&clean, ArchiveLimits::default()).unwrap();
    assert_eq!(doc.read("customXml/item1.xml").unwrap().unwrap(), private);
    assert!(doc.read("customXml/item2.xml").unwrap().is_none());
}

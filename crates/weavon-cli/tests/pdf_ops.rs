//! Tests of the PDF subcommands and the structure of assembled PDF/UA files.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use weavon::byte_source::SliceSource;
use weavon::shared::sha256_hex;
use weavon_cos::{CosDoc, CosLimits, extract_pages, merge_documents};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("weavon-pdf-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let work = Self(dir);
        work.write("input.md", b"---\ntitle: Tagged pages\nlang: en\n---\n\n# Heading\n\nRead [the link](https://example.org/).\n");
        work.ok(&[
            "input.md",
            "--pdf-engine=embedded",
            "--pdf-standard=pdfua-1",
            "--pdf-check=pdfua-1",
            "-o",
            "input.pdf",
        ]);
        work
    }

    fn write(&self, name: &str, data: &[u8]) {
        fs::write(self.0.join(name), data).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let result = self.run(args);
        assert!(
            result.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout)
            .unwrap()
            .replace("\r\n", "\n")
    }

    fn fails(&self, args: &[&str]) -> String {
        let result = self.run(args);
        assert!(!result.status.success(), "{args:?}");
        assert!(result.stdout.is_empty());
        String::from_utf8(result.stderr)
            .unwrap()
            .replace("\r\n", "\n")
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn pdf_info_reports_the_revision_and_never_writes() {
    let work = Work::new("info");
    let bytes = work.read("input.pdf");
    let hash = sha256_hex(&bytes);
    let expected = format!(
        "PDF 1.7\nPages: 1\nBytes: {}\nSHA-256: {hash}\nTitle: Tagged pages\n\
         Creator: Weavon\nProducer: Weavon Embedded PDF Engine\n",
        bytes.len()
    );
    assert_eq!(work.ok(&["pdf", "info", "input.pdf"]), expected);
    assert_eq!(
        work.ok(&["pdf", "info", "input.pdf", "--expect-sha256", &hash]),
        expected
    );
    assert_eq!(
        work.ok(&[
            "pdf",
            "info",
            "input.pdf",
            &format!("--expect-sha256={hash}")
        ]),
        expected
    );
    let stale = [
        "pdf",
        "info",
        "input.pdf",
        "--expect-sha256",
        &"0".repeat(64),
    ];
    assert_eq!(
        error(&work, &stale, 4),
        "The SHA-256 digest does not match the file.\n"
    );
    work.fails(&["pdf", "info", "input.pdf", "--in-place"]);
    work.fails(&["pdf", "info", "input.pdf", "-o", "copy.pdf"]);
    assert_eq!(
        error(&work, &["pdf", "info", "input.md"], 4),
        "The file has no PDF header.\n"
    );
    work.write("bad.pdf", b"%PDF-1.7\nstartxref\n0\n%%EOF\n");
    work.fails(&["pdf", "info", "bad.pdf"]);
    work.fails(&["pdf", "info", "."]);
    work.fails(&["pdf", "invalid", "input.pdf"]);
    assert!(!work.0.join("copy.pdf").exists());
    assert_eq!(bytes, work.read("input.pdf"));
    assert!(work.ok(&["help", "changing"]).contains("    pdf info "));
    assert!(work.ok(&["help", "pdf"]).contains("weavon pdf info FILE"));
    assert_eq!(work.ok(&["help", "pdf"]), work.ok(&["pdf", "--help"]));
    work.write("pdf", b"Ordinary input\n");
    assert_eq!(
        work.ok(&["--compat=pandoc", "-f", "markdown", "-t", "plain", "pdf"]),
        "Ordinary input\n"
    );
}

/// Regression: `pdf info` did not show the document information.
#[test]
fn pdf_info_shows_the_document_information() {
    let work = Work::new("info-fields");
    work.write("r.md", b"---\ntitle: Report\nauthor: Ada\n---\n\nText.\n");
    work.ok(&["r.md", "-o", "r.pdf"]);
    let info = work.ok(&["pdf", "info", "r.pdf"]);
    assert!(info.starts_with("PDF 1."), "{info}");
    assert!(
        info.ends_with(
            "Title: Report\nAuthor: Ada\nCreator: Weavon\nProducer: Weavon Embedded PDF Engine\n"
        ),
        "{info}"
    );
    let json = work.ok(&["pdf", "info", "r.pdf", "--json"]);
    assert!(
        json.contains(r#""info":{"Title":"Report","Author":"Ada","#),
        "{json}"
    );
}

fn strict() -> CosLimits {
    CosLimits {
        max_repair_len: 0,
        ..CosLimits::default()
    }
}

fn check_ua(bytes: &[u8]) {
    let report = check_pdf_compliance(bytes, ComplianceStandard::PdfUa1);
    assert!(report.passed, "{}", report.format_human());
}

#[test]
fn real_pdfua_pages_pass_after_merge_reorder_and_extraction() {
    let work = Work::new("ua");
    let bytes = work.read("input.pdf");
    check_ua(&bytes);
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, strict()).unwrap();
    let mut merged = Vec::new();
    merge_documents(&[&doc, &doc], &strict(), &mut merged).unwrap();
    check_ua(&merged);
    let source = SliceSource(merged);
    let doc = CosDoc::open(&source, strict()).unwrap();
    for range in ["2,1", "2"] {
        let mut result = Vec::new();
        extract_pages(&doc, &range.parse().unwrap(), &mut result).unwrap();
        check_ua(&result);
    }
}

#[cfg(feature = "pdf-edit")]
#[test]
fn edits_preserve_bytes_and_require_a_current_revision_to_replace() {
    let work = Work::new("edits");
    let bytes = work.read("input.pdf");
    let hash = sha256_hex(&bytes);
    for extra in [
        &["--in-place"][..],
        &["--in-place", "--expect-sha256", &"0".repeat(64)],
        &["--in-place", "--expect-sha256", &hash, "-o", "other.pdf"],
        &["--expect-sha256", "bad"],
        &["-o", "input.pdf"],
        &["--pages", "2"],
    ] {
        let mut args = vec!["pdf", "rotate", "input.pdf", "90"];
        args.extend(extra);
        work.fails(&args);
        assert_eq!(work.read("input.pdf"), bytes);
        assert!(!work.0.join("other.pdf").exists());
        assert!(!work.0.join("input.edited.pdf").exists());
    }
    work.fails(&["pdf", "rotate", "input.pdf", "45"]);
    work.fails(&["pdf", "crop", "input.pdf", "0", "0", "0", "0"]);
    work.fails(&["pdf", "set-info", "input.pdf", "Bad", "name"]);
    work.ok(&["pdf", "rotate", "input.pdf", "90", "--pages", "1"]);
    assert_eq!(work.read("input.pdf"), bytes);
    let rotated = work.read("input.edited.pdf");
    assert!(rotated.starts_with(&bytes));
    let source = SliceSource(&rotated);
    let doc = CosDoc::open(&source, strict()).unwrap();
    assert_eq!(doc.pages().unwrap()[0].dict.get_int(b"Rotate"), Some(90));
    work.fails(&["pdf", "rotate", "input.pdf", "180"]);
    assert_eq!(work.read("input.edited.pdf"), rotated);
    work.ok(&[
        "pdf",
        "crop",
        "input.pdf",
        "10",
        "20",
        "200",
        "300",
        "-o",
        "crop.pdf",
    ]);
    let source = SliceSource(work.read("crop.pdf"));
    let doc = CosDoc::open(&source, strict()).unwrap();
    let pages = doc.pages().unwrap();
    let rect = pages[0].get(b"CropBox").unwrap().as_array().unwrap();
    assert_eq!(
        rect.iter()
            .filter_map(weavon_cos::Object::as_int)
            .collect::<Vec<_>>(),
        [10, 20, 200, 300]
    );
    let args = [
        "pdf",
        "set-info",
        "input.pdf",
        "Title",
        "Café",
        "--in-place",
        "--expect-sha256",
        &hash,
    ];
    work.ok(&args);
    let updated = work.read("input.pdf");
    assert!(updated.starts_with(&bytes));
    assert_eq!(work.read(&format!("input.{hash}.undo")), bytes);
    let source = SliceSource(&updated);
    let doc = CosDoc::open(&source, strict()).unwrap();
    let info = doc.get_object(doc.info().unwrap()).unwrap();
    assert_eq!(
        info.dict()
            .unwrap()
            .get(b"Title")
            .unwrap()
            .as_string()
            .unwrap()
            .to_text(),
        "Café"
    );
    work.fails(&args);
    assert_eq!(work.read("input.pdf"), updated);
    assert!(
        !fs::read_dir(&work.0).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp"))
    );
}

#[cfg(all(unix, feature = "pdf-edit"))]
#[test]
fn edits_preserve_permissions_and_keep_the_undo_copy_private() {
    use std::os::unix::fs::PermissionsExt;

    let work = Work::new("permissions");
    let input = work.0.join("input.pdf");
    let hash = sha256_hex(&work.read("input.pdf"));
    let undo = input.with_extension(format!("{hash}.undo"));
    fs::set_permissions(&input, fs::Permissions::from_mode(0o644)).unwrap();

    work.ok(&["pdf", "set-info", "input.pdf", "Title", "New"]);
    work.ok(&[
        "pdf",
        "set-info",
        "input.pdf",
        "Title",
        "New",
        "-o",
        "out.pdf",
    ]);
    for name in ["input.edited.pdf", "out.pdf"] {
        let permissions = work.0.join(name).metadata().unwrap().permissions();
        assert_eq!(permissions.mode() & 0o7777, 0o644, "{name}");
    }

    work.ok(&[
        "pdf",
        "set-info",
        "input.pdf",
        "Title",
        "Changed",
        "--in-place",
        "--expect-sha256",
        &hash,
    ]);

    assert_eq!(
        undo.metadata().unwrap().permissions().mode() & 0o7777,
        0o600
    );
    assert_eq!(
        input.metadata().unwrap().permissions().mode() & 0o7777,
        0o644
    );
}

#[cfg(feature = "pdf-edit")]
#[test]
fn an_in_place_edit_stops_while_another_edit_holds_the_lock() {
    let work = Work::new("lock");
    let bytes = work.read("input.pdf");
    let hash = sha256_hex(&bytes);
    let args = [
        "pdf",
        "set-info",
        "input.pdf",
        "Title",
        "Locked",
        "--in-place",
        "--expect-sha256",
        &hash,
    ];
    let lock = work.0.join(".input.pdf.weavon.lock");
    let undo = work.0.join(format!("input.{hash}.undo"));
    work.write(".input.pdf.weavon.lock", b"held");
    let error = work.fails(&args);
    assert!(error.contains(".input.pdf.weavon.lock"), "{error}");
    assert_eq!(work.read("input.pdf"), bytes);
    assert_eq!(work.read(".input.pdf.weavon.lock"), b"held");
    assert!(!undo.exists());
    fs::remove_file(&lock).unwrap();
    fs::create_dir(&undo).unwrap();
    work.fails(&args);
    assert!(!lock.exists());
    assert_eq!(work.read("input.pdf"), bytes);
    fs::remove_dir(&undo).unwrap();
    work.ok(&args);
    assert!(!lock.exists());
    assert_eq!(fs::read(&undo).unwrap(), bytes);
    assert!(work.read("input.pdf").starts_with(&bytes));
    assert!(
        !fs::read_dir(&work.0).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp"))
    );
}

#[cfg(feature = "pdf-edit")]
#[test]
fn page_operations_keep_tags_and_follow_the_requested_order() {
    let work = Work::new("pages");
    let saved = work.ok(&[
        "pdf",
        "rotate",
        "input.pdf",
        "180",
        "-o",
        "other.pdf",
        "--json",
    ]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&saved).unwrap(),
        serde_json::json!({"schema":"weavon.pdf.rotate","schema_version":"1.0","status":"written"})
    );
    let merge = ["pdf", "merge", "input.pdf", "other.pdf", "-o", "pair.pdf"];
    work.ok(&merge);
    let pair = work.read("pair.pdf");
    work.ok(&merge);
    assert_eq!(work.read("pair.pdf"), pair);
    let changed = [
        "pdf",
        "merge",
        "other.pdf",
        "input.pdf",
        "-o",
        "pair.pdf",
        "--json",
    ];
    let out = work.run(&changed);
    assert_eq!(out.status.code(), Some(4));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["code"], "E_EXISTS");
    assert_eq!(work.read("pair.pdf"), pair);
    work.fails(&["pdf", "reorder", "pair.pdf", "2", "-o", "bad.pdf"]);
    work.fails(&["pdf", "extract", "pair.pdf", "3", "-o", "bad.pdf"]);
    assert!(!work.0.join("bad.pdf").exists());
    work.ok(&["pdf", "reorder", "pair.pdf", "2,1", "-o", "reordered.pdf"]);
    work.ok(&["pdf", "extract", "reordered.pdf", "1", "-o", "single.pdf"]);
    for (name, count, rotation) in [
        ("pair.pdf", 2, 0),
        ("reordered.pdf", 2, 180),
        ("single.pdf", 1, 180),
    ] {
        let bytes = work.read(name);
        check_ua(&bytes);
        let source = SliceSource(bytes);
        let doc = CosDoc::open(&source, strict()).unwrap();
        let pages = doc.pages().unwrap();
        assert_eq!(pages.len(), count);
        assert_eq!(pages[0].dict.get_int(b"Rotate").unwrap_or(0), rotation);
    }
    let mut damaged = work.read("input.pdf");
    let end = damaged.windows(9).rposition(|w| w == b"startxref").unwrap();
    damaged.truncate(end);
    work.write("damaged.pdf", &damaged);
    work.ok(&["pdf", "repair", "damaged.pdf", "-o", "fixed.pdf"]);
    check_ua(&work.read("fixed.pdf"));
    assert_eq!(work.read("damaged.pdf"), damaged);
}

#[cfg(feature = "pdf-edit")]
#[test]
fn reorder_appends_an_update_that_lists_the_same_pages() {
    let work = Work::new("reorder");
    work.ok(&["pdf", "merge", "input.pdf", "input.pdf", "-o", "pair.pdf"]);
    let pair = work.read("pair.pdf");
    work.ok(&["pdf", "reorder", "pair.pdf", "2,1", "-o", "swapped.pdf"]);
    let swapped = work.read("swapped.pdf");
    assert!(swapped.starts_with(&pair));
    check_ua(&swapped);
    let pages = |bytes: &[u8]| {
        let source = SliceSource(bytes);
        let doc = CosDoc::open(&source, strict()).unwrap();
        let refs: Vec<_> = doc.pages().unwrap().iter().map(|page| page.r).collect();
        refs
    };
    let mut order = pages(&pair);
    order.reverse();
    assert_eq!(pages(&swapped), order);
    work.fails(&["pdf", "reorder", "pair.pdf", "2", "-o", "bad.pdf"]);
    assert!(!work.0.join("bad.pdf").exists());
}

#[cfg(feature = "pdf-edit")]
#[test]
fn a_stamp_keeps_a_pdfua_file_valid_and_poppler_reads_its_text() {
    let work = Work::new("stamp-ua");
    work.ok(&[
        "input.md",
        "--pdf-engine=embedded",
        "--pdf-standard=pdfua-1",
        "-V",
        "pagestyle=empty",
        "-o",
        "input.pdf",
    ]);
    check_ua(&work.read("input.pdf"));
    for position in ["center", "diagonal", "footer"] {
        let args = [
            "pdf",
            "stamp",
            "input.pdf",
            "--text",
            "Draft 7",
            "--position",
            position,
            "--opacity",
            "0.5",
            "-o",
            "stamped.pdf",
        ];
        work.ok(&args);
        check_ua(&work.read("stamped.pdf"));
        let poppler = |tool: &str| {
            Command::new(tool)
                .current_dir(&work.0)
                .args(["stamped.pdf", "-"])
                .output()
                .ok()
                .filter(|run| run.status.success())
                .map(|run| String::from_utf8_lossy(&run.stdout).into_owned())
        };
        if let Some(text) = poppler("pdftotext") {
            let letters: String = text.split_whitespace().collect();
            assert!(letters.contains("Draft7"), "{text:?}");
        }
        fs::remove_file(work.0.join("stamped.pdf")).unwrap();
    }
    let args = [
        "pdf",
        "stamp",
        "input.pdf",
        "--text",
        "Draft \u{10FFFD}",
        "-o",
        "stamped.pdf",
    ];
    assert_eq!(
        error(&work, &args, 4),
        "No installed font has a glyph for each character of the stamp text. Install the font pack of its script with `weavon setup --fonts`, or a system font that has it.\n"
    );
    assert!(!work.0.join("stamped.pdf").exists());
}

#[cfg(feature = "pdf-edit")]
const LOCKED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../weavon-pdf/tests/fixtures/encrypted/aes-128.pdf"
);

fn error(work: &Work, args: &[&str], code: i32) -> String {
    let result = work.run(args);
    assert_eq!(result.status.code(), Some(code), "{args:?}");
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(!stderr.contains("Error producing PDF"), "{stderr}");
    stderr.replace("\r\n", "\n")
}

#[cfg(feature = "pdf-edit")]
#[test]
fn pdf_failures_are_plain_sentences_that_name_the_cause() {
    let work = Work::new("errors");
    work.write("locked.pdf", &fs::read(LOCKED).unwrap());
    work.write("junk.pdf", b"junk");
    let edits: [&[&str]; 11] = [
        &["rotate", "locked.pdf", "90"],
        &["crop", "locked.pdf", "0", "0", "10", "10"],
        &["set-info", "locked.pdf", "Title", "Text"],
        &["extract", "locked.pdf", "1"],
        &["reorder", "locked.pdf", "1"],
        &["merge", "input.pdf", "locked.pdf"],
        &["repair", "locked.pdf"],
        &["fill", "locked.pdf", "--flatten"],
        &["stamp", "locked.pdf", "--text", "Draft"],
        &["optimize", "locked.pdf"],
        &["redact", "locked.pdf", "--term", "Heading"],
    ];
    let locked = "Cannot open locked.pdf because the PDF is encrypted.\n";
    for edit in edits {
        let args = [&["pdf"], edit, &["-o", "out.pdf"]].concat();
        assert_eq!(error(&work, &args, 4), locked, "{args:?}");
    }
    assert_eq!(error(&work, &["pdf", "forms", "locked.pdf"], 4), locked);
    assert_eq!(
        error(
            &work,
            &["pdf", "verify-redaction", "locked.pdf", "--term", "a"],
            4
        ),
        "Cannot check locked.pdf because the PDF is encrypted.\n"
    );
    assert_eq!(
        error(
            &work,
            &["pdf", "rotate", "junk.pdf", "90", "-o", "out.pdf"],
            4
        ),
        "Cannot open junk.pdf because the PDF is malformed at byte 0 \
         (the first 1024 bytes have no %PDF-x.y header).\n"
    );
    assert_eq!(
        error(
            &work,
            &["pdf", "extract", "input.pdf", "0", "-o", "out.pdf"],
            6
        ),
        "The page list has page 0, and pages start at 1.\n"
    );
    let past = error(
        &work,
        &["pdf", "extract", "input.pdf", "3", "-o", "out.pdf"],
        4,
    );
    assert!(
        past.starts_with("The page list does not fit the document ("),
        "{past}"
    );
    let folder = error(
        &work,
        &["pdf", "rotate", "input.pdf", "90", "-o", "no/out.pdf"],
        1,
    );
    assert_eq!(folder, "error: cannot write no/out.pdf: no such folder\n");
    assert!(!work.0.join("out.pdf").exists());
}

#[cfg(feature = "pdf-edit")]
#[test]
fn a_bad_argument_gets_one_line_that_names_it() {
    let work = Work::new("usage");
    for (args, named) in [
        (&["rotate", "input.pdf", "45"][..], "45"),
        (&["crop", "input.pdf", "nan", "0", "1", "1"], "nan"),
        (&["crop", "input.pdf", "0", "0", "0", "1"], "crop box"),
        (&["set-info", "input.pdf", "Foo", "bar"], "Foo"),
        (&["stamp", "input.pdf", "--text", ""], "--text"),
        (
            &["stamp", "input.pdf", "--text", "Draft", "--size", "big"],
            "big",
        ),
        (&["rotate", "input.pdf", "90", "--color", "red"], "--color"),
    ] {
        let full = [&["pdf"], args, &["-o", "out.pdf"]].concat();
        let stderr = error(&work, &full, 6);
        assert_eq!(stderr.lines().count(), 1, "{full:?}: {stderr}");
        assert!(stderr.contains(named), "{full:?}: {stderr}");
    }
    assert!(!work.0.join("out.pdf").exists());
}

#[cfg(unix)]
#[test]
fn info_refuses_a_symbolic_link() {
    let work = Work::new("symlink");
    std::os::unix::fs::symlink("input.pdf", work.0.join("link.pdf")).unwrap();
    let want = "error: cannot read link.pdf: it is a symbolic link. Give the path of the file.\n";
    assert_eq!(error(&work, &["pdf", "info", "link.pdf"], 1), want);
    #[cfg(feature = "pdf-edit")]
    {
        let hash = sha256_hex(&work.read("input.pdf"));
        let in_place = [
            "pdf",
            "rotate",
            "link.pdf",
            "90",
            "--in-place",
            "--expect-sha256",
            &hash,
        ];
        assert_eq!(error(&work, &in_place, 1), want);
        let taken = error(
            &work,
            &["pdf", "rotate", "input.pdf", "90", "-o", "link.pdf"],
            4,
        );
        assert!(taken.contains("link.pdf exists."), "{taken}");
    }
}

#[test]
fn info_writes_the_facts_as_json() {
    let work = Work::new("info-json");
    let data = work.read("input.pdf");
    let text = work.ok(&["pdf", "info", "input.pdf", "--json"]);
    let facts: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        facts,
        serde_json::json!({
            "schema": "weavon.pdf.info",
            "schema_version": 1,
            "pdf_version": "1.7",
            "pages": 1,
            "bytes": data.len(),
            "sha256": sha256_hex(&data),
            "info": {
                "Title": "Tagged pages",
                "Creator": "Weavon",
                "Producer": "Weavon Embedded PDF Engine",
            },
        })
    );
}

#[test]
fn a_missing_file_gives_an_input_error_with_its_path() {
    let work = Work::new("missing");
    let record = |args: &[&str]| -> serde_json::Value {
        let out = work.run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        serde_json::from_slice(&out.stderr).unwrap()
    };
    let found = record(&["pdf", "info", "absent.pdf", "--json"]);
    assert_eq!(found["code"], "E_INPUT");
    assert_eq!(found["address"], "absent.pdf");
    assert_eq!(
        found["message"],
        "error: cannot read absent.pdf: no such file"
    );
    #[cfg(feature = "pdf-edit")]
    {
        let found = record(&["pdf", "rotate", "absent.pdf", "90", "--json"]);
        assert_eq!(found["code"], "E_INPUT");
        let found = record(&[
            "pdf",
            "rotate",
            "input.pdf",
            "90",
            "-o",
            "no/a.pdf",
            "--json",
        ]);
        assert_eq!(found["code"], "E_OUTPUT");
        assert_eq!(found["address"], "no/a.pdf");
        assert_eq!(
            found["message"],
            "error: cannot write no/a.pdf: no such folder"
        );
        work.ok(&["pdf", "rotate", "input.pdf", "90"]);
        let saved = work.read("input.edited.pdf");
        work.ok(&["pdf", "rotate", "input.pdf", "90", "--json"]);
        let conflict = work.run(&["pdf", "rotate", "input.pdf", "180", "--json"]);
        assert_eq!(conflict.status.code(), Some(4));
        let error: serde_json::Value = serde_json::from_slice(&conflict.stderr).unwrap();
        assert_eq!(error["code"], "E_EXISTS");
        assert_eq!(saved, work.read("input.edited.pdf"));
    }
}

#[cfg(feature = "pdf-edit")]
#[test]
fn crop_refuses_a_box_with_its_corners_in_the_wrong_order() {
    let work = Work::new("crop-order");
    for corners in [
        ["500", "100", "100", "500"],
        ["100", "500", "500", "100"],
        ["100", "100", "100", "500"],
    ] {
        let args = [
            &["pdf", "crop", "input.pdf"],
            &corners[..],
            &["-o", "out.pdf"],
        ]
        .concat();
        let text = error(&work, &args, 6);
        assert!(text.contains("LEFT must be less than RIGHT"), "{text}");
        assert!(!work.0.join("out.pdf").exists());
    }
    work.ok(&[
        "pdf",
        "crop",
        "input.pdf",
        "100",
        "100",
        "500",
        "500",
        "-o",
        "out.pdf",
    ]);
}

#[cfg(feature = "pdf-edit")]
fn emptied_pages(input: &[u8]) -> Vec<u8> {
    use weavon_cos::{Dict, IncrementalWriter, Object};
    let source = SliceSource(input);
    let doc = CosDoc::open(&source, strict()).unwrap();
    let mut writer = IncrementalWriter::new(&doc).unwrap();
    for page in doc.pages().unwrap() {
        let mut dict = page.dict.clone();
        let empty = writer.add_stream(Dict::new(), Vec::new());
        dict.insert("Contents", Object::Ref(empty));
        writer.set_object(page.r, Object::Dict(dict));
    }
    let mut updated = Vec::new();
    writer.write_to(&mut updated).unwrap();
    updated
}

#[cfg(feature = "pdf-edit")]
#[test]
fn verify_redaction_reads_the_page_text_of_an_earlier_revision() {
    let work = Work::new("earlier");
    work.write("input.md", b"Project codename is HYPERION_VAULT_9941.\n");
    work.ok(&["input.md", "--pdf-engine=embedded", "-o", "input.pdf"]);
    work.write("updated.pdf", &emptied_pages(&work.read("input.pdf")));
    let verify = |term| ["pdf", "verify-redaction", "updated.pdf", "--term", term];
    let found = work.fails(&verify("HYPERION_VAULT_9941"));
    assert!(
        found.contains("Term 1 remains in the data of stream"),
        "{found}"
    );
    assert!(!found.contains("could not be checked"), "{found}");
    work.ok(&verify("HYPERION_VAULT_9942"));
}

#[cfg(feature = "pdf-edit")]
#[test]
fn redact_keeps_the_text_of_a_font_when_the_term_is_a_word_of_its_map() {
    let work = Work::new("map");
    for (term, output) in [("range", "range.pdf"), ("char", "char.pdf")] {
        let out = work.run(&[
            "pdf",
            "redact",
            "input.pdf",
            "--term",
            term,
            "-o",
            output,
            "--json",
        ]);
        assert_eq!(out.status.code(), Some(4));
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["code"], "E_NO_MATCH");
        assert!(!work.0.join(output).exists());
    }
}

/// Returns a PDF file with the `/Prev` offset of its own cross-reference
/// table in the trailer.
#[cfg(feature = "pdf-edit")]
fn pdf_with_prev_cycle(pages: &str, contents: &str) -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        pages,
        &format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents {contents} >>"),
        "<< /Length 3 >>\nstream\nq Q\nendstream",
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut rows = String::new();
    for (number, object) in (1..).zip(objects) {
        rows.push_str(&format!("{:010} 00000 n \n", out.len()));
        out.extend(format!("{number} 0 obj\n{object}\nendobj\n").bytes());
    }
    let xref = out.len();
    out.extend(
        format!(
            "xref\n0 5\n0000000000 65535 f \n{rows}trailer\n<< /Size 5 /Root 1 0 R /Prev {xref} >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .bytes(),
    );
    out
}

#[cfg(feature = "pdf-edit")]
#[test]
fn a_failed_repair_names_the_failed_check_and_the_damage() {
    let work = Work::new("repair-cause");
    let one = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>";
    work.write("sound.pdf", &pdf_with_prev_cycle(one, "4 0 R"));
    work.ok(&["pdf", "repair", "sound.pdf", "-o", "fixed.pdf"]);
    work.ok(&["pdf", "info", "fixed.pdf"]);

    for (pages, contents, check) in [
        (
            one,
            "42",
            "a page has a /Contents entry that is not a stream",
        ),
        (
            "<< /Type /Pages /Kids [] /Count 0 >>",
            "4 0 R",
            "it has no pages",
        ),
    ] {
        work.write("broken.pdf", &pdf_with_prev_cycle(pages, contents));
        let stderr = error(&work, &["pdf", "repair", "broken.pdf", "-o", "out.pdf"], 4);
        assert!(
            stderr.starts_with(&format!(
                "The edited PDF did not pass verification because {check}.\n\
                 The input is damaged because the PDF is malformed at byte "
            )) && stderr
                .ends_with("(the /Prev chain comes back to a section that it read before).\n"),
            "{stderr}"
        );
        assert!(!work.0.join("out.pdf").exists());
    }
}

#[cfg(feature = "pdf-edit")]
#[test]
fn a_stamp_outside_the_page_limits_is_refused() {
    let work = Work::new("stamp-limits");
    for (option, value, cause) in [
        (
            "--size",
            "1e300",
            "the font size is not from 0.0001 to 14400 points",
        ),
        (
            "--position",
            "1e300,0",
            "the position is not from -14400 to 14400 points",
        ),
    ] {
        let args = [
            "pdf",
            "stamp",
            "input.pdf",
            "--text",
            "Draft",
            option,
            value,
            "-o",
            "out.pdf",
        ];
        assert_eq!(
            error(&work, &args, 4),
            format!("The argument is not valid ({cause}).\n")
        );
        assert!(!work.0.join("out.pdf").exists());
    }
}

#[cfg(all(unix, feature = "pdf-edit"))]
#[test]
fn an_in_place_edit_names_the_path_that_blocks_it() {
    use std::os::unix::fs::PermissionsExt;

    let work = Work::new("blocked");
    let bytes = work.read("input.pdf");
    let hash = sha256_hex(&bytes);
    let undo = format!("input.{hash}.undo");
    let edit = ["pdf", "set-info", "input.pdf", "Title", "New"];
    let mut args = edit.to_vec();
    args.extend(["--in-place", "--expect-sha256", &hash]);

    work.write(".input.pdf.weavon.lock", b"held");
    assert_eq!(
        error(&work, &args, 4),
        "Another in-place edit of input.pdf is running. If no edit runs, delete .input.pdf.weavon.lock.\n"
    );
    fs::remove_file(work.0.join(".input.pdf.weavon.lock")).unwrap();
    work.write(&undo, b"other data");
    assert_eq!(
        error(&work, &args, 4),
        format!(
            "I{} exists and holds other data. Move it, then repeat the edit.\n",
            &undo[1..]
        )
    );
    assert_eq!(work.read(&undo), b"other data");
    fs::remove_file(work.0.join(&undo)).unwrap();
    work.write("taken.pdf", b"taken");
    let mut copy = edit.to_vec();
    copy.extend(["-o", "taken.pdf"]);
    let taken = work.fails(&copy);
    let mode = |bits| fs::set_permissions(&work.0, fs::Permissions::from_mode(bits)).unwrap();
    mode(0o300);
    let unreadable = work.fails(&args);
    mode(0o700);
    assert_eq!(taken, "taken.pdf exists. Use -o with a new file name.\n");
    assert_eq!(unreadable, "error: cannot write .: permission denied\n");
    assert_eq!(work.read("input.pdf"), bytes);
}

#[cfg(feature = "pdf-edit")]
#[test]
fn private_pdf_jobs_require_each_term_and_a_fresh_output() {
    let work = Work::new("private-terms");
    let term = "LARCHVAULT30928";
    work.write("secret.md", format!("Remove {term} here.\n").as_bytes());
    work.ok(&["secret.md", "-o", "secret.pdf"]);
    let bytes = work.read("secret.pdf");
    let digest = weavon::shared::sha256_hex(&bytes);
    let args = ["pdf", "redact", "secret.pdf", "--json", "--term", term];
    let run = |more: &[&str]| {
        let out = work.run(&[&args[..], more].concat());
        for stream in [&out.stdout, &out.stderr] {
            let s = String::from_utf8_lossy(stream);
            for private in [term, "absentcanary", "requestcanary", &digest] {
                assert!(!s.contains(private), "{s}");
            }
        }
        out
    };
    let missing = run(&["--term", "absentcanary", "-o", "safe.pdf"]);
    assert_eq!(missing.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("E_NO_MATCH"));
    for more in [
        &["--in-place", "--expect-sha256", &digest][..],
        &["-o", "secret.pdf"],
        &["-o", "secret.undo"],
        &["--request-id", "requestcanary", "-o", "safe.pdf"],
    ] {
        assert!(!run(more).status.success());
    }
    assert!(!work.0.join("safe.pdf").exists());
    let reply = run(&["-o", "safe.pdf"]);
    assert!(
        reply.status.success(),
        "{}",
        String::from_utf8_lossy(&reply.stderr)
    );
    let public: serde_json::Value = serde_json::from_slice(&reply.stdout).unwrap();
    assert_eq!(public.as_object().unwrap().len(), 4);
    assert!(public["job_id"].as_str().unwrap().starts_with("job_"));
    assert!(!run(&["-o", "safe.pdf"]).status.success());
    assert_eq!(bytes, work.read("secret.pdf"));
    for file in fs::read_dir(&work.0).unwrap() {
        let name = file.unwrap().file_name();
        let name = name.to_string_lossy();
        assert!(!name.starts_with('.') && !name.ends_with(".undo"), "{name}");
    }
}

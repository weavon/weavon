//! Tests of `weavon edit`: the Office operations, the copy and in-place
//! write safety, and compat mode.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

#[cfg(feature = "office-edit")]
use weavon::shared::sha256_hex;

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("weavon-edit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let work = Self(dir);
        work.write(
            "doc.md",
            b"# Report\n\nDear {{name}}, the total is due.\n\n| Item | Cost |\n|------|------|\n| Pens | 4 |\n\nNet revenue rose.\n",
        );
        work.ok(&["doc.md", "-o", "doc.docx"]);
        work.write(
            "deck.md",
            b"# First\n\nNet revenue rose.\n\n# Second\n\nCosts fell.\n",
        );
        work.ok(&["deck.md", "-o", "deck.pptx"]);
        work
    }

    #[cfg(feature = "office-edit")]
    fn with_book(name: &str, sheet_name: &str) -> Self {
        Self::with_rows(name, sheet_name, None)
    }

    #[cfg(feature = "office-edit")]
    fn with_rows(name: &str, sheet_name: &str, extra: Option<&str>) -> Self {
        let work = Self::new(name);
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let kind = "application/vnd.openxmlformats-officedocument.spreadsheetml";
        let text = |at: &str, value: &str| {
            format!(r#"<c r="{at}" t="inlineStr"><is><t>{value}</t></is></c>"#)
        };
        let rows = [("Region", "Sales"), ("North", "12"), ("South", "19")];
        let sheet: String = rows
            .iter()
            .enumerate()
            .map(|(at, (name, value))| {
                let row = at + 1;
                let value = match at {
                    0 => text(&format!("B{row}"), value),
                    _ => format!(r#"<c r="B{row}"><v>{value}</v></c>"#),
                };
                format!(
                    r#"<row r="{row}">{}{value}</row>"#,
                    text(&format!("A{row}"), name)
                )
            })
            .chain(extra.map(str::to_owned))
            .collect();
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
                    r#"<workbook xmlns="{main}" xmlns:r="{rel}"><sheets><sheet name="{sheet_name}" sheetId="1" r:id="rId1"/></sheets></workbook>"#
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
                format!(r#"<worksheet xmlns="{main}"><sheetData>{sheet}</sheetData></worksheet>"#),
            ),
        ];
        let mut zip = weavon_archive::zip::ArchiveWriter::new();
        for (name, xml) in parts {
            zip.write_deflated(name, xml.as_bytes()).unwrap();
        }
        work.write("book.xlsx", &zip.finish().unwrap());
        work
    }

    fn write(&self, name: &str, data: &[u8]) {
        fs::write(self.0.join(name), data).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn exists(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }

    fn run_with(&self, args: &[&str], stdin: &[u8]) -> Output {
        self.run_env(args, stdin, &[])
    }

    fn run_env(&self, args: &[&str], stdin: &[u8], env: &[(&str, &str)]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env_remove("SOURCE_DATE_EPOCH")
            .envs(env.iter().copied())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin).unwrap();
        child.wait_with_output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        self.ok_with(args, b"")
    }

    fn ok_with(&self, args: &[&str], stdin: &[u8]) -> String {
        let result = self.run_with(args, stdin);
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
        self.fails_with(args, b"")
    }

    fn fails_with(&self, args: &[&str], stdin: &[u8]) -> String {
        let result = self.run_with(args, stdin);
        assert!(!result.status.success(), "{args:?}");
        assert!(result.stdout.is_empty());
        String::from_utf8(result.stderr)
            .unwrap()
            .replace("\r\n", "\n")
    }

    #[cfg(feature = "office-edit")]
    fn plain(&self, name: &str) -> String {
        self.ok(&[name, "-t", "plain"])
    }

    #[cfg(feature = "office-edit")]
    fn native(&self, name: &str, track_changes: &str) -> String {
        self.ok(&[
            name,
            "-t",
            "native",
            &format!("--track-changes={track_changes}"),
        ])
    }

    #[cfg(feature = "office-edit")]
    fn check_package(&self, name: &str) {
        let checker = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/check_ooxml_package.py");
        let result = Command::new("python3")
            .arg("-I")
            .arg(&checker)
            .arg(self.0.join(name))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{name}: {}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[cfg(feature = "office-edit")]
    fn leftovers(&self) -> Vec<String> {
        fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp") || name.ends_with(".lock"))
            .collect()
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(feature = "office-edit")]
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn compat_mode_reads_edit_as_an_input_file() {
    let work = Work::new("compat");
    work.write("edit", b"Ordinary input\n");
    for compat in ["--compat=pandoc", "--compat=pandoc-3.14"] {
        assert_eq!(
            work.ok(&[compat, "-f", "markdown", "-t", "plain", "edit"]),
            "Ordinary input\n"
        );
    }
    assert_eq!(
        work.ok(&["help", "changing"]).contains("    edit cell "),
        cfg!(feature = "office-edit")
    );
    assert_eq!(
        work.ok(&["__complete", "edit", "ce"]).contains("cell"),
        cfg!(feature = "office-edit")
    );
    assert_eq!(work.ok(&["help", "edit"]), work.ok(&["edit", "--help"]));
}

#[cfg(not(feature = "office-edit"))]
#[test]
fn edit_names_the_feature_that_it_needs() {
    let work = Work::new("feature");
    let doc = work.read("doc.docx");
    let error = work.fails(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net",
        "--replace",
        "Gross",
    ]);
    assert!(error.contains("office-edit"), "{error}");
    assert_eq!(work.read("doc.docx"), doc);
    assert!(!work.exists("doc.edited.docx"));
}

#[cfg(feature = "office-edit")]
#[test]
fn an_edit_writes_a_new_copy_and_never_replaces_a_file() {
    let work = Work::new("copy");
    let doc = work.read("doc.docx");
    let edit = [
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net revenue",
        "--replace",
        "Gross revenue",
    ];
    work.ok(&edit);
    assert_eq!(work.read("doc.docx"), doc);
    assert!(
        work.plain("doc.edited.docx")
            .contains("Gross revenue rose.")
    );
    let edited = work.read("doc.edited.docx");
    let replay = work.run_with(&edit, b"");
    assert!(replay.status.success());
    assert!(String::from_utf8_lossy(&replay.stderr).contains("unchanged"));
    let mut named = edit.to_vec();
    named.extend(["-o", "doc.edited.docx"]);
    work.ok(&named);
    named[6] = "Other";
    assert!(work.fails(&named).contains("exists"));
    assert_eq!(work.read("doc.edited.docx"), edited);
    let mut over_input = edit.to_vec();
    over_input.extend(["-o", "doc.docx"]);
    work.fails(&over_input);
    assert_eq!(work.read("doc.docx"), doc);
    let mut other = edit.to_vec();
    other.extend(["-o", "other.docx"]);
    work.ok(&other);
    assert_eq!(work.read("other.docx"), edited);
    assert_eq!(work.leftovers(), Vec::<String>::new());
}

#[cfg(feature = "office-edit")]
#[test]
fn a_file_error_names_the_file_and_the_cause() {
    let work = Work::new("file-errors");
    let edit = |file: &str, rest: &[&str]| -> serde_json::Value {
        let head = [
            "edit",
            "replace-text",
            file,
            "--find",
            "Net",
            "--replace",
            "Gross",
            "--json",
        ];
        let result = work.run_with(&[&head, rest].concat(), b"");
        assert_eq!(result.status.code(), Some(1), "{file} {rest:?}");
        serde_json::from_slice(&result.stderr).unwrap()
    };
    let found = edit("absent.docx", &[]);
    assert_eq!(found["code"], "E_INPUT");
    assert_eq!(found["address"], "absent.docx");
    assert_eq!(
        found["message"],
        "error: cannot read absent.docx: no such file"
    );
    let found = edit("doc.docx", &["-o", "no/a.docx"]);
    assert_eq!(found["code"], "E_OUTPUT");
    assert_eq!(found["address"], "no/a.docx");
    assert_eq!(
        found["message"],
        "error: cannot write no/a.docx: no such folder"
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("doc.docx", work.0.join("link.docx")).unwrap();
        let hash = sha256_hex(&work.read("doc.docx"));
        let found = edit("link.docx", &["--in-place", "--expect-sha256", &hash]);
        assert_eq!(
            found["message"],
            "error: cannot read link.docx: it is a symbolic link. Give the path of the file."
        );
    }
}

#[cfg(feature = "office-edit")]
#[test]
fn an_in_place_edit_needs_the_current_sha256_and_keeps_an_undo_copy() {
    let work = Work::new("in-place");
    let doc = work.read("doc.docx");
    let hash = sha256_hex(&doc);
    let stale = "0".repeat(64);
    let edit = [
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net revenue",
        "--replace",
        "Gross revenue",
    ];
    for extra in [
        &["--in-place"][..],
        &["--in-place", "--expect-sha256", &stale],
        &["--in-place", "--expect-sha256", &hash, "-o", "other.docx"],
        &["--expect-sha256", &stale],
    ] {
        let mut args = edit.to_vec();
        args.extend(extra);
        work.fails(&args);
        assert_eq!(work.read("doc.docx"), doc, "{extra:?}");
        assert!(!work.exists("other.docx") && !work.exists("doc.edited.docx"));
        assert!(!work.exists(&format!("doc.{hash}.undo")));
    }
    let mut args = edit.to_vec();
    args.extend(["--in-place", "--expect-sha256", &hash]);
    work.ok(&args);
    assert!(work.plain("doc.docx").contains("Gross revenue rose."));
    assert_eq!(work.read(&format!("doc.{hash}.undo")), doc);
    assert!(!work.exists("doc.edited.docx"));
    let edited = work.read("doc.docx");
    assert!(work.fails(&args).contains("SHA-256"));
    assert_eq!(work.read("doc.docx"), edited);
    assert_eq!(work.leftovers(), Vec::<String>::new());
}

#[cfg(all(unix, feature = "office-edit"))]
#[test]
fn edits_preserve_permissions_and_keep_the_undo_copy_private() {
    use std::os::unix::fs::PermissionsExt;

    let work = Work::new("permissions");
    let input = work.0.join("doc.docx");
    let hash = sha256_hex(&work.read("doc.docx"));
    let undo = input.with_extension(format!("{hash}.undo"));
    fs::set_permissions(&input, fs::Permissions::from_mode(0o644)).unwrap();

    work.ok(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net",
        "--replace",
        "Gross",
    ]);
    work.ok(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net",
        "--replace",
        "Gross",
        "-o",
        "out.docx",
    ]);
    for name in ["doc.edited.docx", "out.docx"] {
        let permissions = work.0.join(name).metadata().unwrap().permissions();
        assert_eq!(permissions.mode() & 0o7777, 0o644, "{name}");
    }

    work.ok(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net revenue",
        "--replace",
        "Gross revenue",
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

#[cfg(all(unix, feature = "office-edit"))]
#[test]
fn an_in_place_edit_refuses_a_read_only_file() {
    use std::os::unix::fs::PermissionsExt;

    let work = Work::new("read-only");
    let input = work.0.join("doc.docx");
    let doc = work.read("doc.docx");
    let hash = sha256_hex(&doc);
    fs::set_permissions(&input, fs::Permissions::from_mode(0o444)).unwrap();
    let error = work.fails(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net",
        "--replace",
        "Gross",
        "--in-place",
        "--expect-sha256",
        &hash,
    ]);
    let mode = input.metadata().unwrap().permissions().mode() & 0o7777;
    fs::set_permissions(&input, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(error.contains("read-only"), "{error}");
    assert_eq!(mode, 0o444);
    assert_eq!(work.read("doc.docx"), doc);
    assert!(!work.exists(&format!("doc.{hash}.undo")));
    assert_eq!(work.leftovers(), Vec::<String>::new());
}

#[cfg(feature = "office-edit")]
#[test]
fn an_in_place_edit_stops_while_another_edit_holds_the_lock() {
    let work = Work::new("lock");
    let doc = work.read("doc.docx");
    let hash = sha256_hex(&doc);
    let args = [
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net",
        "--replace",
        "Gross",
        "--in-place",
        "--expect-sha256",
        &hash,
    ];
    work.write(".doc.docx.weavon.lock", b"held");
    let error = work.fails(&args);
    assert!(error.contains(".doc.docx.weavon.lock"), "{error}");
    assert_eq!(work.read("doc.docx"), doc);
    assert_eq!(work.read(".doc.docx.weavon.lock"), b"held");
    assert!(!work.exists(&format!("doc.{hash}.undo")));
    fs::remove_file(work.0.join(".doc.docx.weavon.lock")).unwrap();
    work.ok(&args);
    assert_eq!(work.read(&format!("doc.{hash}.undo")), doc);
    assert_eq!(work.leftovers(), Vec::<String>::new());
}

#[cfg(feature = "office-edit")]
#[test]
fn a_spec_applies_each_operation_or_none() {
    let work = Work::with_book("spec", "Sales");
    let book = work.read("book.xlsx");
    let spec = br#"[
        {"op": "insert-row", "sheet": "Sales", "row": 2},
        {"op": "set-cell", "at": "Sales/A2", "value": "East"},
        {"op": "set-cell", "at": "Sales/B2", "value": 7}
    ]"#;
    work.write("ops.json", spec);
    work.ok(&["edit", "book.xlsx", "--ops", "ops.json"]);
    let rows: Vec<String> = work
        .plain("book.edited.xlsx")
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect();
    let at = |row: &str| rows.iter().position(|line| line == row);
    assert!(
        at("East 7").is_some() && at("East 7") < at("North 12"),
        "{rows:?}"
    );
    work.ok_with(
        &["edit", "book.xlsx", "--ops", "-", "-o", "stdin.xlsx"],
        spec,
    );
    assert_eq!(work.read("stdin.xlsx"), work.read("book.edited.xlsx"));
    let error = work.fails_with(
        &["edit", "book.xlsx", "--ops", "-", "-o", "half.xlsx"],
        br#"[{"op": "set-cell", "at": "Sales/A2", "value": "East"}, {"op": "replace-text", "at": "Sales/A1:B3", "find": "Missing", "replace": "x"}]"#,
    );
    assert!(error.contains("Operation 2: E_NOT_FOUND"), "{error}");
    assert!(!work.exists("half.xlsx"));
    let typo = work.fails(&[
        "edit",
        "set-cell",
        "book.xlsx",
        "--at",
        "Sales/A2",
        "--vlue",
        "1",
    ]);
    assert!(typo.contains("no field vlue"), "{typo}");
    let wrong = work.fails(&[
        "edit",
        "insert-slide",
        "book.xlsx",
        "--slide",
        "1",
        "--title",
        "T",
    ]);
    assert!(
        wrong.contains("XLSX files have no operation insert-slide"),
        "{wrong}"
    );
    assert_eq!(work.read("book.xlsx"), book);
    assert_eq!(work.leftovers(), Vec::<String>::new());
}

#[cfg(feature = "office-edit")]
#[test]
fn each_format_edits_through_its_engine() {
    let work = Work::with_book("formats", "Sales");
    work.ok(&[
        "edit",
        "insert-paragraph",
        "doc.docx",
        "--at",
        "b2",
        "--text",
        "Added line.",
        "-o",
        "p.docx",
    ]);
    let text = work.plain("p.docx");
    assert!(
        text.find("total is due").unwrap() < text.find("Added line.").unwrap(),
        "{text}"
    );
    work.ok(&[
        "edit",
        "insert-table-row",
        "doc.docx",
        "--table",
        "1",
        "--after-row",
        "2",
        "--cell",
        "Ink",
        "--cell",
        "9",
        "-o",
        "row.docx",
    ]);
    assert!(work.plain("row.docx").contains("Ink"));
    work.write("data.json", br#"{"name": "Ada"}"#);
    work.ok(&[
        "edit",
        "fill",
        "doc.docx",
        "--data",
        "data.json",
        "-o",
        "fill.docx",
    ]);
    assert!(
        work.plain("fill.docx")
            .contains("Dear Ada, the total is due.")
    );
    for (data, field) in [
        (&br#"{"name": "Ada", "tags": ["a"]}"#[..], "tags[0]"),
        (br#"{"order": {"lines": [{"n": 1}, 2]}}"#, "order.lines[1]"),
    ] {
        work.write("bad.json", data);
        let args = [
            "edit", "fill", "doc.docx", "--data", "bad.json", "-o", "bad.docx",
        ];
        let error = work.fails(&args);
        assert!(
            error.contains(&format!("{field} in the fill data is not a JSON object.")),
            "{error}"
        );
    }

    work.ok(&[
        "edit",
        "insert-slide",
        "deck.pptx",
        "--slide",
        "2",
        "--title",
        "Middle",
        "--body",
        "Agenda",
        "-o",
        "s.pptx",
    ]);
    let slides = work.plain("s.pptx");
    assert!(slides.find("First").unwrap() < slides.find("Middle").unwrap());
    assert!(slides.find("Agenda").unwrap() < slides.find("Second").unwrap());
    work.ok(&[
        "edit",
        "replace-text",
        "deck.pptx",
        "--at",
        "p2",
        "--find",
        "Costs",
        "--replace",
        "Prices",
        "-o",
        "r.pptx",
    ]);
    assert!(work.plain("r.pptx").contains("Prices fell."));
    let chart = "type: line\nlabels: [Q1, Q2]\nseries:\n  - name: Revenue\n    values: [12, 19]";
    work.ok(&[
        "edit",
        "chart",
        "deck.pptx",
        "--slide",
        "1",
        "--spec",
        chart,
        "-o",
        "c.pptx",
    ]);
    assert!(contains(&work.read("c.pptx"), b"ppt/charts/chart1.xml"));

    work.ok(&[
        "edit",
        "chart",
        "book.xlsx",
        "--at",
        "Sales/A1:B3",
        "--type",
        "pie",
        "--title",
        "Share",
        "-o",
        "c.xlsx",
    ]);
    assert!(contains(&work.read("c.xlsx"), b"xl/charts/chart"));
    work.ok(&[
        "edit",
        "delete-row",
        "book.xlsx",
        "--sheet",
        "Sales",
        "--row",
        "2",
        "-o",
        "d.xlsx",
    ]);
    let rows = work.plain("d.xlsx");
    assert!(!rows.contains("North") && rows.contains("South"), "{rows}");
    work.ok(&[
        "edit",
        "replace-text",
        "book.xlsx",
        "--at",
        "Sales/A1:B3",
        "--find",
        "South",
        "--replace",
        "West",
        "-o",
        "t.xlsx",
    ]);
    assert!(work.plain("t.xlsx").contains("West"));
}

#[cfg(feature = "office-edit")]
const ADA: [&str; 4] = ["--author", "Ada", "--date", "2026-12-17T09:30:00Z"];

#[cfg(feature = "office-edit")]
fn tracked_replace<'a>(file: &'a str, find: &'a str, replace: &'a str) -> Vec<&'a str> {
    let mut args = vec![
        "edit",
        "replace-text",
        file,
        "--find",
        find,
        "--replace",
        replace,
        "--track-changes",
    ];
    args.extend(ADA);
    args
}

#[cfg(feature = "office-edit")]
#[test]
fn a_tracked_replacement_accepts_to_the_edit_and_rejects_to_the_source() {
    let work = Work::new("track");
    let doc = work.read("doc.docx");
    work.ok(&tracked_replace("doc.docx", "Net revenue", "Gross income"));
    assert_eq!(work.read("doc.docx"), doc);
    work.check_package("doc.edited.docx");
    work.ok(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net revenue",
        "--replace",
        "Gross income",
        "-o",
        "plain.docx",
    ]);
    assert_eq!(
        work.native("doc.edited.docx", "accept"),
        work.native("plain.docx", "accept")
    );
    assert_eq!(
        work.native("doc.edited.docx", "reject"),
        work.native("doc.docx", "reject")
    );
    let all = work.native("doc.edited.docx", "all");
    for class in ["deletion", "insertion"] {
        let span = all.find(&format!(r#"[ "{class}" ]"#)).unwrap();
        let attributes = &all[span..span + 120];
        assert!(
            attributes.contains(r#"( "author" , "Ada" )"#)
                && attributes.contains(r#"( "date" , "2026-12-17T09:30:00Z" )"#),
            "{all}"
        );
    }

    let hash = sha256_hex(&doc);
    work.ok(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "the total",
        "--replace",
        "the sum",
        "--track-changes",
        "--author",
        "Ada",
        "--date",
        "2026-12-17",
        "--in-place",
        "--expect-sha256",
        &hash,
    ]);
    assert_eq!(work.read(&format!("doc.{hash}.undo")), doc);
    work.check_package("doc.docx");
    assert!(
        work.plain("doc.docx")
            .contains("Dear {{name}}, the sum is due.")
    );
    assert!(
        work.ok(&["doc.docx", "-t", "plain", "--track-changes=reject"])
            .contains("Dear {{name}}, the total is due.")
    );
    assert_eq!(work.leftovers(), Vec::<String>::new());
}

#[cfg(feature = "office-edit")]
#[test]
fn a_second_tracked_replacement_keeps_each_revision_and_comment() {
    let work = Work::new("track-twice");
    work.ok(&tracked_replace("doc.docx", "Net revenue", "Gross income"));
    let mut comment = vec![
        "edit",
        "comment",
        "doc.edited.docx",
        "--find",
        "rose",
        "--text",
        "Since when?",
        "-o",
        "commented.docx",
    ];
    comment.extend(ADA);
    work.ok(&comment);
    let second = [
        "edit",
        "replace-text",
        "commented.docx",
        "--find",
        "income rose",
        "--replace",
        "income fell",
        "--track-changes",
        "--author",
        "Bob",
        "--date",
        "2026-12-18T10:00:00Z",
        "-o",
        "twice.docx",
    ];
    work.ok(&second);
    work.check_package("twice.docx");
    let all = work.native("twice.docx", "all");
    assert!(all.contains(r#"( "author" , "Bob" )"#), "{all}");
    assert_eq!(all.matches(r#"[ "comment-start" ]"#).count(), 1, "{all}");
    assert_eq!(all.matches(r#"[ "deletion" ]"#).count(), 4, "{all}");
    assert_eq!(all.matches(r#"[ "insertion" ]"#).count(), 2, "{all}");
    assert!(
        work.plain("twice.docx").contains("Gross income fell."),
        "{}",
        work.plain("twice.docx")
    );
    assert!(
        work.ok(&["twice.docx", "-t", "plain", "--track-changes=reject"])
            .contains("Net revenue rose.")
    );
}

#[cfg(feature = "office-edit")]
#[test]
fn a_comment_marks_text_or_a_paragraph_and_keeps_each_comment() {
    let work = Work::new("comment");
    let doc = work.read("doc.docx");
    let mut first = vec![
        "edit",
        "comment",
        "doc.docx",
        "--find",
        "total",
        "--text",
        "Add the tax.",
    ];
    first.extend(ADA);
    work.ok(&first);
    assert_eq!(work.read("doc.docx"), doc);
    work.check_package("doc.edited.docx");
    assert_eq!(
        work.native("doc.edited.docx", "accept"),
        work.native("doc.docx", "accept")
    );
    let spec = br#"[
        {"op": "comment", "at": "b1", "text": "Which year?", "author": "Bob", "date": "2026-12-18"},
        {"op": "replace-text", "find": "Pens", "replace": "Pencils", "track-changes": true, "author": "Bob", "date": "2026-12-18"}
    ]"#;
    work.write("ops.json", spec);
    work.ok(&[
        "edit",
        "doc.edited.docx",
        "--ops",
        "ops.json",
        "-o",
        "two.docx",
    ]);
    work.check_package("two.docx");
    let all = work.native("two.docx", "all");
    let starts: Vec<usize> = all
        .match_indices(r#"[ "comment-start" ]"#)
        .map(|(at, _)| at)
        .collect();
    assert_eq!(starts.len(), 2, "{all}");
    assert!(
        all[starts[0]..].contains(r#"( "author" , "Ada" )"#),
        "{all}"
    );
    assert!(
        all[starts[1]..].contains(r#"( "author" , "Bob" )"#),
        "{all}"
    );
    assert!(
        all.contains(r#"Str "Add" , Space , Str "the" , Space , Str "tax.""#),
        "{all}"
    );
    assert!(
        all.contains(r#"Str "Which" , Space , Str "year?""#),
        "{all}"
    );
    assert!(all.contains(r#"[ "insertion" ]"#), "{all}");
    let entry = |name: &str, part: &str| {
        let bytes = work.read(name);
        let mut archive = weavon_archive::zip::Archive::open(
            &bytes,
            weavon_archive::zip::ArchiveLimits::default(),
        )
        .unwrap();
        String::from_utf8(archive.read(part).unwrap().unwrap()).unwrap()
    };
    let one = entry("doc.edited.docx", "word/comments.xml");
    let two = entry("two.docx", "word/comments.xml");
    assert!(
        two.starts_with(one.trim_end_matches("</w:comments>")),
        "{one}\n{two}"
    );
}

#[cfg(feature = "office-edit")]
#[test]
fn the_default_date_is_source_date_epoch() {
    let work = Work::new("epoch");
    let args = [
        "edit",
        "comment",
        "doc.docx",
        "--at",
        "b2",
        "--text",
        "Whole paragraph.",
        "--author",
        "Ada",
    ];
    let result = work.run_env(&args, b"", &[("SOURCE_DATE_EPOCH", "1797499800")]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let all = work.native("doc.edited.docx", "all");
    assert!(
        all.contains(r#"( "date" , "2026-12-17T09:30:00Z" )"#),
        "{all}"
    );
}

#[cfg(feature = "office-edit")]
#[test]
fn tracking_and_comment_fields_are_checked_before_any_write() {
    let work = Work::new("collab-fields");
    let doc = work.read("doc.docx");
    let replace = [
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net",
        "--replace",
        "Gross",
    ];
    let comment = ["edit", "comment", "doc.docx", "--text", "Note."];
    for (extra, base, message) in [
        (
            &["--author", "Ada"][..],
            &replace[..],
            "Give author and date only with track-changes.",
        ),
        (
            &["--date", "2026-12-17"],
            &replace,
            "Give author and date only with track-changes.",
        ),
        (&["--track-changes"], &replace, "Give author."),
        (
            &["--track-changes", "--author", "Ada", "--date", "17/12/2026"],
            &replace,
            "is not an ISO 8601 date",
        ),
        (
            &["--track-changes", "--author", ""],
            &replace,
            "the author is empty",
        ),
        (&["--author", "Ada"], &comment, "Give find, at or para-id."),
        (&["--find", "Net"], &comment, "Give author."),
        (
            &[
                "--find",
                "Net",
                "--author",
                "Ada",
                "--part",
                "word/header1.xml",
            ],
            &comment,
            "no field part",
        ),
        (
            &["--find", "Absent", "--author", "Ada"],
            &comment,
            "the text to find does not occur",
        ),
    ] {
        let mut args = base.to_vec();
        args.extend(extra);
        let error = work.fails(&args);
        assert!(error.contains(message), "{extra:?}: {error}");
    }
    assert_eq!(work.read("doc.docx"), doc);
    assert!(!work.exists("doc.edited.docx"));
    assert_eq!(work.leftovers(), Vec::<String>::new());
}

#[cfg(feature = "office-edit")]
#[test]
fn set_cell_writes_a_number_and_no_stale_formula_result() {
    let total = r#"<row r="4"><c r="A4" t="inlineStr"><is><t>Total</t></is></c><c r="B4"><f>SUM(B2:B3)</f><v>31</v></c></row>"#;
    let work = Work::with_rows("numbers", "Sales", Some(total));
    let set = |value: &str, extra: &[&str], out: &str| {
        work.ok(&[
            &[
                "edit",
                "set-cell",
                "book.xlsx",
                "--at",
                "Sales/B2",
                "--value",
                value,
            ],
            extra,
            &["-o", out],
        ]
        .concat());
        let bytes = work.read(out);
        let mut archive = weavon_archive::zip::Archive::open(
            &bytes,
            weavon_archive::zip::ArchiveLimits::default(),
        )
        .unwrap();
        String::from_utf8(archive.read("xl/worksheets/sheet1.xml").unwrap().unwrap()).unwrap()
    };
    let sheet = set("99", &[], "number.xlsx");
    assert!(sheet.contains(r#"<c r="B2"><v>99</v></c>"#), "{sheet}");
    assert!(
        sheet.contains(r#"<c r="B4"><f>SUM(B2:B3)</f></c>"#),
        "{sheet}"
    );
    assert!(!work.plain("number.xlsx").contains("31"));
    let sheet = set("99", &["--type", "text"], "text.xlsx");
    assert!(
        sheet.contains(r#"<c r="B2" t="inlineStr"><is><t>99</t></is></c>"#),
        "{sheet}"
    );
    for (value, name) in [("01", "id.xlsx"), ("=1+1", "value.xlsx")] {
        let sheet = set(value, &[], name);
        assert!(
            sheet.contains(&format!("<t>{value}</t>")) && !sheet.contains("<f>1+1</f>"),
            "{sheet}"
        );
    }
    let sheet = set("1.5e2", &[], "exponent.xlsx");
    assert!(sheet.contains(r#"<c r="B2"><v>150</v></c>"#), "{sheet}");
    let sheet = set("007", &[], "code.xlsx");
    assert!(
        sheet.contains(r#"<c r="B2" t="inlineStr"><is><t>007</t></is></c>"#),
        "{sheet}"
    );
}

#[cfg(feature = "office-edit")]
#[test]
fn sheet_names_accept_literal_and_encoded_number_signs() {
    let work = Work::with_book("number-sign", "Sales #1");
    for (at, name) in [
        ("Sales #1/A2", "raw.xlsx"),
        ("Sales %231/A2:A2", "encoded.xlsx"),
    ] {
        work.ok(&[
            "edit",
            "set-cell",
            "book.xlsx",
            "--at",
            at,
            "--value",
            "West",
            "-o",
            name,
        ]);
        assert!(work.plain(name).contains("West"));
    }
}

#[cfg(feature = "office-edit")]
#[test]
fn inline_flags_accept_only_boolean_values() {
    let work = Work::new("booleans");
    let mut args = tracked_replace("doc.docx", "Net", "Gross");
    args[7] = "--track-changes=true";
    args.push("--all=true");
    work.ok(&args);
    assert!(work.native("doc.edited.docx", "reject").contains("Net"));
    assert!(work.native("doc.edited.docx", "accept").contains("Gross"));
    let plain = &args[..7];
    work.ok(&[
        plain,
        &["--track-changes=false", "--all=false", "-o", "plain.docx"],
    ]
    .concat());
    assert!(work.native("plain.docx", "reject").contains("Gross"));
    let result = work.run_with(&[plain, &["--all=1"]].concat(), b"");
    assert_eq!(result.status.code(), Some(6));
}

#[cfg(feature = "office-edit")]
#[test]
fn inline_notes_flag_selects_the_notes_or_the_slide() {
    let work = Work::new("notes");
    let mut args = [
        "edit",
        "replace-text",
        "deck.pptx",
        "--slide",
        "1",
        "--shape",
        "3",
        "--find",
        "Net",
        "--replace",
        "Gross",
        "--notes=true",
    ];
    let notes = work.run_with(&args, b"");
    assert_eq!(notes.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&notes.stderr).contains("no notes"));
    args[11] = "--notes=false";
    work.ok(&args);
    assert!(
        work.plain("deck.edited.pptx")
            .contains("Gross revenue rose.")
    );
}

/// Returns a ZIP archive of stored entries, with any entry name.
fn stored_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let offset = out.len() as u32;
        let mut fields = Vec::new();
        for value in [10u16, 0, 0, 0, 0] {
            fields.extend(value.to_le_bytes());
        }
        for value in [crc.sum(), data.len() as u32, data.len() as u32] {
            fields.extend(value.to_le_bytes());
        }
        fields.extend((name.len() as u16).to_le_bytes());
        fields.extend(0u16.to_le_bytes());
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend(&fields);
        out.extend(name.as_bytes());
        out.extend(data);
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        central.extend(&fields);
        central.extend([0; 10]);
        central.extend(offset.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let start = out.len() as u32;
    let count = entries.len() as u16;
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0; 4]);
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}

#[test]
fn a_package_with_an_unsafe_entry_name_gives_no_output() {
    let work = Work::new("zip-slip");
    let docx = work.read("doc.docx");
    let mut source =
        weavon_archive::zip::Archive::open(&docx, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let names: Vec<String> = source
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let parts: Vec<(String, Vec<u8>)> = names
        .into_iter()
        .map(|name| {
            let data = source.read(&name).unwrap().unwrap();
            (name, data)
        })
        .collect();
    for hostile in [
        "../../../../tmp/weavon-zip-slip-proof.txt",
        "/abs-slip.txt",
        "word/media/..\\..\\..\\evil.png",
    ] {
        let mut entries = parts.clone();
        entries.push((hostile.to_owned(), b"payload".to_vec()));
        work.write("slip.docx", &stored_zip(&entries));
        let error = work.fails(&["slip.docx", "-o", "round.docx"]);
        assert!(error.contains(hostile), "{error}");
        assert!(!work.exists("round.docx"), "{hostile}");
        #[cfg(feature = "office-edit")]
        {
            let args = ["edit", "replace-text", "slip.docx", "--find", "total"];
            let edit = [&args[..], &["--replace", "sum", "-o", "edited.docx"]].concat();
            work.fails(&edit);
            assert!(!work.exists("edited.docx"), "{hostile}");
        }
    }
}

#[cfg(all(unix, feature = "office-edit"))]
#[test]
fn an_in_place_edit_names_the_path_that_blocks_it() {
    use std::os::unix::fs::PermissionsExt;

    let work = Work::new("blocked");
    let doc = work.read("doc.docx");
    let hash = sha256_hex(&doc);
    let undo = format!("doc.{hash}.undo");
    let edit = [
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net",
        "--replace",
        "Gross",
    ];
    let mut args = edit.to_vec();
    args.extend(["--in-place", "--expect-sha256", &hash]);

    work.write(".doc.docx.weavon.lock", b"held");
    assert_eq!(
        work.fails(&args),
        "Another in-place edit of doc.docx is running. If no edit runs, delete .doc.docx.weavon.lock.\n"
    );
    fs::remove_file(work.0.join(".doc.docx.weavon.lock")).unwrap();
    work.write(&undo, b"other data");
    assert_eq!(
        work.fails(&args),
        format!("{undo} exists and holds other data. Move it, then repeat the edit.\n")
    );
    assert_eq!(work.read(&undo), b"other data");
    fs::remove_file(work.0.join(&undo)).unwrap();
    work.write("taken.docx", b"taken");
    let mut copy = edit.to_vec();
    copy.extend(["-o", "taken.docx"]);
    let taken = work.fails(&copy);
    let mode = |bits| fs::set_permissions(&work.0, fs::Permissions::from_mode(bits)).unwrap();
    mode(0o300);
    let unreadable = work.fails(&args);
    mode(0o700);
    assert_eq!(taken, "taken.docx exists. Use -o with a new file name.\n");
    assert_eq!(
        unreadable,
        format!("error: cannot write {undo}: permission denied\n")
    );
    assert_eq!(work.read("doc.docx"), doc);
}

/// Regression: `weavon edit` refused a DOCX file with an unsafe ZIP entry
/// name, but `extract` and the conversion read it.
#[cfg(feature = "office-edit")]
#[test]
fn each_command_refuses_a_docx_entry_name_that_leaves_the_package() {
    use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};
    let work = Work::new("entry-names");
    let docx = work.read("doc.docx");
    let mut archive = Archive::open(&docx, ArchiveLimits::default()).unwrap();
    let mut parts = Vec::new();
    for name in archive.entry_names() {
        parts.push(name.to_owned());
    }
    for (safe, unsafe_name) in [
        ("xx/evil.xml", "../evil.xml"),
        ("word/evil.xml", "word\\evil.xml"),
        ("xevil.xml", "/evil.xml"),
    ] {
        let mut writer = ArchiveWriter::new();
        for name in &parts {
            let bytes = archive.read(name).unwrap().unwrap();
            writer.write_stored(name, &bytes).unwrap();
        }
        writer.write_stored(safe, b"<x/>").unwrap();
        let mut bytes = writer.finish().unwrap();
        let (safe, unsafe_name) = (safe.as_bytes(), unsafe_name.as_bytes());
        let mut at = 0;
        while let Some(found) = bytes[at..].windows(safe.len()).position(|w| w == safe) {
            let start = at + found;
            bytes[start..start + safe.len()].copy_from_slice(unsafe_name);
            at = start + safe.len();
        }
        work.write("bad.docx", &bytes);
        for args in [
            &["extract", "bad.docx"][..],
            &["bad.docx", "-t", "plain"],
            &[
                "edit", "comment", "bad.docx", "--at", "b1", "--text", "Hi", "--author", "Me",
            ],
        ] {
            let error = work.fails(args);
            let shown = String::from_utf8_lossy(unsafe_name);
            assert!(
                error.contains(&format!("unsafe ZIP entry name '{shown}'")),
                "{args:?}: {error}"
            );
        }
    }
}

#[cfg(all(feature = "index", feature = "office-edit"))]
#[test]
fn a_section_edit_uses_native_run_text_and_returns_one_receipt() {
    let work = Work::new("section");
    work.write("clause.md", "# 4.1 Before\n\nDue $50,000\n\n# 4.2 Price\n\nDue **$50**,000\n\nPipe | α β \\\\file\n\nEquation $a+b$.\n\n# 4.3 After\n\nDue $50,000\n".as_bytes());
    work.ok(&["clause.md", "-o", "rate%23.docx"]);
    let read = work.ok(&["read", "rate%2523.docx#h4.2", "--json"]);
    let value: serde_json::Value = serde_json::from_str(&read).unwrap();
    assert_eq!(
        value["editable_text"],
        "4.2 Price\n\nDue $50,000\n\nPipe | α β \\file\n\nEquation ."
    );
    for (input, at, output) in [
        ("rate%2523.docx#h4.2", &[][..], "one.docx"),
        ("rate%23.docx", &["--at", "h4.2"][..], "two.docx"),
    ] {
        let mut args = vec![
            "edit",
            "replace-text",
            input,
            "--json",
            "--find",
            "$50,000",
            "--replace",
            "€42",
            "-o",
            output,
        ];
        args.extend_from_slice(at);
        let receipt: serde_json::Value = serde_json::from_str(&work.ok(&args)).unwrap();
        assert_eq!(receipt["schema"], "weavon.edit");
        assert_eq!(receipt["destination"], output);
        assert_eq!(receipt["status"], "changed");
        let result = work.plain(output);
        assert_eq!(result.matches("€42").count(), 1);
        let read = work.ok(&["read", output, "--at", "h4.2", "--json"]);
        let after: serde_json::Value = serde_json::from_str(&read).unwrap();
        assert!(after["text"].as_str().unwrap().contains("a + b"));
        assert_eq!(
            after["editable_text"],
            value["editable_text"]
                .as_str()
                .unwrap()
                .replace("$50,000", "€42")
        );
        assert_eq!(result.matches("$50,000").count(), 2);
    }
}

#[cfg(feature = "office-edit")]
#[test]
fn retries_and_undo_are_bound_to_the_input_and_result() {
    let work = Work::new("replay");
    let before = work.read("doc.docx");
    let hash = sha256_hex(&before);
    let args = [
        "edit",
        "insert-paragraph",
        "doc.docx",
        "--at",
        "b1",
        "--text",
        "once",
        "--request-id",
        "abc",
        "--in-place",
        "--expect-sha256",
        &hash,
        "--json",
    ];
    #[cfg(unix)]
    std::thread::scope(|scope| {
        let a = scope.spawn(|| work.ok(&args));
        let b = work.ok(&args);
        let a = a.join().unwrap();
        let changed = |reply: &str| {
            serde_json::from_str::<serde_json::Value>(reply).unwrap()["status"] == "changed"
        };
        assert_ne!(changed(&a), changed(&b));
    });
    #[cfg(not(unix))]
    work.ok(&args);
    let result = work.read("doc.docx");
    let committed = fs::read_dir(&work.0)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "done"))
        .unwrap();
    fs::rename(&committed, committed.with_extension("")).unwrap();
    work.ok(&args);
    assert!(committed.is_file());
    assert_eq!(work.read("doc.docx"), result);
    let mut conflict = args;
    conflict[6] = "twice";
    assert!(work.fails(&conflict).contains("E_CONFLICT"));
    assert!(
        work.ok(&["edit", "undo", "doc.docx", "--list"])
            .contains(&hash)
    );
    work.ok(&["edit", "undo", "doc.docx"]);
    assert_eq!(work.read("doc.docx"), before);
    assert!(work.fails(&args).contains("E_CONFLICT"));
    conflict[8] = "new-branch";
    work.ok(&conflict);
    work.ok(&["edit", "undo", "doc.docx"]);
    assert_eq!(work.read("doc.docx"), before);
}

#[cfg(feature = "index")]
#[test]
fn predicates_distinguish_incomplete_input_from_a_negative_result() {
    let work = Work::new("predicates");
    work.write("empty.md", b"");
    for command in ["grep", "find"] {
        work.ok(&[command, "revenue", "."]);
        let absent = work.run_with(&[command, "absent", "."], b"");
        assert_eq!(absent.status.code(), Some(1), "{command}");
    }
    work.write("broken.docx", b"Invalid document");
    for args in [
        &["check", "empty.md"][..],
        &["check", "-"],
        &["check", "missing.md"],
        &["diff", "--exit-code", "missing.md", "doc.md"],
        &["diff", "--exit-code", "empty.md", "doc.md"],
        &["grep", "revenue", "."],
        &["find", "revenue", "."],
    ] {
        let out = work.run_with(args, b"");
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
    assert_eq!(
        work.run_with(&["diff", "missing.md", "doc.md"], b"")
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        work.run_with(&["check", "--evidence", "out.zip"], b"Hello")
            .status
            .code(),
        Some(6)
    );
    assert!(!work.exists("out.zip"));
}

#[test]
#[cfg(feature = "office-edit")]
fn each_explicit_redaction_term_must_match() {
    let work = Work::new("private");
    let out = work.run_with(
        &[
            "redact",
            "doc.md",
            "--term",
            "revenue",
            "--term",
            "absent-canary",
            "-o",
            "out.md",
            "--json",
        ],
        b"",
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(out.stdout.is_empty());
    assert!(!work.exists("out.md"));
    assert!(contains(&out.stderr, b"E_NO_MATCH"));
    assert!(!contains(&out.stderr, b"absent-canary"));
}

#[cfg(all(feature = "office-edit", feature = "index"))]
#[test]
fn choices_bind_one_question_to_one_revision_and_destination() {
    let work = Work::new("questions");
    work.write(
        "question.md",
        b"# 4.2 Terms\n\nDue first.\n\nDue second.\n\n# 4.3 Elsewhere\n\nDue third.\n",
    );
    work.ok(&["question.md", "-o", "question.docx"]);
    let read: serde_json::Value =
        serde_json::from_str(&work.ok(&["read", "question.docx", "--at", "h4.2", "--json"]))
            .unwrap();
    let analysis = read["revision"]["analysis_id"].as_str().unwrap();
    let args = [
        "edit",
        "replace-text",
        "question.docx#h4.2",
        "--find",
        "Due",
        "--replace",
        "Paid",
        "--json",
        "--analysis-id",
        analysis,
    ];
    let question = work.run_with(&args, b"");
    assert_eq!(
        question.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&question.stderr)
    );
    let reply: serde_json::Value = serde_json::from_slice(&question.stdout).unwrap();
    let q = &reply["questions"][0];
    assert_eq!(q["expected_revision"], read["revision"]["source_sha256"]);
    assert_eq!(q["candidates"].as_array().unwrap().len(), 2);
    let id = q["id"].as_str().unwrap();
    let cand = q["candidates"][1]["id"].as_str().unwrap();
    let answer = format!("{id}={cand}");
    for extra in [
        &["--choose", "wrong=answer"][..],
        &["--choose", &answer, "--choose", &answer],
        &["-o", "other.docx", "--choose", &answer],
    ] {
        work.fails(&[&args[..], extra].concat());
        assert!(!work.exists("question.edited.docx"));
        assert!(!work.exists("other.docx"));
    }
    work.write("choices.json", format!(r#"{{"{id}":"{cand}"}}"#).as_bytes());
    work.ok(&[&args[..], &["--choices", "choices.json"]].concat());
    let text = work.plain("question.edited.docx");
    for expected in ["Due first", "Paid second", "Due third"] {
        assert!(text.contains(expected), "{text}");
    }
    work.write("question.docx", &work.read("question.edited.docx"));
    assert!(
        work.fails(&[&args[..], &["--choose", &answer]].concat())
            .contains("E_ADDRESS_STALE")
    );
}

#[cfg(all(feature = "office-edit", feature = "index"))]
#[test]
fn copy_retries_distinguish_a_collision_and_a_changed_analysis() {
    let work = Work::new("copies");
    let args = [
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "revenue",
        "--replace",
        "receipts",
    ];
    let first = work.run_with(&args, b"");
    assert!(first.status.success());
    assert!(first.stdout.is_empty());
    assert_eq!(String::from_utf8(first.stderr).unwrap().lines().count(), 1);
    let retry = work.run_with(&[&args[..], &["--quiet"]].concat(), b"");
    assert!(retry.status.success() && retry.stdout.is_empty() && retry.stderr.is_empty());
    let json = work.ok(&[&args[..], &["--json"]].concat());
    let receipt: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(receipt["status"], "unchanged");
    work.write("doc.edited.docx", b"other");
    assert!(
        work.fails(&[&args[..], &["--json"]].concat())
            .contains("E_EXISTS")
    );
    assert_eq!(work.read("doc.edited.docx"), b"other");
    for cmd in ["read", "inspect"] {
        let error = work.fails(&[cmd, "doc.docx#h4.9", "--json"]);
        let e: serde_json::Value = serde_json::from_str(&error).unwrap();
        assert_eq!(e["code"], "E_ADDRESS");
        assert_eq!(e.get("fix"), Some(&serde_json::Value::Null));
        assert!(error.contains("inspect"));
    }
}

#[cfg(feature = "office-edit")]
#[test]
fn pruning_and_restoring_require_the_original_file_and_backup() {
    let work = Work::new("prune");
    let input = work.read("doc.docx");
    let hash = sha256_hex(&input);
    let file = format!("doc.{hash}.undo");
    work.ok(&[
        "edit",
        "insert-paragraph",
        "doc.docx",
        "--at",
        "b1",
        "--text",
        "once",
        "--in-place",
        "--expect-sha256",
        &hash,
    ]);
    let result = work.read("doc.docx");
    work.write(&file, b"tampered");
    work.fails(&["edit", "undo", "doc.docx"]);
    work.fails(&["edit", "undo", "doc.docx", "--prune", &hash]);
    assert_eq!(work.read("doc.docx"), result);
    work.write(&file, &input);
    work.write("doc.docx", b"stale");
    work.fails(&["edit", "undo", "doc.docx"]);
    work.write("doc.docx", &result);
    work.ok(&["edit", "undo", "doc.docx", "--prune", &hash]);
    assert!(!work.exists(&file));
    assert_eq!(work.read("doc.docx"), result);
}

#[cfg(feature = "office-edit")]
#[test]
fn a_private_job_never_records_the_input_or_replaces_a_destination() {
    let work = Work::new("private-receipt");
    let secret = "canaryd92b71";
    let source = format!("Before {secret} after.");
    work.write("in.md", source.as_bytes());
    let args = [
        "redact", "in.md", "--term", secret, "-o", "safe.md", "--json",
    ];
    let output = work.run_with(&args, b"");
    assert!(output.status.success());
    let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply.as_object().unwrap().len(), 4);
    assert!(reply["job_id"].as_str().unwrap().starts_with("job_"));
    assert!(output.stderr.is_empty());
    let refused = work.run_with(&args, b"");
    assert_eq!(refused.status.code(), Some(4));
    let alias = work.run_with(
        &["redact", "in.md", "--term", secret, "-o", "in.md", "--json"],
        b"",
    );
    let request = work.run_with(&[&args[..], &["--request-id", "private-ID"]].concat(), b"");
    for result in [&output, &refused, &alias, &request] {
        for stream in [&result.stdout, &result.stderr] {
            for token in [
                secret,
                "private-ID",
                &weavon::shared::sha256_hex(source.as_bytes()),
            ] {
                assert!(!contains(stream, token.as_bytes()));
            }
        }
    }
    for file in fs::read_dir(&work.0).unwrap() {
        let file = file.unwrap();
        if file.file_name() == "in.md" {
            continue;
        }
        assert!(!file.file_name().to_string_lossy().ends_with(".undo"));
        assert!(!contains(
            &fs::read(file.path()).unwrap(),
            secret.as_bytes()
        ));
    }
}

#[cfg(feature = "index")]
#[test]
fn reopening_a_stored_index_purges_old_backups_and_overlays() {
    use weavon_index::{
        DocPath, DocumentText, FileStamp, IndexConfig, IndexStore, Interrupt, SourceDocument,
    };
    let work = Work::new("index-purge");
    let store = IndexStore::new(work.0.join(".weavon/index"));
    let config = IndexConfig::default();
    let none = Interrupt::none();
    let term = "hiddenorchard";
    for name in ["letter.undo", "letter_overlay.png.json"] {
        work.write(name, term.as_bytes());
        store
            .edit(&config, &none, |builder| {
                builder.insert(SourceDocument {
                    path: DocPath::new(name)?,
                    stamp: FileStamp::default(),
                    content_hash: [1; 32],
                    text: DocumentText::from_plain_text("plain", "", term),
                })
            })
            .unwrap();
        let result = work.run_with(&["find", term, name], b"");
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
    }
    for args in [
        &["grep", term, ".", "--index"][..],
        &["find", term, "."],
        &["grep", term, "."],
    ] {
        let result = work.run_with(args, b"");
        assert_eq!(
            result.status.code(),
            Some(1),
            "{args:?} {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(result.stdout.is_empty());
    }
    let index = store.load(&config, &none).unwrap().unwrap();
    assert_eq!(index.documents().count(), 0);
}

#[test]
fn a_single_snapshot_decides_the_topics_for_streams_and_misnamed_files() {
    let work = Work::new("sniff");
    work.ok(&["doc.md", "-o", "real.pdf"]);
    let bytes = work.read("real.pdf");
    work.write("fake.md", &bytes);
    work.write("fake.pdf", b"Simple prose.\n");
    work.write("zero.md", b"");
    let real = work.run_with(&["check", "real.pdf", "--format=json"], b"");
    for file in ["-", "fake.md"] {
        let out = work.run_with(&["check", file, "--format=json"], &bytes);
        assert_eq!(out.status.code(), real.status.code());
        assert_eq!(out.stdout, real.stdout);
    }
    assert_eq!(
        work.run_with(&["check", "fake.pdf"], b"").status.code(),
        Some(0)
    );
    assert_eq!(
        work.run_with(&["check", "-f", "pdf", "fake.pdf"], b"")
            .status
            .code(),
        Some(1)
    );
    assert_eq!(
        work.run_with(&["check", "fake.pdf", "zero.md"], b"")
            .status
            .code(),
        Some(2)
    );
}

#[cfg(unix)]
#[test]
fn check_waits_for_a_terminal_only_with_an_explicit_stream_operand() {
    let work = Work::new("tty");
    for (args, expected) in [(&["check"][..], 6), (&["check", "-"][..], 0)] {
        let tty = nix::pty::openpty(None, None).unwrap();
        let mut input = fs::File::from(tty.master);
        input.write_all(b"Hello\n\x04").unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&work.0)
            .env_remove("WEAVON_COMPAT")
            .args(args)
            .stdin(tty.slave)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(expected), "{args:?}");
    }
}

#[cfg(feature = "office-edit")]
#[test]
fn each_choice_belongs_to_one_question_even_when_the_addresses_coincide() {
    let work = Work::new("two-questions");
    work.write("a.md", b"red car\n\nred bike\n\nblue car\n");
    work.ok(&["a.md", "-o", "a.docx"]);
    let spec = r#"[{"op":"replace-text","find":"red","replace":"black"},{"op":"replace-text","find":"car","replace":"bus"}]"#;
    work.write("choices-ops.json", spec.as_bytes());
    let args = ["edit", "a.docx", "--ops", "choices-ops.json", "--json"];
    let reply = work.run_with(&args, b"");
    let q: serde_json::Value = serde_json::from_slice(&reply.stdout).unwrap();
    let questions = q["questions"].as_array().unwrap();
    assert_eq!(questions.len(), 2);
    let choose = |i: usize, from: usize| {
        format!(
            "{}={}",
            questions[i]["id"].as_str().unwrap(),
            questions[from]["candidates"][1]["id"].as_str().unwrap()
        )
    };
    let a = choose(0, 0);
    let b = choose(1, 1);
    let cross = choose(1, 0);
    for extra in [&["--choose", &a][..], &["--choose", &a, "--choose", &cross]] {
        let output = work.run_with(&[&args[..], extra].concat(), b"");
        assert_eq!(output.status.code(), Some(4));
        assert!(!work.exists("a.edited.docx"));
    }
    work.ok(&[&args[..], &["--choose", &b, "--choose", &a]].concat());
    let text = work.plain("a.edited.docx");
    for expected in ["red car", "black bike", "blue bus"] {
        assert!(text.contains(expected), "{text}");
    }
}

#[cfg(feature = "office-edit")]
#[test]
fn undo_rejects_copies_and_links_and_doctor_reports_an_orphan() {
    let work = Work::new("orphan");
    let hash = sha256_hex(&work.read("doc.docx"));
    work.ok(&[
        "edit",
        "insert-paragraph",
        "doc.docx",
        "--at",
        "b1",
        "--text",
        "once",
        "--in-place",
        "--expect-sha256",
        &hash,
    ]);
    let backup = format!("doc.{hash}.undo");
    let copied = format!("copy.{hash}.undo");
    work.write("copy.docx", &work.read("doc.docx"));
    work.write(&copied, &work.read(&backup));
    let report: serde_json::Value = serde_json::from_str(&work.ok(&["doctor", "--json"])).unwrap();
    assert!(
        report["orphan_undo"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s.as_str().unwrap().ends_with(&copied))
    );
    work.write(
        &format!(".{copied}.weavon"),
        &work.read(&format!(".{backup}.weavon")),
    );
    work.fails(&["edit", "undo", "copy.docx"]);
    #[cfg(unix)]
    {
        fs::hard_link(work.0.join(&backup), work.0.join("linked")).unwrap();
        work.fails(&["edit", "undo", "doc.docx"]);
    }
}
#[cfg(feature = "office-edit")]
#[test]
fn edit_json_receipt_binds_binary_input_output_and_checker_version() {
    let work = Work::new("edit-receipt-binding");
    let before = work.read("doc.docx");
    let binary_sha256 = sha256_hex(&fs::read(env!("CARGO_BIN_EXE_weavon")).unwrap());
    let json = work.ok(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net revenue",
        "--replace",
        "Gross revenue",
        "-o",
        "bound.docx",
        "--json",
    ]);
    let after = work.read("bound.docx");
    let receipt: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(receipt["schema"], "weavon.edit");
    assert_eq!(receipt["checker_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(receipt["binary_sha256"], binary_sha256);
    assert_eq!(receipt["input_sha256"], sha256_hex(&before));
    assert_eq!(receipt["output_sha256"], sha256_hex(&after));
}

#[cfg(feature = "office-edit")]
#[test]
fn edit_undo_json_receipt_binds_binary_input_output_and_checker_version() {
    let work = Work::new("edit-undo-receipt-binding");
    let original = work.read("doc.docx");
    let original_sha = sha256_hex(&original);
    let binary_sha256 = sha256_hex(&fs::read(env!("CARGO_BIN_EXE_weavon")).unwrap());
    let edit_json = work.ok(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "Net revenue",
        "--replace",
        "Gross revenue",
        "--in-place",
        "--expect-sha256",
        &original_sha,
        "--json",
    ]);
    let edited = work.read("doc.docx");
    let edited_sha = sha256_hex(&edited);
    assert_ne!(edited_sha, original_sha);
    let edit_receipt: serde_json::Value = serde_json::from_str(&edit_json).unwrap();
    assert_eq!(edit_receipt["status"], "changed");
    assert_eq!(edit_receipt["input_sha256"], original_sha);
    assert_eq!(edit_receipt["output_sha256"], edited_sha);

    let list_json = work.ok(&["edit", "undo", "doc.docx", "--list", "--json"]);
    let list_receipt: serde_json::Value = serde_json::from_str(&list_json).unwrap();
    assert_eq!(list_receipt["schema"], "weavon.edit");
    assert_eq!(list_receipt["status"], "listed");
    assert_eq!(list_receipt["checker_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(list_receipt["binary_sha256"], binary_sha256);
    assert_eq!(list_receipt["input_sha256"], edited_sha);
    assert_eq!(list_receipt["output_sha256"], edited_sha);

    let undo_json = work.ok(&["edit", "undo", "doc.docx", "--json"]);
    let restored = work.read("doc.docx");
    assert_eq!(restored, original);
    let undo_receipt: serde_json::Value = serde_json::from_str(&undo_json).unwrap();
    assert_eq!(undo_receipt["schema"], "weavon.edit");
    assert_eq!(undo_receipt["status"], "restored");
    assert_eq!(undo_receipt["checker_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(undo_receipt["binary_sha256"], binary_sha256);
    assert_eq!(undo_receipt["input_sha256"], edited_sha);
    assert_eq!(undo_receipt["output_sha256"], original_sha);
}

#[cfg(feature = "office-edit")]
#[test]
fn both_cell_spellings_write_the_same_typed_workbook_and_required_calculation_rolls_back() {
    let work = Work::with_rows(
        "cell",
        "Sales",
        Some(r#"<row r="4"><c r="B4"><f>SUM(B2:B3)</f><v>31</v></c></row>"#),
    );
    let original = work.read("book.xlsx");
    let report = work.ok(&[
        "edit",
        "cell",
        "book.xlsx",
        "Sales/B2",
        "-17",
        "--json",
        "-o",
        "one.xlsx",
    ]);
    assert!(report.contains("StaleUncomputed"), "{report}");
    work.ok(&[
        "edit",
        "set-cell",
        "book.xlsx",
        "--at",
        "Sales/B2",
        "--value",
        "-17",
        "-o",
        "two.xlsx",
    ]);
    assert_eq!(work.read("one.xlsx"), work.read("two.xlsx"));
    assert!(work.plain("one.xlsx").contains("-17"));
    let failure = work.fails(&[
        "edit",
        "cell",
        "book.xlsx",
        "Sales/B2",
        "17",
        "--recalculate",
        "-o",
        "refused.xlsx",
    ]);
    assert!(failure.contains("E_CAPABILITY_MISSING"), "{failure}");
    assert!(!work.exists("refused.xlsx"));
    assert_eq!(work.read("book.xlsx"), original);
}

#[test]
#[cfg(feature = "office-edit")]
fn checkout_commit_binds_text_to_file_revision_selection_and_order() {
    let work = Work::with_book("checkout", "Sales");
    let view = work.ok(&["edit", "checkout", "doc.docx", "--at", "b2"]);
    assert!(view.contains("the total is due."), "{view}");
    let changed = view.replace("total is due.", "price is *5* [net]_%.");
    let args = ["edit", "commit", "doc.docx", "-", "-o", "result.docx"];
    for bad in [
        changed.lines().take(2).collect::<Vec<_>>().join("\n") + "\n",
        changed.replace("selection b2", "selection b1"),
        format!("{changed}#p0002 extra\n"),
    ] {
        work.fails_with(&args, bad.as_bytes());
        assert!(!work.exists("result.docx"));
    }
    work.ok_with(&args, view.as_bytes());
    assert!(!work.exists("result.docx"));
    work.ok_with(&args, changed.as_bytes());
    let exact = work.ok(&["edit", "checkout", "result.docx", "--at", "b2"]);
    assert!(exact.contains("price is *5* [net]_%."), "{exact}");
    work.write("doc.docx", &work.read("result.docx"));
    work.fails_with(
        &["edit", "commit", "doc.docx", "-", "-o", "stale.docx"],
        changed.as_bytes(),
    );
    assert!(!work.exists("stale.docx"));
    for (source, out, old, new) in [
        ("book.xlsx", "sales.xlsx", "number 12", "number 73"),
        ("deck.pptx", "deck2.pptx", "Costs fell.", "Costs rose."),
    ] {
        let input = format!("{source}.txt");
        work.ok(&["edit", "checkout", source, "-o", &input]);
        let view = String::from_utf8(work.read(&input)).unwrap();
        assert!(view.contains(old), "{view}");
        work.write("view.txt", view.replace(old, new).as_bytes());
        work.ok(&["edit", "commit", source, "view.txt", "-o", out]);
        let edited = work.ok(&["edit", "checkout", out]);
        assert!(edited.contains(new), "{edited}");
    }
}

#[cfg(all(feature = "office-edit", feature = "server"))]
#[test]
fn cli_and_mcp_publish_the_same_host_calculated_workbook() {
    use weavon::edit::calculation::{
        Calculator, CellAddress, CellContent, Evaluation, Request, Response,
    };
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_server::{McpConfig, McpServer};

    struct Reference;
    impl Calculator for Reference {
        fn calculate(&self, request: Request<'_>) -> Option<Response> {
            let address = |s: &str| CellAddress::new("Sales", s.parse().unwrap());
            assert_eq!(request.max_steps, 3);
            assert_eq!(request.changes.len(), 1);
            assert_eq!(request.changes[0].address, address("B2"));
            assert!(
                matches!(request.workbook.content(&address("B4")), Some(CellContent::Formula {expr, ..}) if expr == "B2")
            );
            let CellContent::Literal(value) = request.workbook.content(&address("B2"))? else {
                return None;
            };
            let mut evaluation = Evaluation::default();
            evaluation.values.insert(address("B4"), value.clone());
            Some(Response {
                id: request.id,
                evaluation,
                steps: 3,
            })
        }
    }
    let work = Work::with_rows(
        "host",
        "Sales",
        Some(r#"<row r="4"><c r="B4" s="2"><f>B2</f><v>12</v></c></row>"#),
    );
    let source = work.read("book.xlsx");
    let input = work.0.join("book.xlsx");
    let output = work.0.join("cli.xlsx");
    let args = [
        "cell",
        input.to_str().unwrap(),
        "Sales/B2",
        "17",
        "--recalculate",
        "-o",
        output.to_str().unwrap(),
    ]
    .map(str::to_owned);
    assert_eq!(
        weavon_cli::subcommands::edit_with_calculator(&args, &Reference, 3).unwrap(),
        0
    );
    let server = McpServer::new(McpConfig {
        root: Some(work.0.clone()),
        allow_write: true,
        ..Default::default()
    })
    .unwrap()
    .with_calculator(Reference, 3);
    let message = serde_json::json!({
        "jsonrpc":"2.0", "id":1, "method":"tools/call",
        "params":{"name":"edit","arguments":{"operation":"set-cell","path":"book.xlsx","address":"Sales/B2","value":"17","type":"number","recalculate":true,"output":"mcp.xlsx"}}
    });
    let reply = server.handle(message.to_string().as_bytes()).unwrap();
    assert!(reply.contains("Evaluated"), "{reply}");
    let bytes = work.read("cli.xlsx");
    assert_eq!(bytes, work.read("mcp.xlsx"));
    assert_eq!(source, work.read("book.xlsx"));
    let mut zip = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    let xml = String::from_utf8(zip.read("xl/worksheets/sheet1.xml").unwrap().unwrap()).unwrap();
    assert!(
        xml.contains(r#"<c r="B4" s="2"><f>B2</f><v>17</v></c>"#),
        "{xml}"
    );
}

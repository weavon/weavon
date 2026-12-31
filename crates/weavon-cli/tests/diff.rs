//! Integration tests for Excel formula diff, uncached formula reads, and edit recalculation.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "test failures abort directly with the observed output"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const SML: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

struct TestDir(PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-ec7-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        fs::write(self.0.join(name), bytes).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .args(args)
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.0.join("home"))
            .stdin(Stdio::null())
            .output()
            .expect("run weavon")
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn build_xlsx(sheets: &[(&str, &str)], calc_pr: &str) -> Vec<u8> {
    let mut sheet_tags = String::new();
    let mut rel_tags = String::new();
    let mut overrides = String::new();
    let mut zip = ArchiveWriter::new();
    for (idx, (name, rows)) in sheets.iter().enumerate() {
        let num = idx + 1;
        sheet_tags.push_str(&format!(
            r#"<sheet name="{name}" sheetId="{num}" r:id="rId{num}"/>"#
        ));
        rel_tags.push_str(&format!(
            r#"<Relationship Id="rId{num}" Type="{REL_NS}/worksheet" Target="worksheets/sheet{num}.xml"/>"#
        ));
        overrides.push_str(&format!(
            r#"<Override PartName="/xl/worksheets/sheet{num}.xml" ContentType="{SML}.worksheet+xml"/>"#
        ));
        let sheet_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{MAIN_NS}"><sheetData>{rows}</sheetData></worksheet>"#
        );
        zip.write_deflated(
            &format!("xl/worksheets/sheet{num}.xml"),
            sheet_xml.as_bytes(),
        )
        .unwrap();
    }
    let types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{TYPES_NS}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{SML}.sheet.main+xml"/>{overrides}</Types>"#
    );
    let root_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PKG_REL_NS}"><Relationship Id="rId1" Type="{REL_NS}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    );
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><sheets>{sheet_tags}</sheets>{calc_pr}</workbook>"#
    );
    let book_rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PKG_REL_NS}">{rel_tags}</Relationships>"#
    );
    for (path, content) in [
        ("[Content_Types].xml", types),
        ("_rels/.rels", root_rels),
        ("xl/workbook.xml", workbook),
        ("xl/_rels/workbook.xml.rels", book_rels),
    ] {
        zip.write_deflated(path, content.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

fn read_part(path: &Path, entry: &str) -> String {
    let bytes = fs::read(path).unwrap();
    let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    String::from_utf8(archive.read(entry).unwrap().unwrap()).unwrap()
}

#[test]
fn xlsx_diff_detects_formula_replaced_with_same_literal_value() {
    let dir = TestDir::new("formula-literal");
    let old_rows = concat!(
        r#"<row r="1"><c r="B1"><v>20</v></c><c r="C1"><f>SUM(B1:B2)</f><v>37</v></c></row>"#,
        r#"<row r="2"><c r="B2"><v>17</v></c></row>"#,
    );
    let new_rows = concat!(
        r#"<row r="1"><c r="B1"><v>20</v></c><c r="C1"><v>37</v></c></row>"#,
        r#"<row r="2"><c r="B2"><v>17</v></c></row>"#,
    );
    dir.write("old.xlsx", &build_xlsx(&[("Sheet1", old_rows)], ""));
    dir.write("new.xlsx", &build_xlsx(&[("Sheet1", new_rows)], ""));

    let human = dir.run(&[
        "diff",
        "old.xlsx",
        "new.xlsx",
        "--exit-code",
        "--stats",
        "-t",
        "criticmarkup",
    ]);
    let human_out = String::from_utf8_lossy(&human.stdout);
    let human_err = String::from_utf8_lossy(&human.stderr);
    assert_eq!(
        human.status.code(),
        Some(1),
        "expected diff exit code 1, got {:?}\nstdout: {human_out}\nstderr: {human_err}",
        human.status.code()
    );
    assert!(
        human_out.contains("=SUM(B1:B2)") && human_out.contains("Sheet1!C1"),
        "expected formula removal in human diff\nstdout: {human_out}\nstderr: {human_err}"
    );
    assert!(
        human_err.contains("Sheet1!C1"),
        "expected Sheet1!C1 in --stats\nstderr: {human_err}"
    );

    let json = dir.run(&["diff", "old.xlsx", "new.xlsx", "--exit-code", "-t", "json"]);
    let json_out = String::from_utf8_lossy(&json.stdout);
    let json_err = String::from_utf8_lossy(&json.stderr);
    assert_eq!(
        json.status.code(),
        Some(1),
        "expected json diff exit code 1\nstdout: {json_out}\nstderr: {json_err}"
    );
    let parsed: serde_json::Value = serde_json::from_str(&json_out).unwrap();
    let cells = parsed["xlsx_cells"]
        .as_array()
        .expect("xlsx_cells array missing from JSON diff output");
    assert_eq!(cells.len(), 1, "{cells:?}");
    let diff = &cells[0];
    assert_eq!(diff["sheet"], "Sheet1");
    assert_eq!(diff["cell"], "C1");
    assert_eq!(diff["old_formula"], "=SUM(B1:B2)");
    assert!(diff["new_formula"].is_null(), "{diff}");
    assert_eq!(diff["new_value"]["type"], "number");
    assert_eq!(diff["new_value"]["value"], "37");
    assert_eq!(diff["old_cached"]["type"], "number");
    assert_eq!(diff["old_cached"]["value"], "37");
    assert!(diff["new_cached"].is_null(), "{diff}");
    assert_eq!(diff["formula_changed"], true);
}

#[test]
fn xlsx_diff_detects_formula_change_cached_drift_and_type_change() {
    let dir = TestDir::new("formula-and-cached");
    let sum_rows = concat!(
        r#"<row r="1"><c r="B1"><v>20</v></c><c r="C1"><f>SUM(B1:B2)</f><v>37</v></c></row>"#,
        r#"<row r="2"><c r="B2"><v>17</v></c></row>"#,
    );
    let add_rows = concat!(
        r#"<row r="1"><c r="B1"><v>20</v></c><c r="C1"><f>B1+B2</f><v>37</v></c></row>"#,
        r#"<row r="2"><c r="B2"><v>17</v></c></row>"#,
    );
    let drift_rows = concat!(
        r#"<row r="1"><c r="B1"><v>20</v></c><c r="C1"><f>SUM(B1:B2)</f><v>40</v></c></row>"#,
        r#"<row r="2"><c r="B2"><v>17</v></c></row>"#,
    );
    let num_rows = r#"<row r="1"><c r="C1"><v>37</v></c></row>"#;
    let str_rows = r#"<row r="1"><c r="C1" t="inlineStr"><is><t>37</t></is></c></row>"#;

    dir.write("sum.xlsx", &build_xlsx(&[("Sheet1", sum_rows)], ""));
    dir.write("add.xlsx", &build_xlsx(&[("Sheet1", add_rows)], ""));
    dir.write("drift.xlsx", &build_xlsx(&[("Sheet1", drift_rows)], ""));
    dir.write("num.xlsx", &build_xlsx(&[("Sheet1", num_rows)], ""));
    dir.write("str.xlsx", &build_xlsx(&[("Sheet1", str_rows)], ""));

    let expr = dir.run(&["diff", "sum.xlsx", "add.xlsx", "--exit-code", "-t", "json"]);
    assert_eq!(expr.status.code(), Some(1));
    let parsed: serde_json::Value = serde_json::from_slice(&expr.stdout).unwrap();
    let cells = parsed["xlsx_cells"].as_array().expect("xlsx_cells missing");
    assert_eq!(cells.len(), 1, "{cells:?}");
    assert_eq!(cells[0]["old_formula"], "=SUM(B1:B2)");
    assert_eq!(cells[0]["new_formula"], "=B1+B2");
    assert_eq!(cells[0]["formula_changed"], true);
    assert_eq!(cells[0]["cached_changed"], false);

    let drift = dir.run(&[
        "diff",
        "sum.xlsx",
        "drift.xlsx",
        "--exit-code",
        "-t",
        "json",
    ]);
    assert_eq!(drift.status.code(), Some(1));
    let parsed: serde_json::Value = serde_json::from_slice(&drift.stdout).unwrap();
    let cells = parsed["xlsx_cells"].as_array().expect("xlsx_cells missing");
    assert_eq!(cells.len(), 1, "{cells:?}");
    assert_eq!(cells[0]["old_formula"], "=SUM(B1:B2)");
    assert_eq!(cells[0]["new_formula"], "=SUM(B1:B2)");
    assert_eq!(cells[0]["formula_changed"], false);
    assert_eq!(cells[0]["cached_changed"], true);
    assert_eq!(cells[0]["old_cached"]["value"], "37");
    assert_eq!(cells[0]["new_cached"]["value"], "40");

    let typed = dir.run(&["diff", "num.xlsx", "str.xlsx", "--exit-code", "-t", "json"]);
    assert_eq!(typed.status.code(), Some(1));
    let parsed: serde_json::Value = serde_json::from_slice(&typed.stdout).unwrap();
    let cells = parsed["xlsx_cells"].as_array().expect("xlsx_cells missing");
    assert_eq!(cells.len(), 1, "{cells:?}");
    assert_eq!(cells[0]["old_value"]["type"], "number");
    assert_eq!(cells[0]["new_value"]["type"], "string");
    assert_eq!(cells[0]["value_changed"], true);

    let same = dir.run(&["diff", "sum.xlsx", "sum.xlsx", "--exit-code", "-t", "json"]);
    assert_eq!(same.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&same.stdout).unwrap();
    assert_eq!(parsed["xlsx_cells"].as_array().unwrap().len(), 0);
}

#[test]
fn xlsx_read_and_extract_warn_and_evaluate_or_mark_uncached_formulas() {
    let dir = TestDir::new("uncached-read");
    let supported_rows = concat!(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1"><v>20</v></c></row>"#,
        r#"<row r="2"><c r="A2" t="inlineStr"><is><t>Extra</t></is></c><c r="B2"><v>17</v></c></row>"#,
        r#"<row r="3"><c r="A3" t="inlineStr"><is><t>Total</t></is></c><c r="B3"><f>SUM(B1:B2)</f></c></row>"#,
    );
    let unsupported_rows =
        r#"<row r="1"><c r="A1"><v>20</v></c><c r="B1"><f>VLOOKUP(A1,A1:B2,2,FALSE)</f></c></row>"#;
    dir.write(
        "supported.xlsx",
        &build_xlsx(
            &[("Budget", supported_rows)],
            r#"<calcPr fullCalcOnLoad="1"/>"#,
        ),
    );
    dir.write(
        "unsupported.xlsx",
        &build_xlsx(
            &[("Lookup", unsupported_rows)],
            r#"<calcPr fullCalcOnLoad="1"/>"#,
        ),
    );

    for args in [
        &["supported.xlsx", "-t", "plain"][..],
        &["extract", "supported.xlsx"][..],
    ] {
        let out = dir.run(args);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {stderr}");
        assert!(
            stdout.contains("37"),
            "expected recalculated 37 for {args:?}\nstdout: {stdout}\nstderr: {stderr}"
        );
        assert!(
            stderr.contains("W_XLSX_FORMULA_UNCACHED")
                && stderr.contains("Budget")
                && stderr.contains("B3"),
            "expected W_XLSX_FORMULA_UNCACHED naming Budget and B3 for {args:?}\nstderr: {stderr}"
        );
    }

    for args in [
        &["unsupported.xlsx", "-t", "plain"][..],
        &["extract", "unsupported.xlsx"][..],
    ] {
        let out = dir.run(args);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {stderr}");
        assert!(
            stdout.contains("uncached") && stdout.contains("VLOOKUP"),
            "expected explicit uncached marker for {args:?}\nstdout: {stdout}\nstderr: {stderr}"
        );
        assert!(
            stderr.contains("W_XLSX_FORMULA_UNCACHED")
                && stderr.contains("Lookup")
                && stderr.contains("B1"),
            "expected W_XLSX_FORMULA_UNCACHED naming Lookup and B1 for {args:?}\nstderr: {stderr}"
        );
    }
}

#[cfg(feature = "office-edit")]
#[test]
fn xlsx_edit_recalculates_dependent_chain_and_warns_on_unsupported_formula() {
    let dir = TestDir::new("edit-recalc");
    let sheet1 = concat!(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Part A</t></is></c><c r="B1"><v>20</v></c></row>"#,
        r#"<row r="2"><c r="A2" t="inlineStr"><is><t>Part B</t></is></c><c r="B2"><v>17</v></c></row>"#,
        r#"<row r="3"><c r="A3" t="inlineStr"><is><t>Total</t></is></c><c r="B3"><f>SUM(B1:B2)</f><v>37</v></c></row>"#,
        r#"<row r="4"><c r="A4" t="inlineStr"><is><t>Double</t></is></c><c r="B4"><f>B3*2</f><v>74</v></c></row>"#,
    );
    let sheet2 = r#"<row r="1"><c r="A1"><f>Sheet1!B3+10</f><v>47</v></c></row>"#;
    dir.write(
        "calc.xlsx",
        &build_xlsx(&[("Sheet1", sheet1), ("Summary", sheet2)], ""),
    );

    let edit_out = dir.run(&[
        "edit",
        "set-cell",
        "calc.xlsx",
        "--at",
        "Sheet1/B1",
        "--value",
        "30",
        "-o",
        "calc_edited.xlsx",
    ]);
    assert_eq!(
        edit_out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&edit_out.stderr)
    );

    let s1_xml = read_part(&dir.0.join("calc_edited.xlsx"), "xl/worksheets/sheet1.xml");
    let s2_xml = read_part(&dir.0.join("calc_edited.xlsx"), "xl/worksheets/sheet2.xml");
    assert!(
        s1_xml.contains(r#"<c r="B3"><f>SUM(B1:B2)</f><v>47</v></c>"#),
        "expected recalculated B3=47 in {s1_xml}"
    );
    assert!(
        s1_xml.contains(r#"<c r="B4"><f>B3*2</f><v>94</v></c>"#),
        "expected recalculated B4=94 in {s1_xml}"
    );
    assert!(
        s2_xml.contains(r#"<c r="A1"><f>Sheet1!B3+10</f><v>57</v></c>"#),
        "expected cross-sheet recalculated Summary!A1=57 in {s2_xml}"
    );

    let plain = dir.run(&["calc_edited.xlsx", "-t", "plain"]);
    let plain_out = String::from_utf8_lossy(&plain.stdout);
    let plain_err = String::from_utf8_lossy(&plain.stderr);
    assert_eq!(plain.status.code(), Some(0), "{plain_err}");
    assert!(
        plain_out.contains("47") && plain_out.contains("94") && plain_out.contains("57"),
        "expected recalculated totals in plain output: {plain_out}"
    );
    assert!(
        !plain_err.contains("W_XLSX_FORMULA_UNCACHED"),
        "expected no stale warning after full recalculation: {plain_err}"
    );

    let unsup_rows = r#"<row r="1"><c r="B1"><v>20</v></c><c r="C1"><f>VLOOKUP(B1,A1:B2,2,FALSE)</f><v>99</v></c></row>"#;
    dir.write("unsup.xlsx", &build_xlsx(&[("Sheet1", unsup_rows)], ""));
    let unsup_edit = dir.run(&[
        "edit",
        "set-cell",
        "unsup.xlsx",
        "--at",
        "Sheet1/B1",
        "--value",
        "30",
        "-o",
        "unsup_edited.xlsx",
    ]);
    let unsup_err = String::from_utf8_lossy(&unsup_edit.stderr);
    assert_eq!(unsup_edit.status.code(), Some(0), "{unsup_err}");
    assert!(
        unsup_err.contains("W_XLSX_FORMULA_UNCACHED")
            && unsup_err.contains("Sheet1")
            && unsup_err.contains("C1"),
        "expected W_XLSX_FORMULA_UNCACHED on edit of unsupported formula\nstderr: {unsup_err}"
    );
    let unsup_xml = read_part(&dir.0.join("unsup_edited.xlsx"), "xl/worksheets/sheet1.xml");
    assert!(
        unsup_xml.contains(r#"<c r="C1"><f>VLOOKUP(B1,A1:B2,2,FALSE)</f></c>"#),
        "expected stale <v> stripped for unsupported formula: {unsup_xml}"
    );
    let read_unsup = dir.run(&["unsup_edited.xlsx", "-t", "plain"]);
    let read_unsup_out = String::from_utf8_lossy(&read_unsup.stdout);
    let read_unsup_err = String::from_utf8_lossy(&read_unsup.stderr);
    assert_eq!(read_unsup.status.code(), Some(0), "{read_unsup_err}");
    assert!(
        read_unsup_out.contains("uncached") && read_unsup_out.contains("VLOOKUP"),
        "expected explicit uncached marker after edit: {read_unsup_out}"
    );
    assert!(
        read_unsup_err.contains("W_XLSX_FORMULA_UNCACHED") && read_unsup_err.contains("C1"),
        "expected W_XLSX_FORMULA_UNCACHED on read after edit: {read_unsup_err}"
    );
}

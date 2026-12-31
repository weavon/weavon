//! Integration tests for Excel formula diff, uncached formula reads, and edit recalculation.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "test failures abort directly with the observed output"
)]

use std::fs;
#[cfg(feature = "office-edit")]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use weavon_archive::zip::ArchiveWriter;
#[cfg(feature = "office-edit")]
use weavon_archive::zip::{Archive, ArchiveLimits};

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
            "weavon-xlsx-diff-{label}-{}-{:?}",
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

#[cfg(feature = "office-edit")]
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

fn build_xlsx_with_names(sheets: &[(&str, &str)], defined_names: &str) -> Vec<u8> {
    let extra = if defined_names.is_empty() {
        String::new()
    } else {
        format!("<definedNames>{defined_names}</definedNames>")
    };
    build_xlsx(sheets, &extra)
}

#[test]
fn xlsx_diff_distinguishes_error_cells_from_text_in_json_and_criticmarkup() {
    let dir = TestDir::new("diff-error-type");
    let text_err = r#"<row r="1"><c r="A1" t="inlineStr"><is><t>#DIV/0!</t></is></c></row>"#;
    let real_err = r#"<row r="1"><c r="A1" t="e"><v>#DIV/0!</v></c></row>"#;
    dir.write("text_err.xlsx", &build_xlsx(&[("Data", text_err)], ""));
    dir.write("real_err.xlsx", &build_xlsx(&[("Data", real_err)], ""));

    let err_json = dir.run(&[
        "diff",
        "text_err.xlsx",
        "real_err.xlsx",
        "--exit-code",
        "--json",
    ]);
    assert_eq!(err_json.status.code(), Some(1), "error diff JSON exit code");
    let parsed: serde_json::Value = serde_json::from_slice(&err_json.stdout).unwrap();
    let cells = parsed["xlsx_cells"].as_array().unwrap();
    assert_eq!(cells.len(), 1, "{cells:?}");
    assert_eq!(cells[0]["old_value"]["type"], "string");
    assert_eq!(cells[0]["new_value"]["type"], "error");
    assert_eq!(cells[0]["value_changed"], true);

    let err_cm = dir.run(&[
        "diff",
        "text_err.xlsx",
        "real_err.xlsx",
        "--exit-code",
        "--stats",
        "-t",
        "criticmarkup",
    ]);
    assert_eq!(
        err_cm.status.code(),
        Some(1),
        "error diff criticmarkup exit code"
    );
    let err_cm_stderr = String::from_utf8_lossy(&err_cm.stderr);
    assert!(
        err_cm_stderr.contains("Changed Data!A1") && !err_cm_stderr.contains("0 modified"),
        "expected modified block and Data!A1 in stats: {err_cm_stderr}"
    );

    let cached_str = r#"<row r="1"><c r="A1" t="str"><f>1/0</f><v>#DIV/0!</v></c></row>"#;
    let cached_err = r#"<row r="1"><c r="A1" t="e"><f>1/0</f><v>#DIV/0!</v></c></row>"#;
    dir.write("cached_str.xlsx", &build_xlsx(&[("Data", cached_str)], ""));
    dir.write("cached_err.xlsx", &build_xlsx(&[("Data", cached_err)], ""));
    let cached_json = dir.run(&[
        "diff",
        "cached_str.xlsx",
        "cached_err.xlsx",
        "--exit-code",
        "--json",
    ]);
    assert_eq!(cached_json.status.code(), Some(1), "cachedError exit code");
    let parsed: serde_json::Value = serde_json::from_slice(&cached_json.stdout).unwrap();
    let cells = parsed["xlsx_cells"].as_array().unwrap();
    assert_eq!(cells.len(), 1, "{cells:?}");
    assert_eq!(cells[0]["old_cached"]["type"], "string");
    assert_eq!(cells[0]["new_cached"]["type"], "error");
    assert_eq!(cells[0]["cached_changed"], true);
}

#[test]
fn xlsx_diff_detects_array_range_and_defined_name_retarget() {
    let dir = TestDir::new("diff-scope");
    let wide_arr = concat!(
        r#"<row r="1"><c r="A1"><f t="array" ref="A1:A2">B1:B2*2</f><v>2</v></c><c r="B1"><v>1</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>4</v></c><c r="B2"><v>2</v></c></row>"#,
    );
    let narrow_arr = concat!(
        r#"<row r="1"><c r="A1"><f t="array" ref="A1">B1:B2*2</f><v>2</v></c><c r="B1"><v>1</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>4</v></c><c r="B2"><v>2</v></c></row>"#,
    );
    dir.write("arr_wide.xlsx", &build_xlsx(&[("Data", wide_arr)], ""));
    dir.write("arr_narrow.xlsx", &build_xlsx(&[("Data", narrow_arr)], ""));
    let arr_json = dir.run(&[
        "diff",
        "arr_wide.xlsx",
        "arr_narrow.xlsx",
        "--exit-code",
        "--json",
    ]);
    assert_eq!(arr_json.status.code(), Some(1), "arrayref exit code");
    let parsed: serde_json::Value = serde_json::from_slice(&arr_json.stdout).unwrap();
    let cells = parsed["xlsx_cells"].as_array().unwrap();
    assert_eq!(cells.len(), 2, "{cells:?}");
    assert_eq!(cells[0]["cell"], "A1");
    assert_eq!(cells[0]["formula_changed"], true);
    assert_eq!(cells[1]["cell"], "A2");
    assert_eq!(cells[1]["formula_changed"], true);

    let named_rows = concat!(
        r#"<row r="1"><c r="A1"><v>3</v></c><c r="B1"><f>Rate</f><v>3</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>3</v></c></row>"#,
    );
    dir.write(
        "rate_a1.xlsx",
        &build_xlsx_with_names(
            &[("Data", named_rows)],
            r#"<definedName name="Rate">Data!$A$1</definedName>"#,
        ),
    );
    dir.write(
        "rate_a2.xlsx",
        &build_xlsx_with_names(
            &[("Data", named_rows)],
            r#"<definedName name="Rate">Data!$A$2</definedName>"#,
        ),
    );
    let retarget_json = dir.run(&[
        "diff",
        "rate_a1.xlsx",
        "rate_a2.xlsx",
        "--exit-code",
        "--json",
    ]);
    assert_eq!(retarget_json.status.code(), Some(1), "retarget exit code");
    let parsed: serde_json::Value = serde_json::from_slice(&retarget_json.stdout).unwrap();
    let cells = parsed["xlsx_cells"].as_array().unwrap();
    assert_eq!(cells.len(), 1, "{cells:?}");
    assert_eq!(cells[0]["cell"], "B1");
    assert_eq!(cells[0]["formula_changed"], true);
}

#[test]
fn xlsx_diff_emits_structured_diagnostics_for_uncached_formulas() {
    let dir = TestDir::new("diff-uncached-diags");
    let cached_sin = r#"<row r="1"><c r="A1"><f>SIN(1.5707963267948966)</f><v>1</v></c></row>"#;
    let uncached_sin = r#"<row r="1"><c r="A1"><f>SIN(1.5707963267948966)</f></c></row>"#;
    dir.write("sin_cached.xlsx", &build_xlsx(&[("Data", cached_sin)], ""));
    dir.write(
        "sin_uncached.xlsx",
        &build_xlsx(&[("Data", uncached_sin)], ""),
    );

    let one_uncached = dir.run(&[
        "diff",
        "sin_cached.xlsx",
        "sin_uncached.xlsx",
        "--exit-code",
        "--json",
    ]);
    assert_eq!(one_uncached.status.code(), Some(1));
    let parsed: serde_json::Value = serde_json::from_slice(&one_uncached.stdout).unwrap();
    let diags = parsed["diagnostics"]
        .as_array()
        .expect("diagnostics array missing in diff --json");
    assert!(
        diags.iter().any(|d| d["code"] == "W_XLSX_FORMULA_UNCACHED"),
        "expected W_XLSX_FORMULA_UNCACHED in diff --json diagnostics: {diags:?}"
    );

    let both_uncached = dir.run(&[
        "diff",
        "sin_uncached.xlsx",
        "sin_uncached.xlsx",
        "--exit-code",
        "--json",
    ]);
    assert_eq!(both_uncached.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&both_uncached.stdout).unwrap();
    assert_eq!(parsed["xlsx_cells"].as_array().unwrap().len(), 0);
    let diags = parsed["diagnostics"]
        .as_array()
        .expect("diagnostics array missing when both sides lack cache");
    assert!(
        diags.iter().any(|d| d["code"] == "W_XLSX_FORMULA_UNCACHED"),
        "expected W_XLSX_FORMULA_UNCACHED when both sides lack cache: {diags:?}"
    );

    let plain_conv = dir.run(&["sin_uncached.xlsx", "-t", "json"]);
    assert_eq!(plain_conv.status.code(), Some(0));
    let conv_json: serde_json::Value = serde_json::from_slice(&plain_conv.stdout).unwrap();
    assert!(conv_json.get("pandoc-api-version").is_some());
    assert!(conv_json.get("diagnostics").is_none());
    assert!(conv_json.get("xlsx_cells").is_none());
}

#[cfg(feature = "office-edit")]
#[test]
fn xlsx_edit_handles_blank_aggregates_and_signed_zero() {
    let dir = TestDir::new("edit-blank-zero");

    let blank_rows = concat!(
        r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>Z1</f><v>0</v></c>"#,
        r#"<c r="C1"><f>COUNT(A1:B1)</f><v>2</v></c>"#,
        r#"<c r="D1"><f>AVERAGE(A1:B1)</f><v>1</v></c>"#,
        r#"<c r="E1"><f>COUNTA(A1:B1)</f><v>2</v></c></row>"#,
    );
    dir.write("blank.xlsx", &build_xlsx(&[("Data", blank_rows)], ""));
    let out = dir.run(&[
        "edit",
        "set-cell",
        "blank.xlsx",
        "--at",
        "Data/A1",
        "--value",
        "10",
        "-o",
        "blank_out.xlsx",
        "--json",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let xml = read_part(&dir.0.join("blank_out.xlsx"), "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<c r="B1"><f>Z1</f><v>0</v></c>"#), "{xml}");
    assert!(
        xml.contains(r#"<c r="C1"><f>COUNT(A1:B1)</f><v>2</v></c>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<c r="D1"><f>AVERAGE(A1:B1)</f><v>5</v></c>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<c r="E1"><f>COUNTA(A1:B1)</f><v>2</v></c>"#),
        "{xml}"
    );

    let precision_rows = concat!(
        r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>A1/2</f><v>1</v></c>"#,
        r#"<c r="C1"><f>IF(A1*0=0,1,0)</f><v>1</v></c>"#,
        r#"<c r="D1"><f>IF(-A1*0=0,1,0)</f><v>1</v></c></row>"#,
    );
    dir.write(
        "precision.xlsx",
        &build_xlsx(&[("Data", precision_rows)], ""),
    );
    let out = dir.run(&[
        "edit",
        "set-cell",
        "precision.xlsx",
        "--at",
        "Data/A1",
        "--value",
        "10",
        "-o",
        "precision_out.xlsx",
        "--json",
    ]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let xml = read_part(
        &dir.0.join("precision_out.xlsx"),
        "xl/worksheets/sheet1.xml",
    );
    assert!(
        xml.contains(r#"<c r="B1"><f>A1/2</f><v>5</v></c>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<c r="C1"><f>IF(A1*0=0,1,0)</f><v>1</v></c>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<c r="D1"><f>IF(-A1*0=0,1,0)</f><v>1</v></c>"#),
        "{xml}"
    );
}

#[test]
fn xlsx_invalid_explicit_refs_and_data_table_binding_diffs() {
    let dir = TestDir::new("bounds-and-dt-diff");
    let implicit_bad = concat!(
        r#"<row r="1"><c r="A1"><v>2</v></c><c r="XFE1"><v>99</v></c>"#,
        r#"<c><v>5</v></c><c r="C1"><f>A1+B1</f><v>7</v></c></row>"#,
    );
    let explicit_ok = concat!(
        r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><v>5</v></c>"#,
        r#"<c r="C1"><f>A1+B1</f><v>7</v></c></row>"#,
    );
    dir.write("bad.xlsx", &build_xlsx(&[("Data", implicit_bad)], ""));
    dir.write("good.xlsx", &build_xlsx(&[("Data", explicit_ok)], ""));

    let read = dir.run(&["read", "bad.xlsx#Data/A1:C1"]);
    assert_eq!(read.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&read.stdout), "2\t5\t7\n");

    let diff = dir.run(&["diff", "bad.xlsx", "good.xlsx", "--exit-code", "--json"]);
    assert_eq!(
        diff.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&diff.stdout)
    );

    let dt = |attrs: &str| {
        format!(
            concat!(
                r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>D1*2+E1*3</f><v>10</v></c><c r="D1"><v>2</v></c><c r="E1"><v>2</v></c></row>"#,
                r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><f t="dataTable" ref="B2:B3" {attrs}/><v>10</v></c></row>"#,
                r#"<row r="3"><c r="A3"><v>2</v></c><c r="B3"><v>10</v></c></row>"#,
            ),
            attrs = attrs,
        )
    };
    for (tag, a, b) in [
        ("retarget", r#"r1="D1""#, r#"r1="E1""#),
        (
            "swap",
            r#"dt2D="1" r1="D1" r2="E1""#,
            r#"dt2D="1" r1="E1" r2="D1""#,
        ),
        ("orient", r#"r1="D1""#, r#"r1="D1" dtr="1""#),
    ] {
        let left = format!("{tag}_a.xlsx");
        let right = format!("{tag}_b.xlsx");
        dir.write(&left, &build_xlsx(&[("Data", &dt(a))], ""));
        dir.write(&right, &build_xlsx(&[("Data", &dt(b))], ""));
        let j = dir.run(&["diff", &left, &right, "--exit-code", "--json"]);
        assert_eq!(j.status.code(), Some(1), "{tag} json");
        let parsed: serde_json::Value = serde_json::from_slice(&j.stdout).unwrap();
        let cells = parsed["xlsx_cells"].as_array().unwrap();
        assert_eq!(cells.len(), 2, "{tag}: {cells:?}");
        assert_eq!(cells[0]["formula_changed"], true, "{tag}: {cells:?}");
        let cm = dir.run(&[
            "diff",
            &left,
            &right,
            "--exit-code",
            "--stats",
            "-t",
            "criticmarkup",
        ]);
        assert_eq!(cm.status.code(), Some(1), "{tag} criticmarkup");
        assert!(
            String::from_utf8_lossy(&cm.stderr).contains("Data!B2"),
            "{tag}: {}",
            String::from_utf8_lossy(&cm.stderr)
        );
    }
}

#[cfg(feature = "office-edit")]
#[test]
fn xlsx_edit_and_reopen_keep_unavailable_range_dependents_uncached() {
    let dir = TestDir::new("reopen-unavailable-ranges");
    let sheet1 = concat!(
        r#"<row r="1"><c r="A1"><v>2</v></c><c r="B1"><f>D1*2</f><v>4</v></c><c r="D1"><v>2</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>3</v></c><c r="B2"><f t="dataTable" ref="B2:B3" r1="D1"/><v>6</v></c><c r="C2"><f>B3+1</f><v>9</v></c><c r="E2"><f>SUM(B2:B3)</f><v>14</v></c></row>"#,
        r#"<row r="3"><c r="A3"><v>4</v></c></row>"#,
    );
    let sheet2 = r#"<row r="1"><c r="A1"><f>Data!B3+1</f><v>9</v></c></row>"#;
    dir.write(
        "sparse.xlsx",
        &build_xlsx(&[("Data", sheet1), ("Totals", sheet2)], ""),
    );
    let ed = dir.run(&[
        "edit",
        "set-cell",
        "sparse.xlsx",
        "--at",
        "Data/A3",
        "--value",
        "10",
        "-o",
        "sparse_out.xlsx",
        "--json",
    ]);
    assert_eq!(
        ed.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&ed.stderr)
    );
    let s1 = read_part(&dir.0.join("sparse_out.xlsx"), "xl/worksheets/sheet1.xml");
    let s2 = read_part(&dir.0.join("sparse_out.xlsx"), "xl/worksheets/sheet2.xml");
    assert!(s1.contains(r#"<c r="C2"><f>B3+1</f></c>"#), "{s1}");
    assert!(s1.contains(r#"<c r="E2"><f>SUM(B2:B3)</f></c>"#), "{s1}");
    assert!(s2.contains(r#"<c r="A1"><f>Data!B3+1</f></c>"#), "{s2}");

    let read = dir.run(&["read", "sparse_out.xlsx#Data/A1:E3"]);
    assert_eq!(read.status.code(), Some(0));
    let read_out = String::from_utf8_lossy(&read.stdout);
    assert!(read_out.contains("[uncached: =B3+1]"), "{read_out}");
    assert!(read_out.contains("[uncached: =SUM(B2:B3)]"), "{read_out}");

    let ext = dir.run(&["extract", "sparse_out.xlsx", "--json"]);
    assert_eq!(ext.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&ext.stdout).unwrap();
    let msgs: Vec<String> = parsed["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["message"].as_str().map(str::to_owned))
        .collect();
    assert!(
        msgs.iter()
            .any(|m| m.contains("C2") && m.contains("could not be recalculated")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter()
            .any(|m| m.contains("E2") && m.contains("could not be recalculated")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter().any(|m| m.contains("Totals")
            && m.contains("A1")
            && m.contains("could not be recalculated")),
        "{msgs:?}"
    );
}

#[test]
fn xlsx_invalid_rows_and_data_table_missing_first_input_diffs() {
    let dir = TestDir::new("invalid-rows-and-dt2d-missing");
    let ctrl = concat!(
        r#"<row r="1"><c r="A1"><v>2</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>5</v></c></row>"#,
    );
    dir.write("ctrl.xlsx", &build_xlsx(&[("Data", ctrl)], ""));
    for bad in ["0", "1048577", "-1", "BAD"] {
        let rows = format!(
            r#"<row r="1"><c r="A1"><v>2</v></c></row><row r="{bad}"/><row><c><v>5</v></c></row>"#
        );
        let name = format!("row_{bad}.xlsx");
        dir.write(&name, &build_xlsx(&[("Data", &rows)], ""));
        let read = dir.run(&["read", &format!("{name}#Data/A1:A3")]);
        assert_eq!(read.status.code(), Some(0), "{bad}");
        assert_eq!(String::from_utf8_lossy(&read.stdout), "2\n5\n", "{bad}");

        let diff = dir.run(&["diff", &name, "ctrl.xlsx", "--exit-code", "--json"]);
        assert_eq!(
            diff.status.code(),
            Some(0),
            "{bad}: {}",
            String::from_utf8_lossy(&diff.stdout)
        );
    }

    let dt = |attrs: &str| {
        format!(
            concat!(
                r#"<row r="1"><c r="B1"><f>D1*2</f><v>4</v></c><c r="D1"><v>2</v></c><c r="E1"><v>2</v></c></row>"#,
                r#"<row r="2"><c r="A2"><v>3</v></c><c r="B2"><f t="dataTable" ref="B2:B3" {attrs}/><v>6</v></c></row>"#,
                r#"<row r="3"><c r="A3"><v>4</v></c><c r="B3"><v>8</v></c></row>"#,
            ),
            attrs = attrs,
        )
    };
    for (tag, a, b) in [
        ("missing_r1", r#"r1="D1""#, r#"dt2D="1" r2="D1""#),
        ("missing_r2", r#"dtr="1" r1="D1""#, r#"dt2D="1" r1="D1""#),
        ("empty_1d_2d", "", r#"dt2D="1""#),
        ("empty_1d_dtr", "", r#"dtr="1""#),
        (
            "dt2d_dtr",
            r#"dt2D="1" r1="D1" r2="E1""#,
            r#"dt2D="1" r1="D1" r2="E1" dtr="1""#,
        ),
    ] {
        let left = format!("{tag}_a.xlsx");
        let right = format!("{tag}_b.xlsx");
        dir.write(&left, &build_xlsx(&[("Data", &dt(a))], ""));
        dir.write(&right, &build_xlsx(&[("Data", &dt(b))], ""));
        let j = dir.run(&["diff", &left, &right, "--exit-code", "--json"]);
        assert_eq!(j.status.code(), Some(1), "{tag} json");
        let parsed: serde_json::Value = serde_json::from_slice(&j.stdout).unwrap();
        let cells = parsed["xlsx_cells"].as_array().unwrap();
        assert_eq!(cells.len(), 2, "{tag}: {cells:?}");
        assert_eq!(cells[0]["formula_changed"], true, "{tag}: {cells:?}");
        let cm = dir.run(&[
            "diff",
            &left,
            &right,
            "--exit-code",
            "--stats",
            "-t",
            "criticmarkup",
        ]);
        assert_eq!(cm.status.code(), Some(1), "{tag} criticmarkup");
        assert!(
            String::from_utf8_lossy(&cm.stderr).contains("Data!B2"),
            "{tag}: {}",
            String::from_utf8_lossy(&cm.stderr)
        );
    }
}

#[cfg(feature = "office-edit")]
#[test]
fn xlsx_edit_and_reopen_absolute_mixed_range_refs_stay_uncached() {
    let dir = TestDir::new("reopen-abs-mixed-ranges");
    for (tag, kind, ref_attr, extra, body) in [
        ("abs_array", "array", "$B$2:$B$3", "", "A2:A3*2"),
        ("mixed_array", "array", "B2:B$3", "", "A2:A3*2"),
        ("rev_array", "array", "$B$3:$B$2", "", "A2:A3*2"),
        ("abs_table", "dataTable", "$B$2:$B$3", r#" r1="D1""#, ""),
        ("mixed_table", "dataTable", "B2:B$3", r#" r1="D1""#, ""),
    ] {
        let sheet1 = format!(
            concat!(
                r#"<row r="1"><c r="B1"><f>D1*2</f><v>4</v></c><c r="D1"><v>2</v></c></row>"#,
                r#"<row r="2"><c r="A2"><v>3</v></c><c r="B2"><f t="{kind}" ref="{ref_attr}"{extra}>{body}</f><v>6</v></c><c r="C2"><f>B3+1</f><v>9</v></c></row>"#,
                r#"<row r="3"><c r="A3"><v>4</v></c><c r="B3"><v>8</v></c></row>"#,
            ),
            kind = kind,
            ref_attr = ref_attr,
            extra = extra,
            body = body,
        );
        let sheet2 = r#"<row r="1"><c r="A1"><f>Data!B3+1</f><v>9</v></c></row>"#;
        let src = format!("{tag}_in.xlsx");
        let dst = format!("{tag}_out.xlsx");
        dir.write(
            &src,
            &build_xlsx(&[("Data", &sheet1), ("Totals", sheet2)], ""),
        );
        let ed = dir.run(&[
            "edit", "set-cell", &src, "--at", "Data/A3", "--value", "10", "-o", &dst, "--json",
        ]);
        assert_eq!(ed.status.code(), Some(0), "{tag}");

        let read = dir.run(&["read", &format!("{dst}#Data/A1:D3")]);
        assert_eq!(read.status.code(), Some(0), "{tag}");
        let read_out = String::from_utf8_lossy(&read.stdout);
        assert!(read_out.contains("[uncached: =B3+1]"), "{tag}: {read_out}");

        let ext = dir.run(&["extract", &dst, "--json"]);
        assert_eq!(ext.status.code(), Some(0), "{tag}");
        let parsed: serde_json::Value = serde_json::from_slice(&ext.stdout).unwrap();
        let msgs: Vec<String> = parsed["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d["message"].as_str().map(str::to_owned))
            .collect();
        assert!(
            msgs.iter()
                .any(|m| m.contains("C2") && m.contains("could not be recalculated")),
            "{tag}: {msgs:?}"
        );
        assert!(
            msgs.iter().any(|m| m.contains("Totals")
                && m.contains("A1")
                && m.contains("could not be recalculated")),
            "{tag}: {msgs:?}"
        );
    }
}

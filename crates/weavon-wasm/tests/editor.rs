//! Binary editor protocol tests through the public session API.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]
#![forbid(unsafe_code)]

use serde_json::{Value, json};
use weavon_wasm::api::{self, CODE_INVALID_ARG, Operation, WasmOutput};
use weavon_wasm::session::Session;

fn send(bytes: &[u8], action: Value) -> WasmOutput {
    let mut session = Session::wasm();
    session.parts.insert("input".into(), bytes.to_vec());
    api::run(Operation::Edit, action.to_string().as_bytes(), session)
}

fn decode(result: &WasmOutput) -> (Value, &[u8]) {
    assert!(result.is_ok(), "{}", String::from_utf8_lossy(&result.data));
    let data = &result.data;
    let header = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
    let body = u64::from_le_bytes(data[4..12].try_into().unwrap());
    assert!((1..=4096).contains(&header));
    assert_eq!(data.len() as u64, 12 + header as u64 + body);
    (
        serde_json::from_slice(&data[12..12 + header]).unwrap(),
        &data[12 + header..],
    )
}

#[test]
fn addresses_are_bound_to_the_revision_and_source() {
    let bytes = b"# Notes\n\nOne\n\nTwo\n";
    let mut request =
        json!({"protocol":"editor.v1","source":"a.md","from":"markdown","action":"open"});
    let opened = send(bytes, request.clone());
    let (header, view) = decode(&opened);
    let rows: Value = serde_json::from_slice(view).unwrap();
    assert_eq!(rows[1]["address"], "a.md#b2");
    request["action"] = json!("apply");
    request["address"] = rows[1]["address"].clone();
    request["new"] = json!("First\n\nExtra");
    request["expect_sha256"] = header["revision"].clone();
    let result = send(bytes, request.clone());
    let (header, edited) = decode(&result);
    assert_eq!(edited, b"# Notes\n\nFirst\n\nExtra\n\nTwo\n");
    assert_eq!(header["receipt"]["moves"][0]["new"], "a.md#b4");
    assert_eq!(header["formula_deltas"], json!([]));
    assert!(header.get("output_base64").is_none());
    assert_eq!(send(edited, request.clone()).code, CODE_INVALID_ARG);
    request["address"] = json!("other.md#b2");
    assert_eq!(send(bytes, request.clone()).code, CODE_INVALID_ARG);
    request["protocol"] = json!("editor.v2");
    assert_eq!(send(bytes, request).code, CODE_INVALID_ARG);
}

#[test]
fn negotiated_edits_require_binary_input_and_charge_the_prefix() {
    let request = json!({"protocol":"editor.v1","action":"open","source":"f.txt","from":"plain"});
    assert_eq!(
        api::edit(request.to_string().as_bytes()).code,
        CODE_INVALID_ARG
    );
    let input = b"one\r\ntwo";
    let opened = send(input, request.clone());
    let (header, _) = decode(&opened);
    let mut session = Session::wasm();
    session.limits.limits.max_output_size = opened.data.len() as u64 - 1;
    session.parts.insert("input".into(), input.to_vec());
    assert_eq!(
        api::run(Operation::Edit, request.to_string().as_bytes(), session).code,
        CODE_INVALID_ARG
    );
    let edited = send(
        input,
        json!({"protocol":"editor.v1","action":"apply","source":"f.txt","from":"plain",
        "expect_sha256":header["revision"],"address":"f.txt#b2","new":"second"}),
    );
    assert_eq!(decode(&edited).1, b"one\r\nsecond");
    let legacy = send(
        b"one",
        json!({"from":"markdown","old":"one","new":"second"}),
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&legacy.data).unwrap()["output"],
        "second"
    );
}

#[test]
fn plain_addresses_escape_the_source_and_follow_inserted_lines() {
    let input = b"one\ntwo";
    let opened = send(
        input,
        json!({"protocol":"editor.v1","action":"open","source":"a#b.txt","from":"plain"}),
    );
    let (header, view) = decode(&opened);
    let rows: Value = serde_json::from_slice(view).unwrap();
    assert_eq!(rows[0]["address"], "a%23b.txt#b1");
    let result = send(
        input,
        json!({"protocol":"editor.v1","action":"apply","source":"a#b.txt","from":"plain",
        "expect_sha256":header["revision"],"address":rows[0]["address"],"new":"one\nmore"}),
    );
    let (header, edited) = decode(&result);
    assert_eq!(edited, b"one\nmore\ntwo");
    assert_eq!(header["receipt"]["moves"][0]["new"], "a%23b.txt#b3");
}

#[test]
fn large_plain_text_newline_insertion_stays_within_header_limit() {
    let input: String = (1..=100)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let opened = send(
        input.as_bytes(),
        json!({"protocol":"editor.v1","action":"open","source":"notes.txt","from":"plain"}),
    );
    let (open_header, _) = decode(&opened);
    assert_eq!(open_header["total"], 100);
    let result = send(
        input.as_bytes(),
        json!({
            "protocol":"editor.v1",
            "action":"apply",
            "source":"notes.txt",
            "from":"plain",
            "expect_sha256": open_header["revision"],
            "address":"notes.txt#b1",
            "new":"line 1a\nline 1b"
        }),
    );
    let (header, edited) = decode(&result);
    let moves = header["receipt"]["moves"].as_array().unwrap();
    let omitted = header["moves_omitted"].as_u64().unwrap() as usize;
    assert!(!moves.is_empty());
    assert!(omitted > 0);
    assert_eq!(moves.len() + omitted, 99);
    assert_eq!(moves[0]["old"], "notes.txt#b2");
    assert_eq!(moves[0]["new"], "notes.txt#b3");
    let edited_text = std::str::from_utf8(edited).unwrap();
    assert_eq!(edited_text.lines().count(), 101);
    assert!(edited_text.starts_with("line 1a\nline 1b\nline 2\n"));
}

#[test]
fn large_markdown_paragraph_split_stays_within_header_limit() {
    let input: String = (1..=100)
        .map(|n| format!("Paragraph {n}."))
        .collect::<Vec<_>>()
        .join("\n\n");
    let opened = send(
        input.as_bytes(),
        json!({"protocol":"editor.v1","action":"open","source":"notes.md","from":"markdown"}),
    );
    let (open_header, _) = decode(&opened);
    assert_eq!(open_header["total"], 100);
    let result = send(
        input.as_bytes(),
        json!({
            "protocol":"editor.v1",
            "action":"apply",
            "source":"notes.md",
            "from":"markdown",
            "expect_sha256": open_header["revision"],
            "address":"notes.md#b1",
            "new":"Paragraph 1a.\n\nParagraph 1b."
        }),
    );
    let (header, edited) = decode(&result);
    let moves = header["receipt"]["moves"].as_array().unwrap();
    let omitted = header["moves_omitted"].as_u64().unwrap() as usize;
    assert!(!moves.is_empty());
    assert!(omitted > 0);
    assert_eq!(moves.len() + omitted, 99);
    assert_eq!(moves[0]["old"], "notes.md#b2");
    assert_eq!(moves[0]["new"], "notes.md#b3");
    let reopened = send(
        edited,
        json!({"protocol":"editor.v1","action":"open","source":"notes.md","from":"markdown"}),
    );
    let (reopen_header, _) = decode(&reopened);
    assert_eq!(reopen_header["total"], 101);
}

#[cfg(feature = "editor")]
mod office_tests {
    use super::*;
    use weavon_archive::zip::{ArchiveLimits, ArchiveOverlay};
    use weavon_office::edit::calculation::{
        Calculator, CellAddress, CellContent, Evaluation, Request, Response, Value as CalcValue,
    };
    use weavon_wasm::session::set_editor_calculator;

    const DOCX_FIXTURE: &[u8] =
        include_bytes!("../../../conformance/fixtures/reader-baseline/docx-heading.docx");
    const PPTX_FIXTURE: &[u8] =
        include_bytes!("../../../conformance/fixtures/reader-baseline/pptx-inline-formatting.pptx");
    const XLSX_FIXTURE: &[u8] =
        include_bytes!("../../../conformance/fixtures/reader-baseline/xlsx-cached-formula.xlsx");

    fn patch_zip(base: &[u8], part: &str, content: &str) -> Vec<u8> {
        let mut overlay = ArchiveOverlay::open(base, ArchiveLimits::default()).unwrap();
        overlay
            .replace(part.to_owned(), content.as_bytes().to_vec())
            .unwrap();
        overlay.write().unwrap().bytes
    }

    struct TestCalc;

    impl Calculator for TestCalc {
        fn calculate(&self, request: Request<'_>) -> Option<Response> {
            let mut evaluation = Evaluation::default();
            for sheet in request.workbook.sheets() {
                let a1 = sheet
                    .cells
                    .iter()
                    .find(|(pos, _)| pos.row() == 0 && pos.column() == 0)
                    .and_then(|(_, c)| match &c.content {
                        Some(CellContent::Literal(CalcValue::Number(n))) => Some(n.get()),
                        _ => None,
                    })
                    .unwrap_or(0.0);
                for (&pos, cell) in &sheet.cells {
                    if matches!(cell.content, Some(CellContent::Formula { .. })) {
                        let out = format!("{}", a1 as i64 + i64::from(pos.row()) + 1);
                        evaluation
                            .values
                            .insert(CellAddress::new(sheet.name(), pos), CalcValue::Text(out));
                    }
                }
            }
            Some(Response {
                id: request.id,
                evaluation,
                steps: 1,
            })
        }
    }

    #[test]
    fn sixty_formula_xlsx_bounds_header_and_recalculates_all_cells() {
        let mut rows_xml = String::from(r#"<row r="1"><c r="A1" t="n"><v>8</v></c>"#);
        rows_xml.push_str(r#"<c r="B1" t="str"><f>A1+1</f><v>9</v></c></row>"#);
        for row in 2..=60 {
            rows_xml.push_str(&format!(
                r#"<row r="{row}"><c r="B{row}" t="str"><f>A1+{row}</f><v>{}</v></c></row>"#,
                8 + row
            ));
        }
        let sheet_xml = format!(
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" "#,
                r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
                r#"<dimension ref="A1:B60"/><sheetData>{rows_xml}</sheetData></worksheet>"#
            ),
            rows_xml = rows_xml,
        );
        let bytes = patch_zip(XLSX_FIXTURE, "xl/worksheets/sheet1.xml", &sheet_xml);
        set_editor_calculator(&TestCalc);
        let opened = send(
            &bytes,
            json!({"protocol":"editor.v1","action":"open","source":"sixty.xlsx","from":"xlsx"}),
        );
        let (open_header, _) = decode(&opened);
        assert_eq!(open_header["total"], 61);
        let applied = send(
            &bytes,
            json!({
                "protocol":"editor.v1",
                "action":"apply",
                "source":"sixty.xlsx",
                "from":"xlsx",
                "expect_sha256": open_header["revision"],
                "address":"sixty.xlsx#Totals/A1:A1",
                "kind":"number",
                "new":"12"
            }),
        );
        let (header, edited) = decode(&applied);
        let deltas = header["formula_deltas"].as_array().unwrap();
        let omitted = header["formula_deltas_omitted"].as_u64().unwrap() as usize;
        assert!(!deltas.is_empty());
        assert!(omitted > 0);
        assert_eq!(deltas.len() + omitted, 60);
        assert_eq!(deltas[0]["before"], "9");
        assert_eq!(deltas[0]["after"], "13");

        let page2 = send(
            edited,
            json!({"protocol":"editor.v1","action":"open","source":"sixty.xlsx","from":"xlsx","offset":32}),
        );
        let (_, view) = decode(&page2);
        let rows: Value = serde_json::from_slice(view).unwrap();
        assert_eq!(rows.as_array().unwrap().last().unwrap()["display"], "72");
    }

    #[test]
    fn docx_empty_paragraph_stays_editable_and_pptx_without_text_opens() {
        let opened = send(
            DOCX_FIXTURE,
            json!({"protocol":"editor.v1","action":"open","source":"doc.docx","from":"docx"}),
        );
        let (open_header, open_view) = decode(&opened);
        let open_rows: Value = serde_json::from_slice(open_view).unwrap();
        let first_address = open_rows[0]["address"].as_str().unwrap().to_owned();
        let cleared = send(
            DOCX_FIXTURE,
            json!({
                "protocol":"editor.v1",
                "action":"apply",
                "source":"doc.docx",
                "from":"docx",
                "expect_sha256": open_header["revision"],
                "address": first_address,
                "new": ""
            }),
        );
        let (_, cleared_bytes) = decode(&cleared);
        let reopened = send(
            cleared_bytes,
            json!({"protocol":"editor.v1","action":"open","source":"doc.docx","from":"docx"}),
        );
        let (reopen_header, reopen_view) = decode(&reopened);
        let reopen_rows: Value = serde_json::from_slice(reopen_view).unwrap();
        assert_eq!(reopen_rows[0]["address"], first_address);
        assert_eq!(reopen_rows[0]["text"], "");

        let restored = send(
            cleared_bytes,
            json!({
                "protocol":"editor.v1",
                "action":"apply",
                "source":"doc.docx",
                "from":"docx",
                "expect_sha256": reopen_header["revision"],
                "address": first_address,
                "new": "Restored & verified\tline 1\n line 2 "
            }),
        );
        let (_, restored_bytes) = decode(&restored);
        let final_open = send(
            restored_bytes,
            json!({"protocol":"editor.v1","action":"open","source":"doc.docx","from":"docx"}),
        );
        let (_, final_view) = decode(&final_open);
        let final_rows: Value = serde_json::from_slice(final_view).unwrap();
        assert_eq!(
            final_rows[0]["text"],
            "Restored & verified\tline 1\n line 2 "
        );

        let blank_slide = concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
            r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">"#,
            r#"<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>"#,
            r#"<p:grpSpPr/></p:spTree></p:cSld></p:sld>"#
        );
        let blank_pptx = patch_zip(PPTX_FIXTURE, "ppt/slides/slide1.xml", blank_slide);
        let empty_deck = send(
            &blank_pptx,
            json!({"protocol":"editor.v1","action":"open","source":"blank.pptx","from":"pptx"}),
        );
        let (deck_header, deck_view) = decode(&empty_deck);
        assert_eq!(deck_header["total"], 0);
        assert_eq!(
            serde_json::from_slice::<Value>(deck_view).unwrap(),
            json!([])
        );
    }

    #[test]
    fn replacing_xlsx_formula_with_literal_omits_blank_delta() {
        set_editor_calculator(&TestCalc);
        let opened = send(
            XLSX_FIXTURE,
            json!({"protocol":"editor.v1","action":"open","source":"lit.xlsx","from":"xlsx"}),
        );
        let (open_header, _) = decode(&opened);
        let replaced = send(
            XLSX_FIXTURE,
            json!({
                "protocol":"editor.v1",
                "action":"apply",
                "source":"lit.xlsx",
                "from":"xlsx",
                "expect_sha256": open_header["revision"],
                "address":"lit.xlsx#Totals/A2:A2",
                "kind":"number",
                "new":"42"
            }),
        );
        let (header, _) = decode(&replaced);
        let deltas = header["formula_deltas"].as_array().unwrap();
        assert!(
            deltas
                .iter()
                .all(|d| d["address"] != "lit.xlsx#Totals/A2:A2"),
            "unexpected literal delta: {deltas:?}"
        );
    }
}

use super::Work;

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

#[cfg(feature = "server")]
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

#[test]
fn replace_text_row_edits_and_empty_cell_enforce_recalculate_and_shorthand() {
    let work = Work::with_rows(
        "recalc-rt",
        "Sales",
        Some(
            r#"<row r="4"><c r="A4" t="str"><f>A2</f><v>North</v></c><c r="B4"><f>B2*2</f><v>24</v></c></row>"#,
        ),
    );
    let original = work.read("book.xlsx");
    let failure = work.fails(&[
        "edit",
        "replace-text",
        "book.xlsx",
        "--at",
        "Sales/A2",
        "--find",
        "North",
        "--replace",
        "West",
        "--recalculate",
        "-o",
        "refused-rt.xlsx",
    ]);
    assert!(failure.contains("E_CAPABILITY_MISSING"), "{failure}");
    assert!(!work.exists("refused-rt.xlsx"));
    assert_eq!(work.read("book.xlsx"), original);

    let row_failure = work.fails(&[
        "edit",
        "insert-row",
        "book.xlsx",
        "--sheet",
        "Sales",
        "--row",
        "2",
        "--recalculate",
        "-o",
        "refused-row.xlsx",
    ]);
    assert!(
        row_failure.contains("E_CAPABILITY_MISSING"),
        "{row_failure}"
    );
    assert!(!work.exists("refused-row.xlsx"));

    work.ok(&[
        "edit",
        "cell",
        "book.xlsx",
        "Sales/B2",
        "--type",
        "empty",
        "-o",
        "empty-short.xlsx",
    ]);
    work.ok(&[
        "edit",
        "set-cell",
        "book.xlsx",
        "--at",
        "Sales/B2",
        "--type",
        "empty",
        "-o",
        "empty-long.xlsx",
    ]);
    assert_eq!(work.read("empty-short.xlsx"), work.read("empty-long.xlsx"));
}

#[test]
fn replace_text_with_calculator_writes_escaped_xstring_and_preserve() {
    use weavon::edit::calculation::{
        Calculator, CellAddress, CellContent, Evaluation, Request, Response, Value,
    };
    use weavon_archive::zip::{Archive, ArchiveLimits};

    struct EchoText;
    impl Calculator for EchoText {
        fn calculate(&self, request: Request<'_>) -> Option<Response> {
            let a2 = CellAddress::new("Sales", "A2".parse().unwrap());
            let a4 = CellAddress::new("Sales", "A4".parse().unwrap());
            let CellContent::Literal(Value::Text(text)) = request.workbook.content(&a2)? else {
                return None;
            };
            let mut evaluation = Evaluation::default();
            evaluation
                .values
                .insert(a4, Value::Text(format!("  {text}_x000D_  ")));
            Some(Response {
                id: request.id,
                evaluation,
                steps: 1,
            })
        }
    }
    let work = Work::with_rows(
        "recalc-xstr",
        "Sales",
        Some(r#"<row r="4"><c r="A4" t="str"><f>A2</f><v>North</v></c></row>"#),
    );
    let input = work.0.join("book.xlsx");
    let output = work.0.join("out.xlsx");
    let args = [
        "replace-text",
        input.to_str().unwrap(),
        "--at",
        "Sales/A2",
        "--find",
        "North",
        "--replace",
        "West",
        "--recalculate",
        "-o",
        output.to_str().unwrap(),
    ]
    .map(str::to_owned);
    assert_eq!(
        weavon_cli::subcommands::edit_with_calculator(&args, &EchoText, 4).unwrap(),
        0
    );
    let bytes = work.read("out.xlsx");
    let mut zip = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    let xml = String::from_utf8(zip.read("xl/worksheets/sheet1.xml").unwrap().unwrap()).unwrap();
    assert!(
        xml.contains(r#"<v xml:space="preserve">  West_x005F_x000D_  </v>"#),
        "{xml}"
    );
}

#[test]
fn checkout_commit_fills_empty_word_paragraph_and_clears_non_empty() {
    use weavon_archive::zip::ArchiveWriter;

    let work = Work::new("empty-para");
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let doc_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{w}"><w:body><w:p><w:r><w:t>Marked</w:t></w:r></w:p><w:p/><w:p><w:pPr><w:jc w:val="center"/></w:pPr></w:p><w:p><w:r><w:t>Tail</w:t></w:r></w:p></w:body></w:document>"#
    );
    let ct = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let mut zip = ArchiveWriter::new();
    zip.write_deflated("[Content_Types].xml", ct.as_bytes())
        .unwrap();
    zip.write_deflated("_rels/.rels", rels.as_bytes()).unwrap();
    zip.write_deflated("word/document.xml", doc_xml.as_bytes())
        .unwrap();
    work.write("empty.docx", &zip.finish().unwrap());

    let view = work.ok(&["edit", "checkout", "empty.docx"]);
    assert!(view.contains("#p0002 \n#p0003 \n"), "{view}");
    let edited = view
        .replace("#p0001 Marked\n", "#p0001 \n")
        .replace("#p0002 \n", "#p0002 Filled self-closing\n")
        .replace("#p0003 \n", "#p0003 Filled open\n");
    work.ok_with(
        &["edit", "commit", "empty.docx", "-", "-o", "filled.docx"],
        edited.as_bytes(),
    );
    let after = work.ok(&["edit", "checkout", "filled.docx"]);
    assert!(after.contains("#p0001 \n"), "{after}");
    assert!(after.contains("#p0002 Filled self-closing\n"), "{after}");
    assert!(after.contains("#p0003 Filled open\n"), "{after}");
    assert!(after.contains("#p0004 Tail\n"), "{after}");
}

#[cfg(feature = "server")]
#[test]
fn mcp_set_cell_accepts_nan_inf_as_text_and_empty_without_value() {
    use weavon_server::{McpConfig, McpServer};

    let work = Work::with_book("mcp-edge", "Sales");
    let server = McpServer::new(McpConfig {
        root: Some(work.0.clone()),
        allow_write: true,
        ..Default::default()
    })
    .unwrap();
    for (id, value, out) in [(1, "NaN", "nan.xlsx"), (2, "inf", "inf.xlsx")] {
        let msg = serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": "edit", "arguments": {"operation": "set-cell", "path": "book.xlsx", "address": "Sales/B2", "value": value, "output": out}}
        });
        let reply = server.handle(msg.to_string().as_bytes()).unwrap();
        assert!(!reply.contains("\"isError\":true"), "{reply}");
        let view = work.ok(&["edit", "checkout", out, "--at", "Sales/B2"]);
        assert!(view.contains(&format!("text {value}")), "{view}");
    }
    let clear = serde_json::json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "edit", "arguments": {"operation": "set-cell", "path": "book.xlsx", "address": "Sales/B2", "type": "empty", "output": "cleared.xlsx"}}
    });
    let reply = server.handle(clear.to_string().as_bytes()).unwrap();
    assert!(!reply.contains("\"isError\":true"), "{reply}");
    assert!(work.exists("cleared.xlsx"));
}

fn xml_part(work: &Work, file: &str, part: &str) -> String {
    let bytes = work.read(file);
    let mut archive = weavon_archive::zip::Archive::open(&bytes, Default::default()).unwrap();
    String::from_utf8(archive.read(part).unwrap().unwrap()).unwrap()
}

#[test]
fn commit_keeps_word_review_ranges_and_refuses_intersections() {
    let work = Work::new("review-ranges");
    work.ok_with(
        &["-f", "markdown", "-o", "pay.docx"],
        b"Pay within 30 days.\n",
    );
    work.ok(&[
        "edit",
        "replace-text",
        "pay.docx",
        "--find",
        "30 days",
        "--replace",
        "45 days",
        "--track-changes",
        "--author",
        "QA",
        "-o",
        "track.docx",
    ]);
    work.ok(&[
        "edit",
        "comment",
        "pay.docx",
        "--find",
        "30 days",
        "--text",
        "Check term",
        "--author",
        "QA",
        "-o",
        "note.docx",
    ]);
    for (source, output, term) in [
        ("track.docx", "due.docx", "45 days"),
        ("note.docx", "comment.docx", "30 days"),
    ] {
        let view = work.ok(&["edit", "checkout", source]);
        work.ok_with(
            &["edit", "commit", source, "-", "-o", output],
            view.replace("Pay", "Due").as_bytes(),
        );
        assert_eq!(
            xml_part(&work, output, "word/document.xml"),
            xml_part(&work, source, "word/document.xml").replace("Pay", "Due")
        );
        let error = work.fails_with(
            &["edit", "commit", source, "-", "-o", "refused.docx"],
            view.replace(term, "today").as_bytes(),
        );
        assert!(
            error.contains("revision") || error.contains("comment"),
            "{error}"
        );
        assert!(!work.exists("refused.docx"));
    }
    for (mode, expected) in [
        ("reject", "Due within 30 days."),
        ("accept", "Due within 45 days."),
    ] {
        assert_eq!(
            work.ok(&[
                "due.docx",
                &format!("--track-changes={mode}"),
                "-t",
                "plain"
            ])
            .trim(),
            expected
        );
    }
}

#[test]
fn commit_changes_only_the_addressed_occurrence_in_rich_text() {
    let work = Work::new("rich-suffix");
    for (source, output, part) in [
        ("rich.docx", "out.docx", "word/document.xml"),
        ("rich.pptx", "out.pptx", "ppt/slides/slide1.xml"),
    ] {
        work.ok_with(
            &["-f", "markdown", "-o", source],
            b"## Heading\n\n**End** *italic* End\n",
        );
        let view = work.ok(&["edit", "checkout", source]);
        let edited = view.replace("italic End", "italic Tail");
        work.ok_with(
            &["edit", "commit", source, "-", "-o", output],
            edited.as_bytes(),
        );
        let before = xml_part(&work, source, part);
        let (left, right) = before.rsplit_once("End</").unwrap();
        assert_eq!(
            xml_part(&work, output, part),
            format!("{left}Tail</{right}")
        );
    }
}

#[test]
fn checkout_translates_shared_formulas_outside_the_selection() {
    let work = Work::with_rows(
        "shared-view",
        "Stock",
        Some(concat!(
            r#"<row r="4"><c r="B4"><f t="shared" ref="B4:B5" si="7">A4*$A$1</f><v>22</v></c></row>"#,
            r#"<row r="5"><c r="B5"><f t="shared" si="7"/><v>30</v></c></row>"#,
        )),
    );
    let view = work.ok(&["edit", "checkout", "book.xlsx", "--at", "Stock/B5"]);
    assert_eq!(view.lines().last(), Some("#s01.B5 formula A5*$A$1"));
}

#[test]
fn commit_calculates_all_changed_cells_together() {
    use weavon::edit::{calculation::Calculation, checkout, commit_ops, execute_calculated};
    let work = Work::with_rows(
        "batch-view",
        "Sales",
        Some(r#"<row r="4"><c r="B4"><f>SUM(B2:B3)</f><v>31</v></c></row>"#),
    );
    let bytes = work.read("book.xlsx");
    let view = checkout("book.xlsx", &bytes, None, 65536).unwrap();
    let edited = view
        .replace("number 12", "number 42")
        .replace("number 19", "number 13")
        .replace("text Region", "text Area");
    let ops = commit_ops("book.xlsx", &bytes, None, &edited, 65536).unwrap();
    let mut calculation = Calculation::default();
    let result = execute_calculated(
        &bytes,
        "book.xlsx",
        &ops,
        &Default::default(),
        "commit",
        &mut calculation,
    )
    .unwrap();
    assert_eq!(calculation.reports.len(), 1);
    let weavon::edit::Decision::Complete(out) = result else {
        unreachable!()
    };
    assert_eq!(out.receipt.changes.len(), 3);
    let actual = checkout("book.xlsx", &out.bytes, None, 65536).unwrap();
    assert!(actual.lines().skip(2).eq(edited.lines().skip(2)));
    let invalid = edited.replace("number 13", "number NaN");
    let error = work.fails_with(
        &["edit", "commit", "book.xlsx", "-", "-o", "invalid.xlsx"],
        invalid.as_bytes(),
    );
    assert!(
        error.contains("Sales/B3") && error.contains("E_INVALID_VALUE"),
        "{error}"
    );
    assert!(!work.exists("invalid.xlsx"));
}

#[test]
fn commit_refuses_crossing_enclosing_comment_when_inner_comment_starts_in_deletion() {
    use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

    let work = Work::new("del-comment-start");
    work.ok_with(
        &["-f", "markdown", "-o", "orig.docx"],
        b"Pay within 30 days.\n",
    );
    work.ok(&[
        "edit",
        "comment",
        "orig.docx",
        "--find",
        "30 days",
        "--text",
        "Check",
        "--author",
        "QA",
        "-o",
        "note.docx",
    ]);
    let raw = work.read("note.docx");
    let mut archive = Archive::open(&raw, ArchiveLimits::default()).unwrap();
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut out = ArchiveWriter::new();
    for name in names {
        let mut data = archive.read(&name).unwrap().unwrap();
        if name == "word/document.xml" {
            let xml = String::from_utf8(data).unwrap();
            let start = xml.find("<w:p").unwrap();
            let end = xml[start..].find("</w:p>").unwrap() + start + "</w:p>".len();
            let para = concat!(
                r#"<w:p>"#,
                r#"<w:commentRangeStart w:id="1"/><w:r><w:t xml:space="preserve">alpha </w:t></w:r>"#,
                r#"<w:del w:id="9" w:author="QA" w:date="2026-01-01T00:00:00Z">"#,
                r#"<w:commentRangeStart w:id="2"/><w:r><w:delText>old </w:delText></w:r>"#,
                r#"</w:del>"#,
                r#"<w:commentRangeEnd w:id="2"/><w:r><w:commentReference w:id="2"/></w:r>"#,
                r#"<w:r><w:t xml:space="preserve">beta </w:t></w:r>"#,
                r#"<w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r>"#,
                r#"<w:r><w:t>tail</w:t></w:r>"#,
                r#"</w:p>"#
            );
            data = format!("{}{}{}", &xml[..start], para, &xml[end..]).into_bytes();
        }
        out.write_deflated(&name, &data).unwrap();
    }
    work.write("del_comment.docx", &out.finish().unwrap());

    let view = work.ok(&["edit", "checkout", "del_comment.docx"]);
    let crossing = view.replace("beta tail", "BETA TAIL");
    let err = work.fails_with(
        &[
            "edit",
            "commit",
            "del_comment.docx",
            "-",
            "-o",
            "cross.docx",
        ],
        crossing.as_bytes(),
    );
    assert!(
        err.contains("tracked revision or comment range"),
        "expected review-range refusal, got: {err}"
    );
    assert!(!work.exists("cross.docx"));

    let outside = view.replace("beta tail", "beta TAIL");
    work.ok_with(
        &["edit", "commit", "del_comment.docx", "-", "-o", "safe.docx"],
        outside.as_bytes(),
    );
    let doc = xml_part(&work, "safe.docx", "word/document.xml");
    assert!(
        doc.contains(r#"<w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r><w:r><w:t>TAIL</w:t></w:r>"#),
        "{doc}"
    );
}

#[test]
fn office_edit_refusals_preserve_structured_codes_in_cli_json_and_mcp() {
    let work = Work::with_rows(
        "err-codes",
        "Sales",
        Some(r#"<row r="4"><c r="B4"><f>SUM(B2:B3)</f><v>31</v></c></row>"#),
    );
    let view = work.ok(&["edit", "checkout", "book.xlsx", "--at", "Sales/B2"]);
    let edited = view.replace("number 12", "number 14");
    work.write("view.txt", edited.as_bytes());

    let parse_code = |args: &[&str]| -> (i32, String) {
        let out = work.run_with(args, b"");
        let status = out.status.code().unwrap_or(-1);
        let stderr = String::from_utf8(out.stderr).unwrap();
        let val: serde_json::Value = serde_json::from_str(stderr.trim()).unwrap_or_else(|e| {
            panic!("expected JSON diagnostic for {args:?}, got {stderr:?} ({e})")
        });
        (status, val["code"].as_str().unwrap().to_owned())
    };

    let (status, code) = parse_code(&[
        "edit",
        "commit",
        "book.xlsx",
        "view.txt",
        "--at",
        "Sales/A2",
        "--error-format=json",
        "-o",
        "wrong.xlsx",
    ]);
    assert_eq!((status, code.as_str()), (4, "E_ADDRESS_STALE"));
    assert!(!work.exists("wrong.xlsx"));

    work.ok(&[
        "edit",
        "cell",
        "book.xlsx",
        "Sales/B2",
        "17",
        "-o",
        "revised.xlsx",
    ]);
    work.write("book.xlsx", &work.read("revised.xlsx"));

    let (status, code) = parse_code(&[
        "edit",
        "commit",
        "book.xlsx",
        "view.txt",
        "--error-format=json",
        "-o",
        "stale.xlsx",
    ]);
    assert_eq!((status, code.as_str()), (4, "E_ADDRESS_STALE"));
    assert!(!work.exists("stale.xlsx"));

    let (status, code) = parse_code(&[
        "edit",
        "cell",
        "book.xlsx",
        "Sales/B2",
        "18",
        "--recalculate",
        "--error-format=json",
        "-o",
        "recalc.xlsx",
    ]);
    assert_eq!((status, code.as_str()), (4, "E_CAPABILITY_MISSING"));
    assert!(!work.exists("recalc.xlsx"));

    let (status, code) = parse_code(&[
        "edit",
        "cell",
        "book.xlsx",
        "Sales/B2",
        "18",
        "--expect-sha256",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "--error-format=json",
        "-o",
        "bad-sha.xlsx",
    ]);
    assert_eq!((status, code.as_str()), (4, "E_ADDRESS_STALE"));
    assert!(!work.exists("bad-sha.xlsx"));

    let (status, code) = parse_code(&[
        "edit",
        "cell",
        "book.xlsx",
        "MissingSheet/A1",
        "1",
        "--error-format=json",
        "-o",
        "missing.xlsx",
    ]);
    assert_eq!((status, code.as_str()), (4, "E_NOT_FOUND"));
    assert!(!work.exists("missing.xlsx"));

    let (status, code) = parse_code(&[
        "edit",
        "replace-text",
        "doc.docx",
        "--find",
        "absent phrase",
        "--replace",
        "new",
        "--error-format=json",
        "-o",
        "nomatch.docx",
    ]);
    assert_eq!((status, code.as_str()), (4, "E_NO_MATCH"));
    assert!(!work.exists("nomatch.docx"));

    #[cfg(feature = "server")]
    {
        use std::io::Cursor;
        use weavon_server::mcp::serve_stream;
        use weavon_server::{McpConfig, McpServer};
        let server = McpServer::new(McpConfig {
            root: Some(work.0.clone()),
            allow_write: true,
            ..Default::default()
        })
        .unwrap();
        let requests = [
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "test", "version": "1"}
                }
            }),
            serde_json::json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized"
            }),
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "edit",
                    "arguments": {
                        "path": "book.xlsx",
                        "address": "Sales/B2",
                        "operation": "commit",
                        "value": edited,
                        "output": "mcp-stale.xlsx"
                    }
                }
            }),
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "edit",
                    "arguments": {
                        "path": "book.xlsx",
                        "address": "Sales/B2",
                        "operation": "cell",
                        "value": "19",
                        "recalculate": true,
                        "output": "mcp-calc.xlsx"
                    }
                }
            }),
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "edit",
                    "arguments": {
                        "path": "book.xlsx",
                        "address": "not-a-cell",
                        "operation": "cell",
                        "value": "19",
                        "output": "mcp-addr.xlsx"
                    }
                }
            }),
        ];
        let mut wire = String::new();
        for req in &requests {
            wire.push_str(&req.to_string());
            wire.push('\n');
        }
        let mut out = Vec::new();
        serve_stream(&server, &mut Cursor::new(wire.as_bytes()), &mut out).unwrap();
        let replies: Vec<serde_json::Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(replies.len(), 4, "{replies:?}");

        let diag_code = |reply: &serde_json::Value| -> String {
            let result = &reply["result"];
            assert_eq!(result["isError"], true, "{reply}");
            let sc = &result["structuredContent"];
            let text_val: serde_json::Value =
                serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(&text_val, sc);
            sc["diagnostics"][0]["code"].as_str().unwrap().to_owned()
        };

        assert_eq!(diag_code(&replies[1]), "E_ADDRESS_STALE");
        assert!(!work.exists("mcp-stale.xlsx"));

        assert_eq!(diag_code(&replies[2]), "E_CAPABILITY_MISSING");
        assert!(!work.exists("mcp-calc.xlsx"));

        assert_eq!(diag_code(&replies[3]), "E_ADDRESS");
        assert!(!work.exists("mcp-addr.xlsx"));
    }
}

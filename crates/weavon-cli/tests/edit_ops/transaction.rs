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

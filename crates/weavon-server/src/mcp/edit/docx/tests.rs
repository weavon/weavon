use serde_json::{Value, json};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

use crate::mcp::edit::tests::{names, refusal, sha256, writer};
use crate::mcp::{MIB, McpConfig, McpServer, structured, temp_root};

const PACKAGE_RELS: &str =
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#;
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR not a real image";
const CLAUSE: &str = "Clause 4.2: Payment is due in 30 days.";

fn plain(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

fn clause_in_three_runs() -> String {
    concat!(
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Clause </w:t></w:r>"#,
        r#"<w:r><w:rPr><w:i/></w:rPr><w:t>4.2</w:t></w:r>"#,
        r#"<w:r><w:t xml:space="preserve">: Payment is due in 30 days.</w:t></w:r></w:p>"#,
    )
    .to_owned()
}

fn docx(paragraphs: &[String]) -> Vec<u8> {
    let types = concat!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
        r#"<Default Extension="xml" ContentType="application/xml"/>"#,
        r#"<Default Extension="png" ContentType="image/png"/>"#,
        r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
        r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#,
        r#"</Types>"#,
    );
    let parts = [
        ("[Content_Types].xml", types.to_owned()),
        (
            "_rels/.rels",
            format!(
                r#"{PACKAGE_RELS}<Relationship Id="rId1" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"{PACKAGE_RELS}<Relationship Id="rId1" Type="{R}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{R}/image" Target="media/image1.png"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                "<w:document {W}><w:body>{}</w:body></w:document>",
                paragraphs.concat()
            ),
        ),
        (
            "word/styles.xml",
            format!(
                r#"<w:styles {W}><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#
            ),
        ),
        (
            "docProps/core.xml",
            r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"/>"#.to_owned(),
        ),
    ];
    let mut zip = ArchiveWriter::new();
    for (name, xml) in parts {
        zip.write_deflated(name, xml.as_bytes()).unwrap();
    }
    zip.write_stored("word/media/image1.png", IMAGE).unwrap();
    zip.finish().unwrap()
}

fn changed_entries(source: &[u8], edited: &[u8]) -> Vec<String> {
    let limits = ArchiveLimits::default();
    let old = Archive::open(source, limits).unwrap();
    let new = Archive::open(edited, limits).unwrap();
    assert_eq!(old.len(), new.len());
    (0..old.len())
        .filter_map(|at| {
            let (a, b) = (old.raw_entry(at).unwrap(), new.raw_entry(at).unwrap());
            assert_eq!(a.name(), b.name());
            let copy = a.local_header() == b.local_header()
                && a.data() == b.data()
                && a.data_descriptor() == b.data_descriptor();
            (!copy).then(|| String::from_utf8_lossy(a.name()).into_owned())
        })
        .collect()
}

fn read(server: &McpServer, args: Value) -> String {
    let (failed, read) = structured(server, "read", args);
    assert!(!failed, "{read}");
    read["text"].as_str().unwrap().to_owned()
}

#[test]
fn an_edit_across_runs_keeps_the_formatting_and_copies_each_other_entry() {
    let root = temp_root("docx-runs");
    let source = docx(&[
        plain("Terms of sale"),
        clause_in_three_runs(),
        plain("Signed."),
    ]);
    std::fs::write(root.join("a.docx"), &source).unwrap();
    let server = writer(&root);
    assert_eq!(
        read(&server, json!({"address": "a.docx#b2"})),
        "**Clause** *4.2*: Payment is due in 30 days.\n"
    );
    let args = json!({"path": "a.docx", "old": "Clause 4.2", "new": "Clause 4.3"});
    let (failed, receipt) = structured(&server, "edit", args);
    assert!(!failed, "{receipt}");
    let edited = std::fs::read(root.join("a.edited.docx")).unwrap();
    assert_eq!(
        receipt,
        json!({
            "schema": "weavon.mcp.edit",
            "schema_version": "1.0",
            "untrusted": true,
            "old_sha256": sha256(&source),
            "new_sha256": sha256(&edited),
            "output_path": "a.edited.docx",
            "in_place": false,
            "dry_run": false,
            "changes": [{"address": "a.docx#b2"}]
        })
    );
    assert_eq!(std::fs::read(root.join("a.docx")).unwrap(), source);
    assert_eq!(changed_entries(&source, &edited), ["word/document.xml"]);
    assert_eq!(
        read(&server, json!({"path": "a.edited.docx"})),
        "Terms of sale\n\n**Clause 4.3**: Payment is due in 30 days.\n\nSigned.\n"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_docx_edit_in_place_needs_the_current_sha256_and_a_dry_run_writes_nothing() {
    let root = temp_root("docx-in-place");
    let source = docx(&[clause_in_three_runs()]);
    std::fs::write(root.join("a.DOCX"), &source).unwrap();
    let read_only = McpServer::new(McpConfig {
        root: Some(root.clone()),
        ..McpConfig::default()
    })
    .unwrap();
    let change = json!({"path": "a.DOCX", "old": "30 days", "new": "45 days"});
    let (failed, refused) = structured(&read_only, "edit", change.clone());
    assert!(failed, "{refused}");
    assert!(refusal(&refused).1.contains("--allow-write"), "{refused}");
    let mut dry = change.clone();
    dry["dry_run"] = json!(true);
    let (failed, preview) = structured(&read_only, "edit", dry);
    assert!(!failed, "{preview}");
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["output_path"], "a.edited.DOCX");
    assert_eq!(names(&root), ["a.DOCX"]);

    let server = writer(&root);
    let mut in_place = change;
    in_place["in_place"] = json!(true);
    in_place["expect_sha256"] = json!(sha256(b"another file"));
    let (failed, stale) = structured(&server, "edit", in_place.clone());
    assert!(failed, "{stale}");
    assert_eq!(refusal(&stale).0, "E_ADDRESS_STALE");
    assert_eq!(std::fs::read(root.join("a.DOCX")).unwrap(), source);

    in_place["expect_sha256"] = json!(sha256(&source));
    let (failed, receipt) = structured(&server, "edit", in_place.clone());
    assert!(!failed, "{receipt}");
    let edited = std::fs::read(root.join("a.DOCX")).unwrap();
    assert_eq!(receipt["in_place"], true);
    assert_eq!(receipt["output_path"], "a.DOCX");
    assert_eq!(receipt["new_sha256"], sha256(&edited).as_str());
    assert_eq!(receipt["new_sha256"], preview["new_sha256"]);
    assert_eq!(changed_entries(&source, &edited), ["word/document.xml"]);
    assert_eq!(
        read(&server, json!({"path": "a.DOCX"})),
        "**Clause** *4.2*: Payment is due in 45 days.\n"
    );
    let (failed, repeated) = structured(&server, "edit", in_place);
    assert!(failed, "{repeated}");
    assert_eq!(refusal(&repeated).0, "E_ADDRESS_STALE");
    assert_eq!(names(&root), ["a.DOCX"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_docx_edit_refuses_a_missing_or_ambiguous_match_unless_it_replaces_all() {
    let root = temp_root("docx-match");
    let split = concat!(
        r#"<w:p><w:r><w:t>Notice in 30</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve"> days.</w:t></w:r></w:p>"#,
    );
    let source = docx(&[
        clause_in_three_runs(),
        plain("Terms apply."),
        split.to_owned(),
    ]);
    std::fs::write(root.join("a.docx"), &source).unwrap();
    std::fs::write(root.join("broken.docx"), "not a package").unwrap();
    let server = writer(&root);
    let refusals = [
        (json!({"old": "45 days", "new": "60 days"}), "E_NO_MATCH"),
        (json!({"old": "30 days", "new": "60 days"}), "E_AMBIGUOUS"),
        (json!({"old": "30 days", "new": "60\rdays"}), "E_OPTION"),
        (
            json!({"path": "broken.docx", "old": "30", "new": "60"}),
            "E_PARSE",
        ),
    ];
    for (extra, code) in refusals {
        let mut args = json!({"path": "a.docx"});
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let (failed, refused) = structured(&server, "edit", args.clone());
        assert!(failed, "{args}: {refused}");
        assert_eq!(refusal(&refused).0, code, "{args}: {refused}");
    }
    let args = json!({"path": "a.docx", "old": "30 days", "new": "60 days", "replace_all": true});
    let (failed, receipt) = structured(&server, "edit", args);
    assert!(!failed, "{receipt}");
    assert_eq!(
        receipt["changes"],
        json!([{"address": "a.docx#b1"}, {"address": "a.docx#b3"}])
    );
    assert_eq!(
        read(&server, json!({"path": "a.edited.docx"})),
        "**Clause** *4.2*: Payment is due in 60 days.\n\nTerms apply.\n\nNotice in 60 days**.**\n"
    );
    assert_eq!(names(&root), ["a.docx", "a.edited.docx", "broken.docx"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_docx_edit_past_the_size_limits_or_the_deadline_writes_nothing() {
    let root = temp_root("docx-limits");
    std::fs::write(
        root.join("a.docx"),
        docx(&[clause_in_three_runs(), clause_in_three_runs()]),
    )
    .unwrap();
    let server = McpServer::new(McpConfig {
        root: Some(root.clone()),
        allow_write: true,
        max_input: MIB,
        ..McpConfig::default()
    })
    .unwrap();
    let new = "b".repeat(usize::try_from(MIB).unwrap() * 3 / 5);
    for dry_run in [false, true] {
        let args = json!({"path": "a.docx", "old": "30", "new": new, "replace_all": true, "dry_run": dry_run});
        let (failed, refused) = structured(&server, "edit", args);
        assert!(failed, "{refused:.300}");
        let (code, message) = refusal(&refused);
        assert_eq!(code, "E_LIMIT", "{refused:.300}");
        assert!(message.starts_with("a.docx: "), "{message}");
    }
    let args = json!({"path": "a.docx", "old": "30", "new": "45", "replace_all": true});
    let (failed, receipt) = structured(&server, "edit", args);
    assert!(!failed, "{receipt}");
    std::fs::remove_file(root.join("a.edited.docx")).unwrap();
    let tool = crate::mcp::tools::find("edit").unwrap();
    let mut cx = server.context(Some(std::time::Instant::now()), tool);
    let tape = crate::rpc::parse(br#"{"path":"a.docx","old":"30","new":"45"}"#).unwrap();
    let error = server
        .edit(crate::mcp::Args(Some(tape.root())), &mut cx)
        .err()
        .unwrap();
    let reply = crate::mcp::tools::failure(error, crate::mcp::ProtocolVersion::LATEST);
    assert!(reply.contains(r#""code":"E_TIMEOUT""#), "{reply}");
    assert_eq!(names(&root), ["a.docx"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_agent_changes_one_clause_of_300_contracts_in_docx_in_few_calls() {
    let root = temp_root("docx-contracts");
    let target = "contracts/c-138.docx";
    std::fs::create_dir_all(root.join("contracts")).unwrap();
    let mut originals = Vec::new();
    for number in 0..300 {
        let other = format!("Clause 4.2: Delivery is due in {number} days.");
        let (name, bytes) = if number % 2 == 1 {
            let text = format!("# Contract {number}\n\n{other}\n");
            (format!("contracts/c-{number:03}.md"), text.into_bytes())
        } else {
            let name = format!("contracts/c-{number:03}.docx");
            let body = if name == target {
                [
                    plain("Contract 138"),
                    plain("Clause 4.1: Terms apply."),
                    clause_in_three_runs(),
                ]
            } else {
                [
                    plain(&format!("Contract {number}")),
                    plain(&other),
                    plain("End."),
                ]
            };
            (name, docx(&body))
        };
        std::fs::write(root.join(&name), &bytes).unwrap();
        originals.push((name, bytes));
    }
    let server = writer(&root);
    let calls = std::cell::Cell::new(0);
    let call = |tool: &str, args: Value| {
        calls.set(calls.get() + 1);
        let (failed, result) = structured(&server, tool, args);
        assert!(!failed, "{tool}: {result}");
        assert_eq!(result["untrusted"], true, "{tool}: {result}");
        result
    };

    let found = call("find", json!({"query": "clause 4.2: payment", "path": "."}));
    let address = "contracts/c-138.docx#b3";
    assert_eq!(
        found["matches"],
        json!([{"path": target, "text": CLAUSE, "address": address}])
    );

    let read = call("read", json!({"address": address, "tokens": 200}));
    assert_eq!(
        read["text"],
        "**Clause** *4.2*: Payment is due in 30 days.\n"
    );
    let revision = read["revision"]["source_sha256"].as_str().unwrap();

    let change = json!({
        "path": target,
        "old": "Clause 4.2",
        "new": "Clause 4.3",
        "in_place": true,
        "expect_sha256": revision,
    });
    let receipt = call("edit", change);
    assert_eq!(receipt["old_sha256"], revision);
    assert_eq!(receipt["changes"], json!([{"address": address}]));

    let after = call("read", json!({"address": address}));
    assert_eq!(
        after["text"],
        "**Clause 4.3**: Payment is due in 30 days.\n"
    );
    assert!(calls.get() <= 6, "{} calls", calls.get());

    for (name, bytes) in &originals {
        let now = std::fs::read(root.join(name)).unwrap();
        if name == target {
            assert_eq!(changed_entries(bytes, &now), ["word/document.xml"]);
        } else {
            assert_eq!(&now, bytes, "{name}");
        }
    }
    assert_eq!(names(&root.join("contracts")).len(), 300);
    std::fs::remove_dir_all(&root).unwrap();
}

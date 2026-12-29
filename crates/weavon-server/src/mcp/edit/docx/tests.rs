use serde_json::{Value, json};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

use crate::mcp::edit::tests::{names, refusal, sha256, writer};
use crate::mcp::{MIB, McpConfig, McpServer, structured, temp_root};

const PACKAGE_RELS: &str =
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#;
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR not a real image";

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
    let undo = format!("a.{}.undo", sha256(&source));
    assert_eq!(receipt["undo_path"], undo.as_str());
    assert_eq!(std::fs::read(root.join(&undo)).unwrap(), source);
    assert_eq!(names(&root), [undo.as_str(), "a.DOCX"]);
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
fn a_docx_edit_refuses_a_block_address_and_names_old() {
    let root = temp_root("docx-address");
    std::fs::write(root.join("a.docx"), docx(&[clause_in_three_runs()])).unwrap();
    let server = writer(&root);
    for (key, value) in [("address", "a.docx#b1"), ("analysis_id", "v1")] {
        let mut args = json!({"path": "a.docx", "old": "30", "new": "45"});
        args[key] = json!(value);
        let (failed, refused) = structured(&server, "edit", args);
        assert!(failed, "{refused}");
        let (code, message) = refusal(&refused);
        assert_eq!(code, "E_OPTION");
        assert!(message.contains("give `old`"), "{message}");
    }
    assert_eq!(names(&root), ["a.docx"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_docx_larger_than_the_input_limit_is_not_read() {
    let root = temp_root("docx-input-limit");
    let mut source = docx(&[clause_in_three_runs()]);
    source.resize(usize::try_from(MIB).unwrap() + 1, 0);
    std::fs::write(root.join("a.docx"), &source).unwrap();
    let server = McpServer::new(McpConfig {
        root: Some(root.clone()),
        allow_write: true,
        max_input: MIB,
        ..McpConfig::default()
    })
    .unwrap();
    let args = json!({"path": "a.docx", "old": "30", "new": "45"});
    let (failed, refused) = structured(&server, "edit", args);
    assert!(failed, "{refused}");
    assert_eq!(refusal(&refused).0, "E_LIMIT", "{refused}");
    assert_eq!(names(&root), ["a.docx"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn a_docx_edit_stays_in_the_root_and_does_not_follow_a_link() {
    let dir = temp_root("docx-escape");
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let source = docx(&[clause_in_three_runs()]);
    std::fs::write(dir.join("outside.docx"), &source).unwrap();
    std::fs::write(root.join("a.docx"), &source).unwrap();
    std::os::unix::fs::symlink("../outside.docx", root.join("link.docx")).unwrap();
    std::os::unix::fs::symlink("a.docx", root.join("inner.docx")).unwrap();
    std::os::unix::fs::symlink("..", root.join("up")).unwrap();
    let server = writer(&root);
    let hash = sha256(&source);
    let mut attempts = Vec::new();
    for path in [
        "../outside.docx",
        "link.docx",
        "inner.docx",
        "up/outside.docx",
    ] {
        attempts.push(json!({"path": path, "in_place": true, "expect_sha256": hash}));
    }
    for output in ["../out.docx", "link.docx", "up/out.docx"] {
        attempts.push(json!({"path": "a.docx", "output": output}));
    }
    for mut args in attempts {
        args["old"] = json!("30");
        args["new"] = json!("45");
        let (failed, refused) = structured(&server, "edit", args.clone());
        assert!(failed, "{args}: {refused}");
    }
    assert_eq!(std::fs::read(dir.join("outside.docx")).unwrap(), source);
    assert_eq!(std::fs::read(root.join("a.docx")).unwrap(), source);
    assert_eq!(names(&dir), ["outside.docx", "root"]);
    assert_eq!(names(&root), ["a.docx", "inner.docx", "link.docx", "up"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn of_concurrent_docx_edits_of_one_revision_one_edit_succeeds() {
    const WORKERS: usize = 4;
    let root = temp_root("docx-concurrent");
    let file = root.join("a.docx");
    let source = docx(&[clause_in_three_runs()]);
    let hash = sha256(&source);
    for round in 0..10 {
        std::fs::write(&file, &source).unwrap();
        let start = std::sync::Barrier::new(WORKERS);
        let written: Vec<String> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..WORKERS)
                .map(|worker| {
                    let (root, start, hash) = (&root, &start, &hash);
                    scope.spawn(move || {
                        let server = writer(root);
                        let args = json!({"path": "a.docx", "old": "30", "new": format!("4{worker}"),
                            "in_place": true, "expect_sha256": hash});
                        start.wait();
                        let (failed, reply) = structured(&server, "edit", args);
                        assert!(!failed || refusal(&reply).0 == "E_ADDRESS_STALE", "{reply}");
                        (!failed).then(|| reply["new_sha256"].as_str().unwrap().to_owned())
                    })
                })
                .collect();
            workers
                .into_iter()
                .filter_map(|worker| worker.join().unwrap())
                .collect()
        });
        assert_eq!(written, [sha256(&std::fs::read(&file).unwrap())], "{round}");
    }
    assert_eq!(names(&root), [format!("a.{hash}.undo").as_str(), "a.docx"]);
    std::fs::remove_dir_all(&root).unwrap();
}

fn changes(server: &McpServer, args: Value) -> Value {
    let (failed, mut receipt) = structured(server, "edit", args.clone());
    assert!(!failed, "{args}: {receipt}");
    receipt["changes"].take()
}

#[test]
fn an_edit_that_only_removes_text_or_changes_spaces_gives_the_block_addresses() {
    let root = temp_root("docx-removal");
    let cell = |text: &str| format!("<w:tc>{}</w:tc>", plain(text));
    let table = format!(
        "<w:tbl><w:tr>{}{}</w:tr></w:tbl>",
        cell("Fee"),
        cell("10 EUR")
    );
    let source = docx(&[
        plain("Terms of sale"),
        plain("Draft"),
        clause_in_three_runs(),
        plain("Draft"),
        plain("  "),
        table,
        plain("Only here"),
    ]);
    std::fs::write(root.join("a.docx"), source).unwrap();
    let server = writer(&root);
    for old in ["Terms of sale", "Only here", "10 EUR"] {
        let found = json!({"query": old, "path": "a.docx"});
        let (_, found) = structured(&server, "find", found);
        let address = &found["matches"][0]["address"];
        for new in ["", " ", "changed"] {
            let args = json!({"path": "a.docx", "old": old, "new": new, "dry_run": true});
            assert_eq!(changes(&server, args), json!([{"address": address}]));
        }
    }
    let cases = [
        ("30", "  30  ", json!([{"address": "a.docx#b3"}])),
        (
            "Draft",
            "",
            json!([{"address": "a.docx#b2"}, {"address": "a.docx#b4"}]),
        ),
        (
            " ",
            "  ",
            json!([{"address": "a.docx#b1"}, {"address": "a.docx#b3"}, {"address": "a.docx#b5"}, {"address": "a.docx#b6"}]),
        ),
    ];
    for (old, new, expected) in cases {
        let args =
            json!({"path": "a.docx", "old": old, "new": new, "replace_all": true, "dry_run": true});
        assert_eq!(changes(&server, args), expected, "{old:?} to {new:?}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_docx_edit_of_text_to_itself_keeps_each_byte() {
    let root = temp_root("docx-same");
    let source = docx(&[clause_in_three_runs(), plain("30 and 30")]);
    std::fs::write(root.join("a.docx"), &source).unwrap();
    let server = writer(&root);
    for (text, code) in [("Clause 9", "E_NO_MATCH"), ("30", "E_AMBIGUOUS")] {
        let args = json!({"path": "a.docx", "old": text, "new": text});
        let (failed, refused) = structured(&server, "edit", args);
        assert!(failed, "{refused}");
        assert_eq!(refusal(&refused).0, code, "{refused}");
    }
    for (text, replace_all) in [("Clause 4.2", false), ("30", true)] {
        let args = json!({"path": "a.docx", "old": text, "new": text, "replace_all": replace_all,
            "in_place": true, "expect_sha256": sha256(&source)});
        let (failed, receipt) = structured(&server, "edit", args);
        assert!(!failed, "{receipt}");
        assert_eq!(receipt["changes"], json!([]));
        assert_eq!(receipt["new_sha256"], receipt["old_sha256"]);
        assert_eq!(std::fs::read(root.join("a.docx")).unwrap(), source);
    }
    std::fs::remove_dir_all(&root).unwrap();
}

fn with_media(source: &[u8], write: impl FnOnce(&mut ArchiveWriter)) -> Vec<u8> {
    let archive = Archive::open(source, ArchiveLimits::default()).unwrap();
    let mut zip = ArchiveWriter::new();
    for entry in archive.raw_entries() {
        zip.copy_raw(&entry.unwrap()).unwrap();
    }
    write(&mut zip);
    zip.finish().unwrap()
}

fn small_server(root: &std::path::Path) -> McpServer {
    McpServer::new(McpConfig {
        root: Some(root.to_path_buf()),
        allow_write: true,
        max_input: MIB,
        ..McpConfig::default()
    })
    .unwrap()
}

#[test]
fn a_docx_edit_gives_a_limit_error_for_media_that_unpacks_past_the_limit() {
    let root = temp_root("docx-bomb");
    let unpacked = vec![0; 10 * usize::try_from(MIB).unwrap()];
    let source = with_media(&docx(&[clause_in_three_runs()]), |zip| {
        zip.write_deflated("word/media/bomb.bin", &unpacked)
            .unwrap();
    });
    assert!(source.len() < 16 << 10, "{}", source.len());
    std::fs::write(root.join("a.docx"), source).unwrap();
    let args = json!({"path": "a.docx", "old": "30", "new": "45"});
    let (failed, refused) = structured(&small_server(&root), "edit", args);
    assert!(failed, "{refused}");
    assert_eq!(refusal(&refused).0, "E_LIMIT", "{refused}");
    assert_eq!(names(&root), ["a.docx"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_docx_edit_can_grow_past_the_input_limit_up_to_the_output_limit() {
    let root = temp_root("docx-growth");
    let mib = usize::try_from(MIB).unwrap();
    let small = docx(&[clause_in_three_runs()]);
    let fill = |size| {
        with_media(&small, |zip| {
            zip.write_stored("word/media/fill.bin", &vec![0x5a; size])
                .unwrap();
        })
    };
    let source = fill(mib - 64 - (fill(0).len()));
    assert_eq!(source.len(), mib - 64);
    std::fs::write(root.join("a.docx"), &source).unwrap();
    let server = small_server(&root);
    let long: String = (0..64u8).map(|seed| sha256(&[seed])).collect();
    let tool = crate::mcp::tools::find("edit").unwrap();
    let mut cx = server.context(None, tool);
    cx.limits.max_output_size = MIB;
    let args = json!({"path": "a.docx", "old": "30", "new": long}).to_string();
    let tape = crate::rpc::parse(args.as_bytes()).unwrap();
    let error = server
        .edit(crate::mcp::Args(Some(tape.root())), &mut cx)
        .err()
        .unwrap();
    let reply = crate::mcp::tools::failure(error, crate::mcp::ProtocolVersion::LATEST);
    assert!(reply.contains(r#""code":"E_LIMIT""#), "{reply}");
    assert!(reply.contains("the edited file is larger"), "{reply}");
    assert_eq!(names(&root), ["a.docx"]);

    let args = json!({"path": "a.docx", "old": "30", "new": long});
    assert_eq!(changes(&server, args), json!([{"address": "a.docx#b1"}]));
    let edited = std::fs::read(root.join("a.edited.docx")).unwrap();
    assert!(edited.len() > mib, "{}", edited.len());
    assert_eq!(changed_entries(&source, &edited), ["word/document.xml"]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_question_binds_the_office_edit_to_its_source_and_destination() {
    let root = temp_root("docx-choice");
    let source = docx(&[plain("red car"), plain("red van")]);
    std::fs::write(root.join("a.docx"), &source).unwrap();
    let server = writer(&root);
    let mut args = json!({
        "path":"a.docx", "output":"b.docx", "expect_sha256":sha256(&source),
        "ops":[{"op":"text", "old":"red", "new":"blue"}]
    });
    let (failed, ask) = structured(&server, "edit", args.clone());
    assert!(!failed, "{ask}");
    let q = &ask["questions"][0];
    let key = q["id"].as_str().unwrap();
    args["choices"] = json!({(key):q["candidates"][1]["id"]});
    assert!(!root.join("b.docx").exists());
    let mut other = args.clone();
    other["output"] = json!("other.docx");
    assert!(structured(&server, "edit", other).0);
    assert!(!root.join("other.docx").exists());
    let (failed, result) = structured(&server, "edit", args);
    assert!(!failed, "{result}");
    assert_eq!(read(&server, json!({"address":"b.docx#b2"})), "blue van\n");
    assert_eq!(std::fs::read(root.join("a.docx")).unwrap(), source);
    std::fs::remove_dir_all(root).unwrap();
}

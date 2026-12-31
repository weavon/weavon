#![forbid(unsafe_code)]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use weavon_base::{
    Fuel,
    json::{JsonKind, JsonValue},
};
use weavon_change_set::{FsStore, Snapshot, Source, Store};
use weavon_companion_ipc::{decode_frame, encode_frame};
use weavon_living as live;
use weavon_press_service::living::{
    Access, Error, Job, PROJECT, PdfExportPort, handle, handle_with_pdf, initialize,
    initialize_with_nonce, open, verify_no_pptx_note_leaks,
};

type Test = Result<(), String>;
const LEDGER: &[u8] = include_bytes!("ledger.xlsx");

const FORMULAS: &str = r#""a":["cell","ledger.xlsx#Data/A1","USD",-2],"b":["cell","ledger.xlsx#Data/A2","USD",-2],"delta":["formula","ledger.xlsx#Data/A3","USD",-2,["a","b"],"A1-A2","difference"],
"x":["cell","ledger.xlsx#Data/B1","EUR",-2],"y":["cell","ledger.xlsx#Data/B2","EUR",-2],"margin":["formula","ledger.xlsx#Data/B3","ratio",-2,["x","y"],"B1/B2","ratio"],
"c":["cell","ledger.xlsx#Data/C1","GBP",-2],"d":["cell","ledger.xlsx#Data/C2","GBP",-2],"total":["formula","ledger.xlsx#Data/C3","GBP",-2,["c","d"],"C1-C2","difference"]"#;

fn show<T: std::fmt::Debug>(e: T) -> String {
    format!("{e:?}")
}

fn folder(name: &str) -> Result<PathBuf, String> {
    let at = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&at);
    fs::create_dir_all(&at).map_err(show)?;
    Ok(at)
}

fn run(
    store: &mut dyn Store,
    reviewer: &str,
    approval: Option<&str>,
    op: &str,
    body: &str,
    f: &mut Fuel,
) -> Result<String, Error> {
    let job = Job {
        op,
        body: body.as_bytes(),
        max_out: 1 << 20,
        deadline: Instant::now() + Duration::from_secs(30),
    };
    let reply = handle(store, &Access { reviewer, approval }, job, f)?;
    String::from_utf8(reply).map_err(|_| Error::Invalid)
}

fn review_token(reply: &str, f: &mut Fuel) -> Result<String, String> {
    let doc = JsonValue::parse(reply, f).map_err(show)?;
    match doc.root().get("review").map(|v| v.kind()) {
        Some(JsonKind::String(s)) => Ok(s.to_owned()),
        other => Err(show(other)),
    }
}

fn simple_pdf(text: &str) -> Vec<u8> {
    let stream = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
    let content = format!(
        "<< /Length {} >>\nstream\n{stream}\nendstream",
        stream.len()
    );
    let mut out = String::from("%PDF-1.4\n");
    let mut xref = String::from("xref\n0 6\n0000000000 65535 f \n");
    for (i, object) in [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        &content,
    ]
    .iter()
    .enumerate()
    {
        xref.push_str(&format!("{:010} 00000 n \n", out.len()));
        out.push_str(&format!("{} 0 obj\n{object}\nendobj\n", i + 1));
    }
    out.push_str(&format!(
        "{xref}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        out.len()
    ));
    out.into_bytes()
}

fn reject_undo(store: &mut FsStore, body: &str, f: &mut Fuel) -> Test {
    let before = store.pin(PROJECT, &[], f).map_err(show)?;
    let reply = run(store, "ed", None, "living.undo", body, f);
    let after = store.pin(PROJECT, &[], f).map_err(show)?;
    assert!(
        matches!(reply, Err(Error::Invalid)),
        "{reply:?}, pinned {after:?}"
    );
    assert_eq!(after, before);
    Ok(())
}

fn undo_updates(name: &str, values: &[u64]) -> Test {
    let f = &mut live::budget();
    let root = folder(name)?;
    let files = BTreeMap::from([
        ("ledger.xlsx".to_owned(), LEDGER.to_vec()),
        (
            "paper.tex".to_owned(),
            b"Sales rose. Net change was $0.15.\n".to_vec(),
        ),
    ]);
    initialize(&root, &files, f).map_err(show)?;
    let mut store = open(&root, f).map_err(show)?;
    let links = format!(r#"{{{FORMULAS},"note":["claim","paper.tex#b1","USD",-2,["delta"]]}}"#);
    run(&mut store, "ed", None, "living.link", &links, f).map_err(show)?;
    let mut history = Vec::new();
    for value in values {
        history.push(store.pin(PROJECT, &[], f).map_err(show)?);
        let edit = format!(r#"{{"cell":"a","value":{value}}}"#);
        let held = run(&mut store, "ed", None, "living.update", &edit, f).map_err(show)?;
        let token = review_token(&held, f)?;
        let result =
            run(&mut store, "ed", Some(&token), "living.update", &edit, f).map_err(show)?;
        assert!(result.contains(r#""outcome":"published""#), "{result}");
    }
    for target in history.iter().rev() {
        let reply = run(&mut store, "ed", None, "living.undo", "", f).map_err(show)?;
        assert!(
            reply.contains(&format!(
                r#""restored_from_generation":{}"#,
                target.generation()
            )),
            "{reply}"
        );
        let actual = store.pin(PROJECT, &[], f).map_err(show)?;
        for file in files.keys() {
            assert_eq!(
                actual.bytes(file).map_err(show)?,
                target.bytes(file).map_err(show)?
            );
        }
    }
    reject_undo(&mut store, "", f)
}

#[test]
fn undo_stops_after_two_updates() -> Test {
    undo_updates("press_undo_two", &[120, 130])
}

#[test]
fn undo_stops_after_one_update() -> Test {
    undo_updates("press_undo_one", &[120])
}

fn sources(snapshot: &Snapshot) -> Result<Vec<Source<'_>>, String> {
    snapshot
        .present()
        .iter()
        .map(|id| {
            let revision = snapshot.revision(id).map_err(show)?;
            Ok(Source {
                source_id: id,
                bytes: snapshot.bytes(id).map_err(show)?,
                segmentation_version: revision.segmentation_version,
                fingerprint: revision.fingerprint,
            })
        })
        .collect()
}

#[test]
fn undo_rejects_changed_file_membership() -> Test {
    let f = &mut live::budget();
    let root = folder("press_undo_membership")?;
    initialize(
        &root,
        &BTreeMap::from([("paper.tex".into(), b"paper".to_vec())]),
        f,
    )
    .map_err(show)?;
    let mut store = open(&root, f).map_err(show)?;
    let initial = store.pin(PROJECT, &[], f).map_err(show)?;
    let mut files = sources(&initial)?;
    let paper = files
        .iter_mut()
        .find(|s| s.source_id == "paper.tex")
        .ok_or("missing paper")?;
    paper.source_id = "extra.md";
    paper.bytes = b"extra";
    store
        .admit(&initial, "replacement", &files, f)
        .map_err(show)?;
    reject_undo(&mut store, r#"{"generation":0}"#, f)
}

#[test]
fn undo_without_a_journal_never_claims_an_empty_publication() -> Test {
    let f = &mut live::budget();
    let root = folder("press_undo_legacy")?;
    initialize(
        &root,
        &BTreeMap::from([("paper.tex".into(), b"paper".to_vec())]),
        f,
    )
    .map_err(show)?;
    let mut store = open(&root, f).map_err(show)?;
    let initial = store.pin(PROJECT, &[], f).map_err(show)?;
    let mut files = sources(&initial)?;
    files.retain(|s| s.source_id != "undo-journal.json");
    store.admit(&initial, "legacy", &files, f).map_err(show)?;
    let legacy = store.pin(PROJECT, &[], f).map_err(show)?;
    files
        .iter_mut()
        .find(|s| s.source_id == "paper.tex")
        .ok_or("missing paper")?
        .bytes = b"edit";
    store.admit(&legacy, "edited", &files, f).map_err(show)?;
    let body = r#"{"generation":1}"#;
    let reply = run(&mut store, "ed", None, "living.undo", body, f).map_err(show)?;
    assert!(reply.contains(r#""published_generation":3"#), "{reply}");
    assert_eq!(store.pin(PROJECT, &[], f).map_err(show)?.generation(), 3);
    reject_undo(&mut store, body, f)
}

#[test]
fn undo_restores_monotonically_with_journal_and_ipc() -> Test {
    let f = &mut live::budget();
    let root = folder("press_living_undo")?;
    let p_dir = root.join("p");
    fs::create_dir(&p_dir).map_err(show)?;
    let files = BTreeMap::from([
        ("ledger.xlsx".to_owned(), LEDGER.to_vec()),
        (
            "paper.tex".to_owned(),
            b"Sales rose. Net change was $0.15.\n".to_vec(),
        ),
    ]);
    initialize(&p_dir, &files, f).map_err(show)?;
    let mut store: FsStore = open(&p_dir, f).map_err(show)?;

    let links = format!(r#"{{{FORMULAS},"note":["claim","paper.tex#b1","USD",-2,["delta"]]}}"#);
    run(&mut store, "ed", None, "living.link", &links, f).map_err(show)?;
    let gen1 = store.pin(PROJECT, &[], f).map_err(show)?;
    assert_eq!(gen1.generation(), 1);
    assert_eq!(gen1.bytes("undo-journal.json").map_err(show)?, b"[]");

    let held1 = run(
        &mut store,
        "ed",
        None,
        "living.update",
        r#"{"cell":"a","value":120}"#,
        f,
    )
    .map_err(show)?;
    let tok1 = review_token(&held1, f)?;
    let pub1 = run(
        &mut store,
        "ed",
        Some(&tok1),
        "living.update",
        r#"{"cell":"a","value":120}"#,
        f,
    )
    .map_err(show)?;
    assert!(pub1.contains(r#""outcome":"published""#), "{pub1}");
    let gen2 = store.pin(PROJECT, &[], f).map_err(show)?;
    assert_eq!(gen2.generation(), 2);
    assert_eq!(
        gen2.bytes("paper.tex").map_err(show)?,
        b"Sales rose. Net change was $0.20.\n"
    );

    let held2 = run(
        &mut store,
        "ed",
        None,
        "living.update",
        r#"{"cell":"a","value":130}"#,
        f,
    )
    .map_err(show)?;
    let tok2 = review_token(&held2, f)?;
    run(
        &mut store,
        "ed",
        Some(&tok2),
        "living.update",
        r#"{"cell":"a","value":130}"#,
        f,
    )
    .map_err(show)?;
    let gen3 = store.pin(PROJECT, &[], f).map_err(show)?;
    assert_eq!(gen3.generation(), 3);
    assert_eq!(
        gen3.bytes("paper.tex").map_err(show)?,
        b"Sales rose. Net change was $0.30.\n"
    );

    let undo1 = run(&mut store, "ed", None, "living.undo", "", f).map_err(show)?;
    assert!(
        undo1.contains(r#""base_generation":3"#)
            && undo1.contains(r#""published_generation":4"#)
            && undo1.contains(r#""restored_from_generation":2"#),
        "{undo1}"
    );
    let gen4 = store.pin(PROJECT, &[], f).map_err(show)?;
    assert_eq!(gen4.generation(), 4);
    assert_eq!(
        gen4.bytes("paper.tex").map_err(show)?,
        gen2.bytes("paper.tex").map_err(show)?
    );
    assert_eq!(
        gen4.bytes("ledger.xlsx").map_err(show)?,
        gen2.bytes("ledger.xlsx").map_err(show)?
    );

    let mut stream = encode_frame(
        br#"{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1"}"#,
        &[],
        0,
        f,
    )
    .map_err(show)?;
    let undo_body = br#"{"generation":1}"#;
    let job = encode_frame(
        br#"{"t":"job","op":"living.undo","id":1,"max_out":65536,"bytes":50000000,"steps":50000000,"depth":64,"ms":15000,"meta":{}}"#,
        undo_body,
        1 << 20,
        f,
    )
    .map_err(show)?;
    stream.extend(&job);
    let mut out = Vec::new();
    let config = format!(
        r#"{{"extended":true,"living":{{"root":"{}","reviewer":"ed"}}}}"#,
        p_dir.to_str().ok_or("project path")?.escape_debug()
    );
    weavon_press_service::serve(stream.as_slice(), &mut out, Some(&config)).map_err(show)?;
    let prefix = u32::from_le_bytes(out[..4].try_into().unwrap()) as usize;
    let (ready, done) = out.split_at(12 + prefix);
    let ready = decode_frame(ready, 0, f).map_err(show)?;
    let ops = ready.json().get("ops").ok_or("missing ops")?;
    let JsonKind::Array(n) = ops.kind() else {
        return Err("expected operations".into());
    };
    for name in [
        "living.link",
        "living.list",
        "living.remove",
        "living.update",
        "living.undo",
    ] {
        assert!((0..n).any(|i| ops.element(i).unwrap().kind() == JsonKind::String(name)));
    }
    let done = decode_frame(done, 65536, f).map_err(show)?;
    let done_body = std::str::from_utf8(done.body()).map_err(show)?;
    assert!(
        done_body.contains(r#""restored_from_generation":1"#),
        "{done_body}"
    );

    let gen5 = store.pin(PROJECT, &[], f).map_err(show)?;
    assert_eq!(gen5.generation(), 5);
    assert_eq!(
        gen5.bytes("paper.tex").map_err(show)?,
        gen1.bytes("paper.tex").map_err(show)?
    );
    assert_eq!(
        gen5.bytes("ledger.xlsx").map_err(show)?,
        gen1.bytes("ledger.xlsx").map_err(show)?
    );

    let hist = store.history(PROJECT, f).map_err(show)?;
    assert_eq!(hist.len(), 6);
    assert_eq!(
        store
            .pin_generation(PROJECT, 3, &[], f)
            .map_err(show)?
            .bytes("paper.tex")
            .map_err(show)?,
        b"Sales rose. Net change was $0.30.\n"
    );
    Ok(())
}

#[test]
fn verb_families_templates_and_claim_overrides() -> Test {
    let f = &mut live::budget();
    let root = folder("press_living_dir")?;
    let p_dir = root.join("p");
    fs::create_dir(&p_dir).map_err(show)?;
    let paper = "\
Q4 sales rose. Net change was $0.15.
Margin increased by 150%.
North America revenue expanded 1,200.25.
";
    let files = BTreeMap::from([
        ("ledger.xlsx".to_owned(), LEDGER.to_vec()),
        ("paper.tex".to_owned(), paper.as_bytes().to_vec()),
    ]);
    initialize(&p_dir, &files, f).map_err(show)?;
    let mut store = open(&p_dir, f).map_err(show)?;
    let links = format!(
        r#"{{{FORMULAS},
        "note":["claim","paper.tex#b1","USD",-2,["delta"]],
        "share":["claim","paper.tex#b2","ratio",-2,["margin"]],
        "sum":["claim","paper.tex#b3","GBP",-2,["total"]]}}"#
    );
    run(&mut store, "ed", None, "living.link", &links, f).map_err(show)?;

    let down = r#"{"cell":"a","value":85}"#;
    let held = run(&mut store, "ed", None, "living.update", down, f).map_err(show)?;
    let tok = review_token(&held, f)?;
    run(&mut store, "ed", Some(&tok), "living.update", down, f).map_err(show)?;

    let m_down = r#"{"cell":"x","value":-1}"#;
    let held = run(&mut store, "ed", None, "living.update", m_down, f).map_err(show)?;
    let tok = review_token(&held, f)?;
    run(&mut store, "ed", Some(&tok), "living.update", m_down, f).map_err(show)?;

    let t_flat = r#"{"cell":"c","value":3425}"#;
    let held = run(&mut store, "ed", None, "living.update", t_flat, f).map_err(show)?;
    let tok = review_token(&held, f)?;
    run(&mut store, "ed", Some(&tok), "living.update", t_flat, f).map_err(show)?;

    let after = String::from_utf8(
        store
            .pin(PROJECT, &[], f)
            .map_err(show)?
            .bytes("paper.tex")
            .map_err(show)?
            .to_vec(),
    )
    .map_err(show)?;
    assert_eq!(
        after,
        "Q4 sales fell. Net change was -$0.15.\n\
         Margin decreased by -1%.\n\
         North America revenue remained flat 0.00.\n"
    );

    let up = r#"{"cell":"a","value":115}"#;
    let held = run(&mut store, "ed", None, "living.update", up, f).map_err(show)?;
    let tok = review_token(&held, f)?;
    run(&mut store, "ed", Some(&tok), "living.update", up, f).map_err(show)?;
    let back = String::from_utf8(
        store
            .pin(PROJECT, &[], f)
            .map_err(show)?
            .bytes("paper.tex")
            .map_err(show)?
            .to_vec(),
    )
    .map_err(show)?;
    assert!(
        back.starts_with("Q4 sales rose. Net change was $0.15.\n"),
        "{back}"
    );

    let bad_dir = r#"{"cell":"a","value":85,"claims":{"note":"Q4 sales rose sharply to -$0.15."}}"#;
    assert!(matches!(
        run(&mut store, "ed", None, "living.update", bad_dir, f),
        Err(Error::Invalid)
    ));
    let ambig = r#"{"cell":"a","value":85,"claims":{"note":"Q4 sales rose then fell by -$0.15."}}"#;
    assert!(matches!(
        run(&mut store, "ed", None, "living.update", ambig, f),
        Err(Error::Invalid)
    ));
    let custom =
        r#"{"cell":"a","value":85,"claims":{"note":"Q4 sales dropped sharply to -$0.15."}}"#;
    let held = run(&mut store, "ed", None, "living.update", custom, f).map_err(show)?;
    assert!(
        held.contains("direction_flip") && held.contains("text_review"),
        "{held}"
    );
    let tok = review_token(&held, f)?;
    let published = run(&mut store, "ed", Some(&tok), "living.update", custom, f).map_err(show)?;
    assert!(
        published.contains(r#""outcome":"published""#),
        "{published}"
    );
    let text = String::from_utf8(
        store
            .pin(PROJECT, &[], f)
            .map_err(show)?
            .bytes("paper.tex")
            .map_err(show)?
            .to_vec(),
    )
    .map_err(show)?;
    assert!(
        text.starts_with("Q4 sales dropped sharply to -$0.15.\n"),
        "{text}"
    );
    Ok(())
}

#[test]
fn nonce_initialization_validates_and_avoids_dev_urandom() -> Test {
    let f = &mut live::budget();
    let root = folder("press_living_nonce")?;
    let files = BTreeMap::from([("summary.md".to_owned(), b"115\n".to_vec())]);

    let bad_dir = root.join("bad");
    fs::create_dir(&bad_dir).map_err(show)?;
    assert!(matches!(
        initialize_with_nonce(&bad_dir, &files, Some("too-short"), f),
        Err(Error::Invalid)
    ));
    assert!(matches!(
        initialize_with_nonce(
            &bad_dir,
            &files,
            Some("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"),
            f
        ),
        Err(Error::Invalid)
    ));

    let good_dir = root.join("good");
    fs::create_dir(&good_dir).map_err(show)?;
    initialize_with_nonce(
        &good_dir,
        &files,
        Some("0123456789ABCDEF0123456789abcdef"),
        f,
    )
    .map_err(show)?;
    let mut store = open(&good_dir, f).map_err(show)?;
    let snap = store.pin(PROJECT, &[], f).map_err(show)?;
    assert_eq!(
        snap.bytes("project-id.txt").map_err(show)?,
        b"press-0123456789abcdef0123456789abcdef"
    );
    Ok(())
}

struct MarkdownPdfPort {
    renders: usize,
    verifies: usize,
}

impl PdfExportPort for MarkdownPdfPort {
    fn render_pdf(&mut self, p: live::Projection<'_>, _f: &mut Fuel) -> live::Result<Vec<u8>> {
        self.renders += 1;
        let md = format!(
            "{}.md",
            p.file.strip_suffix(".pdf").ok_or(live::Error::Invalid)?
        );
        let source = p.sources.get(&md).ok_or(live::Error::MissingEvidence)?;
        let line = std::str::from_utf8(source)
            .map_err(|_| live::Error::Invalid)?
            .trim();
        Ok(simple_pdf(line))
    }

    fn verify_pdf(
        &mut self,
        source: &str,
        output: &str,
        snapshot: &live::Snapshot,
        _f: &mut Fuel,
    ) -> live::Result<()> {
        self.verifies += 1;
        let md = std::str::from_utf8(snapshot.bytes(source)?)
            .map_err(|_| live::Error::Readback)?
            .trim();
        let pdf = snapshot.bytes(output)?;
        let parsed = weavon_unplot::parse_pdf(pdf).map_err(|_| live::Error::Readback)?;
        if parsed.text.first().map(|t| t.text.as_str()) != Some(md) {
            return Err(live::Error::Readback);
        }
        Ok(())
    }
}

#[test]
fn pdf_export_port_decouples_markdown_pdf_and_blocks_note_leaks() -> Test {
    let f = &mut live::budget();
    let root = folder("press_living_pdf_port")?;
    let p_dir = root.join("p");
    fs::create_dir(&p_dir).map_err(show)?;
    let files = BTreeMap::from([
        ("ledger.xlsx".to_owned(), LEDGER.to_vec()),
        ("summary.md".to_owned(), b"1.15\n".to_vec()),
        ("summary.pdf".to_owned(), simple_pdf("1.15")),
    ]);
    initialize(&p_dir, &files, f).map_err(show)?;
    let mut store = open(&p_dir, f).map_err(show)?;

    let access = Access {
        reviewer: "ed",
        approval: None,
    };
    let mut port = MarkdownPdfPort {
        renders: 0,
        verifies: 0,
    };
    let links = format!(
        r#"{{{FORMULAS},
        "md_val":["tex","summary.md#b1","USD",-2,["a"]],
        "pdf_val":["pdf","summary.pdf#p1/b1","USD",-2,["md_val"]]}}"#
    );

    handle_with_pdf(
        &mut store,
        &access,
        Job {
            op: "living.link",
            body: links.as_bytes(),
            max_out: 1 << 20,
            deadline: Instant::now() + Duration::from_secs(30),
        },
        &mut port,
        f,
    )
    .map_err(show)?;
    let reply = handle_with_pdf(
        &mut store,
        &access,
        Job {
            op: "living.update",
            body: br#"{"cell":"a","value":120}"#,
            max_out: 1 << 20,
            deadline: Instant::now() + Duration::from_secs(30),
        },
        &mut port,
        f,
    )
    .map_err(show)?;
    let text = String::from_utf8(reply).map_err(show)?;
    assert!(text.contains(r#""outcome":"published""#), "{text}");
    assert!(port.renders >= 1 && port.verifies >= 2);
    let snap = store.pin(PROJECT, &[], f).map_err(show)?;
    assert_eq!(snap.bytes("summary.md").map_err(show)?, b"1.20\n");
    assert_eq!(
        snap.bytes("summary.pdf").map_err(show)?,
        simple_pdf("1.20").as_slice()
    );

    let pptx = build_pptx_with_private_notes();
    let clean_pdf = simple_pdf("Public Q4 Summary 135");
    verify_no_pptx_note_leaks(&pptx, &clean_pdf, f).map_err(show)?;

    let leaked_note_pdf = simple_pdf("Public Q4 Summary CONFIDENTIAL BOARD TALKING POINTS");
    assert_eq!(
        verify_no_pptx_note_leaks(&pptx, &leaked_note_pdf, f),
        Err(live::Error::Readback)
    );
    let leaked_hidden_pdf = simple_pdf("Public Q4 Summary SECRET ACQUISITION VALUATION");
    assert_eq!(
        verify_no_pptx_note_leaks(&pptx, &leaked_hidden_pdf, f),
        Err(live::Error::Readback)
    );
    Ok(())
}

fn build_pptx_with_private_notes() -> Vec<u8> {
    let entries: &[(&str, &[u8])] = &[
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/notesSlides/notesSlide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/><Override PartName="/ppt/slides/slide2.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/></Types>"#,
        ),
        (
            "ppt/slides/slide1.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Public Q4 Summary</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
        ),
        (
            "ppt/slides/slide2.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><p:sld show="0" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>SECRET ACQUISITION VALUATION</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
        ),
        (
            "ppt/notesSlides/notesSlide1.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>CONFIDENTIAL BOARD TALKING POINTS</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#,
        ),
    ];
    store_zip(entries)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn store_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        let nlen = name.len() as u16;
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&nlen.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&nlen.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn check_remove_row(body: &str, f: &mut Fuel) -> Test {
    use weavon_companion_ipc::protocol::{Identity, Installation, Sender, Session};
    use weavon_companion_ipc::schema::Operation;
    // Living operations have no core enum variant. Use the same IPC row validator
    // with the operation and array key of a registered Press operation.
    let signed = Identity {
        peer: Operation::ChartExtract.owner(),
        version: env!("CARGO_PKG_VERSION"),
        generation: 1,
        executable_sha256: live::Sha256::digest(b"test peer"),
    };
    let installed = Installation {
        actual: signed,
        signature_valid: true,
        revoked: false,
        host_version_supported: true,
    };
    let mut session = Session::new(
        env!("CARGO_PKG_VERSION"),
        signed,
        &[Operation::ChartExtract],
        installed,
    )
    .map_err(show)?;
    let ready = format!(
        r#"{{"t":"ready","protocol":"companion-ipc-v1","name":"press","version":"{}","ops":{{"chart.extract":1}}}}"#,
        signed.version
    );
    let job = r#"{"t":"job","op":"chart.extract","schema":1,"id":1,"max_out":1048576,"bytes":50000000,"steps":50000000,"depth":64,"ms":15000,"meta":{"panel":0}}"#;
    let done = r#"{"t":"done","id":1,"bytes_used":0,"steps_used":0}"#;
    let envelope = body
        .replace(r#""op":"living.remove""#, r#""op":"chart.extract""#)
        .replace(r#""result":"#, r#""panels":"#);
    for (sender, header, payload) in [
        (Sender::Host, session.hello().as_str(), ""),
        (Sender::Companion, &ready, ""),
        (Sender::Host, job, ""),
        (Sender::Companion, done, &envelope),
    ] {
        let bytes =
            encode_frame(header.as_bytes(), payload.as_bytes(), 1 << 20, f).map_err(show)?;
        let frame = decode_frame(bytes.as_slice(), 1 << 20, f).map_err(show)?;
        session
            .accept(sender, &frame)
            .map_err(|e| format!("{e:?}: {header} {payload}"))?;
    }
    session.finish(true).map_err(show)
}

#[test]
fn negotiated_jobs_bind_the_project_and_check_limits_before_publishing() -> Test {
    let f = &mut live::budget();
    let root = folder("press_living_negotiated")?;
    let files = BTreeMap::from([("ledger.xlsx".to_owned(), LEDGER.to_vec())]);
    let nonce = "0123456789abcdef0123456789abcdef";
    initialize_with_nonce(&root, &files, Some(nonce), f).map_err(show)?;
    let mut store = open(&root, f).map_err(show)?;
    let path = root
        .to_str()
        .ok_or("project path")?
        .escape_debug()
        .to_string();
    let config = format!(r#"{{"extended":true,"living":{{"root":"{path}","reviewer":"ed"}}}}"#);
    let request = |op: &str, fields: &str, body: &str, max: u64| -> Result<String, String> {
        let f = &mut live::budget();
        let hello = format!(
            r#"{{"t":"hello","core":"0.3.3","protocol":"companion-ipc-v1","ops":{{"{op}":1}}}}"#
        );
        let mut stream = encode_frame(hello.as_bytes(), &[], 0, f).map_err(show)?;
        let header = format!(
            r#"{{"t":"job","op":"{op}","schema":1,"id":1,"max_out":{max},"bytes":50000000,"steps":50000000,"depth":64,"ms":15000,"meta":{{"project_dir":"{path}"{fields}}}}}"#
        );
        stream.extend(encode_frame(header.as_bytes(), body.as_bytes(), 1 << 20, f).map_err(show)?);
        let mut out = Vec::new();
        weavon_press_service::serve(stream.as_slice(), &mut out, Some(&config)).map_err(show)?;
        let prefix = u32::from_le_bytes(out[..4].try_into().map_err(show)?) as usize;
        let (ready, done) = out.split_at(12 + prefix);
        let ready = decode_frame(ready, 0, f).map_err(show)?;
        assert!(
            ready
                .json()
                .get("ops")
                .and_then(|ops| ops.get(op))
                .is_some()
        );
        let done = decode_frame(done, max, f).map_err(show)?;
        if let Some(code) = done.json().get("code") {
            let JsonKind::String(code) = code.kind() else {
                return Err("invalid failure".into());
            };
            return Ok(code.to_owned());
        }
        let reply = JsonValue::parse_bytes(done.body(), f).map_err(show)?;
        assert_eq!(
            reply.root().get("op").map(|v| v.kind()),
            Some(JsonKind::String(op))
        );
        assert_eq!(
            reply.root().get("schema").map(|v| v.kind()),
            Some(JsonKind::Number("1"))
        );
        let hash = live::Sha256::digest(body.as_bytes()).to_string();
        assert_eq!(
            reply.root().get("input_sha256").map(|v| v.kind()),
            Some(JsonKind::String(&hash))
        );
        reply.canonical(f).map_err(show)
    };
    let reviewer = r#","reviewer":"ed""#;
    let link = format!(r#"{reviewer},"project_nonce":"{nonce}""#);
    let links = format!("{{{FORMULAS}}}");
    let max = 1 << 20;
    assert_eq!(
        request(
            "living.link",
            &link.replace(nonce, &"0".repeat(32)),
            &links,
            max
        )?,
        "invalid"
    );
    assert_eq!(store.pin(PROJECT, &[], f).map_err(show)?.generation(), 0);
    assert!(request("living.link", &link, &links, max)?.contains("ledger.xlsx#Data/A1"));
    let summary = request("living.list", "", "", max)?;
    let doc = JsonValue::parse(&summary, f).map_err(show)?;
    let summary = doc
        .root()
        .get("result")
        .and_then(|r| r.element(0))
        .ok_or("missing summary")?;
    assert_eq!(
        summary.get("history").map(|v| v.kind()),
        Some(JsonKind::Array(2))
    );
    let files = format!(r#"{{"ledger.xlsx":"{}"}}"#, live::Sha256::digest(LEDGER));
    let tree = live::Sha256::digest(files.as_bytes()).to_string();
    assert_eq!(
        summary.get("workspace_tree_sha256").map(|v| v.kind()),
        Some(JsonKind::String(&tree))
    );
    let update = format!(r#"{reviewer},"workspace_tree_sha256":"{tree}""#);
    let edit = r#"{"cell":"a","value":120}"#;
    assert_eq!(
        request(
            "living.update",
            &update.replace(&tree, &"0".repeat(64)),
            edit,
            max
        )?,
        "invalid"
    );
    assert_eq!(store.pin(PROJECT, &[], f).map_err(show)?.generation(), 1);
    assert!(request("living.update", &update, edit, max)?.contains("number_graph"));
    let linked = store.pin(PROJECT, &[], f).map_err(show)?;
    assert_eq!(request("living.remove", reviewer, "", 140)?, "limit");
    assert_eq!(store.pin(PROJECT, &[], f).map_err(show)?, linked);
    let removed = request("living.remove", reviewer, "", max)?;
    check_remove_row(&removed, f)?;
    assert!(
        removed.contains(r#""result":[{"links":{},"removed":true}]"#),
        "{removed}"
    );
    assert_eq!(
        run(&mut store, "ed", None, "living.list", "", f).map_err(show)?,
        "{}"
    );
    assert_eq!(
        run(&mut store, "ed", None, "living.remove", "", f).map_err(show)?,
        "{}"
    );
    let before = store.pin(PROJECT, &[], f).map_err(show)?;
    let undo = format!(r#"{reviewer},"target_generation":1"#);
    assert_eq!(request("living.undo", &undo, "", 200)?, "limit");
    assert_eq!(store.pin(PROJECT, &[], f).map_err(show)?, before);
    assert!(request("living.undo", &undo, "", max)?.contains(r#""restored_from_generation":1"#));
    assert_eq!(
        store.pin(PROJECT, &[], f).map_err(show)?.generation(),
        before.generation() + 1
    );
    Ok(())
}

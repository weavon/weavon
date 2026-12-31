#![forbid(unsafe_code)]
include!("../examples/shared/mod.rs");

const WORD: &str = "word/document.xml";
const SHEET: &str = "xl/worksheets/sheet1.xml";
const SLIDE: &str = "ppt/slides/slide1.xml";
const CHART: &str = "ppt/charts/chart1.xml";

fn with_file(base: &Snapshot, id: &str, bytes: Vec<u8>, f: &mut Fuel) -> Result<Snapshot> {
    let mut files = BTreeMap::new();
    for name in base.present() {
        let r = base.revision(name)?;
        let old = base.bytes(name)?.to_vec();
        files.insert(
            name.clone(),
            File::new(old, r.segmentation_version, r.fingerprint, f)?,
        );
    }
    files.insert(id.into(), File::new(bytes, "seg.1", None, f)?);
    let (project, revision) = (base.project_id(), base.revision_id());
    let absent = base.absent().to_vec();
    Snapshot::new(project, revision, base.generation(), files, absent, f)
}

fn patch(
    p: &mut Project,
    file: &str,
    part: &str,
    from: &str,
    to: &str,
    f: &mut Fuel,
) -> Result<()> {
    let mut pkg = Package::open(p.base.bytes(file)?, &mut weavon_office_io::session(f))?;
    let content = pkg
        .part(part)
        .ok_or(Error::Invalid)?
        .read(&mut weavon_office_io::session(f))?;
    let xml = content.xml_text(f)?;
    assert!(xml.contains(from), "{xml}");
    pkg.replace_parts(
        &[(part, xml.replacen(from, to, 1).as_bytes())],
        &mut weavon_office_io::session(f),
    )?;
    let bytes = pkg.write_bytes(&mut weavon_office_io::session(f))?;
    p.base = with_file(&p.base, file, bytes, f)?;
    Ok(())
}

fn part_xml(s: &Snapshot, file: &str, part: &str, f: &mut Fuel) -> Result<String> {
    let pkg = Package::open(s.bytes(file)?, &mut weavon_office_io::session(f))?;
    let content = pkg
        .part(part)
        .ok_or(Error::Invalid)?
        .read(&mut weavon_office_io::session(f))?;
    Ok(content.xml_text(f)?.into_owned())
}

#[test]
fn undo_monotonic_restore_and_verify() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let start_gen = p.base.generation();
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let pub_rec = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(pub_rec.commit.outcome, Outcome::Published);
    assert_eq!(store.visible().generation(), start_gen + 1);

    let gen0 = store.pin_generation(p.base.project_id(), start_gen, &["optional.tex"], f)?;
    let gen1 = store.pin(p.base.project_id(), &["optional.tex"], f)?;
    assert_eq!(gen0, p.base);
    assert_ne!(gen0.bytes("data.xlsx")?, gen1.bytes("data.xlsx")?);

    assert_eq!(prepare_undo(&gen0, &gen1, f), Err(Error::Invalid));
    assert_eq!(prepare_undo(&gen1, &gen1, f), Err(Error::Invalid));

    let undo_plan = prepare_undo(&gen1, &gen0, f)?;
    assert_eq!(undo_plan.base_generation, start_gen + 1);
    assert_eq!(undo_plan.target_generation, start_gen);
    assert!(undo_plan.restored_files.contains_key("data.xlsx"));
    assert!(undo_plan.restored_files.contains_key("report.docx"));

    let undo_rec = publish_undo(&undo_plan, &gen1, &gen0, &mut store, f)?;
    assert_eq!(undo_rec.commit.outcome, Outcome::Published);
    assert_eq!(undo_rec.commit.visible_generation, start_gen + 2);
    assert_eq!(undo_rec.restored_from_generation, start_gen);

    let gen2 = store.visible().clone();
    assert_eq!(gen2.generation(), start_gen + 2);
    verify_undo(&undo_rec, &gen0, &gen2, f)?;
    assert_eq!(
        verify_undo(&undo_rec, &gen0, &gen1, f),
        Err(Error::Readback)
    );

    for id in gen0.present() {
        assert_eq!(gen2.bytes(id)?, gen0.bytes(id)?, "file {id} mismatch");
    }
    let gen1_again = store.pin_generation(p.base.project_id(), start_gen + 1, &[], f)?;
    assert_eq!(gen1_again.bytes("data.xlsx")?, gen1.bytes("data.xlsx")?);
    Ok(())
}

#[test]
fn stale_distinguishes_stale_and_blank_cache_from_unsupported() -> Result<()> {
    let f = &mut budget();
    let err = Error::StaleCachedValue {
        node_id: "change".into(),
        cached: Some("99".into()),
        computed: "15".into(),
    };
    assert!(matches!(err, Error::StaleCachedValue { .. }));
    assert_eq!(Alert::StaleWorkbookCache.name(), "stale_workbook_cache");
    assert!(!Alert::StaleWorkbookCache.reviewable());

    let mut p = project(Case::Clean, 0, None, f)?;
    patch(
        &mut p,
        "data.xlsx",
        SHEET,
        "<f>A1-A2</f><v>15</v>",
        "<f>A1-A2</f><v>99</v>",
        f,
    )?;
    let plan = p.plan(f)?;
    assert!(
        plan.evaluation()
            .alerts
            .contains(&("change".into(), Alert::StaleWorkbookCache))
    );
    assert!(
        plan.evaluation()
            .alerts
            .contains(&("claim".into(), Alert::UpstreamBlocked))
    );
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(
        record.commit.outcome,
        Outcome::Refused(Refusal::StaleWorkbook)
    );
    assert_eq!(record.commit.outcome.reason(), "stale_workbook");
    assert_eq!(
        record.commit.outcome.resolution_code(),
        Some("E_STALE_WORKBOOK")
    );
    let wire_text = std::str::from_utf8(&record.wire).map_err(|_| Error::Invalid)?;
    assert!(
        wire_text.contains(r#""kind":"stale_workbook_cache""#),
        "{wire_text}"
    );
    assert!(
        wire_text.contains(r#""reason":"stale_workbook""#),
        "{wire_text}"
    );
    assert!(wire_text.contains(r#""rule":"difference""#), "{wire_text}");
    verify(&record, &plan, store.visible(), &mut p.io, f)?;

    let mut p_blank = project(Case::Clean, 0, None, f)?;
    patch(
        &mut p_blank,
        "data.xlsx",
        SHEET,
        "<f>A1-A2</f><v>15</v>",
        "<f>A1-A2</f>",
        f,
    )?;
    let inv = p_blank.io.inventory(&p_blank.base, f)?;
    assert!(inv.uncached_formulas.contains("change"));
    let plan_blank = p_blank.plan(f)?;
    assert!(
        plan_blank
            .evaluation()
            .alerts
            .contains(&("change".into(), Alert::StaleWorkbookCache))
    );
    let mut store_blank = MemoryStore::new(p_blank.base.clone());
    let rec_blank = publish(&plan_blank, &mut store_blank, &mut p_blank.io, f)?;
    assert_eq!(
        rec_blank.commit.outcome,
        Outcome::Refused(Refusal::StaleWorkbook)
    );
    assert_eq!(
        rec_blank.commit.outcome.resolution_code(),
        Some("E_STALE_WORKBOOK")
    );
    verify(
        &rec_blank,
        &plan_blank,
        store_blank.visible(),
        &mut p_blank.io,
        f,
    )?;
    Ok(())
}

#[test]
fn runs_docx_multi_run_patching_run_targeting_and_guards() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    patch(
        &mut p,
        "report.docx",
        WORD,
        "<w:r><w:t>115</w:t></w:r>",
        "<w:r><w:t>11</w:t></w:r><w:r><w:t>5</w:t></w:r>",
        f,
    )?;
    patch(
        &mut p,
        "report.docx",
        WORD,
        "<w:r><w:t>Sales rose.</w:t></w:r>",
        r#"<w:r><w:t xml:space="preserve">Sales </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>rose</w:t></w:r><w:r><w:t>.</w:t></w:r>"#,
        f,
    )?;
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let rec = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(rec.commit.outcome, Outcome::Published);
    let xml = part_xml(store.visible(), "report.docx", WORD, f)?;
    assert!(
        xml.contains("<w:t>135</w:t></w:r><w:r><w:t></w:t></w:r>"),
        "{xml}"
    );
    verify(&rec, &plan, store.visible(), &mut p.io, f)?;

    let mut p2 = project(Case::Clean, 0, None, f)?;
    let multi_para = concat!(
        r#"<w:p>"#,
        r#"<w:r><w:t xml:space="preserve">Revenue was </w:t></w:r>"#,
        r#"<w:r><w:rPr><w:b/></w:rPr><w:t>115</w:t></w:r>"#,
        r#"<w:r><w:t xml:space="preserve"> and target was </w:t></w:r>"#,
        r#"<w:r><w:t>11</w:t></w:r><w:r><w:t>5</w:t></w:r>"#,
        r#"</w:p>"#,
    );
    patch(
        &mut p2,
        "report.docx",
        WORD,
        "<w:p><w:r><w:t>115</w:t></w:r></w:p>",
        multi_para,
        f,
    )?;
    assert_eq!(p2.plan(f).err(), Some(Error::Ambiguous));

    p2.io.sites.get_mut("table").ok_or(Error::Invalid)?.locator = "report.docx#b1/r2".into();
    let plan2 = p2.plan(f)?;
    let mut store2 = MemoryStore::new(p2.base.clone());
    let rec2 = publish(&plan2, &mut store2, &mut p2.io, f)?;
    assert_eq!(rec2.commit.outcome, Outcome::Published);
    let xml2 = part_xml(store2.visible(), "report.docx", WORD, f)?;
    assert!(
        xml2.contains("<w:rPr><w:b/></w:rPr><w:t>135</w:t>"),
        "{xml2}"
    );
    assert!(
        xml2.contains("<w:r><w:t>11</w:t></w:r><w:r><w:t>5</w:t></w:r>"),
        "{xml2}"
    );
    verify(&rec2, &plan2, store2.visible(), &mut p2.io, f)?;

    let mut p_alias = project(Case::Clean, 0, None, f)?;
    p_alias.io.sites.insert(
        "table_run".into(),
        site("report.docx#b1/r1", Kind::DocxTableCell, "USD", 0),
    );
    p_alias
        .edges
        .push(edge("table_run", &["sales"], Rule::Copy));
    assert_eq!(p_alias.plan(f).err(), Some(Error::Alias));

    for (snippet, expected) in [
        ("<w:ins><w:r><w:t>115</w:t></w:r></w:ins>", Error::Ambiguous),
        (
            "<w:del><w:r><w:delText>115</w:delText></w:r></w:del>",
            Error::Ambiguous,
        ),
        (
            r#"<w:fldSimple w:instr="PAGE"><w:r><w:t>115</w:t></w:r></w:fldSimple>"#,
            Error::Ambiguous,
        ),
        (
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:t>115</w:t></w:r>"#,
            Error::Ambiguous,
        ),
        (
            r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r><w:r><w:t>115</w:t></w:r>"#,
            Error::MissingEvidence,
        ),
        (
            r#"<w:r><w:rPr><w:webHidden/></w:rPr><w:t>secret</w:t></w:r><w:r><w:t>115</w:t></w:r>"#,
            Error::MissingEvidence,
        ),
        (
            r#"<w:r><w:rPr><w:specVanish/></w:rPr><w:t>secret</w:t></w:r><w:r><w:t>115</w:t></w:r>"#,
            Error::MissingEvidence,
        ),
    ] {
        let mut bad = project(Case::Clean, 0, None, f)?;
        patch(
            &mut bad,
            "report.docx",
            WORD,
            "<w:r><w:t>115</w:t></w:r>",
            snippet,
            f,
        )?;
        assert_eq!(bad.plan(f).err(), Some(expected), "snippet: {snippet}");
    }
    Ok(())
}

#[test]
fn runs_pptx_multi_run_and_partial_chart_series() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    p.io.sites.remove("chart1");
    p.edges.retain(|e| e.target != "chart1");
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let rec = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(rec.commit.outcome, Outcome::Published);
    let chart_xml = part_xml(store.visible(), "deck.pptx", CHART, f)?;
    assert!(
        chart_xml.contains(r#"<c:pt idx="0"><c:v>135</c:v></c:pt>"#),
        "{chart_xml}"
    );
    assert!(
        chart_xml.contains(r#"<c:pt idx="1"><c:v>100</c:v></c:pt>"#),
        "{chart_xml}"
    );
    verify(&rec, &plan, store.visible(), &mut p.io, f)?;

    let mut p_dep = project(Case::Clean, 0, None, f)?;
    p_dep.io.sites.remove("chart1");
    p_dep.edges.retain(|e| e.target != "chart1");
    let mut deck_pkg = Package::open(
        p_dep.base.bytes("deck.pptx")?,
        &mut weavon_office_io::session(f),
    )?;
    let emb_bytes = deck_pkg
        .part("ppt/embeddings/values.xlsx")
        .ok_or(Error::Invalid)?
        .read(&mut weavon_office_io::session(f))?
        .to_vec();
    let mut emb_pkg = Package::open(&emb_bytes, &mut weavon_office_io::session(f))?;
    let emb_sheet = emb_pkg
        .part(SHEET)
        .ok_or(Error::Invalid)?
        .read(&mut weavon_office_io::session(f))?;
    let emb_sheet = emb_sheet.xml_text(f)?.replace(
        "<c r=\"A2\"><v>100</v></c>",
        "<c r=\"A2\"><f>A1*2</f><v>230</v></c>",
    );
    emb_pkg.replace_parts(
        &[(SHEET, emb_sheet.as_bytes())],
        &mut weavon_office_io::session(f),
    )?;
    let new_emb = emb_pkg.write_bytes(&mut weavon_office_io::session(f))?;
    deck_pkg.replace_parts(
        &[("ppt/embeddings/values.xlsx", &new_emb)],
        &mut weavon_office_io::session(f),
    )?;
    let deck = deck_pkg.write_bytes(&mut weavon_office_io::session(f))?;
    p_dep.base = with_file(&p_dep.base, "deck.pptx", deck, f)?;
    assert_eq!(p_dep.plan(f).err(), Some(Error::MissingEvidence));

    let mut p_slide = project(Case::Clean, 0, None, f)?;
    patch(
        &mut p_slide,
        "deck.pptx",
        SLIDE,
        "</p:spTree>",
        concat!(
            "<p:sp><p:txBody><a:p>",
            "<a:r><a:t>Sales </a:t></a:r>",
            "<a:r><a:t>rose.</a:t></a:r>",
            "</a:p></p:txBody></p:sp></p:spTree>",
        ),
        f,
    )?;
    p_slide.io.sites.insert(
        "slide_claim".into(),
        site("deck.pptx#p1/b2", Kind::DocxProseClaim, "", 0),
    );
    p_slide
        .edges
        .push(edge("slide_claim", &["change"], Rule::Describes));
    let plan_s = p_slide.plan(f)?;
    let mut store_s = MemoryStore::new(p_slide.base.clone());
    let rec_s = publish(&plan_s, &mut store_s, &mut p_slide.io, f)?;
    assert_eq!(rec_s.commit.outcome, Outcome::Published);
    verify(&rec_s, &plan_s, store_s.visible(), &mut p_slide.io, f)?;
    Ok(())
}

#[test]
fn pdf_and_receipt_markdown_derivation_checker_version_and_notes() -> Result<()> {
    let f = &mut budget();
    assert_eq!(CHECKER_VERSION, "1.0.0");

    let mut p = project(Case::Clean, 0, None, f)?;
    let mut files = BTreeMap::new();
    for name in p.base.present() {
        if name == "paper.tex" {
            continue;
        }
        let r = p.base.revision(name)?;
        files.insert(
            name.clone(),
            File::new(
                p.base.bytes(name)?.to_vec(),
                r.segmentation_version,
                r.fingerprint,
                f,
            )?,
        );
    }
    files.insert(
        "paper.md".into(),
        File::new(b"115\n".to_vec(), "seg.1", None, f)?,
    );
    p.base = Snapshot::new(
        p.base.project_id(),
        p.base.revision_id(),
        p.base.generation(),
        files,
        p.base.absent().to_vec(),
        f,
    )?;
    struct MdPdfHost(ExampleHost);
    impl Host for MdPdfHost {
        fn authenticate(&mut self, d: &Decision, f: &mut Fuel) -> Result<()> {
            self.0.authenticate(d, f)
        }
        fn interpret(&mut self, id: &str, text: &str, f: &mut Fuel) -> Result<Value> {
            self.0.interpret(id, text, f)
        }
        fn verify_pdf(
            &mut self,
            source: &str,
            output: &str,
            candidate: &Snapshot,
            _f: &mut Fuel,
        ) -> Result<()> {
            let md = std::str::from_utf8(candidate.bytes(source)?)
                .map_err(|_| Error::Invalid)?
                .trim();
            let parsed =
                weavon_unplot::parse_pdf(candidate.bytes(output)?).map_err(|_| Error::Readback)?;
            (parsed.text.first().map(|t| t.text.as_str()) == Some(md))
                .then_some(())
                .ok_or(Error::Readback)
        }
        fn render_pdf(&mut self, p: Projection<'_>, _f: &mut Fuel) -> Result<Vec<u8>> {
            let md = std::str::from_utf8(p.sources.get("paper.md").ok_or(Error::MissingEvidence)?)
                .map_err(|_| Error::Invalid)?
                .trim();
            Ok(pdf(md))
        }
    }

    p.io.sites.get_mut("macro").ok_or(Error::Invalid)?.locator = "paper.md#b1".into();
    let mut md_io = Native {
        host: MdPdfHost(p.io.host),
        sites: p.io.sites,
        derivations: p.io.derivations,
    };
    let plan = prepare(
        Request {
            snapshot: &p.base,
            edges: &p.edges,
            changes: &p.changes,
        },
        &mut md_io,
        f,
    )?;
    md_io
        .host
        .0
        .decisions
        .extend(plan.confirmations().iter().cloned());
    let mut store = MemoryStore::new(p.base.clone());
    let rec = publish(&plan, &mut store, &mut md_io, f)?;
    assert_eq!(rec.commit.outcome, Outcome::Published);
    assert_eq!(store.visible().bytes("paper.md")?, b"135\n");
    let wire_text = std::str::from_utf8(&rec.wire).map_err(|_| Error::Invalid)?;
    assert!(wire_text.contains(r#""checker_version":"1.0.0""#));
    assert!(
        wire_text.contains(r#"{"derived_id":"paper.pdf","source_id":"paper.md"}"#),
        "{wire_text}"
    );

    let mut p_ambig = project(Case::Clean, 0, None, f)?;
    p_ambig.base = with_file(&p_ambig.base, "paper.md", b"115\n".to_vec(), f)?;
    let inv = p_ambig.io.inventory(&p_ambig.base, f)?;
    assert!(inv.derivations.is_empty());

    let mut deck_pkg = Package::open(
        p.base.bytes("deck.pptx")?,
        &mut weavon_office_io::session(f),
    )?;
    let notes_xml = br#"<?xml version="1.0" encoding="UTF-8"?><p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>CONFIDENTIAL BOARD NOTE</a:t></a:r></a:p><a:p><a:r><a:t>short</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#;
    let hidden_slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?><p:sld show="0" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>HIDDEN VALUATION TABLE</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;
    deck_pkg.put_part(
        "ppt/notesSlides/notesSlide1.xml",
        "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml",
        notes_xml,
        &mut weavon_office_io::session(f),
    )?;
    deck_pkg.put_part(
        "ppt/slides/slide2.xml",
        "application/vnd.openxmlformats-officedocument.presentationml.slide+xml",
        hidden_slide_xml,
        &mut weavon_office_io::session(f),
    )?;
    let deck = deck_pkg.write_bytes(&mut weavon_office_io::session(f))?;
    let priv_texts = pptx_private_texts(&deck, f)?;
    assert!(
        priv_texts.contains(&"CONFIDENTIAL BOARD NOTE".to_owned()),
        "{priv_texts:?}"
    );
    assert!(
        priv_texts.contains(&"HIDDEN VALUATION TABLE".to_owned()),
        "{priv_texts:?}"
    );
    assert!(!priv_texts.contains(&"short".to_owned()));
    Ok(())
}

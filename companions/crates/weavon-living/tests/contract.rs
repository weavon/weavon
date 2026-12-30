include!("../examples/shared/mod.rs");

const SHEET: &str = "xl/worksheets/sheet1.xml";
const CHART: &str = "ppt/charts/chart1.xml";
const WORD: &str = "word/document.xml";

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
    files.insert(id.into(), File::new(bytes, "segment.1", None, f)?);
    let (project, revision) = (base.project_id(), base.revision_id());
    Snapshot::new(
        project,
        revision,
        base.generation(),
        files,
        base.absent().to_vec(),
        f,
    )
}
fn part(s: &Snapshot, file: &str, name: &str, f: &mut Fuel) -> Result<String> {
    let pkg = Package::open(s.bytes(file)?, &mut weavon_office_io::session(f))?;
    Ok({
        let data = pkg
            .part(name)
            .ok_or(Error::Invalid)?
            .read(&mut weavon_office_io::session(f))?;
        data.xml_text(f)?.into_owned()
    }
    .to_string())
}
fn patch(
    p: &mut Project,
    file: &str,
    name: &str,
    from: &str,
    to: &str,
    f: &mut Fuel,
) -> Result<()> {
    let xml = part(&p.base, file, name, f)?;
    assert!(xml.contains(from), "{xml}");
    let mut pkg = Package::open(p.base.bytes(file)?, &mut weavon_office_io::session(f))?;
    pkg.replace_parts(
        &[(name, xml.replacen(from, to, 1).as_bytes())],
        &mut weavon_office_io::session(f),
    )?;
    let result = pkg.write_bytes(&mut weavon_office_io::session(f))?;
    p.base = with_file(&p.base, file, result, f)?;
    Ok(())
}
fn attempt(p: &mut Project, f: &mut Fuel) -> (Result<Outcome>, Snapshot) {
    let mut store = MemoryStore::new(p.base.clone());
    let done = p
        .plan(f)
        .and_then(|plan| Ok(publish(&plan, &mut store, &mut p.io, f)?.commit.outcome));
    (done, store.visible().clone())
}
fn cell(at: &str, kind: Kind, x: i128) -> Node {
    Node {
        site: site(format!("b.xlsx#{at}"), kind, "USD", 0),
        value: Value::Number(x),
    }
}
fn replay(nodes: Nodes, edges: &[Edge]) -> Result<Evaluation> {
    evaluate(&nodes, edges, &BTreeMap::new(), &mut budget())
}

#[test]
fn m1_a_stale_tree_uses_the_new_analysis() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let plan = p.plan(f)?;
    let rival = p.base_with_optional(f)?;
    let got = publish(&plan, &mut MemoryStore::new(rival.clone()), &mut p.io, f)?.commit;
    assert_eq!(got.outcome, Outcome::Refused(Refusal::StaleRead));
    p.base = rival;
    assert_eq!(got.rechecked_tree, p.plan(f)?.reads().digest());
    Ok(())
}
#[test]
fn m2_a_formula_outside_the_inventory_is_not_left_stale() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let row = r#"<row r="9"><c r="A9"><f>A1*2</f><v>230</v></c></row></sheetData>"#;
    patch(&mut p, "data.xlsx", SHEET, "</sheetData>", row, f)?;
    let (done, visible) = attempt(&mut p, f);
    let xml = part(&visible, "data.xlsx", SHEET, f)?;
    let stale = xml.contains("<v>135</v>") && xml.contains("<f>A1*2</f><v>230</v>");
    assert!(!stale, "{done:?} left A9 = A1*2 = 230 beside A1 = 135");
    Ok(())
}
#[test]
fn m2_a_second_series_is_not_left_stale() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let ser = r#"<c:ser><c:idx val="1"/><c:order val="1"/><c:val><c:numRef><c:f>Data!$A$1:$A$1</c:f><c:numCache><c:ptCount val="1"/><c:pt idx="0"><c:v>115</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="1"/>"#;
    patch(&mut p, "deck.pptx", CHART, r#"<c:axId val="1"/>"#, ser, f)?;
    let (done, visible) = attempt(&mut p, f);
    let xml = part(&visible, "deck.pptx", CHART, f)?;
    let stale = xml.contains("<c:v>135</c:v>") && xml.contains("<c:v>115</c:v>");
    assert!(!stale, "{done:?} left two values for Data!A1 in one chart");
    Ok(())
}
#[test]
fn m3_array_output_is_not_a_source_cell() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::LostSignificance, 0, None, f)?;
    let anchor = r#"<row r="6"><c r="A6"><f t="array" ref="A6:A12">A1*{0;1;2;3;4;5;6}/115</f><v>0</v></c></row><row r="7">"#;
    patch(&mut p, "data.xlsx", SHEET, r#"<row r="7">"#, anchor, f)?;
    let stat = Value::Test(SignTest {
        direction: Direction::Up,
        num: 1,
        den: 32,
        ci_low: 1,
        ci_high: 60,
        significant: true,
    });
    p.io.host
        .statements
        .insert("up p=1/32 CI=[1,60]".into(), stat);
    p.changes = BTreeMap::from([("delta6".into(), Value::Number(60))]);
    let (done, _) = attempt(&mut p, f);
    assert!(
        done.is_err(),
        "{done:?} with six observations from one array formula on A1"
    );
    Ok(())
}

struct Render {
    native: Native<ExampleHost>,
    checked: Vec<String>,
}
impl Formats for Render {
    fn inventory(&mut self, s: &Snapshot, f: &mut Fuel) -> Result<Inventory> {
        self.native.inventory(s, f)
    }
    fn rewrite(&mut self, p: Projection<'_>, f: &mut Fuel) -> Result<Vec<u8>> {
        if p.file == "brief.pdf" {
            return Ok(two_lines("135", "Dividend 999999"));
        }
        self.native.rewrite(p, f)
    }
    fn verify_derived(&mut self, s: &str, o: &str, c: &Snapshot, f: &mut Fuel) -> Result<()> {
        self.checked.push(o.into());
        self.native.verify_derived(s, o, c, f)
    }
    fn authenticate(&mut self, d: &Decision, f: &mut Fuel) -> Result<()> {
        self.native.authenticate(d, f)
    }
}
fn two_lines(a: &str, b: &str) -> Vec<u8> {
    pdf(&format!("{a}) Tj ET BT /F1 12 Tf 30 650 Td ({b}"))
}
#[test]
fn m4_a_changed_pdf_without_tex_is_read_back() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    p.base = with_file(&p.base, "brief.pdf", two_lines("115", "Dividend 4"), f)?;
    let brief = site("brief.pdf#p1/b1", Kind::PdfExtractedValue, "USD", 0);
    p.io.sites.insert("brief".into(), brief);
    p.edges.push(edge("brief", &["sales"], Rule::Copy));
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let mut io = Render {
        native: p.io,
        checked: vec![],
    };
    let done = publish(&plan, &mut store, &mut io, f).map(|r| r.commit.outcome);
    let page = weavon_unplot::parse_pdf(store.visible().bytes("brief.pdf")?);
    let text: Vec<_> = page
        .map_err(|_| Error::Invalid)?
        .text
        .into_iter()
        .map(|t| t.text)
        .collect();
    assert!(
        done.is_err() || io.checked.iter().any(|id| id == "brief.pdf"),
        "{done:?} checked {:?} and shows {text:?}",
        io.checked
    );
    Ok(())
}
#[test]
fn m5_the_document_shows_the_interval_in_its_unit() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::LostSignificance, 0, None, f)?;
    for i in 1..=6 {
        let row = 6 + i;
        let (old, new) = (
            format!(r#"r="A{row}"><v>{i}<"#),
            format!(r#"r="A{row}"><v>0.0{i}<"#),
        );
        patch(&mut p, "data.xlsx", SHEET, &old, &new, f)?;
        p.io.sites
            .get_mut(&format!("delta{i}"))
            .ok_or(Error::Invalid)?
            .scale = -2;
    }
    p.io.sites.get_mut("test").ok_or(Error::Invalid)?.scale = -2;
    let stat = Value::Test(SignTest {
        direction: Direction::Up,
        num: 1,
        den: 32,
        ci_low: 1,
        ci_high: 60,
        significant: true,
    });
    for text in ["up p=1/32 CI=[1,60]", "up p=1/32 CI=[0.01,0.60]"] {
        p.io.host.statements.insert(text.into(), stat.clone());
    }
    p.changes = BTreeMap::from([("delta6".into(), Value::Number(60))]);
    let (done, visible) = attempt(&mut p, f);
    let xml = part(&visible, "report.docx", WORD, f)?;
    assert!(
        !xml.contains("CI=[1,60]"),
        "{done:?} prints CI=[1,60] for a sample from 0.01 to 0.60"
    );
    let old = "up p=1/32 CI=[1,6]";
    let scaled = "up p=1/32 CI=[0.01,0.06]";
    patch(&mut p, "report.docx", WORD, old, scaled, f)?;
    p.io.host
        .statements
        .insert(scaled.into(), p.io.host.statements[old].clone());
    let (done, visible) = attempt(&mut p, f);
    assert_eq!(done?, Outcome::Published);
    assert!(part(&visible, "report.docx", WORD, f)?.contains("CI=[0.01,0.60]"));
    p.io.sites.get_mut("test").ok_or(Error::Invalid)?.scale = 0;
    assert!(p.plan(f).is_err());
    Ok(())
}
#[test]
fn m6_a_visible_minus_is_part_of_the_number() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    patch(
        &mut p,
        "report.docx",
        WORD,
        "<w:t>115",
        "<w:noBreakHyphen/><w:t>115",
        f,
    )?;
    let read =
        p.io.inventory(&p.base, f)
            .map(|i| i.nodes["table"].value.clone());
    assert_ne!(
        read,
        Ok(Value::Number(115)),
        "Word shows a minus sign before 115"
    );
    Ok(())
}
#[test]
fn m7_the_number_graph_quotes_the_document() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    patch(&mut p, "report.docx", WORD, "<w:t>115<", "<w:t>115.0<", f)?;
    let plan = p.plan(f)?;
    let graph = std::str::from_utf8(plan.number_graph()).map_err(|_| Error::Invalid)?;
    let at = graph.find(r#"{"id":"table""#).ok_or(Error::Invalid)?;
    let raw = graph[at..]
        .split(r#""raw_text":"#)
        .nth(1)
        .and_then(|s| s.split(',').next());
    assert_eq!(raw, Some(r#""115.0""#));
    assert!(plan.resolutions(f)?.iter().any(|r| matches!(r.op(),
        weavon_resolve::resolution::EditOp::SetNumber { old_raw_text, new_raw_text, .. }
        if old_raw_text.as_str() == "115.0" && new_raw_text.as_str() == "135.0")));
    Ok(())
}
#[test]
fn m8_an_unquoted_sheet_reference_is_a_reference() {
    let nodes = |raw: &str| {
        Nodes::from([
            ("a".into(), cell("Data/A1", Kind::XlsxCell, 5)),
            ("b".into(), cell("Sum/A2", Kind::XlsxCell, 3)),
            ("c".into(), cell("Sum/A3", Kind::Formula(raw.into()), 2)),
        ])
    };
    let edges = [edge("c", &["a", "b"], Rule::Difference)];
    assert!(replay(nodes("'Data'!A1-A2"), &edges).is_ok());
    assert_eq!(replay(nodes("Data!A1-A2"), &edges).err(), None);
}
#[test]
fn m8_a_sheet_name_uses_the_locator_escapes() -> Result<()> {
    let f = &mut budget();
    for (name, escaped) in [("Growth %", "Growth %25"), ("Q#1", "Q%231")] {
        let bytes = book(name, r#"<row r="1"><c r="A1"><v>5</v></c></row>"#, f)?;
        let files = BTreeMap::from([("b.xlsx".into(), File::new(bytes, "s", None, f)?)]);
        let base = Snapshot::new("p", "r", 0, files, vec![], f)?;
        let mut io = project(Case::Clean, 0, None, f)?.io;
        let at = site(format!("b.xlsx#{escaped}/A1"), Kind::XlsxCell, "USD", 0);
        io.sites = BTreeMap::from([("a".into(), at)]);
        assert_eq!(io.inventory(&base, f).err(), None, "{name}");
    }
    Ok(())
}
#[test]
fn m9_a_repeated_reference_gets_a_refusal_record() {
    let nodes = Nodes::from([
        ("a".into(), cell("S/A1", Kind::XlsxCell, 5)),
        (
            "c".into(),
            cell("S/A2", Kind::Formula("IF(A1>0,A1,0)".into()), 5),
        ),
    ]);
    let alerts = replay(nodes, &[edge("c", &["a"], Rule::Unsupported)]).map(|e| e.alerts);
    assert_eq!(
        alerts,
        Ok(Alerts::from([("c".into(), Alert::UnsupportedFormula)]))
    );
}
#[test]
fn m9_a_small_base_sample_gets_a_refusal_record() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::LostSignificance, 0, None, f)?;
    p.io.sites.remove("delta6");
    for e in p.edges.iter_mut().filter(|e| e.target == "test") {
        e.inputs.pop();
    }
    patch(
        &mut p,
        "report.docx",
        WORD,
        "up p=1/32 CI=[1,6]",
        "Too few pairs",
        f,
    )?;
    p.io.host
        .statements
        .insert("Too few pairs".into(), Value::Unavailable);
    let alerts = p.plan(f).map(|plan| plan.evaluation().alerts.clone())?;
    assert!(alerts.contains(&("test".into(), Alert::InsufficientSample)));
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(
        record.commit.outcome,
        Outcome::Refused(Refusal::ReviewRequired)
    );
    verify(&record, &plan, store.visible(), &mut p.io, f)?;
    Ok(())
}
#[test]
fn m10_sharp_s_sheets_are_aliases() {
    let nodes = Nodes::from([
        ("a".into(), cell("Stra\u{1e9e}e/A1", Kind::XlsxCell, 5)),
        ("b".into(), cell("stra\u{df}e/A1", Kind::XlsxCell, 5)),
    ]);
    assert_eq!(replay(nodes, &[]).err(), Some(Error::Alias));
}
#[test]
fn m11_rfc_example_2_replays() {
    let mut nodes = Nodes::new();
    let mut changes = BTreeMap::new();
    for (i, after) in [2, -1, -3, -4, -5, -6].into_iter().enumerate() {
        let id = format!("d{}", i + 1);
        nodes.insert(
            id.clone(),
            cell(&format!("Pairs/D{}", i + 1), Kind::XlsxCell, i as i128 + 1),
        );
        changes.insert(id, Value::Number(after));
    }
    let test = SignTest {
        direction: Direction::Up,
        num: 1,
        den: 32,
        ci_low: 1,
        ci_high: 6,
        significant: true,
    };
    let at = |loc: &str, kind, value| Node {
        site: site(loc, kind, "", 0),
        value,
    };
    nodes.insert(
        "trend".into(),
        at(
            "study.tex#b7",
            Kind::StatisticalAssertion,
            Value::Test(test),
        ),
    );
    nodes.insert(
        "claim".into(),
        at(
            "study.tex#b8",
            Kind::DocxProseClaim,
            claim(Direction::Up, true),
        ),
    );
    let edges = [
        edge(
            "trend",
            &["d1", "d2", "d3", "d4", "d5", "d6"],
            Rule::SignTest,
        ),
        edge("claim", &["trend"], Rule::Describes),
    ];
    let alerts = evaluate(&nodes, &edges, &changes, &mut budget()).map(|e| e.alerts);
    let expected = Alerts::from([
        ("claim".into(), Alert::DirectionFlip),
        ("claim".into(), Alert::ProseMismatch),
        ("claim".into(), Alert::SignificanceMismatch),
        ("trend".into(), Alert::DirectionFlip),
        ("trend".into(), Alert::SignificanceFlip),
    ]);
    assert_eq!(alerts, Ok(expected));
}

#[test]
fn pin_selects_the_negative_reads_and_rejects_aliases() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let id = p.base.project_id();
    assert!(store.pin(id, &[], f)?.absent().is_empty());
    assert_eq!(
        store.pin(id, &["optional.tex", "extra.tex"], f)?.absent(),
        ["extra.tex", "optional.tex"]
    );
    assert!(store.pin(id, &["data.xlsx"], f).is_err());
    assert_eq!(store.pin(id, &["A.tex", "a.tex"], f), Err(Error::Alias));
    p.base = store.pin(id, &[], f)?;
    let plan = p.plan(f)?;
    assert_eq!(
        publish(&plan, &mut store, &mut p.io, f)?.commit.outcome,
        Outcome::Published
    );
    Ok(())
}

#[test]
fn cents_replay_exactly_in_ten_thousand_pairs() -> Result<()> {
    let mut seed = 0x12345678_u64;
    let mut cents = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        i128::from((seed >> 32) % 2_000_001) - 1_000_000
    };
    let edges = [edge("c", &["a", "b"], Rule::Sum)];
    for _ in 0..10_000 {
        let (x, y) = (cents(), cents());
        let mut nodes = Nodes::from([
            ("a".into(), cell("S/A1", Kind::XlsxCell, x)),
            ("b".into(), cell("S/A2", Kind::XlsxCell, y)),
            (
                "c".into(),
                cell("S/A3", Kind::Formula("A1+A2".into()), x + y),
            ),
        ]);
        for node in nodes.values_mut() {
            node.site.scale = -2;
        }
        let result = replay(nodes, &edges)?;
        assert!(result.alerts.is_empty(), "{x} + {y}");
        assert_eq!(result.after["c"].value, Value::Number(x + y));
    }
    Ok(())
}
#[test]
fn distinct_dotless_i_and_equal_sharp_s() -> Result<()> {
    let mut nodes = Nodes::from([
        ("a".into(), cell("I/A1", Kind::XlsxCell, 1)),
        ("b".into(), cell("ı/A1", Kind::XlsxCell, 2)),
    ]);
    assert!(replay(nodes.clone(), &[]).is_ok());
    for (a, b) in [("ẞ", "ss"), ("ς", "Σ"), ("ﬀ", "FF")] {
        nodes.get_mut("a").ok_or(Error::Invalid)?.site.locator = format!("b.xlsx#{a}/A1");
        nodes.get_mut("b").ok_or(Error::Invalid)?.site.locator = format!("b.xlsx#{b}/A1");
        assert_eq!(replay(nodes.clone(), &[]).err(), Some(Error::Alias));
    }
    Ok(())
}
#[test]
fn stale_cache_is_a_verified_refusal() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    patch(
        &mut p,
        "data.xlsx",
        SHEET,
        "<f>A1-A2</f><v>15",
        "<f>A1+A2</f><v>214",
        f,
    )?;
    p.edges
        .iter_mut()
        .find(|e| e.target == "change")
        .ok_or(Error::Invalid)?
        .rule = Rule::Sum;
    p.io.sites.get_mut("change").ok_or(Error::Invalid)?.kind = Kind::Formula("A1+A2".into());
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(
        record.commit.outcome,
        Outcome::Refused(Refusal::UnevaluatedFormula)
    );
    assert_eq!(store.visible(), &p.base);
    verify(&record, &plan, &p.base, &mut p.io, f)
}
#[test]
fn equivalent_blocks_are_one_site() -> Result<()> {
    for ext in ["pdf", "tex"] {
        let f = &mut budget();
        let mut p = project(Case::Clean, 0, None, f)?;
        let mut duplicate = p.io.sites[if ext == "pdf" { "printed" } else { "macro" }].clone();
        duplicate.locator = format!("paper.{ext}#{}", if ext == "pdf" { "b1" } else { "p1/b1" });
        p.io.sites.insert("alias".into(), duplicate);
        p.edges.push(edge("alias", &["sales"], Rule::Copy));
        assert_eq!(p.plan(f).err(), Some(Error::Alias));
    }
    Ok(())
}

#[test]
fn slide_and_chart_cannot_be_matched_by_filename() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    patch(
        &mut p,
        "deck.pptx",
        "ppt/slides/slide1.xml",
        r#"<c:chart r:id="rId1"/>"#,
        "",
        f,
    )?;
    assert!(p.plan(f).is_err());
    Ok(())
}
#[test]
fn hidden_runs_and_data_tables_cannot_supply_observations() -> Result<()> {
    for element in [
        "<w:sym/>",
        "<w:rPr><w:vanish/></w:rPr>",
        "<w:tab/>",
        "<w:br/>",
    ] {
        let f = &mut budget();
        let mut p = project(Case::Clean, 0, None, f)?;
        patch(
            &mut p,
            "report.docx",
            WORD,
            "<w:t>115",
            &format!("{element}<w:t>115"),
            f,
        )?;
        assert!(p.plan(f).is_err());
    }
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    patch(
        &mut p,
        "data.xlsx",
        SHEET,
        "</sheetData>",
        r#"<row r="4"><c r="B4"><f t="dataTable" ref="A1:B4"/></c></row></sheetData>"#,
        f,
    )?;
    assert!(p.plan(f).is_err());
    Ok(())
}
#[test]
fn cells_have_linear_inventory_cost() -> Result<()> {
    let mut previous = None;
    for size in [400, 800, 1600] {
        let f = &mut budget();
        let mut io = project(Case::Clean, 0, None, f)?.io;
        io.sites.clear();
        let mut rows = String::new();
        for i in 1..=size {
            rows.push_str(&format!(r#"<row r="{i}"><c r="A{i}"><v>{i}</v></c></row>"#));
            io.sites.insert(
                format!("n{i}"),
                site(format!("b.xlsx#Data/A{i}"), Kind::XlsxCell, "USD", 0),
            );
        }
        let bytes = book("Data", &rows, f)?;
        let snapshot = Snapshot::new(
            "p",
            "r",
            0,
            BTreeMap::from([("b.xlsx".into(), File::new(bytes, "v", None, f)?)]),
            vec![],
            f,
        )?;
        let mut fuel = budget();
        let result = io.inventory(&snapshot, &mut fuel)?;
        assert_eq!(result.nodes.len(), size);
        assert_eq!(
            result.nodes[&format!("n{size}")].value,
            Value::Number(size as i128)
        );
        let bytes = budget().bytes_left() - fuel.bytes_left();
        let steps = budget().steps_left() - fuel.steps_left();
        println!("cells={size} bytes={bytes} steps={steps}");
        if let Some((last_bytes, last_steps)) = previous {
            assert!(bytes * 10 < last_bytes * 23 && steps * 10 < last_steps * 23);
        }
        previous = Some((bytes, steps));
    }
    Ok(())
}

#[test]
fn printed_numbers_keep_their_marks_and_scale() -> Result<()> {
    for (raw, scale, expected) in [
        ("1,235", 0, 1235),
        ("$115", 0, 115),
        ("(115)", 0, -115),
        ("12.5%", -1, 125),
        ("1235", 3, 1235),
    ] {
        assert_eq!(coefficient(raw, scale)?, expected);
    }
    assert!(coefficient("1,23", 0).is_err());
    for (raw, expected) in [("$115", "$135"), ("115.0", "135.0")] {
        let f = &mut budget();
        let mut p = project(Case::Clean, 0, None, f)?;
        patch(
            &mut p,
            "report.docx",
            WORD,
            "<w:t>115<",
            &format!("<w:t>{raw}<"),
            f,
        )?;
        patch(&mut p, "data.xlsx", SHEET, "<v>115<", "<v>1.15E+2<", f)?;
        let plan = p.plan(f)?;
        let graph = std::str::from_utf8(plan.number_graph()).map_err(|_| Error::Invalid)?;
        assert!(graph.contains(r#""raw_text":"1.15E+2""#));
        let mut store = MemoryStore::new(p.base.clone());
        let record = publish(&plan, &mut store, &mut p.io, f)?;
        assert_eq!(record.commit.outcome, Outcome::Published);
        assert!(
            part(store.visible(), "report.docx", WORD, f)?.contains(&format!("<w:t>{expected}<"))
        );
        verify(&record, &plan, store.visible(), &mut p.io, f)?;
    }
    Ok(())
}

#[test]
fn reverse_edits_require_a_unique_root_and_replay_it() -> Result<()> {
    for id in ["table", "macro", "chart0", "printed"] {
        let f = &mut budget();
        let mut p = project(Case::Clean, 0, None, f)?;
        p.changes = BTreeMap::from([(id.into(), Value::Number(187))]);
        let plan = p.plan(f)?;
        assert_eq!(plan.evaluation().after["sales"].value, Value::Number(187));
        let mut store = MemoryStore::new(p.base.clone());
        let record = publish(&plan, &mut store, &mut p.io, f)?;
        assert_eq!(record.commit.outcome, Outcome::Published);
        verify(&record, &plan, store.visible(), &mut p.io, f)?;
    }
    let f = &mut budget();
    let mut p = project(Case::Round, 0, None, f)?;
    p.changes = BTreeMap::from([("table".into(), Value::Number(15))]);
    assert_eq!(p.plan(f).err(), Some(Error::Ambiguous));
    let mut p = project(Case::Clean, 0, None, f)?;
    p.changes = BTreeMap::from([("change".into(), Value::Number(40))]);
    assert_eq!(p.plan(f).err(), Some(Error::Ambiguous));
    p.changes.insert("prior".into(), Value::Number(100));
    assert_eq!(
        p.plan(f)?.evaluation().after["sales"].value,
        Value::Number(140)
    );
    p.changes.insert("sales".into(), Value::Number(145));
    assert!(p.plan(f).is_err());
    Ok(())
}

#[test]
fn numeric_claim_must_be_corrected_and_preserve_spaces() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let old = "Sales rose to 115.";
    let new = " Sales rose to 135. ";
    patch(&mut p, "report.docx", WORD, "Sales rose.", old, f)?;
    p.edges
        .iter_mut()
        .find(|e| e.target == "claim")
        .ok_or(Error::Invalid)?
        .inputs = vec!["sales".into()];
    for sentence in [old, new] {
        p.io.host.statements.insert(
            sentence.into(),
            Value::Claim {
                text: sentence.into(),
                direction: Direction::Up,
                claims_significance: false,
            },
        );
    }
    assert!(p.plan(f).is_err());
    p.changes
        .insert("claim".into(), p.io.host.statements[new].clone());
    let mut plan = p.plan(f)?;
    p.approve(&mut plan, f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(record.commit.outcome, Outcome::Published);
    assert!(
        part(store.visible(), "report.docx", WORD, f)?
            .contains(r#"<w:t xml:space="preserve"> Sales rose to 135. </w:t>"#)
    );
    verify(&record, &plan, store.visible(), &mut p.io, f)
}

#[test]
fn citation_must_reopen_the_edition_and_its_span() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let raw = b"Edition 8\nActual source\n";
    p.base = with_file(&p.base, "edition.tex", raw.to_vec(), f)?;
    p.io.sites.get_mut("claim").ok_or(Error::Invalid)?.kind = Kind::Citation;
    p.edges
        .iter_mut()
        .find(|e| e.target == "claim")
        .ok_or(Error::Invalid)?
        .rule = Rule::Cites;
    let edition = Sha256::digest(raw);
    let support = Sha256::digest(b"Actual source");
    let bad = Sha256::digest(b"absent");
    for (source, span) in [(bad, support), (edition, bad), (edition, support)] {
        p.io.host.statements.insert(
            "Sales rose.".into(),
            Value::Citation {
                text: "Sales rose.".into(),
                edition: source,
                support: span,
            },
        );
        if source == bad || span == bad {
            assert!(p.plan(f).is_err());
        }
    }
    p.plan(f)?;
    p.io.host.statements.insert(
        "Sales rose.".into(),
        Value::Citation {
            text: "Sales rose.".into(),
            edition,
            support: Sha256::digest(b"Actual"),
        },
    );
    for wrong in [10..15, 10..17, 10..100, 12..12] {
        p.io.host.span = Some(wrong);
        assert_eq!(p.plan(f).err(), Some(Error::MissingEvidence));
    }
    p.io.host.span = Some(10..16);
    let mut plan = p.plan(f)?;
    p.approve(&mut plan, f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(record.commit.outcome, Outcome::Published);
    verify(&record, &plan, store.visible(), &mut p.io, f)
}

#[test]
fn linked_series_in_an_unlisted_deck_still_blocks_publication() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    p.io.sites.retain(|_, s| s.file() != "deck.pptx");
    p.edges.retain(|e| !e.target.starts_with("chart"));
    assert_eq!(p.plan(f).err(), Some(Error::MissingEvidence));
    Ok(())
}

#[test]
fn pptx_and_pdf_claims_are_read_as_text() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    patch(
        &mut p,
        "deck.pptx",
        "ppt/slides/slide1.xml",
        "</p:spTree>",
        "<p:sp><p:txBody><a:p><a:r><a:t>Sales rose.</a:t></a:r></a:p></p:txBody></p:sp></p:spTree>",
        f,
    )?;
    p.base = with_file(&p.base, "note.pdf", pdf("Sales rose."), f)?;
    for (id, loc) in [("slide", "deck.pptx#p1/b2"), ("note", "note.pdf#p1/b1")] {
        p.io.sites
            .insert(id.into(), site(loc, Kind::DocxProseClaim, "", 0));
        p.edges.push(edge(id, &["change"], Rule::Describes));
    }
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(record.commit.outcome, Outcome::Published);
    verify(&record, &plan, store.visible(), &mut p.io, f)
}

#[test]
fn accounting_percent_and_thousands_round_trip() -> Result<()> {
    for (raw, cell, unit, scale, new, expected) in [
        ("(115)", "-115", "USD", 0, -135, "(135)"),
        ("12.5%", "12.5", "percent", -1, 135, "13.5%"),
        ("12.5%", "0.125", "ratio", -3, 135, "13.5%"),
        ("1,235", "1234567", "USD", 3, 1236000, "1,236"),
    ] {
        let f = &mut budget();
        let mut p = project(Case::Clean, 0, None, f)?;
        let cells = format!(r#"<row r="1"><c r="A1"><v>{cell}</v></c></row>"#);
        let files = BTreeMap::from([
            (
                "data.xlsx".into(),
                File::new(book("Data", &cells, f)?, "s", None, f)?,
            ),
            (
                "report.docx".into(),
                File::new(word(raw, "Notes", "Results", f)?, "s", None, f)?,
            ),
        ]);
        p.base = Snapshot::new("p", "r", 0, files, vec![], f)?;
        p.io.sites = BTreeMap::from([
            (
                "sales".into(),
                site("data.xlsx#Data/A1", Kind::XlsxCell, unit, scale.min(0)),
            ),
            (
                "table".into(),
                site("report.docx#b1", Kind::DocxTableCell, unit, scale),
            ),
        ]);
        let rule = if scale == 3 {
            Rule::Rounded {
                precision: 0,
                display_scale_pow10: 3,
                tie_rule: Tie::HalfEven,
            }
        } else {
            Rule::Copy
        };
        p.edges = vec![edge("table", &["sales"], rule)];
        p.changes = BTreeMap::from([("sales".into(), Value::Number(new))]);
        let plan = p
            .plan(f)
            .inspect_err(|e| eprintln!("planning {unit} {raw} failed {e:?}"))?;
        let mut store = MemoryStore::new(p.base.clone());
        let record = publish(&plan, &mut store, &mut p.io, f)?;
        assert_eq!(record.commit.outcome, Outcome::Published);
        assert!(
            part(store.visible(), "report.docx", WORD, f)?.contains(&format!("<w:t>{expected}<"))
        );
        verify(&record, &plan, store.visible(), &mut p.io, f)?;
    }
    Ok(())
}

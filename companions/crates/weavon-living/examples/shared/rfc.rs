use super::*;

fn snapshot(
    project: &str,
    generation: u64,
    files: Vec<(&str, Vec<u8>)>,
    f: &mut Fuel,
) -> Result<Snapshot> {
    let mut manifest = BTreeMap::new();
    for (file, bytes) in files {
        manifest.insert(file.to_owned(), File::new(bytes, "seg.1", None, f)?);
    }
    Snapshot::new(
        project,
        &format!("r{generation}"),
        generation,
        manifest,
        vec![],
        f,
    )
}

pub fn growth_period(generation: u64, delta: i128, f: &mut Fuel) -> Result<Snapshot> {
    period(generation, delta, false, f)
}

pub fn period(generation: u64, delta: i128, rival: bool, f: &mut Fuel) -> Result<Snapshot> {
    let extra = if rival {
        format!(r#"<c r="D1"><v>{delta}</v></c>"#)
    } else {
        String::new()
    };
    let cells = format!(
        r#"<row r="1"><c r="A1"><v>{}</v></c><c r="B1"><v>100</v></c><c r="C1"><f>A1-B1</f><v>{delta}</v></c>{extra}</row>"#,
        100 + delta
    );
    let deck_bytes = deck(delta, 100, f)?;
    let mut pkg = Package::open(&deck_bytes, &mut weavon_office_io::session(f))?;
    let slide = "ppt/slides/slide1.xml";
    let chart = "ppt/charts/chart1.xml";
    let slide_xml = {
        let data = pkg
            .part(slide)
            .ok_or(Error::Invalid)?
            .read(&mut weavon_office_io::session(f))?;
        data.xml_text(f)?.into_owned()
    }
    .replace(
        "<p:spTree>",
        "<p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Sales</a:t></a:r></a:p></p:txBody></p:sp>",
    );
    let chart_xml = {
        let data = pkg
            .part(chart)
            .ok_or(Error::Invalid)?
            .read(&mut weavon_office_io::session(f))?;
        data.xml_text(f)?.into_owned()
    }
    .replace("$A$1:$A$2", "$A$1")
    .replace(r#"<c:ptCount val="2"/>"#, r#"<c:ptCount val="1"/>"#)
    .replace(r#"<c:pt idx="1"><c:v>100</c:v></c:pt>"#, "");
    pkg.replace_parts(
        &[(slide, slide_xml.as_bytes()), (chart, chart_xml.as_bytes())],
        &mut weavon_office_io::session(f),
    )?;
    let table = word(&delta.to_string(), "Notes", "Results", f)?;
    let mut doc = Package::open(&table, &mut weavon_office_io::session(f))?;
    let path = "word/document.xml";
    let updated = {
        let data = doc
            .part(path)
            .ok_or(Error::Invalid)?
            .read(&mut weavon_office_io::session(f))?;
        data.xml_text(f)?.into_owned()
    }
    .replace("<w:body>", "<w:body><w:p/><w:p/>");
    doc.replace_parts(
        &[(path, updated.as_bytes())],
        &mut weavon_office_io::session(f),
    )?;
    let report = doc.write_bytes(&mut weavon_office_io::session(f))?;
    let deck = pkg.write_bytes(&mut weavon_office_io::session(f))?;
    snapshot(
        "growth",
        generation,
        vec![
            ("data.xlsx", book("Data", &cells, f)?),
            ("report.docx", report),
            ("deck.pptx", deck),
            (
                "paper.tex",
                format!("{}{delta}\n", "\n".repeat(8)).into_bytes(),
            ),
            ("paper.pdf", pdf_pages(&["Cover", &delta.to_string()])),
        ],
        f,
    )
}

pub fn growth(f: &mut Fuel) -> Result<Project> {
    let mut p = project(Case::Clean, 0, None, f)?;
    p.base = growth_period(7, 10, f)?;
    p.io.sites = [
        ("a", "data.xlsx#Data/A1", Kind::XlsxCell),
        ("b", "data.xlsx#Data/B1", Kind::XlsxCell),
        ("delta", "data.xlsx#Data/C1", Kind::Formula("A1-B1".into())),
        ("table", "report.docx#b3", Kind::DocxTableCell),
        (
            "point",
            "deck.pptx#p1/b2",
            Kind::PptxChartPoint {
                series: 0,
                point: 0,
            },
        ),
        ("source", "paper.tex#b9", Kind::TexMacroOrValue),
        ("output", "paper.pdf#p2/b1", Kind::PdfExtractedValue),
    ]
    .into_iter()
    .map(|(id, loc, k)| (id.into(), site(loc, k, "count", 0)))
    .collect();
    let mut plot = edge("point", &["delta"], Rule::Plot);
    plot.authority = History::bind(
        &p.base,
        &plot,
        [
            growth_period(1, 5, f)?,
            growth_period(2, 7, f)?,
            growth_period(3, 9, f)?,
        ],
    )?;
    p.edges = vec![
        edge("delta", &["a", "b"], Rule::Difference),
        edge("table", &["delta"], Rule::Copy),
        plot,
        edge("source", &["table"], Rule::Copy),
        edge("output", &["source"], Rule::Copy),
    ];
    p.changes = BTreeMap::from([("a".into(), Value::Number(120))]);
    Ok(p)
}

pub fn study(f: &mut Fuel) -> Result<Project> {
    let mut p = project(Case::LostSignificance, 0, None, f)?;
    let mut cells = String::new();
    p.io.sites.clear();
    p.changes.clear();
    for (i, after) in [2, -1, -3, -4, -5, -6].into_iter().enumerate() {
        let n = i + 1;
        cells.push_str(&format!(r#"<row r="{n}"><c r="D{n}"><v>{n}</v></c></row>"#));
        p.io.sites.insert(
            format!("d{n}"),
            site(format!("data.xlsx#Pairs/D{n}"), Kind::XlsxCell, "count", 0),
        );
        p.changes.insert(format!("d{n}"), Value::Number(after));
    }
    p.base = snapshot(
        "study",
        8,
        vec![
            ("data.xlsx", book("Pairs", &cells, f)?),
            (
                "study.tex",
                format!(
                    "{}up p=1/32 CI=[1,6]\nSales rose significantly.\n",
                    "\n".repeat(6)
                )
                .into_bytes(),
            ),
        ],
        f,
    )?;
    p.io.sites.insert(
        "trend".into(),
        site("study.tex#b7", Kind::StatisticalAssertion, "", 0),
    );
    p.io.sites.insert(
        "claim".into(),
        site("study.tex#b8", Kind::DocxProseClaim, "", 0),
    );
    p.edges = vec![
        edge(
            "trend",
            &["d1", "d2", "d3", "d4", "d5", "d6"],
            Rule::SignTest,
        ),
        edge("claim", &["trend"], Rule::Describes),
    ];
    Ok(p)
}

pub fn cent_sum(cached: &str, f: &mut Fuel) -> Result<Project> {
    let mut p = project(Case::Clean, 0, None, f)?;
    p.base = snapshot(
        "sum",
        2,
        vec![(
            "data.xlsx",
            book(
                "Data",
                &format!(
                    r#"<row r="1"><c r="A1"><v>0.10</v></c><c r="B1"><v>0.20</v></c><c r="C1"><f>A1+B1</f><v>{cached}</v></c></row>"#
                ),
                f,
            )?,
        )],
        f,
    )?;
    p.io.sites = [
        ("a", "A1", Kind::XlsxCell),
        ("b", "B1", Kind::XlsxCell),
        ("sum", "C1", Kind::Formula("A1+B1".into())),
    ]
    .into_iter()
    .map(|(id, loc, kind)| {
        (
            id.into(),
            site(format!("data.xlsx#Data/{loc}"), kind, "USD", -2),
        )
    })
    .collect();
    p.edges = vec![edge("sum", &["a", "b"], Rule::Sum)];
    p.changes = BTreeMap::from([("b".into(), Value::Number(45))]);
    Ok(p)
}

pub fn repeated(f: &mut Fuel) -> Result<Project> {
    let mut p = cent_sum("0.30", f)?;
    p.base = snapshot(
        "sum",
        2,
        vec![(
            "data.xlsx",
            book(
                "Data",
                r#"<row r="1"><c r="A1"><v>0.10</v></c><c r="C1"><f>IF(A1&gt;0,A1,0)</f><v>0.10</v></c></row>"#,
                f,
            )?,
        )],
        f,
    )?;
    p.io.sites.remove("b");
    p.io.sites.get_mut("sum").ok_or(Error::Invalid)?.kind = Kind::Formula("IF(A1>0,A1,0)".into());
    p.edges = vec![edge("sum", &["a"], Rule::Unsupported)];
    p.changes = BTreeMap::from([("a".into(), Value::Number(15))]);
    Ok(p)
}

pub fn small(f: &mut Fuel) -> Result<Project> {
    let mut p = study(f)?;
    p.io.sites.remove("d6");
    p.changes.remove("d6");
    p.edges[0].inputs.pop();
    let text = "Too few pairs";
    p.io.host.statements.insert(text.into(), Value::Unavailable);
    let book = p.base.bytes("data.xlsx")?.to_vec();
    p.base = snapshot(
        "study",
        8,
        vec![
            ("data.xlsx", book),
            (
                "study.tex",
                format!("{}{text}\nSales rose significantly.\n", "\n".repeat(6)).into_bytes(),
            ),
        ],
        f,
    )?;
    Ok(p)
}

pub fn checked(mut p: Project, expected: Outcome, f: &mut Fuel) -> Result<Record> {
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(record.commit.outcome, expected);
    verify(&record, &plan, store.visible(), &mut p.io, f)?;
    if expected != Outcome::Published {
        assert_eq!(store.visible(), &p.base)
    } else if p.base.project_id() == "sum" {
        assert_eq!(record.commit.staged.len(), 1);
        let after = p.io.inventory(store.visible(), f)?;
        assert_eq!(plan.evaluation().before["sum"].value, Value::Number(30));
        assert_eq!(after.nodes["sum"].value, Value::Number(55));
        assert_eq!(after.raw_text["sum"], "0.55");
    } else {
        assert_eq!(record.commit.staged.len(), 5);
        assert_eq!(
            store.visible().bytes("paper.pdf")?,
            pdf_pages(&["Cover", "20"])
        );
        assert_eq!(
            p.io.inventory(store.visible(), f)?.nodes["point"].value,
            Value::Number(20)
        );
    }
    Ok(record)
}

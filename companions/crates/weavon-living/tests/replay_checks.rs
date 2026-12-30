include!("../examples/shared/mod.rs");
#[path = "../examples/shared/rfc.rs"]
pub mod rfc;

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
    name: &str,
    from: &str,
    to: &str,
    f: &mut Fuel,
) -> Result<()> {
    let mut pkg = Package::open(p.base.bytes(file)?, &mut weavon_office_io::session(f))?;
    let xml = {
        let data = pkg
            .part(name)
            .ok_or(Error::Invalid)?
            .read(&mut weavon_office_io::session(f))?;
        data.xml_text(f)?.into_owned()
    }
    .to_string();
    assert!(xml.contains(from), "{xml}");
    pkg.replace_parts(
        &[(name, xml.replacen(from, to, 1).as_bytes())],
        &mut weavon_office_io::session(f),
    )?;
    let result = pkg.write_bytes(&mut weavon_office_io::session(f))?;
    p.base = with_file(&p.base, file, result, f)?;
    Ok(())
}
fn outcome(p: &mut Project, f: &mut Fuel) -> Result<Outcome> {
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    verify(&record, &plan, store.visible(), &mut p.io, f)?;
    Ok(record.commit.outcome)
}
fn produced(text: &str) -> Vec<u8> {
    with_info(text, "<< /Producer (Sample) >>")
}
fn with_info(text: &str, dictionary: &str) -> Vec<u8> {
    let old = String::from_utf8_lossy(&pdf(text)).into_owned();
    let at = old.find("xref\n0 6").unwrap_or(old.len());
    let info = format!("6 0 obj\n{dictionary}\nendobj\n");
    let table = old[at..].replacen("0 6\n", "0 7\n", 1).replacen(
        "trailer\n<< ",
        &format!("{at:010} 00000 n \ntrailer\n<< /Info 6 0 R "),
        1,
    );
    let table = table.replace("/Size 6", "/Size 7");
    let table = table.replace(
        &format!("startxref\n{at}"),
        &format!("startxref\n{}", at + info.len()),
    );
    format!("{}{info}{table}", &old[..at]).into_bytes()
}

#[test]
fn d1_a_pdf_with_a_producer_is_read() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let doc = produced("115");
    let page = weavon_unplot::parse_pdf(&doc).map_err(|_| Error::Invalid)?;
    assert_eq!(page.text[0].text, "115");
    p.base = with_file(&p.base, "paper.pdf", doc, f)?;
    assert_eq!(p.io.inventory(&p.base, f).err(), None);
    for dictionary in [
        "<< /Prod#75cer (A \\(name\\) (nested) stream /Filter # %) % /Type /Page\n >>",
        "<< /Length1 3 /Length 3 >>\nstream\nabc\nendstream",
        "<< /L#65ngth 3 >>\nstream\nabc\nendstream",
    ] {
        p.base = with_file(&p.base, "paper.pdf", with_info("115", dictionary), f)?;
        assert_eq!(
            p.io.inventory(&p.base, f)?.nodes["printed"].value,
            Value::Number(115)
        );
    }
    Ok(())
}

struct Engine {
    host: ExampleHost,
    output: Vec<u8>,
    verified: bool,
}
impl Host for Engine {
    fn authenticate(&mut self, _: &Decision, _: &mut Fuel) -> Result<()> {
        Ok(())
    }
    fn interpret(&mut self, id: &str, text: &str, f: &mut Fuel) -> Result<Value> {
        self.host.interpret(id, text, f)
    }
    fn extracted(&mut self, r: Revision<'_>, _: &Site, _: &mut Fuel) -> Result<Option<String>> {
        if r.digest == Sha256::digest(&self.output) {
            return Ok(Some("135".into()));
        }
        Ok((Sha256::digest(&produced("115")) == r.digest).then(|| "115".into()))
    }
    fn verify_pdf(&mut self, _: &str, o: &str, c: &Snapshot, _: &mut Fuel) -> Result<()> {
        self.verified = true;
        (c.bytes(o)? == self.output)
            .then_some(())
            .ok_or(Error::Readback)
    }
    fn render_pdf(&mut self, _: Projection<'_>, _: &mut Fuel) -> Result<Vec<u8>> {
        Ok(self.output.clone())
    }
}
#[test]
fn d1_a_pdf_that_the_host_reads_and_verifies_is_published() -> Result<()> {
    for output in [
        produced("135"),
        with_info(
            "135",
            "<< /Length 3 /DecodeParms null >>\nstream\nabc\nendstream",
        ),
    ] {
        let f = &mut budget();
        let mut p = project(Case::Clean, 0, None, f)?;
        p.base = with_file(&p.base, "paper.pdf", produced("115"), f)?;
        let mut io = Native {
            host: Engine {
                host: p.io.host,
                output,
                verified: false,
            },
            sites: p.io.sites,
            derivations: p.io.derivations,
        };
        let request = Request {
            snapshot: &p.base,
            edges: &p.edges,
            changes: &p.changes,
        };
        let plan = prepare(request, &mut io, f)?;
        let mut store = MemoryStore::new(p.base.clone());
        let done = publish(&plan, &mut store, &mut io, f).map(|r| r.commit.outcome);
        assert_eq!(done, Ok(Outcome::Published));
        assert!(io.host.verified);
    }
    Ok(())
}

#[test]
fn d2_a_chart_can_name_its_series_and_categories() -> Result<()> {
    let cache = |text: &str| {
        format!(
            r#"<c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>{text}</c:v></c:pt></c:strCache>"#
        )
    };
    let name = format!(
        "<c:tx><c:strRef><c:f>Data!$C$1</c:f>{}</c:strRef></c:tx>",
        cache("Sales")
    );
    let cat = format!(
        "<c:cat><c:strRef><c:f>Data!$B$1:$B$2</c:f>{}</c:strRef></c:cat><c:val>",
        cache("Now")
    );
    let title = format!("<c:chart><c:title>{name}</c:title>");
    for (from, to) in [
        ("<c:tx><c:v>Sales</c:v></c:tx>", name),
        ("<c:val>", cat),
        ("<c:chart>", title),
    ] {
        let f = &mut budget();
        let mut p = project(Case::Clean, 0, None, f)?;
        patch(&mut p, "deck.pptx", "ppt/charts/chart1.xml", from, &to, f)?;
        assert_eq!(outcome(&mut p, f), Ok(Outcome::Published), "{to}");
        let overlaps = to.replace("$C$1", "$A$1").replace("$B$1:$B$2", "$A$2:$B$2");
        let mut p = project(Case::Clean, 0, None, f)?;
        patch(
            &mut p,
            "deck.pptx",
            "ppt/charts/chart1.xml",
            from,
            &overlaps,
            f,
        )?;
        assert_eq!(p.plan(f).err(), Some(Error::MissingEvidence));
    }
    Ok(())
}

#[test]
fn d3_a_claim_can_name_a_year() -> Result<()> {
    for text in [
        "Sales rose in 2026.",
        "Sales rose in Q3.",
        "Sales rose (see Table 2).",
        "Sales rose significantly (p < 0.05).",
    ] {
        let f = &mut budget();
        let mut p = project(Case::Clean, 0, None, f)?;

        patch(
            &mut p,
            "report.docx",
            "word/document.xml",
            "Sales rose.",
            &text.replace('<', "&lt;"),
            f,
        )?;
        let value = Value::Claim {
            text: text.into(),
            direction: Direction::Up,
            claims_significance: false,
        };
        p.io.host.statements.insert(text.into(), value);
        assert_eq!(outcome(&mut p, f), Ok(Outcome::Published));
    }
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let old = "Sales rose by 15 in 2026.";
    let wrong = "Sales rose by 25 in 2026.";
    let corrected = "Sales rose by 35 in 2026.";
    patch(
        &mut p,
        "report.docx",
        "word/document.xml",
        "Sales rose.",
        old,
        f,
    )?;
    for text in [old, wrong, corrected] {
        p.io.host.statements.insert(
            text.into(),
            Value::Claim {
                text: text.into(),
                direction: Direction::Up,
                claims_significance: false,
            },
        );
    }
    assert_eq!(p.plan(f).err(), Some(Error::Reanalyze));
    p.changes
        .insert("claim".into(), p.io.host.statements[wrong].clone());
    assert_eq!(p.plan(f).err(), Some(Error::Reanalyze));
    p.changes
        .insert("claim".into(), p.io.host.statements[corrected].clone());
    let mut plan = p.plan(f)?;
    p.approve(&mut plan, f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(record.commit.outcome, Outcome::Published);
    verify(&record, &plan, store.visible(), &mut p.io, f)
}

#[test]
fn r1_a_binary64_cache_is_a_correct_sum() -> Result<()> {
    let f = &mut budget();
    let cached = (0.1f64 + 0.2).to_string();
    assert_eq!(cached, "0.30000000000000004");
    let mut bad = rfc::cent_sum("0.31", f)?;
    bad.changes.insert("sum".into(), Value::Number(55));
    rfc::checked(bad, Outcome::Refused(Refusal::UnevaluatedFormula), f)?;
    let mut reverse = rfc::cent_sum(&cached, f)?;
    reverse.changes.insert("sum".into(), Value::Number(55));
    rfc::checked(reverse, Outcome::Published, f)?;
    let mut free = rfc::cent_sum("0.31", f)?;
    free.changes = BTreeMap::from([("sum".into(), Value::Number(55))]);
    rfc::checked(free, Outcome::Refused(Refusal::UnevaluatedFormula), f)?;
    let mut p = rfc::cent_sum(&cached, f)?;
    assert!(
        std::str::from_utf8(p.plan(f)?.number_graph()).is_ok_and(|graph| graph.contains(&cached))
    );
    assert_eq!(p.io.inventory(&p.base, f)?.raw_text["sum"], cached);
    assert_eq!(outcome(&mut p, f), Ok(Outcome::Published));
    for wrong in ["0.31", "0.3001", "0.3000000000000001"] {
        rfc::checked(
            rfc::cent_sum(wrong, f)?,
            Outcome::Refused(Refusal::UnevaluatedFormula),
            f,
        )?;
    }
    cached_cent_pairs()
}

fn cached_cent_pairs() -> Result<()> {
    use std::fmt::Write;
    let mut seed = 0x12345678_u64;
    let mut cents = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 32) % 2_000_001) as i32 - 1_000_000
    };
    let mut inexact = 0;
    let mut pairs = 0;
    for _ in 0..100 {
        let f = &mut budget();
        let mut p = rfc::cent_sum("0.30", f)?;
        p.io.sites.clear();
        p.edges.clear();
        let mut rows = String::new();
        let mut sums = Vec::new();
        for i in 1..=100 {
            let (x, y) = (cents(), cents());
            let (a, b) = (f64::from(x) / 100., f64::from(y) / 100.);
            let cached = (a + b).to_string();
            inexact += usize::from(cached != (f64::from(x + y) / 100.).to_string());
            let formula = format!("A{i}+B{i}");
            writeln!(rows,r#"<row r="{i}"><c r="A{i}"><v>{a}</v></c><c r="B{i}"><v>{b}</v></c><c r="C{i}"><f>{formula}</f><v>{cached}</v></c></row>"#).map_err(|_| Error::Invalid)?;
            for (column, kind) in [
                ("A", Kind::XlsxCell),
                ("B", Kind::XlsxCell),
                ("C", Kind::Formula(formula)),
            ] {
                let id = format!("{column}{i}");
                p.io.sites.insert(
                    id.clone(),
                    site(format!("data.xlsx#Data/{id}"), kind, "USD", -2),
                );
            }
            let id = format!("C{i}");
            p.edges
                .push(edge(&id, &[&format!("A{i}"), &format!("B{i}")], Rule::Sum));
            sums.push((id, i128::from(x + y), cached));
        }
        p.base = with_file(&p.base, "data.xlsx", book("Data", &rows, f)?, f)?;
        let inv = p.io.inventory(&p.base, f)?;
        let replay = evaluate(&inv.nodes, &p.edges, &BTreeMap::new(), f)?;
        assert!(replay.alerts.is_empty());
        for (id, sum, cache) in sums {
            pairs += 1;
            assert_eq!(inv.raw_text[&id], cache);
            assert_eq!(replay.before[&id].value, Value::Number(sum));
        }
    }
    assert!(inexact > 0);
    assert_eq!(pairs, 10_000);
    println!("binary64 pairs={pairs} inexact={inexact}");
    Ok(())
}

#[test]
fn r2_a_rival_in_a_second_workbook_is_a_rival() -> Result<()> {
    let f = &mut budget();
    let mut p = rfc::growth(f)?;
    let mut add = |s: &Snapshot, x: i128| -> Result<Snapshot> {
        let row = format!(r#"<row r="1"><c r="A1"><v>{x}</v></c></row>"#);
        let bytes = book("Rival", &row, f)?;
        with_file(s, "rival.xlsx", bytes, f)
    };
    let base = add(&p.base, 10)?;
    let g = &mut budget();
    let periods = [
        add(&rfc::growth_period(1, 5, g)?, 5)?,
        add(&rfc::growth_period(2, 7, g)?, 7)?,
        add(&rfc::growth_period(3, 9, g)?, 9)?,
    ];
    p.base = base;
    let at = site("rival.xlsx#Rival/A1", Kind::XlsxCell, "count", 0);
    p.io.sites.insert("rival".into(), at);
    p.edges[2].authority = History::bind(&p.base, &p.edges[2], periods)?;
    assert_eq!(p.plan(f).err(), Some(Error::Ambiguous));
    Ok(())
}

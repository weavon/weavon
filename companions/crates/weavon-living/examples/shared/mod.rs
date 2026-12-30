use std::collections::{BTreeMap, BTreeSet};
use weavon_living::*;
use weavon_opc_kernel::opc::Package;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const X: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const MIME: &str = "application/vnd.openxmlformats-officedocument";

fn package(path: &str, ty: &str, xml: &str, f: &mut Fuel) -> Result<Package<'static>> {
    let mut pkg = Package::new();
    pkg.put_part(
        path,
        &format!("{MIME}.{ty}+xml"),
        xml.as_bytes(),
        &mut weavon_office_io::session(f),
    )?;
    pkg.add_relationship(
        None,
        &format!("{REL}/officeDocument"),
        path,
        false,
        &mut weavon_office_io::session(f),
    )?;
    pkg.put_part(
        "custom/data.bin",
        "application/octet-stream",
        b"retain this local record",
        &mut weavon_office_io::session(f),
    )?;
    Ok(pkg)
}
fn book(sheet: &str, cells: &str, f: &mut Fuel) -> Result<Vec<u8>> {
    let name = sheet.replace('&', "&amp;");
    let mut pkg = package(
        "xl/workbook.xml",
        "spreadsheetml.sheet.main",
        &format!(
            r#"<workbook xmlns="{X}" xmlns:r="{REL}"><sheets><sheet name="{name}" sheetId="1" r:id="rId1"/></sheets></workbook>"#
        ),
        f,
    )?;
    pkg.put_part(
        "xl/worksheets/sheet1.xml",
        &format!("{MIME}.spreadsheetml.worksheet+xml"),
        format!(r#"<worksheet xmlns="{X}"><sheetData>{cells}</sheetData></worksheet>"#).as_bytes(),
        &mut weavon_office_io::session(f),
    )?;
    pkg.add_relationship(
        Some("xl/workbook.xml"),
        &format!("{REL}/worksheet"),
        "worksheets/sheet1.xml",
        false,
        &mut weavon_office_io::session(f),
    )?;
    Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
}
fn point_rows(a: i128, b: i128) -> String {
    format!(r#"<row r="1"><c r="A1"><v>{a}</v></c></row><row r="2"><c r="A2"><v>{b}</v></c></row>"#)
}
fn deck(a: i128, b: i128, f: &mut Fuel) -> Result<Vec<u8>> {
    let pres = "ppt/presentation.xml";
    let slide = "ppt/slides/slide1.xml";
    let chart = "ppt/charts/chart1.xml";
    let p = "http://schemas.openxmlformats.org/presentationml/2006/main";
    let mut pkg = package(
        pres,
        "presentationml.presentation.main",
        &format!(
            r#"<p:presentation xmlns:p="{p}" xmlns:r="{REL}"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#
        ),
        f,
    )?;
    pkg.put_part(slide,&format!("{MIME}.presentationml.slide+xml"),format!(r#"<p:sld xmlns:p="{p}" xmlns:c="{C}" xmlns:r="{REL}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="Sales"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="5000000" cy="3000000"/></p:xfrm><a:graphic><a:graphicData uri="{C}"><c:chart r:id="rId1"/></a:graphicData></a:graphic></p:graphicFrame></p:spTree></p:cSld></p:sld>"#).as_bytes(),&mut weavon_office_io::session(f))?;
    pkg.put_part(chart,&format!("{MIME}.drawingml.chart+xml"),format!(r#"<c:chartSpace xmlns:c="{C}" xmlns:r="{REL}"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Sales</c:v></c:tx><c:val><c:numRef><c:f>Data!$A$1:$A$2</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>{a}</c:v></c:pt><c:pt idx="1"><c:v>{b}</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="l"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart><c:externalData r:id="rId1"/></c:chartSpace>"#).as_bytes(),&mut weavon_office_io::session(f))?;
    pkg.put_part(
        "ppt/embeddings/values.xlsx",
        &format!("{MIME}.spreadsheetml.sheet"),
        &book("Data", &point_rows(a, b), f)?,
        &mut weavon_office_io::session(f),
    )?;
    for (source, kind, target) in [
        (pres, "slide", "slides/slide1.xml"),
        (slide, "chart", "../charts/chart1.xml"),
        (chart, "package", "../embeddings/values.xlsx"),
    ] {
        pkg.add_relationship(
            Some(source),
            &format!("{REL}/{kind}"),
            target,
            false,
            &mut weavon_office_io::session(f),
        )?;
    }
    Ok(pkg.write_bytes(&mut weavon_office_io::session(f))?)
}
fn word(table: &str, claim: &str, stat: &str, f: &mut Fuel) -> Result<Vec<u8>> {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>{table}</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>{claim}</w:t></w:r></w:p><w:p><w:r><w:t>{stat}</w:t></w:r></w:p></w:body></w:document>"#
    );
    Ok(package(
        "word/document.xml",
        "wordprocessingml.document.main",
        &xml,
        f,
    )?
    .write_bytes(&mut weavon_office_io::session(f))?)
}
fn pdf(text: &str) -> Vec<u8> {
    pdf_pages(&[text])
}
fn pdf_pages(pages: &[&str]) -> Vec<u8> {
    let kids = (0..pages.len())
        .map(|i| format!("{} 0 R", 4 + i * 2))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    for (i, text) in pages.iter().enumerate() {
        let stream = format!("BT /F1 12 Tf 30 710 Td ({text}) Tj ET");
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",5+i*2));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{stream}\nendstream",
            stream.len()
        ));
    }
    let mut out = "%PDF-1.4\n".to_string();
    let size = objects.len() + 1;
    let mut table = format!("xref\n0 {size}\n0000000000 65535 f \n");
    for (i, o) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", out.len()));
        out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
    }
    let start = out.len();
    out.push_str(&format!(
        "{table}trailer\n<< /Root 1 0 R /Size {size} >>\nstartxref\n{start}\n%%EOF\n"
    ));
    out.into_bytes()
}
fn filing() -> Vec<u8> {
    let mut x = String::from(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:ix="http://www.xbrl.org/2013/inlineXBRL" xmlns:xbrli="http://www.xbrl.org/2003/instance" xmlns:iso4217="http://www.xbrl.org/2003/iso4217" xmlns:ex="urn:sample"><body><ix:header><ix:resources><xbrli:context id="fy"><xbrli:entity><xbrli:identifier scheme="urn:entity">sample</xbrli:identifier></xbrli:entity><xbrli:period><xbrli:instant>2026-01-01</xbrli:instant></xbrli:period></xbrli:context><xbrli:unit id="USD"><xbrli:measure>iso4217:USD</xbrli:measure></xbrli:unit></ix:resources></ix:header>"#,
    );
    for i in 1..=6 {
        x.push_str(&format!(r#"<ix:nonFraction name="ex:Delta{i}" contextRef="fy" unitRef="USD" decimals="INF">{i}</ix:nonFraction>"#));
    }
    x.push_str("</body></html>");
    x.into_bytes()
}

pub struct ExampleHost {
    decisions: BTreeSet<Decision>,
    statements: BTreeMap<String, Value>,
    pub corrupt_pdf: bool,
    pub span: Option<std::ops::Range<usize>>,
    source: Option<(Digest32, String, String)>,
}
impl Host for ExampleHost {
    fn support_span(
        &mut self,
        _edition: Revision<'_>,
        _support: Digest32,
        _f: &mut Fuel,
    ) -> Result<Option<std::ops::Range<usize>>> {
        Ok(self.span.clone())
    }
    fn authenticate(&mut self, d: &Decision, f: &mut Fuel) -> Result<()> {
        f.step(1)?;
        self.decisions
            .contains(d)
            .then_some(())
            .ok_or(Error::MissingEvidence)
    }
    fn interpret(&mut self, _: &str, text: &str, f: &mut Fuel) -> Result<Value> {
        f.step(text.len())?;
        self.statements
            .get(text)
            .cloned()
            .ok_or(Error::MissingEvidence)
    }
    fn extracted(&mut self, r: Revision<'_>, site: &Site, _: &mut Fuel) -> Result<Option<String>> {
        match &self.source {
            Some((digest, locator, x)) if r.digest == *digest && site.locator == *locator => {
                Ok(Some(x.clone()))
            }
            _ => Ok(None),
        }
    }
    fn verify_pdf(
        &mut self,
        source: &str,
        output: &str,
        candidate: &Snapshot,
        f: &mut Fuel,
    ) -> Result<()> {
        let tex = std::str::from_utf8(candidate.bytes(source)?).map_err(|_| Error::Invalid)?;
        let bytes = candidate.bytes(output)?;
        f.step(tex.len() + bytes.len())?;
        if let Some(text) = tex.lines().nth(8) {
            return (bytes == pdf_pages(&["Cover", text]))
                .then_some(())
                .ok_or(Error::Readback);
        }
        let figure = weavon_unplot::parse_pdf(bytes).map_err(|_| Error::Readback)?;
        let [span] = figure.text.as_slice() else {
            return Err(Error::Readback);
        };
        if !tex.starts_with(&format!("\\newcommand{{\\Sales}}{{{}}}\n", span.text)) {
            return Err(Error::Readback);
        }
        Ok(())
    }
    fn render_pdf(&mut self, p: Projection<'_>, f: &mut Fuel) -> Result<Vec<u8>> {
        let source = p.sources.get("paper.tex").ok_or(Error::MissingEvidence)?;
        f.step(source.len())?;
        let tex = std::str::from_utf8(source).map_err(|_| Error::Invalid)?;
        if let Some(text) = tex.lines().nth(8) {
            return Ok(pdf_pages(&["Cover", text]));
        }
        let text = tex
            .lines()
            .next()
            .and_then(|s| s.strip_prefix(r"\newcommand{\Sales}{"))
            .and_then(|s| s.strip_suffix('}'))
            .ok_or(Error::Invalid)?;
        Ok(pdf(if self.corrupt_pdf { "-999999" } else { text }))
    }
}

pub struct Project {
    pub base: Snapshot,
    pub io: Native<ExampleHost>,
    pub edges: Vec<Edge>,
    pub changes: BTreeMap<String, Value>,
}
impl Project {
    pub fn plan(&mut self, f: &mut Fuel) -> Result<Plan> {
        let plan = prepare(
            Request {
                snapshot: &self.base,
                edges: &self.edges,
                changes: &self.changes,
            },
            &mut self.io,
            f,
        )?;
        self.io
            .host
            .decisions
            .extend(plan.confirmations().iter().cloned());
        Ok(plan)
    }
    pub fn approve(&mut self, plan: &mut Plan, f: &mut Fuel) -> Result<()> {
        for (id, kind) in plan.evaluation().alerts.clone() {
            if kind.reviewable() {
                let d = plan.decision(&id, kind, "editor", f)?;
                self.io.host.decisions.insert(d.clone());
                plan.approve(&id, kind, d, f)?;
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Clean,
    Round,
    Growth,
    Filing,
    Reviewed,
    Unsupported,
    Unreviewed,
    Exhausted,
    Stale,
    Stage,
    Swap,
    LostSignificance,
}
pub const CASES: [Case; 12] = [
    Case::Clean,
    Case::Round,
    Case::Growth,
    Case::Filing,
    Case::Reviewed,
    Case::Unsupported,
    Case::Unreviewed,
    Case::Exhausted,
    Case::Stale,
    Case::Stage,
    Case::Swap,
    Case::LostSignificance,
];

fn site(loc: impl Into<String>, kind: Kind, unit: &str, scale: i8) -> Site {
    Site {
        locator: loc.into(),
        kind,
        unit_id: unit.into(),
        scale,
    }
}
fn edge(target: &str, inputs: &[&str], rule: Rule) -> Edge {
    let authority = if matches!(
        rule,
        Rule::Sum | Rule::Difference | Rule::Ratio | Rule::Unsupported
    ) {
        Authority::Formula
    } else {
        Authority::Confirmed {
            reviewer: "analyst".into(),
        }
    };
    Edge {
        target: target.into(),
        inputs: inputs.iter().map(|k| k.to_string()).collect(),
        rule,
        authority,
    }
}
fn claim(direction: Direction, sig: bool) -> Value {
    Value::Claim {
        text: match (direction, sig) {
            (Direction::Down, _) => "Sales fell.",
            (_, true) => "Sales rose significantly.",
            _ => "Sales rose.",
        }
        .into(),
        direction,
        claims_significance: sig,
    }
}

pub struct Pair {
    pub workbook: Vec<u8>,
    pub source_pdf: Vec<u8>,
    pub witness: Option<(String, String, String)>,
}
pub fn project(case: Case, index: usize, pair: Option<Pair>, f: &mut Fuel) -> Result<Project> {
    let sheet = ["Données", "Q1 (2)", "P&L"][index % 3];
    let loc = |addr: &str| format!("data.xlsx#{sheet}/{addr}");
    let old = 115 + index as i128;
    let new = if matches!(case, Case::Reviewed | Case::Unreviewed) {
        85
    } else {
        old + 20
    };
    let mut cells = point_rows(old, 100);
    let mut sites = BTreeMap::from([
        ("sales".into(), site(loc("A1"), Kind::XlsxCell, "USD", 0)),
        ("prior".into(), site(loc("A2"), Kind::XlsxCell, "USD", 0)),
        (
            "change".into(),
            site(loc("A3"), Kind::Formula("A1-A2".into()), "USD", 0),
        ),
        (
            "macro".into(),
            site("paper.tex#b1", Kind::TexMacroOrValue, "USD", 0),
        ),
        (
            "printed".into(),
            site("paper.pdf#p1/b1", Kind::PdfExtractedValue, "USD", 0),
        ),
        (
            "claim".into(),
            site("report.docx#b2", Kind::DocxProseClaim, "", 0),
        ),
    ]);
    let mut edges = vec![
        edge("change", &["sales", "prior"], Rule::Difference),
        edge("macro", &["sales"], Rule::Copy),
        edge("printed", &["macro"], Rule::Copy),
    ];
    cells.push_str(&format!(
        r#"<row r="3"><c r="A3"><f>A1-A2</f><v>{}</v></c></row>"#,
        old - 100
    ));
    for (i, source) in ["sales", "prior"].iter().enumerate() {
        let id = format!("chart{i}");
        sites.insert(
            id.clone(),
            site(
                "deck.pptx#b1",
                Kind::PptxChartPoint {
                    series: 0,
                    point: i as u32,
                },
                "USD",
                0,
            ),
        );
        edges.push(edge(&id, &[source], Rule::Plot));
    }
    let (unit, scale, table) = match case {
        Case::Growth => {
            let value = format!("0.{:02}", old - 100);
            let value = if old >= 200 {
                format!("1.{:02}", old - 200)
            } else {
                value
            };
            cells.push_str(&format!(
                r#"<row r="4"><c r="A4"><f>A3/A2</f><v>{value}</v></c></row>"#
            ));
            sites.insert(
                "growth".into(),
                site(loc("A4"), Kind::Formula("A3/A2".into()), "ratio", -2),
            );
            edges.push(edge("growth", &["change", "prior"], Rule::Ratio));
            edges.push(edge("table", &["growth"], Rule::Copy));
            ("ratio", -2, value)
        }
        Case::Round => {
            let tie = if index.is_multiple_of(2) {
                Tie::HalfEven
            } else {
                Tie::HalfAwayFromZero
            };
            edges.push(edge(
                "table",
                &["sales"],
                Rule::Rounded {
                    precision: 0,
                    display_scale_pow10: 1,
                    tie_rule: tie,
                },
            ));
            ("USD", 1, rounded(old, 0, 1, tie)?.to_string())
        }
        Case::Unsupported => {
            cells.push_str(r#"<row r="4"><c r="A4"><v>2</v></c></row><row r="5"><c r="A5"><f>A1*A4</f><v>1</v></c></row><row r="6"><c r="A6"><f>TODAY()</f></c></row>"#);
            sites.insert("count".into(), site(loc("A4"), Kind::XlsxCell, "people", 0));
            sites.insert(
                "product".into(),
                site(loc("A5"), Kind::Formula("A1*A4".into()), "USD", 0),
            );
            sites.insert(
                "date".into(),
                site(loc("A6"), Kind::Formula("TODAY()".into()), "days", 0),
            );
            edges.extend([
                edge("product", &["sales", "count"], Rule::Unsupported),
                edge("date", &[], Rule::Unsupported),
                edge("table", &["product"], Rule::Copy),
            ]);
            ("USD", 0, "1".into())
        }
        _ => {
            edges.push(edge("table", &["sales"], Rule::Copy));
            ("USD", 0, old.to_string())
        }
    };
    sites.insert(
        "table".into(),
        site("report.docx#b1", Kind::DocxTableCell, unit, scale),
    );
    let mut changes = BTreeMap::from([("sales".into(), Value::Number(new))]);
    let mut statements = BTreeMap::new();
    let mut files = BTreeMap::new();
    let mut stat = "Sample".to_owned();
    let old_claim = claim(Direction::Up, case == Case::LostSignificance);
    let Value::Claim { text: sentence, .. } = &old_claim else {
        return Err(Error::Invalid);
    };
    statements.insert(sentence.clone(), old_claim.clone());
    if case == Case::Reviewed {
        let corrected = claim(Direction::Down, false);
        statements.insert("Sales fell.".into(), corrected.clone());
        changes.insert("claim".into(), corrected);
    }
    if matches!(case, Case::Filing | Case::LostSignificance) {
        if case == Case::Filing {
            files.insert(
                "facts.xhtml".into(),
                File::new(filing(), "facts.1", None, f)?,
            );
        }
        for i in 1..=6 {
            let src = if case == Case::Filing {
                site(format!("facts.xhtml#b{i}"), Kind::IxbrlFact, "USD", 0)
            } else {
                let row = 6 + i;
                cells.push_str(&format!(
                    r#"<row r="{row}"><c r="A{row}"><v>{i}</v></c></row>"#
                ));
                site(loc(&format!("A{row}")), Kind::XlsxCell, "USD", 0)
            };
            sites.insert(format!("delta{i}"), src);
        }
        if case == Case::LostSignificance {
            changes.insert("delta1".into(), Value::Number(-1));
        }
        stat = "up p=1/32 CI=[1,6]".into();
        statements.insert(
            stat.clone(),
            Value::Test(SignTest {
                direction: Direction::Up,
                num: 1,
                den: 32,
                ci_low: 1,
                ci_high: 6,
                significant: true,
            }),
        );
        sites.insert(
            "test".into(),
            site("report.docx#b3", Kind::StatisticalAssertion, "", 0),
        );
        edges.push(edge(
            "test",
            &["delta1", "delta2", "delta3", "delta4", "delta5", "delta6"],
            Rule::SignTest,
        ));
        edges.push(edge("claim", &["test"], Rule::Describes));
    } else {
        edges.push(edge("claim", &["change"], Rule::Describes));
    }
    let mut source = None;
    if let Some(Pair {
        workbook,
        source_pdf,
        witness,
    }) = pair
    {
        if let Some((cell, locator, amount)) = witness {
            sites.insert("observed".into(), site(cell, Kind::XlsxCell, "units", 0));
            sites.insert(
                "reported".into(),
                site(locator.clone(), Kind::PdfExtractedValue, "units", 0),
            );
            edges.push(edge("reported", &["observed"], Rule::Copy));
            source = Some((Sha256::digest(&source_pdf), locator, amount));
        }
        files.insert(
            "source.xlsx".into(),
            File::new(workbook, "workbook.1", None, f)?,
        );
        files.insert(
            "source.pdf".into(),
            File::new(source_pdf, "paper.1", None, f)?,
        );
    }
    let tex = format!(
        "\\newcommand{{\\Sales}}{{{old}}}\n\\documentclass{{article}}\n\\begin{{document}}\\Sales\\end{{document}}\n"
    );
    for (file, bytes) in [
        ("data.xlsx", book(sheet, &cells, f)?),
        ("report.docx", word(&table, sentence, &stat, f)?),
        ("deck.pptx", deck(old, 100, f)?),
        ("paper.tex", tex.into_bytes()),
        ("paper.pdf", pdf(&old.to_string())),
    ] {
        files.insert(
            file.into(),
            File::new(
                bytes,
                "segment.1",
                Some(Sha256::digest(b"sample-profile")),
                f,
            )?,
        );
    }
    let generation = if case == Case::Exhausted { u64::MAX } else { 7 };
    let base = Snapshot::new(
        &format!("project{index}"),
        "r7",
        generation,
        files,
        vec!["optional.tex".into()],
        f,
    )?;
    let io = Native {
        host: ExampleHost {
            source,
            decisions: BTreeSet::new(),
            statements,
            corrupt_pdf: false,
            span: None,
        },
        sites,
        derivations: Derivations::new(),
    };
    Ok(Project {
        base,
        io,
        edges,
        changes,
    })
}

pub fn run(case: Case, index: usize, pair: Option<Pair>, f: &mut Fuel) -> Result<Record> {
    let (record, expected, derived_current) = exercise(case, index, pair, f)?;
    assert_eq!(record.commit.outcome, expected);
    assert!(derived_current);
    Ok(record)
}

pub fn exercise(
    case: Case,
    index: usize,
    pair: Option<Pair>,
    f: &mut Fuel,
) -> Result<(Record, Outcome, bool)> {
    let mut sample = project(case, index, pair, f)?;
    let mut plan = sample.plan(f)?;
    if case == Case::Reviewed {
        sample.approve(&mut plan, f)?;
    }
    let start = if case == Case::Stale {
        sample.base_with_optional(f)?
    } else {
        sample.base.clone()
    };
    let mut store = MemoryStore::new(start.clone());
    let expected = match case {
        Case::Stale => Outcome::Refused(Refusal::StaleRead),
        Case::Stage => {
            store.inject_fault(Fault::Stage("paper.pdf".into()));
            Outcome::StageFailure {
                failed_file: "paper.pdf".into(),
            }
        }
        Case::Swap => {
            store.inject_fault(Fault::Swap);
            Outcome::SwapFailure
        }
        Case::Unreviewed | Case::LostSignificance => Outcome::Refused(Refusal::ReviewRequired),
        Case::Unsupported => Outcome::Refused(Refusal::UnevaluatedFormula),
        Case::Exhausted => Outcome::Refused(Refusal::GenerationExhausted),
        _ => Outcome::Published,
    };
    let record = publish(&plan, &mut store, &mut sample.io, f)?;
    verify(&record, &plan, store.visible(), &mut sample.io, f)?;
    let mut derived_current = store.visible().bytes("paper.pdf")? == start.bytes("paper.pdf")?;
    if record.commit.outcome == Outcome::Published {
        let visible = store.visible();
        assert_eq!(visible.generation(), 8);
        assert_eq!(record.commit.staged.len(), 5);
        for id in start.present() {
            let changed = matches!(
                id.as_str(),
                "data.xlsx" | "deck.pptx" | "paper.pdf" | "paper.tex" | "report.docx"
            );
            assert_eq!(start.bytes(id)? != visible.bytes(id)?, changed);
        }
        let expected = if case == Case::Reviewed {
            85
        } else {
            135 + index as i128
        };
        derived_current = visible.bytes("paper.pdf")? == pdf(&expected.to_string());
        let observed = sample.io.inventory(visible, f)?.nodes;
        for id in ["sales", "macro", "printed", "chart0"] {
            assert_eq!(observed[id].value, Value::Number(expected));
        }
        assert_eq!(observed["change"].value, Value::Number(expected - 100));
        assert_eq!(observed, plan.evaluation().after);
        assert_eq!(
            store
                .recover(start.project_id(), record.binding, f)?
                .as_ref(),
            Some(&record.commit)
        );
    } else {
        assert_eq!(store.visible(), &start);
        assert_eq!(record.commit.visible_generation, sample.base.generation());
        if case == Case::Stage {
            assert_eq!(record.commit.staged.len(), 2);
        }
        if case == Case::Swap {
            assert_eq!(record.commit.staged.len(), 5);
        }
        if matches!(expected, Outcome::Refused(_)) {
            assert!(record.commit.staged.is_empty());
        }
    }
    Ok((record, expected, derived_current))
}
impl Project {
    pub fn base_with_optional(&self, f: &mut Fuel) -> Result<Snapshot> {
        let mut files = BTreeMap::new();
        for id in self.base.present() {
            let r = self.base.revision(id)?;
            files.insert(
                id.clone(),
                File::new(
                    self.base.bytes(id)?.to_vec(),
                    r.segmentation_version,
                    r.fingerprint,
                    f,
                )?,
            );
        }
        files.insert(
            "optional.tex".into(),
            File::new(b"arrived".to_vec(), "segment.1", None, f)?,
        );
        Snapshot::new(
            self.base.project_id(),
            self.base.revision_id(),
            self.base.generation(),
            files,
            vec![],
            f,
        )
    }
}

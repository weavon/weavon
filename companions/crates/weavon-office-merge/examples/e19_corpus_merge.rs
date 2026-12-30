use std::{
    env, fs,
    path::{Component, Path},
    time::Instant,
};
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind, JsonRef, JsonValue},
    xml::XmlWriter,
};
use weavon_office_io::zip;
use weavon_office_merge::{
    ConflictReason::{self, *},
    merge,
};
use weavon_opc_kernel::xml_ns::{NodeId, XmlDoc};
use weavon_xlsx_calc_core::CellPos;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const WORD: &str = "word/document.xml";
const FIRST: &str = "xl/worksheets/sheet1.xml";
const MANIFEST: &str = "f29fc770530f5e640f63e9b0229f156aaa400c343b539e07ce0d4edf422618ee";
fn fuel() -> Fuel {
    Fuel::new(2_000_000_000, usize::MAX / 2, 128)
}
fn field<'a>(row: JsonRef<'a>, key: &str) -> Result<&'a str> {
    match row.get(key).map(JsonRef::kind) {
        Some(JsonKind::String(s)) => Ok(s),
        _ => Err("Invalid manifest".into()),
    }
}
fn read(bytes: &[u8], name: &str) -> Result<String> {
    let f = &mut fuel();
    let member = zip::Index::open(bytes, f)
        .map_err(|e| format!("{e:?}"))?
        .read(name, f)
        .map_err(|e| format!("{e:?}"))?
        .ok_or("Missing member")?;
    Ok(String::from_utf8(member)?)
}
fn change(bytes: &[u8], path: &str, xml: &str) -> Result<Vec<u8>> {
    let f = &mut fuel();
    Ok(zip::Index::open(bytes, f)
        .and_then(|z| z.write_replacing(path, xml.as_bytes(), f))
        .map_err(|e| format!("{e:?}"))?)
}
fn without_caches(xml: &str) -> Result<String> {
    let f = &mut fuel();
    let doc = XmlDoc::parse(xml.as_bytes(), f).map_err(|e| format!("{e:?}"))?;
    let mut edits = Vec::new();
    for node in doc.nodes() {
        let Some(cell) = node.element().filter(|e| e.expanded.local == "c") else {
            continue;
        };
        if !doc
            .children(node.id)
            .any(|n| n.element().is_some_and(|e| e.expanded.local == "f"))
        {
            continue;
        }
        let mut kept = String::new();
        for a in cell.attributes.iter().filter(|a| a.name.raw != "t") {
            kept.push_str(a.name.raw);
            kept.push(char::from(0));
            kept.push_str(a.value.as_ref());
            kept.push(char::from(0));
        }
        for child in doc
            .children(node.id)
            .filter(|n| n.element().is_none_or(|e| e.expanded.local != "v"))
        {
            kept.push_str(doc.raw(child.id).ok_or("No child bytes")?);
        }
        edits.push((
            node.span.clone(),
            format!("<f>{}</f>", Sha256::digest(kept.as_bytes())),
        ));
    }
    let replacements: Vec<_> = edits
        .iter()
        .map(|(range, s)| (range.clone(), s.as_str()))
        .collect();
    doc.replace_spans(&replacements, f)
        .map_err(|e| format!("{e:?}").into())
}

#[derive(Default)]
struct Run {
    clean: usize,
    refused: usize,
    false_clean: usize,
    false_conflict: usize,
    records: usize,
    different: usize,
    formulas: usize,
    steps: u64,
    bytes: u64,
    merge_us: u128,
}
impl Run {
    fn check(
        &mut self,
        base: &[u8],
        a: &[u8],
        b: &[u8],
        expected: Option<ConflictReason>,
        path: &str,
        required: &[&str],
    ) -> Result<()> {
        let start = Instant::now();
        let m = merge(base, a, b)?;
        self.merge_us += start.elapsed().as_micros();
        for budget in m.inputs.iter().chain(&m.replays) {
            self.bytes += budget.bytes as u64;
            self.steps += budget.steps as u64
        }
        let report = m.report;
        let comm = report.commutation_check;
        let actual = report.conflicts.first().map(|c| c.reason);
        if actual != expected {
            for e in report.dispositions.iter().take(8) {
                eprintln!("{e:?}");
            }
            self.false_clean += usize::from(actual.is_none());
            self.false_conflict += usize::from(expected.is_none());
            return Err(format!(
                "Expected {expected:?}, got {actual:?} in {path}. {} edits",
                report.dispositions.len()
            )
            .into());
        }
        if expected.is_some() {
            if m.output.is_some() || report.output.is_some() {
                return Err("Conflict published output".into());
            }
            if expected == Some(StaticCopyMutated)
                && (comm.static_copy_dependencies_clean || comm.checked_static_copies == 0)
            {
                return Err("Missing static copy evidence".into());
            }
            if expected == Some(OrderDivergence)
                && comm.ours_then_theirs_digest == comm.theirs_then_ours_digest
            {
                return Err("Missing divergence".into());
            }
            self.refused += 1;
            return Ok(());
        }
        let bytes = m.output.ok_or("Missing clean output")?;
        let digest = Sha256::digest(&bytes);
        if Some(digest) != comm.ours_then_theirs_digest
            || Some(digest) != comm.theirs_then_ours_digest
            || Some(digest) != report.output.map(|p| p.digest_sha256)
            || !comm.untouched_parts_byte_equal
        {
            return Err("Replay mismatch".into());
        }
        let xml = read(&bytes, path)?;
        for text in required {
            if !xml.contains(text) {
                return Err(format!("Missing merged content {text}").into());
            }
        }
        let f = &mut fuel();
        let old = zip::Index::open(base, f).map_err(|e| format!("{e:?}"))?;
        let new = zip::Index::open(&bytes, f).map_err(|e| format!("{e:?}"))?;
        for name in old.names() {
            let same = old.local_record(name) == new.local_record(name);
            if same {
                self.records += 1;
                continue;
            }
            if name == path {
                continue;
            }
            if old.local_record("xl/calcChain.xml").is_some()
                && new.local_record("xl/calcChain.xml").is_none()
                && matches!(
                    name,
                    "[Content_Types].xml" | "xl/_rels/workbook.xml.rels" | "xl/calcChain.xml"
                )
            {
                continue;
            }
            if name.starts_with("xl/worksheets/") && name.ends_with(".xml") {
                let (a, b) = (read(base, name)?, read(&bytes, name)?);
                if a != b && without_caches(&a)? == without_caches(&b)? {
                    continue;
                }
            }
            self.different += 1;
            return Err(format!("Untouched part changed {name}").into());
        }
        self.clean += 1;
        self.formulas += comm.recalculated_formula_count;
        Ok(())
    }
    fn word(&mut self, b: &[u8]) -> Result<()> {
        let f = &mut fuel();
        let xml = read(b, WORD)?;
        let d = XmlDoc::parse(xml.as_bytes(), f).map_err(|e| format!("{e:?}"))?;
        let mut paragraphs = vec![];
        for n in d
            .nodes()
            .iter()
            .filter(|n| n.element().is_some_and(|e| e.name.raw == "w:p"))
        {
            if let Some(t) = d.subtree(n.id).iter().find(|t| {
                t.element().is_some_and(|e| e.name.raw == "w:t" && !e.empty)
                    && !t.content_span().is_empty()
            }) {
                paragraphs.push((n.id, t.id))
            }
        }
        if paragraphs.len() < 2 {
            return Err("Need two nonempty paragraphs".into());
        }
        let edit = |id: NodeId, word: &str| -> Result<Vec<u8>> {
            let span = d.node(id).ok_or("Missing text")?.content_span();
            let update = d
                .replace_span(span, word, &mut fuel())
                .map_err(|e| format!("{e:?}"))?;
            change(b, WORD, &update)
        };
        let left = edit(paragraphs[0].1, "E19Alpha")?;
        let right = edit(paragraphs[1].1, "E19Beta")?;
        let same = edit(paragraphs[0].1, "E19Gamma")?;
        let noise = d
            .set_attr(paragraphs[0].0, "w:rsidR", "000000AF", f)
            .map_err(|e| format!("{e:?}"))?;
        let noise = change(b, WORD, &noise)?;
        self.check(b, &left, &right, None, WORD, &["E19Alpha", "E19Beta"])?;
        self.check(b, &noise, &left, None, WORD, &["E19Alpha"])?;
        self.check(b, &left, &same, Some(OrderDivergence), WORD, &[])
    }
    fn book(&mut self, b: &[u8], shift: bool) -> Result<()> {
        let f = &mut fuel();
        let z = zip::Index::open(b, f).map_err(|e| format!("{e:?}"))?;
        for name in z
            .names()
            .filter(|s| s.starts_with("xl/worksheets/sheet") && s.ends_with(".xml"))
        {
            let xml = read(b, name)?;
            let d = XmlDoc::parse(xml.as_bytes(), f).map_err(|e| format!("{e:?}"))?;
            let mut cells = vec![];
            for n in d.nodes() {
                let Some(e) = n.element().filter(|e| {
                    e.expanded.local == "c" && matches!(e.attr("", "t"), None | Some("n"))
                }) else {
                    continue;
                };
                if d.children(n.id)
                    .any(|x| x.element().is_some_and(|e| e.expanded.local == "f"))
                {
                    continue;
                }
                let Some(v) = d
                    .children(n.id)
                    .find(|x| x.element().is_some_and(|e| e.expanded.local == "v"))
                else {
                    continue;
                };
                let val = &xml[v.content_span()];
                if !val.is_empty() {
                    cells.push((v.content_span(), val, e.attr("", "r")))
                }
            }
            if cells.len() < 2 {
                continue;
            }
            let i = if shift {
                cells
                    .iter()
                    .position(|c| c.2 == Some("Q4"))
                    .ok_or("Missing Q4")?
            } else {
                0
            };
            let j = cells
                .iter()
                .position(|c| c.1 != cells[i].1)
                .ok_or("Need two different numbers")?;
            let update = |index: usize, val: &str| -> Result<Vec<u8>> {
                change(
                    b,
                    name,
                    &d.replace_span(cells[index].0.clone(), val, &mut fuel())
                        .map_err(|e| format!("{e:?}"))?,
                )
            };
            let left = update(i, "90761723")?;
            let right = update(j, "67192387")?;
            let conflict = update(i, "80893012")?;
            let copy = update(j, cells[i].1)?;
            if name.starts_with("xl/")
                && z.names().any(|n| n == "xl/worksheets/sheet11.xml")
                && read(b, "xl/worksheets/sheet11.xml")?.contains("'Monthly table (TIC)'!#REF!")
            {
                let mut engine = weavon_xlsx_calc_core::Workbook::new();
                let sheet = engine.add_sheet("Data");
                engine.add_sheet("Monthly table (TIC)");
                let probe = weavon_xlsx_calc_core::Engine::new(engine).evaluate(
                    sheet,
                    CellPos::new(0, 0),
                    "'Monthly table (TIC)'!#REF!",
                );
                if !matches!(
                    probe,
                    Err(weavon_xlsx_calc_core::CalcRefusal::SheetQualifiedError)
                ) {
                    return Err("Formula uncertainty control changed".into());
                }
                return self.check(
                    b,
                    &left,
                    &right,
                    Some(FormulaProvenanceUncertain),
                    name,
                    &[],
                );
            }
            self.check(b, &left, &right, None, name, &[">90761723<", ">67192387<"])?;
            self.check(b, &left, &conflict, Some(OrderDivergence), name, &[])?;
            self.check(b, &left, &copy, Some(StaticCopyMutated), name, &[])?;
            if shift {
                let shifted = insert_fourth_row(b, &d)?;
                self.check(
                    b,
                    &shifted,
                    &update(i, "908210")?,
                    None,
                    FIRST,
                    &["SUM(Q5:Q62)", "<v>15717205</v>", r#"r="Q63""#],
                )?;
            }
            return Ok(());
        }
        Err("Workbook has no numeric pair".into())
    }
}
fn insert_fourth_row(b: &[u8], d: &XmlDoc<'_>) -> Result<Vec<u8>> {
    let mut edits = vec![];
    let f = &mut fuel();
    for n in d.nodes() {
        let Some(e) = n.element() else { continue };
        let Some(r) = e.attr("", "r") else { continue };
        let next = match e.expanded.local {
            "row" => {
                let y = r.parse::<u32>()?;
                if y < 4 {
                    continue;
                }
                if y == 4 {
                    edits.push((
                        n.span.start..n.span.start,
                        r#"<row r="4"><c r="A4"><v>61921</v></c></row>"#.to_owned(),
                    ))
                }
                (y + 1).to_string()
            }
            "c" => {
                let mut pos = CellPos::parse(r).ok_or("Bad address")?;
                if pos.row < 3 {
                    continue;
                }
                pos.row += 1;
                pos.to_string()
            }
            _ => continue,
        };
        let attrs: Vec<_> = e
            .attributes
            .iter()
            .map(|a| {
                (
                    a.name.raw,
                    if a.name.raw == "r" {
                        next.as_str()
                    } else {
                        a.value.as_ref()
                    },
                )
            })
            .collect();
        let mut w = XmlWriter::new(f);
        let raw = if e.empty {
            w.empty(e.name.raw, &attrs)
        } else {
            w.start(e.name.raw, &attrs).and_then(|()| w.end(e.name.raw))
        }
        .and_then(|()| w.finish())
        .map_err(|e| format!("{e:?}"))?;
        let start = if e.empty {
            raw
        } else {
            raw[..raw.len() - e.name.raw.len() - 3].to_owned()
        };
        edits.push((n.span.start..n.content_span().start, start));
    }
    let refs: Vec<_> = edits.iter().map(|(r, s)| (r.clone(), s.as_str())).collect();
    let xml = d.replace_spans(&refs, f).map_err(|e| format!("{e:?}"))?;
    change(b, FIRST, &xml.replace("SUM(Q4:Q61)", "SUM(Q5:Q62)"))
}
fn main() -> Result<()> {
    let start = Instant::now();
    let mut args = env::args_os().skip(1);
    let manifest = fs::read(args.next().ok_or("Pass DEV manifest")?)?;
    if Sha256::digest(&manifest).to_string() != MANIFEST {
        return Err("Unknown manifest".into());
    }
    let doc = JsonValue::parse_bytes(&manifest, &mut fuel()).map_err(|e| format!("{e:?}"))?;
    let dev = doc.root().get("dev").ok_or("Missing DEV rows")?;
    let root = fs::canonicalize(args.next().ok_or("Pass staged DEV root")?)?;
    let xlsx = fs::canonicalize(args.next().ok_or("Pass fresh workbook directory")?)?;
    if xlsx.file_name().and_then(|s| s.to_str()) != Some("unfreeze-fresh-xlsx")
        || [&root, &xlsx].iter().any(|p| {
            ["holdout", "sealed"]
                .iter()
                .any(|s| p.to_string_lossy().to_lowercase().contains(s))
        })
    {
        return Err("Unexpected corpus directory".into());
    }
    let mut run = Run::default();
    let rows = [0, 2, 3, 4, 221, 222, 435];
    for i in rows {
        let r = dev.element(i).ok_or("Missing DEV row")?;
        let rel = Path::new(field(r, "docx_rel")?);
        if field(r, "split")? != "dev"
            || !rel.components().all(|c| matches!(c, Component::Normal(_)))
        {
            return Err("Unexpected Word input".into());
        }
        let path = root.join(rel);
        if path.canonicalize()? != path {
            return Err("Linked input".into());
        }
        let bytes = fs::read(path)?;
        if Sha256::digest(&bytes).to_string() != field(r, "docx_sha256")? {
            return Err("Digest mismatch".into());
        }
        run.word(&bytes).map_err(|e| format!("DEV {i} {e}"))?;
    }
    let books = [
        "fresh_007_ca_dof.xlsx",
        "fresh_008_uk_desnz.xlsx",
        "fresh_009_uk_mod.xlsx",
        "fresh_005_ca_dof.xlsx",
    ];
    for file in books {
        let path = xlsx.join(file);
        if path.canonicalize()? != path {
            return Err("Linked workbook".into());
        }
        run.book(&fs::read(path)?, file.starts_with("fresh_007"))
            .map_err(|e| format!("{file} {e}"))?;
    }
    println!(
        "docx={} xlsx={} clean={} conflicts={} false_clean={} false_conflict={} untouched_equal={}/{} formulas_per_order={} fuel_bytes={} fuel_steps={} merge_us={} total_us={}",
        rows.len(),
        books.len(),
        run.clean,
        run.refused,
        run.false_clean,
        run.false_conflict,
        run.records,
        run.records + run.different,
        run.formulas,
        run.bytes,
        run.steps,
        run.merge_us,
        start.elapsed().as_micros()
    );
    Ok(())
}

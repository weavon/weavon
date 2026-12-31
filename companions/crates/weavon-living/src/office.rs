use crate::native::{block_and_run, page_block_and_run};
use crate::*;
use Error::{Ambiguous, Invalid, MissingEvidence};
use std::ops::Range;
use weavon_base::xml::XmlWriter;
use weavon_office_io::zip::Index;
use weavon_opc_kernel::{
    opc::{Package, Target},
    xml_ns::{Kind as XmlKind, Node as XmlNode, XmlDoc},
};
use weavon_xlsx_adapter::{CellPos, Reference, classify};

const X: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const BOOK: &str = "xl/workbook.xml";
fn is(n: &XmlNode<'_>, ns: &str, tag: &str) -> bool {
    n.element().is_some_and(|e| e.is(ns, tag))
}
fn one<T>(mut items: impl Iterator<Item = T>) -> Result<T> {
    let first = items.next().ok_or(MissingEvidence)?;
    if items.next().is_some() {
        return Err(Ambiguous);
    }
    Ok(first)
}
fn text<'a>(doc: &'a XmlDoc<'_>, n: &XmlNode<'_>) -> Result<&'a str> {
    match &one(doc.children(n.id))?.kind {
        XmlKind::Text(v) | XmlKind::Cdata(v) => Ok(v),
        _ => Err(Ambiguous),
    }
}
fn relationship<'a>(pkg: &'a Package, path: &str, id: &str, kind: &str) -> Result<&'a str> {
    match &pkg
        .relationships(Some(path))
        .and_then(|r| r.get(id))
        .filter(|r| r.relationship_type == format!("{R}/{kind}"))
        .ok_or(MissingEvidence)?
        .resolved
    {
        Target::Internal(part) => Ok(part.as_str()),
        _ => Err(MissingEvidence),
    }
}

type Sites<'a> = [(&'a String, &'a Site)];
type Fields = BTreeMap<String, Field>;
struct RunSpan {
    range: Range<usize>,
    space: Option<Range<usize>>,
}
struct Field {
    path: String,
    spans: Vec<RunSpan>,
    raw: String,
    embedded: Option<(String, Site)>,
}
fn run_span(doc: &XmlDoc<'_>, node: &XmlNode<'_>) -> Result<RunSpan> {
    let range = node.content_span();
    let space = if is(node, W, "t") {
        let end = range.start - 1;
        match node
            .element()
            .and_then(|e| e.attr(weavon_opc_kernel::xml_ns::XML, "space"))
        {
            Some("preserve") => None,
            None => Some(end..end),
            Some("default") => {
                let tag = &doc.source()[node.span.start..end];
                let start = node.span.start + tag.find("xml:space").ok_or(Invalid)?;
                let tail = doc.source()[start..end]
                    .split_once('=')
                    .ok_or(Invalid)?
                    .1
                    .trim_start();
                let quote = tail.chars().next().ok_or(Invalid)?;
                let len = tail[1..].find(quote).ok_or(Invalid)? + 2;
                Some(start..end - tail.len() + len)
            }
            _ => return Err(Invalid),
        }
    } else {
        None
    };
    Ok(RunSpan { range, space })
}
fn field(path: &str, doc: &XmlDoc<'_>, node: &XmlNode<'_>, f: &mut Fuel) -> Result<Field> {
    let raw = text(doc, node)?;
    f.reserve(raw.len() + path.len() + 256)?;
    Ok(Field {
        path: path.into(),
        spans: vec![run_span(doc, node)?],
        raw: raw.into(),
        embedded: None,
    })
}
fn run_text<'a>(doc: &'a XmlDoc<'_>, n: &XmlNode<'_>) -> Result<&'a str> {
    let mut children = doc.children(n.id);
    let Some(first) = children.next() else {
        return Ok("");
    };
    if children.next().is_some() {
        return Err(Ambiguous);
    }
    match &first.kind {
        XmlKind::Text(v) | XmlKind::Cdata(v) => Ok(v),
        _ => Err(Ambiguous),
    }
}
fn multi_field(
    path: &str,
    doc: &XmlDoc<'_>,
    nodes: &[&XmlNode<'_>],
    f: &mut Fuel,
) -> Result<Field> {
    if nodes.is_empty() {
        return Err(MissingEvidence);
    }
    let mut raw = String::new();
    let mut spans = Vec::with_capacity(nodes.len());
    for &node in nodes {
        let piece = run_text(doc, node)?;
        f.reserve(piece.len() + 64)?;
        raw.push_str(piece);
        spans.push(run_span(doc, node)?);
    }
    if raw.is_empty() {
        return Err(MissingEvidence);
    }
    f.reserve(path.len() + 256)?;
    Ok(Field {
        path: path.into(),
        spans,
        raw,
        embedded: None,
    })
}

type Bound<'a> = BTreeMap<String, BTreeMap<CellPos, (&'a String, &'a Site)>>;
fn intersects(
    cells: &BTreeMap<CellPos, (&String, &Site)>,
    r: &Reference,
    f: &mut Fuel,
) -> Result<bool> {
    for (pos, _) in cells.range(r.first..=r.last) {
        f.step(1)?;
        if (r.first.column()..=r.last.column()).contains(&pos.column()) {
            return Ok(true);
        }
    }
    Ok(false)
}
fn references(raw: &str, f: &mut Fuel) -> Result<Vec<Reference>> {
    if raw.is_empty() || raw.len() > 8192 {
        return Err(MissingEvidence);
    }
    f.reserve(256 + raw.len() * 128)?;
    f.step(raw.len() * 16)?;
    let profile = classify(raw);
    if profile.precedents.open
        || profile
            .causes
            .iter()
            .any(|c| matches!(c, weavon_xlsx_adapter::UnevaluatedCause::Malformed { .. }))
    {
        return Err(MissingEvidence);
    }
    Ok(profile.precedents.references)
}
fn check_unlisted(raw: &str, tab: &str, bound: &Bound<'_>, f: &mut Fuel) -> Result<()> {
    for r in references(raw, f)? {
        let key = r.sheet.as_deref().map(fold::key);
        if key.is_none() && tab.is_empty() {
            for cells in bound.values() {
                if intersects(cells, &r, f)? {
                    return Err(MissingEvidence);
                }
            }
        } else if let Some(cells) = bound.get(key.as_deref().unwrap_or(tab))
            && intersects(cells, &r, f)?
        {
            return Err(MissingEvidence);
        }
    }
    Ok(())
}

fn workbook(pkg: &Package, sites: &Sites<'_>, f: &mut Fuel) -> Result<Fields> {
    if pkg
        .parts()
        .any(|part| part.name().starts_with("xl/externalLinks/"))
    {
        return Err(MissingEvidence);
    }
    let mut bound = Bound::new();
    for &(id, site) in sites {
        let (tab, cell) = calc::address(site)?;
        if bound
            .entry(fold::key(&tab))
            .or_default()
            .insert(cell.parse().map_err(|_| Invalid)?, (id, site))
            .is_some()
        {
            return Err(Error::Alias);
        }
    }
    let content = pkg
        .part(BOOK)
        .ok_or(MissingEvidence)?
        .read(&mut weavon_office_io::session(f))?;
    let book = content.xml(f)?;
    let mut fields = Fields::new();
    let mut paths = BTreeSet::new();
    let mut tabs = BTreeSet::new();
    for tab in book
        .nodes()
        .iter()
        .filter_map(|n| n.element())
        .filter(|e| e.is(X, "sheet"))
    {
        let name = tab.attr("", "name").ok_or(Invalid)?;
        let key = fold::key(name);
        let path = relationship(
            pkg,
            BOOK,
            tab.attr(R, "id").ok_or(MissingEvidence)?,
            "worksheet",
        )?;
        if !paths.insert(path) || !tabs.insert(key.clone()) {
            return Err(Error::Alias);
        }
        let content = pkg
            .part(path)
            .ok_or(MissingEvidence)?
            .read(&mut weavon_office_io::session(f))?;
        let doc = content.xml(f)?;
        let cells = bound.get(&key);
        for n in doc.nodes().iter().filter(|n| is(n, X, "c")) {
            let el = n.element().ok_or(Invalid)?;
            let pos = el
                .attr("", "r")
                .ok_or(MissingEvidence)?
                .parse::<CellPos>()
                .map_err(|_| Invalid)?;
            let target = cells.and_then(|c| c.get(&pos));
            let mut formulas = doc.children(n.id).filter(|n| is(n, X, "f"));
            let formula = formulas.next();
            if formulas.next().is_some() {
                return Err(Ambiguous);
            }
            if let Some(formula) = formula {
                let spec = formula.element().ok_or(Invalid)?;
                if let Some(range) = spec.attr("", "ref") {
                    let region = one(references(range, f)?.into_iter())?;
                    if region.sheet.is_some() {
                        return Err(Invalid);
                    }
                    if let Some(c) = cells
                        && intersects(c, &region, f)?
                    {
                        return Err(Error::ReadOnly);
                    }
                } else if matches!(spec.attr("", "t"), Some("array" | "dataTable" | "shared")) {
                    return Err(MissingEvidence);
                }
                if target.is_none() {
                    check_unlisted(text(&doc, formula)?, &key, &bound, f)?;
                }
            }
            let Some(&(id, site)) = target else { continue };
            if !matches!(el.attr("", "t"), None | Some("n")) {
                return Err(Invalid);
            }
            match (&site.kind, formula) {
                (Kind::Formula(raw), Some(n))
                    if n.element().is_some_and(|e| e.attributes.is_empty())
                        && text(&doc, n)? == raw => {}
                (Kind::XlsxCell | Kind::WorkbookImport, None) => {}
                _ => return Err(Error::Reanalyze),
            }
            let mut values = doc.children(n.id).filter(|n| is(n, X, "v"));
            let first = values.next();
            if values.next().is_some() {
                return Err(Ambiguous);
            }
            let value =
                if formula.is_some() && first.is_none_or(|v| doc.children(v.id).next().is_none()) {
                    Field {
                        path: path.into(),
                        spans: vec![RunSpan {
                            range: n.content_span(),
                            space: None,
                        }],
                        raw: String::new(),
                        embedded: None,
                    }
                } else {
                    field(path, &doc, first.ok_or(MissingEvidence)?, f)?
                };
            if fields.insert(id.clone(), value).is_some() {
                return Err(Ambiguous);
            }
        }
    }
    for part in pkg.parts().filter(|p| {
        p.content_type.ends_with(".drawingml.chart+xml")
            || (p.name().starts_with("xl/charts/") && p.name().ends_with(".xml"))
    }) {
        let content = part.read(&mut weavon_office_io::session(f))?;
        let doc = content.xml(f)?;
        for n in doc.nodes().iter().filter(|n| is(n, C, "f")) {
            check_unlisted(text(&doc, n)?, "", &bound, f)?;
        }
    }
    if fields.len() != sites.len() {
        return Err(MissingEvidence);
    }
    Ok(fields)
}

fn word(pkg: &Package, sites: &Sites<'_>, f: &mut Fuel) -> Result<Fields> {
    for part in pkg
        .parts()
        .filter(|p| p.content_type.ends_with(".drawingml.chart+xml"))
    {
        let content = part.read(&mut weavon_office_io::session(f))?;
        if content.xml(f)?.nodes().iter().any(|n| is(n, C, "f")) {
            return Err(MissingEvidence);
        }
    }
    let path = "word/document.xml";
    let content = pkg
        .part(path)
        .ok_or(MissingEvidence)?
        .read(&mut weavon_office_io::session(f))?;
    let doc = content.xml(f)?;
    let paragraphs: Vec<_> = doc.nodes().iter().filter(|n| is(n, W, "p")).collect();
    let mut fields = Fields::new();
    for &(id, site) in sites {
        let (block_idx, run_idx) = block_and_run(site)?;
        let p = paragraphs.get(block_idx).ok_or(MissingEvidence)?;
        if site.kind == Kind::DocxTableCell
            && !p
                .parent
                .and_then(|id| doc.node(id))
                .is_some_and(|n| is(n, W, "tc"))
        {
            return Err(MissingEvidence);
        }
        let mut runs: Vec<Vec<&XmlNode<'_>>> = Vec::new();
        let mut total_t = 0usize;
        for n in doc.children(p.id).filter(|n| n.element().is_some()) {
            if is(n, W, "pPr")
                || is(n, W, "proofErr")
                || is(n, W, "bookmarkStart")
                || is(n, W, "bookmarkEnd")
            {
                continue;
            }
            if !is(n, W, "r") {
                return Err(Ambiguous);
            }
            let mut run_ts = Vec::new();
            for child in doc.children(n.id).filter(|n| n.element().is_some()) {
                if is(child, W, "rPr") {
                    if doc.subtree(child.id).iter().any(|v| {
                        ["vanish", "webHidden", "specVanish"]
                            .iter()
                            .any(|tag| is(v, W, tag))
                    }) {
                        return Err(MissingEvidence);
                    }
                } else if is(child, W, "t") {
                    run_ts.push(child);
                } else {
                    return Err(Ambiguous);
                }
            }
            if !run_ts.is_empty() {
                total_t += run_ts.len();
                runs.push(run_ts);
            }
        }
        if doc.subtree(p.id).iter().filter(|n| is(n, W, "t")).count() != total_t {
            return Err(Ambiguous);
        }
        let resolved = if let Some(target_run) = run_idx {
            let run_ts = runs.get(target_run).ok_or(MissingEvidence)?;
            if run_ts.len() != 1 {
                return Err(Ambiguous);
            }
            field(path, &doc, run_ts[0], f)?
        } else {
            let all_ts: Vec<_> = runs.into_iter().flatten().collect();
            if all_ts.is_empty() {
                return Err(MissingEvidence);
            }
            if all_ts.len() == 1 {
                field(path, &doc, all_ts[0], f)?
            } else {
                let candidate = multi_field(path, &doc, &all_ts, f)?;
                if site.kind.numeric() && number::printed(&candidate.raw, site).is_err() {
                    return Err(Ambiguous);
                }
                candidate
            }
        };
        fields.insert(id.clone(), resolved);
    }
    Ok(fields)
}

const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
fn presentation(pkg: &Package, sites: &Sites<'_>, f: &mut Fuel) -> Result<Fields> {
    let pres = "ppt/presentation.xml";
    let content = pkg
        .part(pres)
        .ok_or(MissingEvidence)?
        .read(&mut weavon_office_io::session(f))?;
    let doc = content.xml(f)?;
    let mut slides = BTreeMap::<usize, Vec<_>>::new();
    for &(id, site) in sites {
        let (page, block, run) = page_block_and_run(site)?;
        slides.entry(page).or_default().push((block, run, id, site));
    }
    let mut fields = Fields::new();
    let mut plotted = BTreeMap::<&str, Bound<'_>>::new();
    let mut unlinked_chart_cells = Vec::<(&str, String, CellPos)>::new();
    let mut labels = Vec::new();
    let mut charts = BTreeMap::<&str, BTreeMap<(u32, u32), _>>::new();
    let mut visited = BTreeSet::new();
    for (page, slide) in doc
        .nodes()
        .iter()
        .filter_map(|n| n.element())
        .filter(|e| e.is(P, "sldId"))
        .enumerate()
    {
        let path = relationship(
            pkg,
            pres,
            slide.attr(R, "id").ok_or(MissingEvidence)?,
            "slide",
        )?;
        if !visited.insert(path) {
            return Err(Error::Alias);
        }
        let content = pkg
            .part(path)
            .ok_or(MissingEvidence)?
            .read(&mut weavon_office_io::session(f))?;
        let doc = content.xml(f)?;
        let blocks: Vec<_> = doc
            .nodes()
            .iter()
            .filter(|n| is(n, P, "graphicFrame") || is(n, P, "sp") || is(n, P, "pic"))
            .collect();
        for (i, run_idx, id, site) in slides.remove(&page).unwrap_or_default() {
            let block = blocks.get(i).ok_or(MissingEvidence)?;
            let contents = doc.subtree(block.id);
            if let Kind::PptxChartPoint { series, point } = site.kind {
                if run_idx.is_some() {
                    return Err(Invalid);
                }
                let chart = one(contents.iter().filter(|n| is(n, C, "chart")))?;
                let rel = chart
                    .element()
                    .and_then(|e| e.attr(R, "id"))
                    .ok_or(MissingEvidence)?;
                let name = relationship(pkg, path, rel, "chart")?;
                if charts
                    .entry(name)
                    .or_default()
                    .insert((series, point), (id, site))
                    .is_some()
                {
                    return Err(Error::Alias);
                }
            } else {
                if contents.iter().any(|n| is(n, A, "fld")) {
                    return Err(Ambiguous);
                }
                let paras: Vec<_> = contents
                    .iter()
                    .filter(|n| is(n, A, "p") && doc.subtree(n.id).iter().any(|c| is(c, A, "t")))
                    .collect();
                let para = one(paras.into_iter())?;
                let mut runs: Vec<Vec<&XmlNode<'_>>> = Vec::new();
                let mut total_t = 0usize;
                for n in doc.children(para.id).filter(|n| n.element().is_some()) {
                    if is(n, A, "pPr") || is(n, A, "endParaRPr") {
                        continue;
                    }
                    if !is(n, A, "r") {
                        return Err(Ambiguous);
                    }
                    let mut run_ts = Vec::new();
                    for child in doc.children(n.id).filter(|n| n.element().is_some()) {
                        if is(child, A, "rPr") {
                            continue;
                        }
                        if is(child, A, "t") {
                            run_ts.push(child);
                        } else {
                            return Err(Ambiguous);
                        }
                    }
                    if !run_ts.is_empty() {
                        total_t += run_ts.len();
                        runs.push(run_ts);
                    }
                }
                if contents.iter().filter(|n| is(n, A, "t")).count() != total_t {
                    return Err(Ambiguous);
                }
                let resolved = if let Some(target_run) = run_idx {
                    let run_ts = runs.get(target_run).ok_or(MissingEvidence)?;
                    if run_ts.len() != 1 {
                        return Err(Ambiguous);
                    }
                    field(path, &doc, run_ts[0], f)?
                } else {
                    let all_ts: Vec<_> = runs.into_iter().flatten().collect();
                    if all_ts.is_empty() {
                        return Err(MissingEvidence);
                    }
                    if all_ts.len() == 1 {
                        field(path, &doc, all_ts[0], f)?
                    } else {
                        let candidate = multi_field(path, &doc, &all_ts, f)?;
                        if site.kind.numeric() && number::printed(&candidate.raw, site).is_err() {
                            return Err(Ambiguous);
                        }
                        candidate
                    }
                };
                fields.insert(id.clone(), resolved);
            }
        }
    }
    if !slides.is_empty() {
        return Err(MissingEvidence);
    }
    for part in pkg.parts().filter(|p| {
        p.content_type.ends_with(".drawingml.chart+xml")
            || (p.name().starts_with("ppt/charts/") && p.name().ends_with(".xml"))
    }) {
        let path = part.name();
        let content = part.read(&mut weavon_office_io::session(f))?;
        let doc = content.xml(f)?;
        let mut points = charts.remove(path).unwrap_or_default();
        let mut checked = BTreeSet::new();
        let mut sources = doc.nodes().iter().filter(|n| is(n, C, "externalData"));
        let external = sources.next();
        if sources.next().is_some() {
            return Err(Ambiguous);
        }
        let book = external
            .map(|n| {
                let rel = n
                    .element()
                    .and_then(|e| e.attr(R, "id"))
                    .ok_or(MissingEvidence)?;
                relationship(pkg, path, rel, "package")
            })
            .transpose()?;
        for ser in doc.nodes().iter().filter(|n| is(n, C, "ser")) {
            let idx = one(doc.children(ser.id).filter(|n| is(n, C, "idx")))?;
            let index = |n: &XmlNode<'_>| {
                n.element()
                    .and_then(|e| e.attr("", "val"))
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or(Invalid)
            };
            let series = index(idx)?;
            let values = one(doc
                .children(ser.id)
                .filter(|n| is(n, C, "val") || is(n, C, "yVal")))?;
            let data = doc.subtree(values.id);
            let link = if data.iter().any(|n| is(n, C, "numRef")) {
                let book = book.ok_or(MissingEvidence)?;
                let formula = one(data.iter().filter(|n| is(n, C, "f")))?;
                checked.insert(formula.id);
                let r = one(references(text(&doc, formula)?, f)?.into_iter())?;
                if r.first.column() != r.last.column() && r.first.row() != r.last.row() {
                    return Err(MissingEvidence);
                }
                Some((book, r))
            } else {
                if !data.iter().any(|n| is(n, C, "numLit")) {
                    return Err(MissingEvidence);
                }
                None
            };
            let mut seen = BTreeSet::new();
            let mut linked_in_series = 0usize;
            fn cell_for(r: &Reference, i: u32) -> Result<(&str, CellPos)> {
                let tab = r.sheet.as_deref().ok_or(MissingEvidence)?;
                let (row, col) = (r.first.row(), r.first.column());
                let cell = if col == r.last.column() && i <= r.last.row() - row {
                    CellPos::new(row + i, col)
                } else if row == r.last.row() && i <= r.last.column() - col {
                    CellPos::new(row, col + i)
                } else {
                    None
                }
                .ok_or(MissingEvidence)?;
                Ok((tab, cell))
            }
            for pt in data.iter().filter(|n| is(n, C, "pt")) {
                let i = pt
                    .element()
                    .and_then(|e| e.attr("", "idx"))
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or(Invalid)?;
                if !seen.insert(i) {
                    return Err(Ambiguous);
                }
                let Some((id, site)) = points.remove(&(series, i)) else {
                    if let Some((book, r)) = &link {
                        let (tab, cell) = cell_for(r, i)?;
                        unlinked_chart_cells.push((book, fold::key(tab), cell));
                    }
                    continue;
                };
                linked_in_series += 1;
                let v = one(doc.children(pt.id).filter(|n| is(n, C, "v")))?;
                let mut item = field(path, &doc, v, f)?;
                if let Some((book, r)) = &link {
                    let (tab, cell) = cell_for(r, i)?;
                    let sheet = tab.replace('%', "%25").replace('#', "%23");
                    plotted
                        .entry(book)
                        .or_default()
                        .entry(fold::key(tab))
                        .or_default()
                        .insert(cell, (id, site));
                    let target = Site {
                        kind: Kind::WorkbookImport,
                        locator: format!("embedded.xlsx#{sheet}/{cell}"),
                        ..site.clone()
                    };
                    item.embedded = Some((book.to_string(), target));
                }
                fields.insert(id.clone(), item);
            }
            if let Some((_, r)) = link {
                if linked_in_series == 0 {
                    return Err(MissingEvidence);
                }
                if seen.len()
                    != 1 + (r.last.row() - r.first.row() + r.last.column() - r.first.column())
                        as usize
                {
                    return Err(MissingEvidence);
                }
            }
        }
        if !points.is_empty() {
            return Err(MissingEvidence);
        }
        for n in doc
            .nodes()
            .iter()
            .filter(|n| is(n, C, "f") && !checked.contains(&n.id))
        {
            let parent = n.parent.and_then(|id| doc.node(id)).ok_or(Invalid)?;
            let label = parent.parent.and_then(|id| doc.node(id)).ok_or(Invalid)?;
            if !(is(label, C, "tx") || is(label, C, "cat")) {
                return Err(MissingEvidence);
            }
            let raw = text(&doc, n)?;
            f.reserve(raw.len() + 64)?;
            labels.push((book, raw.to_owned()));
        }
    }
    let empty = Bound::new();
    for (book, tab, cell) in unlinked_chart_cells {
        if plotted
            .get(book)
            .and_then(|tabs| tabs.get(&tab))
            .is_some_and(|cells| cells.contains_key(&cell))
        {
            return Err(MissingEvidence);
        }
    }
    for (book, raw) in labels {
        let bound = book.and_then(|path| plotted.get(path)).unwrap_or(&empty);
        check_unlisted(&raw, "", bound, f)?;
    }
    if !charts.is_empty() || fields.len() != sites.len() {
        return Err(MissingEvidence);
    }
    Ok(fields)
}
fn resolve(pkg: &Package, file: &str, sites: &Sites<'_>, f: &mut Fuel) -> Result<Fields> {
    f.reserve(sites.len() * 1024)?;
    match file.rsplit_once('.').ok_or(Invalid)?.1 {
        "xlsx" => workbook(pkg, sites, f),
        "docx" => word(pkg, sites, f),
        "pptx" => presentation(pkg, sites, f),
        _ => Err(Invalid),
    }
}
fn nested(fields: &Fields) -> BTreeMap<&str, Vec<(&String, &Site)>> {
    let mut books = BTreeMap::<&str, Vec<_>>::new();
    for (id, item) in fields {
        if let Some((name, site)) = &item.embedded {
            books.entry(name).or_default().push((id, site))
        }
    }
    books
}

pub(crate) fn read(
    rev: Revision<'_>,
    bytes: &[u8],
    sites: &Sites<'_>,
    host: &mut dyn Host,
    inv: &mut Inventory,
    f: &mut Fuel,
) -> Result<()> {
    let pkg = Package::open(bytes, &mut weavon_office_io::session(f))?;
    let fields = resolve(&pkg, rev.source_id, sites, f)?;
    let mut seen = BTreeSet::new();
    let mut caches = Vec::new();
    for &(id, site) in sites {
        let item = fields.get(id).ok_or(MissingEvidence)?;
        for span in &item.spans {
            if !seen.insert((&item.path, span.range.start)) {
                return Err(Error::Alias);
            }
        }
        let raw = &item.raw;
        if matches!(
            site.kind,
            Kind::XlsxCell | Kind::Formula(_) | Kind::WorkbookImport | Kind::PptxChartPoint { .. }
        ) {
            let value = match number::stored(raw, site.scale) {
                Ok(x) => {
                    inv.raw_text.insert(id.clone(), raw.clone());
                    Value::Number(x)
                }
                Err(_) if raw.is_empty() && matches!(site.kind, Kind::Formula(_)) => {
                    inv.uncached_formulas.insert(id.clone());
                    Value::Unavailable
                }
                Err(Error::Unrepresentable) if matches!(site.kind, Kind::Formula(_)) => {
                    caches.push((id, raw.as_str()));
                    Value::Unavailable
                }
                Err(e) => return Err(e),
            };
            inv.nodes.insert(
                id.clone(),
                Node {
                    site: site.clone(),
                    value,
                },
            );
        } else {
            inv.read_text(id, site, raw, host, f)?;
            if site.kind == Kind::DocxTableCell
                && let Value::Number(x) = inv.nodes[id].value
            {
                bind::printed_table(rev, id, site, raw, x, f)?;
            }
        }
    }
    if !caches.is_empty() {
        calc::read_caches(sites, &caches, inv, f)?;
    }
    for (path, sites) in nested(&fields) {
        let content = pkg
            .part(path)
            .ok_or(MissingEvidence)?
            .read(&mut weavon_office_io::session(f))?;
        let sub = Package::open(&content[..], &mut weavon_office_io::session(f))?;
        let cells = workbook(&sub, &sites, f)?;
        for (id, site) in sites {
            if Value::Number(number::stored(&cells[id].raw, site.scale)?) != inv.nodes[id].value {
                return Err(Error::Reanalyze);
            }
        }
    }
    Ok(())
}
fn escape(raw: &str, f: &mut Fuel) -> Result<String> {
    let mut xml = XmlWriter::new(f);
    xml.start("t", &[]).map_err(|_| Invalid)?;
    xml.text(raw).map_err(|_| Invalid)?;
    xml.end("t").map_err(|_| Invalid)?;
    let full = xml.finish().map_err(|_| Invalid)?;
    Ok(full[3..full.len() - 4].to_owned())
}
type Edits = BTreeMap<String, Vec<(Range<usize>, String)>>;
fn apply(
    bytes: &[u8],
    mut pkg: Package,
    edits: Edits,
    books: BTreeMap<String, Vec<u8>>,
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    for (name, mut spans) in edits.iter().map(|(name, spans)| {
        (
            name,
            spans
                .iter()
                .map(|(r, v)| (r.clone(), v.as_str()))
                .collect::<Vec<_>>(),
        )
    }) {
        spans.sort_by_key(|(r, _)| r.start);
        pkg.edit_xml(name, &spans, &mut weavon_office_io::session(f))?;
    }
    for (name, new) in &books {
        pkg.replace_parts(&[(name, new)], &mut weavon_office_io::session(f))?;
    }
    let out = pkg.write_bytes(&mut weavon_office_io::session(f))?;
    let old = Index::open(bytes, f)?;
    let new = Index::open(&out, f)?;
    for name in old.names() {
        if !edits.contains_key(name)
            && !books.contains_key(name)
            && old.local_record(name) != new.local_record(name)
        {
            return Err(Error::Readback);
        }
    }
    Ok(out)
}
pub(crate) fn write(bytes: &[u8], p: &Projection<'_>, f: &mut Fuel) -> Result<Vec<u8>> {
    let pkg = Package::open(bytes, &mut weavon_office_io::session(f))?;
    let sites: Vec<_> = p
        .after
        .iter()
        .filter(|(_, n)| n.site.file() == p.file)
        .map(|(id, n)| (id, &n.site))
        .collect();
    let fields = resolve(&pkg, p.file, &sites, f)?;
    let mut edits = Edits::new();
    for (id, item) in &fields {
        if p.after[id] == p.before[id] {
            continue;
        }
        let new = p.replacement(id)?;
        let spans = edits.entry(item.path.clone()).or_default();
        let first = item.spans.first().ok_or(MissingEvidence)?;
        if let Some(range) = &first.space
            && new.trim() != new
        {
            spans.push((range.clone(), r#" xml:space="preserve""#.into()));
        }
        spans.push((first.range.clone(), escape(&new, f)?));
        for tail in &item.spans[1..] {
            spans.push((tail.range.clone(), String::new()));
        }
    }
    let mut books = BTreeMap::new();
    for (path, sites) in nested(&fields) {
        let content = pkg
            .part(path)
            .ok_or(MissingEvidence)?
            .read(&mut weavon_office_io::session(f))?;
        let bytes = &*content;
        let book = Package::open(bytes, &mut weavon_office_io::session(f))?;
        let cells = workbook(&book, &sites, f)?;
        let mut patches = Edits::new();
        for (id, item) in cells {
            if p.after[&id] != p.before[&id] {
                let first = item.spans.first().ok_or(MissingEvidence)?;
                patches
                    .entry(item.path)
                    .or_default()
                    .push((first.range.clone(), p.replacement(&id)?));
            }
        }
        if !patches.is_empty() {
            books.insert(
                path.to_string(),
                apply(bytes, book, patches, BTreeMap::new(), f)?,
            );
        }
    }
    apply(bytes, pkg, edits, books, f)
}

/// Extract non-empty private strings (longer than 6 non-whitespace chars) from
/// PPTX speaker notes (`ppt/notesSlides/*.xml`) and hidden slides (`show="0"`).
pub fn pptx_private_texts(pptx_bytes: &[u8], f: &mut Fuel) -> Result<Vec<String>> {
    let pkg = Package::open(pptx_bytes, &mut weavon_office_io::session(f))?;
    let mut found = BTreeSet::new();
    let collect = |doc: &XmlDoc<'_>, found: &mut BTreeSet<String>, f: &mut Fuel| -> Result<()> {
        for p in doc.nodes().iter().filter(|n| is(n, A, "p")) {
            let mut line = String::new();
            for t in doc.subtree(p.id).iter().filter(|n| is(n, A, "t")) {
                if let Ok(piece) = text(doc, t) {
                    line.push_str(piece);
                }
            }
            let trimmed = line.trim();
            if trimmed.chars().filter(|c| !c.is_whitespace()).count() > 6 {
                f.reserve(trimmed.len() + 32)?;
                found.insert(trimmed.to_owned());
            }
        }
        Ok(())
    };
    for part in pkg.parts() {
        let name = part.name();
        if name.starts_with("ppt/notesSlides/") && name.ends_with(".xml") {
            let content = part.read(&mut weavon_office_io::session(f))?;
            let doc = content.xml(f)?;
            collect(&doc, &mut found, f)?;
        } else if name.starts_with("ppt/slides/") && name.ends_with(".xml") {
            let content = part.read(&mut weavon_office_io::session(f))?;
            let doc = content.xml(f)?;
            let hidden = doc.nodes().iter().any(|n| {
                is(n, P, "sld") && n.element().and_then(|e| e.attr("", "show")) == Some("0")
            });
            if hidden {
                collect(&doc, &mut found, f)?;
            }
        }
    }
    Ok(found.into_iter().collect())
}

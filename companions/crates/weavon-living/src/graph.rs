use crate::*;
use Error::Invalid;
use weavon_resolve::{Locator, Part};

pub(crate) fn item(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:/-".contains(&c))
}
pub(crate) fn file_id(s: &str) -> bool {
    s.rsplit_once('.').is_some_and(|(base, ext)| {
        base.len() <= 120
            && item(base)
            && !base.contains([':', '/'])
            && matches!(
                ext,
                "docx" | "pptx" | "xlsx" | "tex" | "pdf" | "xhtml" | "md"
            )
    })
}

pub(crate) fn sites(nodes: &Nodes, f: &mut Fuel) -> Result<()> {
    if nodes.is_empty() || nodes.len() > 100_000 {
        return Err(Invalid);
    }
    f.reserve(nodes.len() * 4096)?;
    let mut keys = BTreeSet::new();
    let mut sites = BTreeSet::new();
    let mut ancestors = BTreeSet::new();
    for (id, node) in nodes {
        let s = &node.site;
        let loc = s.locator.as_str();
        if !item(id)
            || loc.len() > 1024
            || loc.chars().count() > 256
            || !file_id(s.file())
            || !(-30..=30).contains(&s.scale)
            || (s.kind.numeric() && !item(&s.unit_id))
        {
            return Err(Invalid);
        }
        f.step(64 + loc.len() * 4)?;
        let (base_loc, run) = native::split_run(loc)?;
        let at: Locator = base_loc.parse().map_err(|_| Invalid)?;
        let (_, base_part) = base_loc.split_once('#').ok_or(Invalid)?;
        let ext = s.file().rsplit_once('.').ok_or(Invalid)?.1;
        let valid = match &s.kind {
            Kind::XlsxCell | Kind::WorkbookImport | Kind::Formula(_) => ext == "xlsx",
            Kind::IxbrlFact => ext == "xhtml",
            Kind::PptxChartPoint { .. } => ext == "pptx",
            Kind::DocxTableCell => ext == "docx",
            Kind::TexMacroOrValue => matches!(ext, "tex" | "md"),
            Kind::PdfExtractedValue => ext == "pdf",
            _ => matches!(ext, "docx" | "tex" | "pptx" | "pdf" | "md"),
        };
        if !valid
            || matches!(at.part(), Part::Range(..))
            || (ext == "xlsx") != matches!(at.part(), Part::Cell(..))
            || (run.is_some()
                && (!matches!(ext, "docx" | "pptx")
                    || matches!(s.kind, Kind::PptxChartPoint { .. })
                    || !matches!(at.part(), Part::Block(_) | Part::PageBlock(_, _))))
        {
            return Err(Invalid);
        }
        if ext != "xlsx" {
            if at.to_string() != base_loc {
                return Err(Invalid);
            }
            for (p, _) in base_part.match_indices(['.', '/']) {
                ancestors.insert(base_loc[..base_loc.len() - base_part.len() + p].to_owned());
            }
        }
        let index = match s.kind {
            Kind::PptxChartPoint { series, point } => Some((series, point)),
            _ => None,
        };
        let key = match at.part() {
            Part::Cell(..) => fold::key(&at.to_string()),
            Part::Block(i) => {
                ancestors.insert(format!("{}#p1", s.file()));
                if let Some(r) = run {
                    ancestors.insert(format!("{}#p1/b{i}", s.file()));
                    format!("{}#p1/b{i}/r{}", s.file(), r + 1)
                } else {
                    format!("{}#p1/b{i}", s.file())
                }
            }
            Part::PageBlock(p, i) => {
                if let Some(r) = run {
                    ancestors.insert(format!("{}#p{p}/b{i}", s.file()));
                    format!("{}#p{p}/b{i}/r{}", s.file(), r + 1)
                } else {
                    base_loc.to_owned()
                }
            }
            _ => base_loc.to_owned(),
        };
        if !keys.insert((key.clone(), index))
            || (index.is_some() && keys.contains(&(key.clone(), None)))
            || (!sites.insert(key) && index.is_none())
        {
            return Err(Error::Alias);
        }
        match &node.value {
            Value::Number(_) if s.kind.numeric() => {}
            Value::Claim { text, .. }
                if s.kind == Kind::DocxProseClaim && !text.trim().is_empty() => {}
            Value::Citation { text, .. } if s.kind == Kind::Citation && !text.trim().is_empty() => {
            }
            Value::Test(_) if s.kind == Kind::StatisticalAssertion => {}
            Value::Unavailable
                if !s.kind.root() && (s.kind.numeric() || s.kind == Kind::StatisticalAssertion) => {
            }
            _ => return Err(Invalid),
        }
        match &node.value {
            Value::Claim { text, .. } | Value::Citation { text, .. } => {
                f.reserve(text.len() * 2)?;
                f.step(text.len())?
            }
            _ => {}
        }
        if let Kind::Formula(raw) = &s.kind {
            if raw.is_empty() || raw.len() > 8192 {
                return Err(Invalid);
            }
            f.reserve(raw.len() * 128)?;
            f.step(raw.len() * 8)?;
        }
    }
    if !ancestors.is_disjoint(&sites) {
        return Err(Error::Alias);
    }
    Ok(())
}

type Edges<'a> = BTreeMap<&'a str, &'a Edge>;

fn validate_edge(nodes: &Nodes, e: &Edge) -> Result<()> {
    let s = &nodes.get(&e.target).ok_or(Invalid)?.site;
    let n = e.inputs.len();
    let ok = match e.rule {
        Rule::Sum => n > 0 && matches!(s.kind, Kind::Formula(_)),
        Rule::Difference | Rule::Ratio => n == 2 && matches!(s.kind, Kind::Formula(_)),
        Rule::Unsupported => matches!(s.kind, Kind::Formula(_)),
        Rule::Copy => {
            n == 1
                && matches!(
                    s.kind,
                    Kind::WorkbookImport
                        | Kind::DocxTableCell
                        | Kind::TexMacroOrValue
                        | Kind::PdfExtractedValue
                )
        }
        Rule::Rounded {
            precision,
            display_scale_pow10,
            ..
        } => {
            n == 1
                && precision <= 30
                && (-30..=30).contains(&display_scale_pow10)
                && s.scale == display_scale_pow10 - precision as i8
                && matches!(
                    s.kind,
                    Kind::DocxTableCell | Kind::TexMacroOrValue | Kind::PdfExtractedValue
                )
        }
        Rule::Plot => n == 1 && matches!(s.kind, Kind::PptxChartPoint { .. }),
        Rule::SignTest => (1..=120).contains(&n) && s.kind == Kind::StatisticalAssertion,
        Rule::Describes => n == 1 && s.kind == Kind::DocxProseClaim,
        Rule::Cites => n == 1 && s.kind == Kind::Citation,
    };
    let formula = matches!(s.kind, Kind::Formula(_));
    if !ok || formula != matches!(e.authority, Authority::Formula) {
        return Err(Invalid);
    }
    if let Authority::Confirmed { reviewer } = &e.authority
        && !item(reviewer)
    {
        return Err(Invalid);
    }
    if let Authority::History(h) = &e.authority
        && (!h.matches(e)
            || (matches!(e.rule, Rule::Copy | Rule::Rounded { .. })
                && nodes
                    .get(&e.inputs[0])
                    .is_none_or(|node| node.site.file() != s.file())))
    {
        return Err(Error::MissingEvidence);
    }
    let mut seen = BTreeSet::new();
    for id in &e.inputs {
        let src = &nodes.get(id).ok_or(Invalid)?.site;
        if !seen.insert(id) {
            return Err(Invalid);
        }
        if matches!(e.rule, Rule::Describes | Rule::Cites) {
            if !src.kind.numeric() && src.kind != Kind::StatisticalAssertion {
                return Err(Invalid);
            }
            continue;
        }
        if !src.kind.numeric()
            || (formula
                && (src.file() != s.file()
                    || !matches!(
                        src.kind,
                        Kind::XlsxCell | Kind::WorkbookImport | Kind::Formula(_)
                    )))
        {
            return Err(Invalid);
        }
        let first = &nodes[&e.inputs[0]].site;
        let valid = match e.rule {
            Rule::Unsupported => true,
            Rule::Ratio => s.unit_id == "ratio" && src.unit_id == first.unit_id,
            Rule::Rounded { .. } => s.unit_id == src.unit_id,
            Rule::SignTest => {
                src.unit_id == first.unit_id && src.scale == first.scale && src.scale == s.scale
            }
            _ => s.unit_id == src.unit_id && s.scale == src.scale,
        };
        if !valid {
            return Err(Invalid);
        }
    }
    Ok(())
}

fn order(nodes: &Nodes, edges: &Edges<'_>, f: &mut Fuel) -> Result<Vec<String>> {
    let mut ready = BTreeSet::new();
    let mut degree = BTreeMap::new();
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (id, node) in nodes {
        let count = match edges.get(id.as_str()) {
            None if node.site.kind.root() => 0,
            Some(e) if !node.site.kind.root() => e.inputs.len(),
            _ => return Err(Invalid),
        };
        degree.insert(id.as_str(), count);
        if count == 0 {
            ready.insert(id.as_str());
        }
    }
    for e in edges.values() {
        validate_edge(nodes, e)?;
        for src in &e.inputs {
            children.entry(src).or_default().push(&e.target)
        }
    }
    let mut result = Vec::with_capacity(nodes.len());
    while let Some(id) = ready.pop_first() {
        f.step(1)?;
        result.push(id.to_owned());
        if let Some(list) = children.get(id) {
            for c in list {
                let d = degree.get_mut(c).ok_or(Invalid)?;
                *d -= 1;
                if *d == 0 {
                    ready.insert(*c);
                }
            }
        }
    }
    if result.len() != nodes.len() {
        let mut id = degree
            .iter()
            .find(|(_, v)| **v > 0)
            .ok_or(Invalid)?
            .0
            .to_owned();
        let mut indices = BTreeMap::new();
        let mut cycle = Vec::new();
        loop {
            f.step(1)?;
            if let Some(start) = indices.insert(id, cycle.len()) {
                cycle.push(id.to_owned());
                cycle.drain(..start);
                cycle.reverse();
                return Err(Error::Cycle(cycle));
            }
            cycle.push(id.to_owned());
            id = edges[id]
                .inputs
                .iter()
                .find(|k| degree[k.as_str()] > 0)
                .ok_or(Invalid)?;
        }
    }
    Ok(result)
}

fn independent(edge: &Edge, edges: &Edges<'_>, f: &mut Fuel) -> Result<()> {
    let mut roots = BTreeSet::new();
    for observation in &edge.inputs {
        let mut pending = vec![observation];
        let mut visited = BTreeSet::new();
        while let Some(id) = pending.pop() {
            f.step(64)?;
            if !visited.insert(id) {
                continue;
            }
            f.reserve(64)?;
            if let Some(e) = edges.get(id.as_str()) {
                f.reserve(e.inputs.len() * 16)?;
                pending.extend(&e.inputs);
            } else if !roots.insert(id) {
                return Err(Error::SharedRoot(id.clone()));
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluation {
    pub before: Nodes,
    pub after: Nodes,
    pub alerts: Alerts,
    pub evaluation_order: Vec<String>,
}

pub(crate) fn compute(e: &Edge, nodes: &Nodes, f: &mut Fuel) -> Result<Value> {
    let xs = e
        .inputs
        .iter()
        .map(|k| match nodes[k].value {
            Value::Number(x) => Ok(x),
            _ => Err(Invalid),
        })
        .collect::<Result<Vec<_>>>()?;
    let target = &nodes[&e.target].site;
    let s = nodes[&e.inputs[0]].site.scale;
    Ok(Value::Number(match e.rule {
        Rule::Sum => exact::sum(&xs)?,
        Rule::Difference => xs[0].checked_sub(xs[1]).ok_or(Error::Unrepresentable)?,
        Rule::Ratio => ratio(
            xs[0],
            xs[1],
            i16::from(s) - i16::from(nodes[&e.inputs[1]].site.scale) - i16::from(target.scale),
        )?,
        Rule::Rounded { tie_rule, .. } => rounded(xs[0], s, target.scale, tie_rule)?,
        Rule::Copy | Rule::Plot => xs[0],
        Rule::SignTest => {
            return Ok(paired_sign_95(&xs, f)?.map_or(Value::Unavailable, Value::Test));
        }
        _ => return Err(Invalid),
    }))
}
fn interpretation(value: &Value) -> Result<(Direction, bool)> {
    match value {
        Value::Number(x) => Ok((
            match x.signum() {
                1 => Direction::Up,
                -1 => Direction::Down,
                _ => Direction::Flat,
            },
            false,
        )),
        Value::Test(t) => Ok((t.direction, t.significant)),
        _ => Err(Invalid),
    }
}
fn text_alerts(
    before: &Value,
    after: &Value,
    old: &Node,
    new: &Node,
    mut alert: impl FnMut(Alert),
) -> Result<()> {
    match (before, after) {
        (Value::Citation { .. }, Value::Citation { .. }) => {
            if old.value != new.value || before != after {
                alert(Alert::CitationReview)
            }
        }
        (
            Value::Claim {
                text: a,
                direction: base,
                claims_significance: claimed,
            },
            Value::Claim {
                text: b,
                direction,
                claims_significance,
            },
        ) => {
            if old.value != new.value {
                let mentions = number::restatements(a, old);
                if mentions > 0
                    && (number::restatements(b, old) != 0
                        || number::restatements(b, new) < mentions)
                {
                    return Err(Error::Reanalyze);
                }
            }
            let (prev, sig) = interpretation(&old.value)?;
            if prev != *base || (*claimed && !sig) || (a == b && before != after) {
                return Err(Error::Reanalyze);
            }
            let (current, significant) = interpretation(&new.value)?;
            if prev != current {
                alert(Alert::DirectionFlip)
            }
            if a != b {
                alert(Alert::TextReview)
            }
            if *direction != current {
                alert(Alert::ProseMismatch)
            }
            if *claims_significance && !significant {
                alert(Alert::SignificanceMismatch)
            }
        }
        _ => return Err(Invalid),
    }
    Ok(())
}

pub(crate) fn supports(e: &Edge, nodes: &Nodes, f: &mut Fuel) -> Result<bool> {
    let v = &nodes[&e.target].value;
    match e.rule {
        Rule::Describes => {
            let source = &nodes[&e.inputs[0]];
            let Value::Claim {
                direction,
                claims_significance,
                ..
            } = v
            else {
                return Err(Invalid);
            };
            let (d, sig) = interpretation(&source.value)?;
            Ok(direction == &d && (!claims_significance || sig))
        }
        Rule::Cites => Ok(true),
        _ => Ok(&compute(e, nodes, f)? == v),
    }
}

fn caches_current(base: &Nodes, edges: &Edges<'_>, f: &mut Fuel) -> Result<bool> {
    for e in edges.values() {
        if e.authority != Authority::Formula || e.rule == Rule::Unsupported {
            continue;
        }
        if base[&e.target].value == Value::Unavailable
            || e.inputs.iter().any(|k| base[k].value == Value::Unavailable)
            || !supports(e, base, f)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn evaluate(
    base: &Nodes,
    dependencies: &[Edge],
    changes: &BTreeMap<String, Value>,
    f: &mut Fuel,
) -> Result<Evaluation> {
    sites(base, f)?;
    if dependencies.len() > base.len() || changes.len() > base.len() {
        return Err(Invalid);
    }
    let mut edges = Edges::new();
    let mut links = 0;
    for e in dependencies {
        if e.inputs.len() > 1_000_000 - links
            || !item(&e.target)
            || e.inputs.iter().any(|k| !item(k))
        {
            return Err(Invalid);
        }
        links += e.inputs.len();
        f.step(e.inputs.len() * 128 + 64)?;
        f.reserve(e.inputs.len() * 512)?;
        if edges.insert(&e.target, e).is_some() {
            return Err(Invalid);
        }
    }
    let evaluation_order = order(base, &edges, f)?;
    let mut before = base.clone();
    let mut after = base.clone();
    let mut reverse = false;
    for (k, v) in changes {
        let node = after.get_mut(k).ok_or(Invalid)?;
        match (&node.site.kind, v) {
            (Kind::XlsxCell, Value::Number(_)) => {}
            (Kind::DocxProseClaim, Value::Claim { text, .. })
            | (Kind::Citation, Value::Citation { text, .. })
                if !text.trim().is_empty() =>
            {
                f.reserve(text.len() * 2)?;
                f.step(text.len())?
            }
            (Kind::IxbrlFact, _) => return Err(Error::ReadOnly),
            (kind, Value::Number(_)) if kind.numeric() => reverse = true,
            _ => return Err(Invalid),
        }
        node.value = v.clone()
    }
    let solve_reverse = reverse && caches_current(base, &edges, f)?;
    if solve_reverse {
        inverse::project(&mut after, &evaluation_order, &edges, changes, f)?;
    }
    let mut alerts = Alerts::new();
    for k in &evaluation_order {
        let Some(e) = edges.get(k.as_str()) else {
            continue;
        };
        let mut alert = |kind| {
            alerts.insert((k.clone(), kind));
        };
        if e.rule == Rule::SignTest {
            independent(e, &edges, f)?;
        }
        let blocked = e.inputs.iter().any(|id| {
            before[id].value == Value::Unavailable || after[id].value == Value::Unavailable
        });
        let (a, b) = if e.rule == Rule::Unsupported || blocked {
            alert(if e.rule == Rule::Unsupported {
                Alert::UnsupportedFormula
            } else {
                Alert::UpstreamBlocked
            });
            if matches!(e.rule, Rule::Describes | Rule::Cites) {
                continue;
            }
            (Value::Unavailable, Value::Unavailable)
        } else if matches!(e.rule, Rule::Describes | Rule::Cites) {
            let input = &e.inputs[0];
            text_alerts(
                &before[k].value,
                &after[k].value,
                &before[input],
                &after[input],
                alert,
            )?;
            continue;
        } else if matches!(base[k].site.kind, Kind::Formula(_))
            && base[k].value == Value::Unavailable
        {
            alert(Alert::StaleWorkbookCache);
            (Value::Unavailable, Value::Unavailable)
        } else {
            let a = compute(e, &before, f)?;
            if a != base[k].value {
                if !matches!(base[k].site.kind, Kind::Formula(_)) {
                    return Err(Error::Reanalyze);
                }
                alert(Alert::StaleWorkbookCache);
                before.get_mut(k).ok_or(Invalid)?.value = Value::Unavailable;
                after.get_mut(k).ok_or(Invalid)?.value = Value::Unavailable;
                continue;
            }
            let b = compute(e, &after, f)?;
            if e.rule == Rule::SignTest {
                if let (Value::Test(a), Value::Test(b)) = (&a, &b) {
                    if a.direction != b.direction {
                        alert(Alert::DirectionFlip)
                    }
                    if a.significant != b.significant {
                        alert(Alert::SignificanceFlip)
                    }
                } else {
                    alert(Alert::InsufficientSample)
                }
            }
            (a, b)
        };
        before.get_mut(k).ok_or(Invalid)?.value = a;
        after.get_mut(k).ok_or(Invalid)?.value = b;
    }
    if solve_reverse && changes.iter().any(|(k, v)| &after[k].value != v) {
        return Err(Error::Unrepresentable);
    }
    calc::check(&before, &edges, f)?;
    calc::check(&after, &edges, f)?;
    Ok(Evaluation {
        before,
        after,
        alerts,
        evaluation_order,
    })
}

use crate::*;
use weavon_xlsx_calc_core::{CellPos, Engine, Limits, SheetId, Value as Excel, Workbook};

pub(crate) fn address(site: &Site) -> Result<(String, String)> {
    let locator: weavon_resolve::Locator = site.locator.parse().map_err(|_| Error::Invalid)?;
    let weavon_resolve::Part::Cell(sheet, cell) = locator.part() else {
        return Err(Error::Invalid);
    };
    Ok((
        sheet.to_string().replace("%23", "#").replace("%25", "%"),
        cell.to_string(),
    ))
}

fn check_inputs(e: &Edge, nodes: &Nodes, formula: &str, f: &mut Fuel) -> Result<()> {
    let invalid = || Error::Formula(e.target.clone());
    let (sheet, _) = address(&nodes[&e.target].site)?;
    let refs = weavon_xlsx_adapter::classify(formula).precedents;
    if refs.open {
        return Err(invalid());
    }
    let declared = e
        .inputs
        .iter()
        .map(|id| {
            let (tab, pos) = address(&nodes[id].site)?;
            Ok((
                fold::key(&tab),
                pos.parse::<weavon_xlsx_adapter::CellPos>()
                    .map_err(|_| invalid())?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut reads = BTreeSet::new();
    let mut index = 0;
    let mut raw = formula.strip_prefix('=').unwrap_or(formula).trim();
    let sum = e.rule == Rule::Sum && raw.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("SUM("));
    if sum {
        raw = raw[4..].strip_suffix(')').ok_or_else(invalid)?;
    }
    let operator = match e.rule {
        Rule::Sum if sum => ',',
        Rule::Sum => '+',
        Rule::Difference => '-',
        Rule::Ratio => '/',
        Rule::Unsupported => ' ',
        _ => return Err(invalid()),
    };
    for (i, r) in refs.references.iter().enumerate() {
        let tab = fold::key(r.sheet.as_deref().unwrap_or(&sheet));
        for row in r.first.row()..=r.last.row() {
            for col in r.first.column()..=r.last.column() {
                f.step(64 + tab.len())?;
                let pos = weavon_xlsx_adapter::CellPos::new(row, col).ok_or_else(invalid)?;
                if e.rule == Rule::Unsupported {
                    if reads.len() > declared.len() {
                        return Err(invalid());
                    }
                    reads.insert((tab.clone(), pos));
                } else {
                    let (name, cell) = declared.get(index).ok_or_else(invalid)?;
                    if *name != tab || *cell != pos {
                        return Err(invalid());
                    }
                    index += 1;
                }
            }
        }
        if e.rule == Rule::Unsupported {
            continue;
        }
        if i > 0 {
            raw = raw
                .trim_start()
                .strip_prefix(operator)
                .ok_or_else(invalid)?;
        }
        raw = raw.trim_start();
        if let Some(name) = &r.sheet {
            let quoted = format!("'{}'!", name.replace('\'', "''"));
            raw = raw
                .strip_prefix(&quoted)
                .or_else(|| raw.strip_prefix(name)?.strip_prefix('!'))
                .ok_or_else(invalid)?;
        }
        let end = raw
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '$' | ':'))
            .unwrap_or(raw.len());
        let (token, tail) = raw.split_at(end);
        let (a, b) = token.split_once(':').unwrap_or((token, token));
        if (!sum && a != b) || a.parse().ok() != Some(r.first) || b.parse().ok() != Some(r.last) {
            return Err(invalid());
        }
        raw = tail;
    }
    let valid = if e.rule == Rule::Unsupported {
        reads == declared.into_iter().collect()
    } else {
        index == declared.len() && raw.trim().is_empty()
    };
    valid.then_some(()).ok_or_else(invalid)
}

fn number(x: i128, scale: i8) -> Result<f64> {
    let value = if x.unsigned_abs() <= 1 << 53 && scale.unsigned_abs() <= 22 {
        let power = weavon_base::math::pow10(i32::from(scale.unsigned_abs()));
        if scale < 0 {
            x as f64 / power
        } else {
            x as f64 * power
        }
    } else {
        weavon_resolve::Decimal::new(x, scale.into())
            .ok_or(Error::Invalid)?
            .to_string()
            .parse::<f64>()
            .map_err(|_| Error::Unrepresentable)?
    };
    if !value.is_finite() || number::stored(&value.to_string(), scale)? != x {
        return Err(Error::Unrepresentable);
    }
    Ok(value)
}

type Formulas<'a> = BTreeMap<&'a str, (SheetId, CellPos)>;

fn workbook<'a, 'n>(
    rows: impl Iterator<Item = (&'a str, &'n Node)>,
    f: &Fuel,
) -> Result<(Engine, Formulas<'a>)> {
    let mut book = Workbook::new();
    let mut tabs = BTreeMap::new();
    let mut formulas = BTreeMap::new();
    for (id, n) in rows {
        let (tab, cell) = address(&n.site)?;
        let sheet = *tabs
            .entry(fold::key(&tab))
            .or_insert_with(|| book.add_sheet(&tab));
        let pos = CellPos::parse(&cell).ok_or(Error::Invalid)?;
        if let Kind::Formula(raw) = &n.site.kind {
            book.set_formula(sheet, pos, raw);
            formulas.insert(id, (sheet, pos));
        } else if let Value::Number(value) = n.value {
            book.set_value(sheet, pos, Excel::Number(number(value, n.site.scale)?));
        }
    }
    let total_steps = 20_000_000.min(f.steps_left() as u64);
    let engine = Engine::with_limits(
        book,
        Limits {
            formula_steps: total_steps.min(2_000_000),
            total_steps,
            depth: 64,
            array_cells: 100_000,
            text_bytes: 8_388_608,
        },
    );
    Ok((engine, formulas))
}

fn at_precision(x: f64, scale: i8) -> Result<i128> {
    let precision = usize::from(scale.min(0).unsigned_abs());
    number::stored(&format!("{x:.precision$}"), scale)
}

pub(crate) fn read_caches(
    sites: &[(&String, &Site)],
    caches: &[(&String, &str)],
    inv: &mut Inventory,
    f: &mut Fuel,
) -> Result<()> {
    let rows = sites.iter().map(|(id, _)| (id.as_str(), &inv.nodes[*id]));
    let (mut engine, formulas) = workbook(rows, f)?;
    for &(id, raw) in caches {
        let (sheet, pos) = formulas[id.as_str()];
        let used = engine.steps_used();
        let result = engine.value(sheet, pos);
        f.step((engine.steps_used() - used) as usize)?;
        if let Ok(Excel::Number(x)) = result
            && x.is_finite()
            && raw.parse::<f64>() == Ok(x)
        {
            let node = inv.nodes.get_mut(id).ok_or(Error::Invalid)?;
            node.value = Value::Number(at_precision(x, node.site.scale)?);
            inv.raw_text.insert(id.clone(), raw.into());
        }
    }
    Ok(())
}

pub(crate) fn check(nodes: &Nodes, edges: &BTreeMap<&str, &Edge>, f: &mut Fuel) -> Result<()> {
    let mut files = BTreeMap::<&str, Vec<(&str, &Node)>>::new();
    for (id, n) in nodes {
        if n.site.file().ends_with(".xlsx") {
            files.entry(n.site.file()).or_default().push((id, n));
        }
    }
    for rows in files.values() {
        for &(id, n) in rows {
            if let Kind::Formula(raw) = &n.site.kind {
                check_inputs(edges[id], nodes, raw, f)?;
            }
        }
        let numbers = rows
            .iter()
            .copied()
            .filter(|(_, n)| matches!(n.value, Value::Number(_)));
        let (mut engine, formulas) = workbook(numbers, f)?;
        for (id, (sheet, pos)) in formulas {
            let scale = nodes[id].site.scale;
            let Value::Number(expected) = nodes[id].value else {
                return Err(Error::Invalid);
            };
            number(expected, scale)?;
            let used = engine.steps_used();
            let first = engine.value(sheet, pos);
            let second = engine.evaluate_again(sheet, pos);
            f.step((engine.steps_used() - used) as usize)?;
            if !matches!(first, Ok(Excel::Number(x)) if x.is_finite()
                && at_precision(x, scale) == Ok(expected))
                || second.as_ref() != Some(&first)
            {
                return Err(Error::Formula(id.to_owned()));
            }
        }
    }
    Ok(())
}

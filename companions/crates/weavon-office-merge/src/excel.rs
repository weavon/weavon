use super::*;
use weavon_xlsx_calc_core::{DateSystem, Engine, ExcelError, FormulaId, HiddenBy, Workbook};
mod axis;
mod formula;
mod table;
use axis::{Layout, Projection, transport};

fn uncertain() -> Error {
    Error::Conflict(FormulaProvenanceUncertain)
}
pub(crate) fn position(cell: &Block) -> Result<CellPos> {
    cell.get("r").and_then(CellPos::parse).ok_or(Invalid)
}
fn data<'a>(doc: &'a Block, path: &str) -> Option<&'a Block> {
    doc.by_key(path)?.kids.first()?.child("sheetData")
}
fn data_mut<'a>(doc: &'a mut Block, path: &str) -> Option<&'a mut Block> {
    doc.by_key_mut(path)?
        .kids
        .first_mut()?
        .child_mut("sheetData")
}
fn strings(doc: &Block) -> Vec<&Block> {
    doc.by_key(SST)
        .and_then(|p| p.kids.first())
        .into_iter()
        .flat_map(|r| r.kids.iter().filter(|n| n.tag.as_ref() == "si"))
        .collect()
}
fn date_serial(text: &str, system: DateSystem) -> Option<f64> {
    let (date, time) = text
        .split_once('T')
        .map_or((text, None), |(d, t)| (d, Some(t)));
    let mut parts = date.split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: usize = parts.next()?.parse().ok()?;
    let d: i32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=9999).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let months = [
        31,
        28 + i32::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=months[m - 1]).contains(&d) {
        return None;
    }
    let days = |year: i32| {
        let n = year - 1;
        n * 365 + n / 4 - n / 100 + n / 400
    };
    let ordinal = days(y) + months[..m - 1].iter().sum::<i32>() + d - 1;
    let serial = match system {
        DateSystem::Excel1900 => ordinal - days(1900) + 1 + i32::from((y, m) >= (1900, 3)),
        DateSystem::Excel1904 => ordinal - days(1904),
    };
    let Some(time) = time else {
        return Some(serial.into());
    };
    let mut parts = time.trim_end_matches('Z').split(':');
    let hour: u32 = parts.next()?.parse().ok()?;
    let minute: u32 = parts.next()?.parse().ok()?;
    let sec: f64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || hour >= 24 || minute >= 60 || !(0.0..60.0).contains(&sec) {
        return None;
    }
    Some(f64::from(serial) + (f64::from(hour * 3600 + minute * 60) + sec) / 86400.0)
}

fn value(c: &Block, strings: &[&Block], system: DateSystem) -> Result<Value> {
    let v = c.value("v").map_or("", |s| s);
    Ok(match c.get("t") {
        Some("inlineStr") => Value::Text(c.value("is").map_or("", |s| s).into()),
        Some("str") => Value::Text(v.into()),
        _ if v.is_empty() => Value::Empty,
        Some("s") => Value::Text(
            strings
                .get(v.parse::<usize>().map_err(|_| Invalid)?)
                .ok_or(Invalid)?
                .skin
                .text
                .to_string(),
        ),
        Some("d") => Value::Number(date_serial(v, system).ok_or_else(uncertain)?),
        Some("b") => Value::Bool(matches!(v, "1" | "true")),
        Some("e") => Value::Error(ExcelError::from_code(v).ok_or_else(uncertain)?),
        Some("n") | None => Value::Number(
            v.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(uncertain)?,
        ),
        _ => return Err(uncertain()),
    })
}
fn serialize(v: &Value) -> Result<(&'static str, String)> {
    Ok(match v {
        Value::Number(n) if n.is_finite() => ("n", n.to_string()),
        Value::Bool(b) => ("b", u8::from(*b).to_string()),
        Value::Error(e) => ("e", e.to_string()),
        Value::Text(t) => ("str", t.clone()),
        Value::Empty => ("n", "0".into()),
        _ => return Err(uncertain()),
    })
}
#[derive(Default, Debug, PartialEq)]
pub(crate) struct Facts {
    pub values: Map<Address, Value>,
    caches: Map<Address, Value>,
    pub formulas: Map<Address, (String, String)>,
}
pub(crate) fn calculate(tree: &Block, tabs: &[Tab], f: &mut Fuel) -> Result<Facts> {
    let mut book = Workbook::new();
    let meta = tree
        .by_key(BOOK)
        .and_then(|b| b.kids.first())
        .ok_or(Invalid)?;
    let system = if matches!(
        meta.child("workbookPr").and_then(|n| n.get("date1904")),
        Some("1" | "true")
    ) {
        DateSystem::Excel1904
    } else {
        DateSystem::Excel1900
    };
    book.set_date_system(system);
    let mut facts = Facts::default();
    let strings = strings(tree);
    let mut formulas = vec![];
    let mut sheet_names = Set::new();
    for tab in tabs {
        if !sheet_names.insert(tab.name.to_lowercase()) {
            return Err(Error::Conflict(StyleRenameCollision));
        }
        let sheet = book.add_sheet(&tab.name);
        let columns = table::columns(tree, tab, f)?;
        let Some(data) = data(tree, &tab.path) else {
            continue;
        };
        let mut shared = Map::<&str, FormulaId>::new();
        for row in data.kids.iter().filter(|r| r.tag.as_ref() == "row") {
            if matches!(row.get("hidden"), Some("true" | "1"))
                && let Some(y) = row
                    .get("r")
                    .and_then(|s| s.parse::<u32>().ok())
                    .and_then(|y| y.checked_sub(1))
            {
                book.hide_row(sheet, y, HiddenBy::User);
            }
            for cell in row.kids.iter().filter(|c| c.tag.as_ref() == "c") {
                f.reserve(256)?;
                let pos = position(cell)?;
                let address = Address {
                    sheet_id: tab.id,
                    cell: pos,
                };
                if let Some(expr) = cell.child("f") {
                    if expr.skin.deleted_target {
                        return Err(Error::Conflict(DeletedTarget));
                    }
                    let text = expr.skin.text.as_ref();
                    let lowered = formula::for_engine(text, &columns, pos, f)?;
                    match expr.get("t") {
                        Some("shared") => {
                            let id = expr.get("si").ok_or_else(uncertain)?;
                            if text.is_empty() {
                                book.share_formula(
                                    sheet,
                                    pos,
                                    *shared.get(id).ok_or_else(uncertain)?,
                                )
                            } else if shared
                                .insert(id, book.set_formula(sheet, pos, &lowered))
                                .is_some()
                            {
                                return Err(uncertain());
                            }
                        }
                        Some("array") if expr.get("ref").is_some_and(|s| s.contains(':')) => {
                            return Err(uncertain());
                        }
                        None | Some("normal" | "array") if !text.is_empty() => {
                            book.set_formula(sheet, pos, &lowered);
                        }
                        _ => return Err(uncertain()),
                    }
                    if let Ok(stored) = value(cell, &strings, system)
                        && stored != Value::Empty
                    {
                        facts.caches.insert(address.clone(), stored);
                    }
                    formulas.push((sheet, address, text));
                } else {
                    let v = value(cell, &strings, system)?;
                    if v != Value::Empty {
                        if let Value::Text(s) = &v {
                            f.reserve(s.len().saturating_mul(2))?
                        }
                        book.set_value(sheet, pos, v.clone());
                        facts.values.insert(address, v);
                    }
                }
            }
        }
    }
    if let Some(names) = meta.child("definedNames") {
        let mut seen = Set::new();
        for name in names
            .kids
            .iter()
            .filter(|n| n.tag.as_ref() == "definedName")
        {
            if name.skin.deleted_target {
                return Err(Error::Conflict(DeletedTarget));
            }
            let n = name.get("name").ok_or(Invalid)?;
            let scope = name
                .get("localSheetId")
                .map(|s| s.parse().ok().and_then(|i| book.sheet_id(i)).ok_or(Invalid))
                .transpose()?;
            if !seen.insert((n.to_lowercase(), scope)) {
                return Err(Error::Conflict(StyleRenameCollision));
            }
            book.define_name(n, scope, &name.skin.text)
        }
    }
    let limits = weavon_xlsx_calc_core::Limits {
        total_steps: f.steps_left() as u64,
        text_bytes: (f.bytes_left() / 4) as u64,
        ..Default::default()
    };
    let mut engine = Engine::with_limits(book, limits);
    for (sheet, address, expr) in formulas {
        let v = engine.value(sheet, address.cell).map_err(|_| uncertain())?;
        let (_, cached) = serialize(&v)?;
        f.reserve(cached.len() + expr.len())?;
        facts
            .formulas
            .insert(address.clone(), (expr.to_owned(), cached));
        facts.values.insert(address, v);
    }
    f.step(usize::try_from(engine.steps_used()).map_err(|_| BudgetError::Overflow)?)?;
    Ok(facts)
}
fn cache(c: &mut Block, v: &Value, f: &mut Fuel) -> Result<()> {
    let (ty, text) = serialize(v)?;
    if c.get("t").map_or("n", |s| s) != ty {
        c.attr("t", Some(ty), f)?;
    }
    if let Some(old) = c.child_mut("v") {
        old.set_text(&text, f)?
    } else {
        let mut new = Block {
            tag: "v".into(),
            key: "node:v:1".into(),
            ..Block::default()
        };
        new.skin.name = c
            .skin
            .name
            .rsplit_once(':')
            .map_or_else(|| "v".into(), |(prefix, _)| format!("{prefix}:v").into());
        new.set_text(&text, f)?;
        let i = c
            .kids
            .iter()
            .position(|n| n.tag.as_ref() == "f")
            .ok_or(Invalid)?;
        c.kids.insert(i + 1, new)
    }
    Ok(())
}
fn merged_tabs(tree: &Block, tabs: &[Vec<Tab>; 3]) -> Result<Vec<Tab>> {
    let sheets = tree
        .by_key(BOOK)
        .and_then(|p| p.kids.first())
        .and_then(|b| b.child("sheets"))
        .ok_or(Invalid)?;
    let mut result = vec![];
    for sheet in sheets.kids.iter().filter(|s| s.tag.as_ref() == "sheet") {
        let id = sheet
            .get("sheetId")
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or(Invalid)?;
        let name = sheet.get("name").ok_or(Invalid)?.to_owned();
        let path = tabs
            .iter()
            .flatten()
            .find(|t| t.id == id)
            .ok_or(Invalid)?
            .path
            .clone();
        if tree.by_key(&path).is_none() {
            return Err(Error::Conflict(DeletedTarget));
        }
        let tables = tabs
            .iter()
            .flatten()
            .filter(|t| t.id == id)
            .flat_map(|t| t.tables.iter().cloned())
            .collect::<Set<_>>()
            .into_iter()
            .collect();
        result.push(Tab {
            id,
            name,
            path,
            tables,
        });
    }
    if result.is_empty() {
        return Err(Error::Conflict(DeletedTarget));
    }
    Ok(result)
}
pub(crate) fn recalculate(tree: &mut Block, tabs: &[Vec<Tab>; 3], f: &mut Fuel) -> Result<Facts> {
    let tabs = merged_tabs(tree, tabs)?;
    let mut count = 0;
    for t in &tabs {
        if let Some(data) = data_mut(tree, &t.path) {
            data.sort_items("row", |r| r.get("r").and_then(|s| s.parse::<u32>().ok()));
            for r in &mut data.kids {
                r.sort_items("c", |c| position(c).ok().map_or(u32::MAX, |p| p.col));
                count += r.kids.iter().filter(|n| n.get("t") == Some("s")).count();
            }
        }
    }
    if let Some(sst) = tree.by_key_mut(SST).and_then(|n| n.kids.first_mut()) {
        sst.sort_items("si", |s| {
            s.key
                .strip_prefix("si:")
                .and_then(|x| x.parse::<usize>().ok())
        });
        let len = sst.kids.iter().filter(|n| n.tag.as_ref() == "si").count();
        if sst.get("count").is_some() {
            sst.attr("count", Some(&count.to_string()), f)?
        }
        if sst.get("uniqueCount").is_some() {
            sst.attr("uniqueCount", Some(&len.to_string()), f)?
        }
    }
    let facts = calculate(tree, &tabs, f)?;
    for t in &tabs {
        if let Some(data) = data_mut(tree, &t.path) {
            for c in data
                .kids
                .iter_mut()
                .flat_map(|r| &mut r.kids)
                .filter(|c| c.child("f").is_some())
            {
                let key = Address {
                    sheet_id: t.id,
                    cell: position(c)?,
                };
                cache(c, facts.values.get(&key).ok_or_else(uncertain)?, f)?;
            }
        }
    }
    Ok(facts)
}

fn normalize_strings(
    trees: &mut [Block; 3],
    tabs: &[Vec<Tab>; 3],
    fuel: &mut [Fuel; 3],
) -> Result<()> {
    let [base, ours, theirs] = trees;
    let mut all = Map::new();
    let original = strings(base);
    let mut next = original.len();
    for (i, s) in original.iter().enumerate() {
        fuel[0].step(s.skin.head.len() + 1)?;
        fuel[0].reserve(96)?;
        all.insert(s.skin.head.clone(), i);
    }
    for (i, doc) in [(1, ours), (2, theirs)] {
        let Some(sst) = doc.by_key_mut(SST).and_then(|p| p.kids.first_mut()) else {
            continue;
        };
        let mut mapping = vec![];
        let mut added = Map::new();
        for s in sst.kids.iter().filter(|s| s.tag.as_ref() == "si") {
            fuel[i].step(
                (s.skin.head.len() + 1)
                    .saturating_mul(1 + all.len().checked_ilog2().unwrap_or(0) as usize),
            )?;
            fuel[i].reserve(192)?;
            let index = *all.entry(s.skin.head.clone()).or_insert_with(|| {
                let k = next;
                next += 1;
                k
            });
            mapping.push(index);
            if index >= original.len()
                && let std::collections::btree_map::Entry::Vacant(slot) = added.entry(index)
            {
                s.charge(&mut fuel[i])?;
                let mut new = s.clone();
                new.key = format!("si:{}", index + 1).into();
                slot.insert(new);
            }
        }
        if let Some(old) = base.by_key(SST).and_then(|p| p.kids.first()) {
            old.charge(&mut fuel[i])?;
            *sst = old.clone();
        } else {
            sst.kids.clear();
            for key in ["count", "uniqueCount"] {
                sst.attr(key, Some("0"), &mut fuel[i])?;
            }
        }
        sst.kids.extend(added.into_values());
        for tab in &tabs[i] {
            if let Some(data) = data_mut(doc, &tab.path) {
                for c in data
                    .kids
                    .iter_mut()
                    .flat_map(|r| &mut r.kids)
                    .filter(|c| c.get("t") == Some("s"))
                {
                    let Some(v) = c.child_mut("v") else { continue };
                    if v.skin.text.is_empty() {
                        continue;
                    }
                    let old = v.skin.text.parse::<usize>().map_err(|_| Invalid)?;
                    let new = mapping.get(old).ok_or(Invalid)?;
                    if old != *new {
                        v.set_text(&new.to_string(), &mut fuel[i])?
                    }
                }
            }
        }
    }
    Ok(())
}

fn normalize_shared(
    trees: &mut [Block; 3],
    tabs: &[Vec<Tab>; 3],
    fuel: &mut [Fuel; 3],
) -> Result<()> {
    let mut masters = Map::new();
    let mut used = Set::new();
    for (i, tree) in trees.iter_mut().enumerate() {
        let f = &mut fuel[i];
        for tab in &tabs[i] {
            let Some(data) = data_mut(tree, &tab.path) else {
                continue;
            };
            let mut groups = Map::new();
            let mut next = 0u32;
            for cell in data.kids.iter_mut().flat_map(|r| &mut r.kids) {
                f.step(1)?;
                let Some(expr) = cell.child("f").filter(|e| e.get("t") == Some("shared")) else {
                    continue;
                };
                let id: u32 = expr
                    .get("si")
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(uncertain)?;
                let assigned = if expr.skin.text.is_empty() {
                    *groups.get(&id).ok_or_else(uncertain)?
                } else {
                    f.reserve(256)?;
                    let key = (tab.id, cell.key.clone());
                    let assigned = if let Some(&existing) = masters.get(&key) {
                        existing
                    } else {
                        let assigned = if used.insert((tab.id, id)) {
                            id
                        } else {
                            while !used.insert((tab.id, next)) {
                                f.step(1)?;
                                next = next.checked_add(1).ok_or_else(uncertain)?;
                            }
                            next
                        };
                        masters.insert(key, assigned);
                        assigned
                    };
                    groups.insert(id, assigned);
                    assigned
                };
                if id != assigned {
                    cell.child_mut("f").ok_or(Invalid)?.attr(
                        "si",
                        Some(&assigned.to_string()),
                        f,
                    )?;
                }
            }
        }
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Evidence {
    pub checked: usize,
    pub conflicts: Vec<(Address, Side)>,
    pub original: Option<Block>,
    layout: Layout,
    pub dependents: Map<Address, Side>,
}
impl Evidence {
    pub fn shifts(&self) -> &[Shift] {
        &self.layout.shifts
    }
    pub fn project(
        &self,
        base: &mut Block,
        tabs: &[Vec<Tab>; 3],
        order: [usize; 2],
        f: &mut Fuel,
    ) -> Result<()> {
        if self.original.is_some() {
            self.layout.replay(base, tabs, order, f)?
        }
        Ok(())
    }
}
pub(crate) fn prepare(
    trees: &mut [Block; 3],
    tabs: &[Vec<Tab>; 3],
    options: &Options,
    fuel: &mut [Fuel; 3],
) -> Result<Evidence> {
    let layout = Layout::derive(trees, tabs, options, fuel)?;
    let mut facts = vec![];
    for i in 0..3 {
        facts.push(calculate(&trees[i], &tabs[i], &mut fuel[i])?);
    }
    normalize_strings(trees, tabs, fuel)?;
    let mut evidence = Evidence::default();
    for (i, side) in [(1, Side::Ours), (2, Side::Theirs)] {
        let other = 3 - i;
        let opposite = if side == Side::Ours {
            Side::Theirs
        } else {
            Side::Ours
        };
        let other_value = |src: &Address| -> Result<Option<&Value>> {
            let shifted = layout.moved(src.sheet_id, Projection::ToBranch(opposite), src.cell)?;
            Ok(shifted.and_then(|cell| {
                facts[other].values.get(&Address {
                    sheet_id: src.sheet_id,
                    cell,
                })
            }))
        };
        fuel[i].step(options.copies.len())?;
        fuel[i].reserve(options.copies.len().saturating_mul(128))?;
        let mut copies: Set<(Address, Address)> = options
            .copies
            .iter()
            .filter(|c| c.side == side)
            .map(|c| (c.source.clone(), c.destination.clone()))
            .collect();
        if !options.copy_log_complete {
            let mut original = Map::new();
            for src in facts[0].values.keys() {
                if let Some(cell) =
                    layout.moved(src.sheet_id, Projection::ToBranch(side), src.cell)?
                {
                    original.insert(
                        Address {
                            sheet_id: src.sheet_id,
                            cell,
                        },
                        src,
                    );
                }
            }
            let mut sources: Map<_, Vec<_>> = Map::new();
            for (src, old) in &facts[0].values {
                sources.entry(serialize(old)?).or_default().push(src);
            }
            for (target, v) in &facts[i].values {
                let prior = original.get(target).copied();
                if facts[i].formulas.contains_key(target)
                    || prior.is_some_and(|p| {
                        facts[0].values.get(p) == Some(v) && !facts[0].formulas.contains_key(p)
                    })
                {
                    continue;
                }
                if let Some(src) = prior
                    && facts[0].formulas.contains_key(src)
                    && (facts[0].values.get(src) == Some(v) || facts[0].caches.get(src) == Some(v))
                {
                    copies.insert((src.clone(), target.clone()));
                    continue;
                }
                if let Some(list) = sources.get(&serialize(v)?) {
                    for src in list {
                        fuel[i].step(1)?;
                        if Some(*src) == prior {
                            continue;
                        }
                        if list.len() == 1 || other_value(src)? != Some(v) {
                            fuel[i].reserve(128)?;
                            copies.insert(((*src).clone(), target.clone()));
                        }
                    }
                }
            }
        }
        for (source, mut destination) in copies {
            let old = facts[0].values.get(&source).ok_or_else(uncertain)?;
            let new = other_value(&source)?;
            evidence.checked += 1;
            if new != Some(old) {
                destination.cell = layout
                    .moved(
                        destination.sheet_id,
                        Projection::FromBranch(side),
                        destination.cell,
                    )?
                    .ok_or(Error::Conflict(DeletedTarget))?;
                evidence.conflicts.push((destination, side))
            }
        }
    }
    if layout.changes_coordinates() {
        trees[0].charge(&mut fuel[0])?;
        evidence.original = Some(trees[0].clone());
    }
    for (i, side) in [(1, Side::Ours), (2, Side::Theirs)] {
        for (address, pair) in &facts[i].formulas {
            if facts[0].formulas.get(address) != Some(pair)
                && let Some(cell) =
                    layout.moved(address.sheet_id, Projection::FromBranch(side), address.cell)?
            {
                evidence
                    .dependents
                    .entry(Address {
                        sheet_id: address.sheet_id,
                        cell,
                    })
                    .or_insert(side);
            }
        }
    }
    for i in 0..3 {
        transport(
            &mut trees[i],
            &tabs[i],
            &layout,
            [
                Projection::Merged,
                Projection::FromBranch(Side::Ours),
                Projection::FromBranch(Side::Theirs),
            ][i],
            &mut fuel[i],
        )?;
    }
    normalize_shared(trees, tabs, fuel)?;
    evidence.layout = layout;
    Ok(evidence)
}

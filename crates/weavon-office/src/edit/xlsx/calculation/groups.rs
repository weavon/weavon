use super::*;
use crate::edit::tree::Tree;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Groups {
    shared: HashMap<u32, (Area, CellPos, String)>,
    members: Vec<(u32, CellPos, Cell)>,
    arrays: Vec<Area>,
}

impl Groups {
    #[inline(never)]
    pub(super) fn observe(&mut self, tree: &Tree, node: usize, at: CellPos) -> EditResult<()> {
        let f = tree
            .child(node, Vocab::Spreadsheet, "f")
            .ok_or_else(invalid)?;
        let area = tree.attr(f, "ref").and_then(Area::parse);
        match tree.attr(f, "t") {
            Some("array") => {
                let area = area.ok_or_else(invalid)?;
                if pos(area.from())? != at {
                    return Err(invalid());
                }
                self.arrays.push(area);
            }
            Some("shared") => {
                let id = tree
                    .attr(f, "si")
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(invalid)?;
                if let Some(area) = area {
                    let expr = tree.el(f).ok_or_else(invalid)?.text().to_string();
                    if expr.trim().is_empty() || self.shared.insert(id, (area, at, expr)).is_some()
                    {
                        return Err(invalid());
                    }
                } else {
                    let cell = sheet::cell_at((at.column() + 1) as u16, at.row() + 1)
                        .ok_or_else(invalid)?;
                    self.members.push((id, at, cell));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn translate(
        &self,
        id: u32,
        at: CellPos,
        cell: Cell,
        budget: &mut u64,
    ) -> EditResult<(&str, Option<String>)> {
        let (area, base, expr) = self.shared.get(&id).ok_or_else(invalid)?;
        if !area.contains(cell) {
            return Err(invalid());
        }
        *budget = budget
            .checked_sub(expr.len() as u64)
            .ok_or_else(|| edit_err!(Limit, "Shared formulas exceed the workbook limit"))?;
        Ok((expr, model::shift_formula(expr, *base, at)))
    }

    #[inline(never)]
    pub(super) fn expand(
        self,
        sheet: &mut model::Sheet,
        arrays: &mut Vec<model::Reference>,
        budget: &mut u64,
    ) -> EditResult<()> {
        for &(id, at, cell) in &self.members {
            let (master, shifted) = self.translate(id, at, cell, budget)?;
            let translated = shifted.unwrap_or_else(|| master.to_owned());
            let Some(CellContent::Formula { expr, .. }) =
                sheet.cells.get_mut(&at).and_then(|c| c.content.as_mut())
            else {
                return Err(invalid());
            };
            *expr = translated;
        }
        for area in self.arrays {
            let first = pos(area.from())?;
            let last = pos(area.to())?;
            let master = first.to_string();
            arrays.push(model::Reference {
                sheet: Some(sheet.name().to_owned()),
                first,
                last,
            });
            for (&at, cell) in sheet.cells.range_mut(first..=last) {
                *budget = budget
                    .checked_sub(1)
                    .ok_or_else(|| edit_err!(Limit, "Array formulas exceed the workbook limit"))?;
                if at == first || at.column() < first.column() || at.column() > last.column() {
                    continue;
                }
                let state = match cell.content.take() {
                    Some(CellContent::Literal(v)) => FormulaState::Cached(v),
                    None => FormulaState::StaleUncomputed,
                    _ => return Err(invalid()),
                };
                cell.content = Some(CellContent::formula(&master, state));
            }
        }
        Ok(())
    }
}

pub(in crate::edit::xlsx) fn shared_formulas(
    tree: &Tree,
    grid: &Grid,
    budget: &mut u64,
) -> EditResult<HashMap<Cell, String>> {
    let mut groups = Groups::default();
    for row in &grid.rows {
        for cell in &row.cells {
            if tree
                .child(cell.node, Vocab::Spreadsheet, "f")
                .and_then(|f| tree.attr(f, "t"))
                == Some("shared")
            {
                let at =
                    CellPos::new(row.number - 1, u32::from(cell.col) - 1).ok_or_else(invalid)?;
                groups.observe(tree, cell.node, at)?;
            }
        }
    }
    let mut formulas = HashMap::with_capacity(groups.members.len());
    for &(id, at, cell) in &groups.members {
        let (_, shifted) = groups.translate(id, at, cell, budget)?;
        let expr = shifted.ok_or_else(|| {
            edit_err!(
                Unsupported,
                "Cannot translate the shared formula at {}",
                cell
            )
        })?;
        formulas.insert(cell, expr);
    }
    Ok(formulas)
}

use super::*;
use crate::edit::tree::Tree;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Groups {
    shared: BTreeMap<u32, (Area, CellPos)>,
    members: Vec<(u32, CellPos, Cell)>,
    arrays: Vec<Area>,
}

impl Groups {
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
                    if self.shared.insert(id, (area, at)).is_some() {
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

    pub(super) fn expand(
        self,
        sheet: &mut model::Sheet,
        arrays: &mut Vec<model::Reference>,
        budget: &mut u64,
    ) -> EditResult<()> {
        for (id, at, cell) in self.members {
            let &(area, base) = self.shared.get(&id).ok_or_else(invalid)?;
            if !area.contains(cell) {
                return Err(invalid());
            }
            let Some(CellContent::Formula { expr, .. }) =
                sheet.cells.get(&base).and_then(|c| c.content.as_ref())
            else {
                return Err(invalid());
            };
            *budget = budget
                .checked_sub(expr.len() as u64)
                .ok_or_else(|| edit_err!(Limit, "Shared formulas exceed the workbook limit"))?;
            let translated = model::shift_formula(expr, base, at).unwrap_or_default();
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

//! The changes of two tables: rows, then columns, then cells.

use weavon_ast::align::Budget;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Cell, Table};
use weavon_scene::Role;
use weavon_scene::tree::{Slot, children, table_rows};

use super::tree::{Differ, Part, Side, combine, table_details};
use super::{CellChange, CellEdit, Change, ChangeType, Unit};
use crate::address::Step;
use crate::compare::stable_hash;
use crate::pairing::pair_sequences;

const ROW_PERCENT: u32 = 34;
const LONG_CELL: usize = 200;
const COLUMN_SAMPLE_ROWS: usize = 64;

struct GridCell<'t> {
    cell: &'t Cell,
    index: u32,
    column: usize,
    members: Vec<u32>,
    key: u64,
}

struct Grid<'t> {
    rows: Vec<Vec<GridCell<'t>>>,
    columns: usize,
}

impl<'t> Grid<'t> {
    fn new(side: &Side<'_>, node: u32, table: &'t Table) -> Self {
        let mut rows: Vec<Vec<GridCell<'t>>> = Vec::new();
        let mut busy: Vec<i64> = vec![0; table.col_specs.len()];
        for row in table_rows(table) {
            let mut cells = Vec::with_capacity(row.cells.len());
            let mut column = 0;
            for (index, cell) in row.cells.iter().enumerate() {
                while busy.get(column).is_some_and(|rows| *rows > 0) {
                    column += 1;
                }
                let start = column;
                for _ in 0..cell.col_span.max(1) {
                    if column >= busy.len().max(start + 1) {
                        break;
                    }
                    if let Some(rows) = busy.get_mut(column) {
                        *rows = cell.row_span.max(1);
                    }
                    column += 1;
                }
                cells.push(GridCell {
                    cell,
                    index: index as u32,
                    column: start,
                    members: Vec::new(),
                    key: 0,
                });
            }
            for rows in &mut busy {
                *rows = (*rows - 1).max(0);
            }
            rows.push(cells);
        }
        for child in children(&side.nodes, node) {
            if let Slot::Cell { row, col } = side.node(child).slot
                && let Some(cell) = rows
                    .get_mut(row as usize)
                    .and_then(|row| row.get_mut(col as usize))
            {
                cell.members.push(child);
            }
        }
        let mut columns = busy.len();
        for cell in rows.iter_mut().flatten() {
            let attributes = cell.cell.attr.attributes.iter();
            let attributes = attributes
                .flat_map(|(k, v)| [stable_hash(k.as_bytes()), stable_hash(v.as_bytes())]);
            let content = cell.members.iter().map(|&member| side.key(member));
            cell.key = combine(content.chain([0]).chain(attributes));
            columns = columns.max(cell.column + 1);
        }
        Self { rows, columns }
    }

    fn row_parts(&self, side: &Side<'_>, node: u32) -> Vec<Part> {
        let address = side.address(node);
        let part = |(index, row): (usize, &Vec<GridCell<'t>>)| {
            let members = row.iter().flat_map(|cell| cell.members.clone()).collect();
            let address = address.clone().then(Step::Row(index as u32));
            let mut part = Part::new(side, Unit::Row, Role::Table, members, address);
            part.key = combine(row.iter().map(|cell| cell.key));
            part
        };
        self.rows.iter().enumerate().map(part).collect()
    }

    /// One part for each column. The key holds the cells of `rows`.
    fn column_parts(&self, side: &Side<'_>, node: u32, rows: &[usize]) -> Vec<Part> {
        let mut members = vec![Vec::new(); self.columns];
        for cell in self.rows.iter().flatten() {
            if let Some(all) = members.get_mut(cell.column) {
                all.extend_from_slice(&cell.members);
            }
        }
        let mut keys = vec![Vec::new(); self.columns];
        for (order, &row) in rows.iter().enumerate() {
            for cell in self.rows.at(row) {
                if let Some(keys) = keys.get_mut(cell.column) {
                    keys.push(combine([order as u64, cell.key]));
                }
            }
        }
        let address = side.address(node);
        let part = |(column, (members, keys)): (usize, (Vec<u32>, Vec<u64>))| {
            let address = address.clone().then(Step::Column(column as u32));
            let mut part = Part::new(side, Unit::Column, Role::Table, members, address);
            part.key = combine(keys);
            part
        };
        members
            .into_iter()
            .zip(keys)
            .enumerate()
            .map(part)
            .collect()
    }
}

fn shared_percent(a: &[GridCell<'_>], b: &[GridCell<'_>], budget: &mut Budget<'_>) -> u32 {
    let longest = a.len().max(b.len());
    if longest == 0 || !budget.spend(a.len() + b.len()) {
        return 0;
    }
    let mut keys: Vec<u64> = b.iter().map(|cell| cell.key).collect();
    keys.sort_unstable();
    let filled = a.iter().filter(|cell| !cell.members.is_empty());
    let shared = filled.filter(|cell| keys.binary_search(&cell.key).is_ok());
    (100 * shared.count() / longest) as u32
}

impl Differ<'_, '_, '_, '_> {
    pub(super) fn table(&mut self, i: u32, j: u32, a: &Table, b: &Table) {
        let caption = |side: &Side<'_>, index: u32| -> Vec<u32> {
            children(&side.nodes, index)
                .filter(|&child| side.node(child).slot == Slot::Caption)
                .collect()
        };
        let (old, new) = (caption(self.a, i), caption(self.b, j));
        self.blocks(&old, &new);

        let (old, new) = (Grid::new(self.a, i, a), Grid::new(self.b, j, b));
        let (old_rows, new_rows) = (old.row_parts(self.a, i), new.row_parts(self.b, j));
        let row_pairs = self.pair_rows(&old, &new, &old_rows, &new_rows);
        let old_paired: Vec<usize> = row_pairs.iter().map(|&(row, _)| row as usize).collect();
        let new_paired: Vec<usize> = row_pairs.iter().map(|&(_, row)| row as usize).collect();
        let old_columns = old.column_parts(self.a, i, &old_paired);
        let new_columns = new.column_parts(self.b, j, &new_paired);
        let columns = self.pair_columns(&old, &new, &old_columns, &new_columns, &row_pairs);

        self.emit(&old_columns, &new_columns, &columns, &mut |_, _, _| {});
        self.emit(&old_rows, &new_rows, &row_pairs, &mut |this, a, b| {
            let index = |part: &Part| match part.address.steps().last() {
                Some(Step::Row(row)) => *row as usize,
                _ => 0,
            };
            this.cells(&old.rows[index(a)], &new.rows[index(b)], a, b, &columns);
        });
        if a.col_specs.len() == b.col_specs.len() && table_details(a) != table_details(b) {
            self.out.push(Change {
                address_a: Some(self.a.address(i)),
                address_b: Some(self.b.address(j)),
                format_a: Some(table_details(a)),
                format_b: Some(table_details(b)),
                ..Change::new(ChangeType::Format, Unit::Block)
            });
        }
    }

    fn pair_rows(
        &mut self,
        old: &Grid<'_>,
        new: &Grid<'_>,
        a: &[Part],
        b: &[Part],
    ) -> Vec<(u32, u32)> {
        let keys = |parts: &[Part]| parts.iter().map(|part| part.key).collect::<Vec<_>>();
        let (side_a, side_b, rarity) = (self.a, self.b, &self.rarity);
        let mut score = |i: usize, j: usize, budget: &mut Budget<'_>| {
            let shared = shared_percent(old.rows.at(i), new.rows.at(j), budget);
            let (a, b) = (a.at(i).bag(side_a, budget), b.at(j).bag(side_b, budget));
            let title = |row: &[GridCell<'_>]| {
                row.first()
                    .filter(|cell| !cell.members.is_empty())
                    .map(|cell| cell.key)
            };
            let titled =
                title(old.rows.at(i)).is_some_and(|key| Some(key) == title(new.rows.at(j)));
            let percent = shared.max(rarity.percent(a, b, budget)) + if titled { 50 } else { 0 };
            if percent < ROW_PERCENT {
                0
            } else {
                percent + shared
            }
        };
        pair_sequences(&keys(a), &keys(b), &mut score, self.budget)
    }

    fn pair_columns(
        &mut self,
        old: &Grid<'_>,
        new: &Grid<'_>,
        a: &[Part],
        b: &[Part],
        rows: &[(u32, u32)],
    ) -> Vec<(u32, u32)> {
        let keys = |parts: &[Part]| parts.iter().map(|part| part.key).collect::<Vec<_>>();
        let cells = |grid: &Grid<'_>, row: usize| -> Vec<Option<u64>> {
            let mut out = vec![None; grid.columns];
            for cell in grid.rows.at(row) {
                if let Some(slot) = out
                    .get_mut(cell.column)
                    .filter(|_| !cell.members.is_empty())
                {
                    *slot = Some(cell.key);
                }
            }
            out
        };
        let sample: Vec<_> = rows
            .iter()
            .take(COLUMN_SAMPLE_ROWS)
            .map(|&(i, j)| (cells(old, i as usize), cells(new, j as usize)))
            .collect();
        let same_width = old.columns == new.columns;
        let (side_a, side_b, rarity) = (self.a, self.b, &self.rarity);
        let mut score = |i: usize, j: usize, budget: &mut Budget<'_>| {
            budget.spend(sample.len());
            let equal = |(a, b): &&(Vec<Option<u64>>, Vec<Option<u64>>)| {
                a.at(i).is_some() && a.at(i) == b.at(j)
            };
            let shared = sample.iter().filter(equal).count();
            let title = sample.first().filter(equal).is_some();
            let percent = rarity.percent(
                a.at(i).bag(side_a, budget),
                b.at(j).bag(side_b, budget),
                budget,
            );
            let shared = (100 * shared).checked_div(sample.len()).unwrap_or(0) as u32;
            let known = percent.max(shared) + if title { 100 } else { 0 };
            if known >= ROW_PERCENT {
                2 * known + u32::from(i == j)
            } else {
                u32::from(same_width && i == j)
            }
        };
        pair_sequences(&keys(a), &keys(b), &mut score, self.budget)
    }

    fn cells(
        &mut self,
        old: &[GridCell<'_>],
        new: &[GridCell<'_>],
        old_row: &Part,
        new_row: &Part,
        columns: &[(u32, u32)],
    ) {
        let columns = columns.iter().map(|&(i, j)| (i as usize, j as usize));
        for (i, j) in columns {
            let at = |cells: &[GridCell<'_>], column: usize| {
                cells.binary_search_by_key(&column, |cell| cell.column).ok()
            };
            let a = at(old, i).map(|index| old.at(index));
            let b = at(new, j).map(|index| new.at(index));
            if a.map(|cell| cell.key) == b.map(|cell| cell.key) {
                continue;
            }
            self.cell(a, b, old_row, new_row);
        }
    }

    fn cell(
        &mut self,
        a: Option<&GridCell<'_>>,
        b: Option<&GridCell<'_>>,
        old_row: &Part,
        new_row: &Part,
    ) {
        let read = |cell: Option<&GridCell<'_>>| {
            cell.and_then(|cell| (self.formula)(cell.cell))
                .map(str::to_owned)
        };
        let (old_formula, new_formula) = (read(a), read(b));
        let text = |side: &Side<'_>, cell: Option<&GridCell<'_>>| {
            cell.map(|cell| side.text(&cell.members))
        };
        let (old_text, new_text) = (text(self.a, a), text(self.b, b));
        let has_formula = old_formula.is_some() || new_formula.is_some();
        let long = |text: &Option<String>| text.as_ref().is_some_and(|t| t.len() > LONG_CELL);
        if let (Some(a), Some(b)) = (a, b)
            && !has_formula
            && (old_text == new_text || long(&old_text) && long(&new_text))
        {
            self.blocks(&a.members, &b.members);
            return;
        }
        let edit = match (&old_formula, &new_formula) {
            (Some(_), None) => CellEdit::FormulaToValue,
            (None, Some(_)) => CellEdit::ValueToFormula,
            (old, new) if old == new => CellEdit::Value,
            _ if old_text == new_text => CellEdit::Formula,
            _ => CellEdit::FormulaAndValue,
        };
        let change_type = match (a, b) {
            (None, _) => ChangeType::Insert,
            (_, None) => ChangeType::Delete,
            _ => ChangeType::Replace,
        };
        let address = |row: &Part, cell: Option<&GridCell<'_>>| {
            let cell = cell?;
            let mut steps = row.address.steps().to_vec();
            if let Some(Step::Row(row)) = steps.pop() {
                steps.push(Step::Cell {
                    row,
                    cell: cell.index,
                });
            }
            Some(crate::Address::new(steps))
        };
        self.out.push(Change {
            address_a: address(old_row, a),
            address_b: address(new_row, b),
            old_text,
            new_text,
            cell: Some(CellChange {
                edit,
                old_formula,
                new_formula,
            }),
            ..Change::new(change_type, Unit::Cell)
        });
    }
}

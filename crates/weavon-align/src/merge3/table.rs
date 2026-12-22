//! The merge of tables: columns, then rows, then cells.

use weavon_ast::align::{Budget, NoteBodies, key};
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Cell, Row, Table, TableBody, TableFoot, TableHead, Text};

use super::order::{Clash, Links, Slot, Triple, merge_order};
use super::{ConflictKind, MOVE_WORDS, Merger, PAIR_PERCENT, Three, block_marker, marker_attr};
use super::{merge_attr, pick};
use crate::compare::{mix, text_of};
use crate::similar::{Bag, Rarity};

/// The score that an equal column head or an equal first cell adds.
const TITLE_PERCENT: u32 = 50;

/// One table as a list of row lists: the head, the head and the rows of
/// each body, and the foot.
struct Grid<'t> {
    table: &'t Table,
    sections: Vec<&'t [Row]>,
    columns: usize,
}

impl<'t> Grid<'t> {
    fn new(table: &'t Table) -> Self {
        let mut sections: Vec<&[Row]> = vec![&table.head.rows];
        for body in &table.bodies {
            sections.extend([body.head.as_slice(), body.body.as_slice()]);
        }
        sections.push(&table.foot.rows);
        let cells = sections
            .iter()
            .copied()
            .flatten()
            .map(|row| row.cells.len());
        let columns = cells.max().unwrap_or(0).max(table.col_specs.len());
        Self {
            table,
            sections,
            columns,
        }
    }

    fn rows(&self) -> impl Iterator<Item = &'t Row> {
        self.sections.iter().copied().flatten()
    }

    /// `true` when each row has one cell in each column.
    fn is_plain(&self) -> bool {
        self.columns == self.table.col_specs.len()
            && self.rows().all(|row| {
                let plain = |cell: &Cell| cell.row_span == 1 && cell.col_span == 1;
                row.cells.len() == self.columns && row.cells.iter().all(plain)
            })
    }

    fn same_shape(&self, other: &Self) -> bool {
        let lengths = |grid: &Self| {
            grid.sections
                .iter()
                .map(|rows| rows.len())
                .collect::<Vec<_>>()
        };
        let spans = |row: &Row| -> Vec<(i64, i64)> {
            let cells = row.cells.iter();
            cells.map(|cell| (cell.row_span, cell.col_span)).collect()
        };
        self.columns == other.columns
            && self.table.col_specs.len() == other.table.col_specs.len()
            && lengths(self) == lengths(other)
            && self.rows().map(spans).eq(other.rows().map(spans))
    }
}

#[derive(Default)]
struct Lanes {
    keys: Vec<u64>,
    cells: Vec<Vec<u64>>,
    bags: Vec<Bag>,
    titles: Vec<Option<u64>>,
}

impl Lanes {
    fn push(&mut self, cells: &[&Cell], budget: &mut Budget<'_>) {
        let hash = |cell: &&Cell| key(&cell.content, NoteBodies::Hash);
        let keys: Vec<u64> = cells.iter().map(hash).collect();
        let bags: Vec<Bag> = cells
            .iter()
            .map(|cell| Bag::of_text(&text_of(&cell.content), budget))
            .collect();
        let title = cells.first().filter(|cell| !cell.content.is_empty());
        self.titles.push(title.map(hash));
        self.keys
            .push(keys.iter().fold(0, |all, &key| mix(all ^ key)));
        self.bags.push(Bag::union(&bags));
        let mut sorted = keys;
        sorted.sort_unstable();
        self.cells.push(sorted);
    }

    fn links(base: &Self, side: &Self, budget: &mut Budget<'_>) -> Links {
        let rarity = Rarity::new(base.bags.iter().chain(&side.bags));
        let mut percent = |i: usize, j: usize, budget: &mut Budget<'_>| {
            let (a, b) = (base.cells.at(i), side.cells.at(j));
            budget.spend(a.len() + b.len());
            let shared = 200 * shared(a, b) / (a.len() + b.len()).max(1);
            let title = base.titles.at(i);
            let titled = title.is_some() && title == side.titles.at(j);
            let percent = rarity.percent(base.bags.at(i), side.bags.at(j), budget);
            percent.max(shared as u32) + if titled { TITLE_PERCENT } else { 0 }
        };
        let movable = |i: usize| base.bags.at(i).tokens().len() + 1 >= MOVE_WORDS;
        Links::new(
            &base.keys,
            &side.keys,
            PAIR_PERCENT,
            &mut percent,
            &movable,
            budget,
        )
    }
}

/// The number of values that two sorted lists share.
fn shared(a: &[u64], b: &[u64]) -> usize {
    let (mut i, mut j, mut count) = (0, 0, 0);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        count += usize::from(x == y);
        (i, j) = (i + usize::from(x <= y), j + usize::from(y <= x));
    }
    count
}

fn column_lanes(grid: &Grid<'_>, budget: &mut Budget<'_>) -> Lanes {
    let mut lanes = Lanes::default();
    for column in 0..grid.columns {
        let cells: Vec<&Cell> = grid
            .rows()
            .filter_map(|row| row.cells.get(column))
            .collect();
        lanes.push(&cells, budget);
    }
    lanes
}

fn row_lanes(rows: &[Row], columns: &[u32], budget: &mut Budget<'_>) -> Lanes {
    let mut lanes = Lanes::default();
    for row in rows {
        let cells = columns.iter();
        let cells: Vec<&Cell> = cells
            .filter_map(|&column| row.cells.get(column as usize))
            .collect();
        lanes.push(&cells, budget);
    }
    lanes
}

struct SideLinks {
    columns: Links,
    rows: Vec<Links>,
}

impl SideLinks {
    fn new(base: &Grid<'_>, side: &Grid<'_>, plain: bool, budget: &mut Budget<'_>) -> Self {
        let mut columns = if plain {
            let (base, side) = (column_lanes(base, budget), column_lanes(side, budget));
            Lanes::links(&base, &side, budget)
        } else {
            Links::identity(base.columns)
        };
        let linked: Vec<(u32, u32)> = columns
            .of
            .iter()
            .enumerate()
            .filter_map(|(column, link)| Some((column as u32, link.as_ref()?.at)))
            .collect();
        let (base_columns, side_columns): (Vec<u32>, Vec<u32>) = linked.iter().copied().unzip();
        let sections = || base.sections.iter().zip(&side.sections);
        let mut rows: Vec<Links> = sections()
            .map(|(base, side)| {
                if !plain {
                    return Links::identity(base.len());
                }
                let base = row_lanes(base, &base_columns, budget);
                let side = row_lanes(side, &side_columns, budget);
                Lanes::links(&base, &side, budget)
            })
            .collect();
        let mut changed = vec![false; base.columns];
        for ((base, side), rows) in sections().zip(&mut rows) {
            rows.mark_equal(|i, j| {
                let (old, new) = (base.at(i as usize), side.at(j as usize));
                let mut equal = old.attr == new.attr;
                for &(a, b) in &linked {
                    if old.cells.get(a as usize) != new.cells.get(b as usize) {
                        *changed.at_mut(a as usize) = true;
                        equal = false;
                    }
                }
                equal
            });
        }
        columns.mark_equal(|i, j| {
            let specs = (&base.table.col_specs, &side.table.col_specs);
            !changed.copy_at(i as usize) && specs.0.get(i as usize) == specs.1.get(j as usize)
        });
        Self { columns, rows }
    }
}

struct Plan<'t> {
    grids: Three<Grid<'t>>,
    columns: Vec<Triple>,
    plain: bool,
}

impl Merger<'_, '_> {
    /// Merges three tables. `None` means that the changes have no common
    /// result.
    pub(super) fn table(&mut self, base: &Table, ours: &Table, theirs: &Table) -> Option<Table> {
        let grids = Three { base, ours, theirs }.map(Grid::new);
        let bodies = base.bodies.len();
        if ours.bodies.len() != bodies || theirs.bodies.len() != bodies {
            return None;
        }
        let plain = grids.base.is_plain() && grids.ours.is_plain() && grids.theirs.is_plain();
        if !plain && !(grids.base.same_shape(&grids.ours) && grids.base.same_shape(&grids.theirs)) {
            return None;
        }
        let our_links = SideLinks::new(&grids.base, &grids.ours, plain, self.budget);
        let their_links = SideLinks::new(&grids.base, &grids.theirs, plain, self.budget);
        let mut same_column = |o: u32, t: u32| {
            if ours.col_specs.get(o as usize) != theirs.col_specs.get(t as usize) {
                return false;
            }
            let cell = |rows: &'_ [Row], row: u32, column: u32| {
                rows.at(row as usize).cells.get(column as usize).cloned()
            };
            let sections = grids.ours.sections.iter().zip(&grids.theirs.sections);
            let links = our_links.rows.iter().zip(&their_links.rows);
            sections.zip(links).all(|((ours, theirs), links)| {
                links.0.of.iter().zip(&links.1.of).all(|pair| match pair {
                    (Some(i), Some(j)) => cell(ours, i.at, o) == cell(theirs, j.at, t),
                    _ => true,
                })
            })
        };
        let mut columns = Vec::new();
        for slot in merge_order(&our_links.columns, &their_links.columns, &mut same_column) {
            match slot {
                Slot::One(triple) => columns.push(triple),
                Slot::Clash(_) => return None,
            }
        }
        let mut col_specs = Vec::with_capacity(base.col_specs.len());
        for column in columns.iter().filter(|_| !base.col_specs.is_empty()) {
            let spec = |table: &Table, at: Option<u32>| {
                at.and_then(|at| table.col_specs.get(at as usize).copied())
            };
            let specs = (
                spec(base, column.base),
                spec(ours, column.ours),
                spec(theirs, column.theirs),
            );
            col_specs.extend(match specs {
                (Some(base), Some(ours), Some(theirs)) => Some(pick(base, ours, theirs)?),
                (_, ours, theirs) => ours.or(theirs),
            });
        }
        let plan = Plan {
            grids,
            columns,
            plain,
        };
        let mut sections = Vec::with_capacity(our_links.rows.len());
        for (section, (ours, theirs)) in our_links.rows.iter().zip(&their_links.rows).enumerate() {
            sections.push(self.rows(&plan, section, ours, theirs));
        }
        let mut sections = sections.into_iter();
        let mut next = || sections.next().unwrap_or_default();
        let head = TableHead {
            attr: merge_attr(&base.head.attr, &ours.head.attr, &theirs.head.attr)?,
            rows: next(),
        };
        let mut merged = Vec::with_capacity(bodies);
        for ((base, ours), theirs) in base.bodies.iter().zip(&ours.bodies).zip(&theirs.bodies) {
            merged.push(TableBody {
                attr: merge_attr(&base.attr, &ours.attr, &theirs.attr)?,
                row_head_columns: pick(
                    base.row_head_columns,
                    ours.row_head_columns,
                    theirs.row_head_columns,
                )?,
                head: next(),
                body: next(),
            });
        }
        Some(Table {
            attr: merge_attr(&base.attr, &ours.attr, &theirs.attr)?,
            caption: self.caption(&base.caption, &ours.caption, &theirs.caption),
            col_specs,
            head,
            bodies: merged,
            foot: TableFoot {
                attr: merge_attr(&base.foot.attr, &ours.foot.attr, &theirs.foot.attr)?,
                rows: next(),
            },
        })
    }

    fn rows(&mut self, plan: &Plan<'_>, section: usize, ours: &Links, theirs: &Links) -> Vec<Row> {
        let rows = Three {
            base: plan.grids.base.sections.copy_at(section),
            ours: plan.grids.ours.sections.copy_at(section),
            theirs: plan.grids.theirs.sections.copy_at(section),
        };
        let mut same = |i: u32, j: u32| {
            let (ours, theirs) = (rows.ours.at(i as usize), rows.theirs.at(j as usize));
            ours.attr == theirs.attr
                && plan.columns.iter().all(|column| {
                    let (Some(o), Some(t)) = (column.ours, column.theirs) else {
                        return true;
                    };
                    ours.cells.get(o as usize) == theirs.cells.get(t as usize)
                })
        };
        let mut out = Vec::new();
        for slot in merge_order(ours, theirs, &mut same) {
            match slot {
                Slot::One(triple) => out.extend(self.row(plan, rows, triple)),
                Slot::Clash(clash) => out.extend(self.row_clash(plan, rows, &clash)),
            }
        }
        out
    }

    fn row(&mut self, plan: &Plan<'_>, rows: Three<&[Row]>, triple: Triple) -> Vec<Row> {
        let at = |rows: &'_ [Row], index: Option<u32>| {
            index.and_then(|index| rows.get(index as usize)).cloned()
        };
        let three = (
            at(rows.base, triple.base),
            at(rows.ours, triple.ours),
            at(rows.theirs, triple.theirs),
        );
        let attr = match &three {
            (Some(base), Some(ours), Some(theirs)) => {
                merge_attr(&base.attr, &ours.attr, &theirs.attr)
            }
            (_, ours, theirs) => ours
                .as_ref()
                .or(theirs.as_ref())
                .map(|row| row.attr.clone()),
        };
        let Some(attr) = attr else {
            let list = |index: Option<u32>| index.into_iter().collect();
            let clash = Clash {
                kind: ConflictKind::EditEdit,
                base: list(triple.base),
                ours: list(triple.ours),
                theirs: list(triple.theirs),
            };
            return self.row_clash(plan, rows, &clash);
        };
        let mut cells = Vec::with_capacity(plan.columns.len());
        for column in &plan.columns {
            let cell = |row: &'_ Option<Row>, at: Option<u32>| {
                row.as_ref()?.cells.get(at? as usize).cloned()
            };
            let ours = cell(&three.1, column.ours);
            let theirs = cell(&three.2, column.theirs);
            match (cell(&three.0, column.base), ours, theirs) {
                (Some(base), Some(ours), Some(theirs)) => cells.push(self.cell(Three {
                    base: &base,
                    ours: &ours,
                    theirs: &theirs,
                })),
                (_, None, None) if !plan.plain => {}
                (_, ours, theirs) => cells.push(ours.or(theirs).unwrap_or_default()),
            }
        }
        vec![Row { attr, cells }]
    }

    fn row_clash(&mut self, plan: &Plan<'_>, rows: Three<&[Row]>, clash: &Clash) -> Vec<Row> {
        let of = |rows: &[Row], indices: &[u32]| -> Vec<Row> {
            let rows = indices.iter().filter_map(|&index| rows.get(index as usize));
            rows.cloned().collect()
        };
        let base = of(rows.base, &clash.base);
        let ours = of(rows.ours, &clash.ours);
        let theirs = of(rows.theirs, &clash.theirs);
        let line = |row: &Row| {
            let cells: Vec<String> = row
                .cells
                .iter()
                .map(|cell| text_of(&cell.content))
                .collect();
            cells.join("\t")
        };
        let text = |rows: &[Row]| rows.iter().map(line).collect::<Vec<_>>().join("\n");
        let texts = Three {
            base: text(&base),
            ours: text(&ours),
            theirs: text(&theirs),
        };
        let number = self.record(clash.kind, texts);
        let mark = |row: Row, side: &str, at: fn(&Triple) -> Option<u32>| {
            let marker = marker_attr(number, clash.kind, Some(side));
            let mut attr = row.attr;
            attr.classes.extend(marker.classes);
            attr.attributes
                .retain(|(name, _)| marker.attributes.iter().all(|(own, _)| own != name));
            attr.attributes.extend(marker.attributes);
            let cell = |column: &Triple| {
                let cell = at(column).and_then(|column| row.cells.get(column as usize));
                if plan.plain {
                    Some(cell.cloned().unwrap_or_default())
                } else {
                    cell.cloned()
                }
            };
            let cells = plan.columns.iter().filter_map(cell).collect();
            Row { attr, cells }
        };
        let ours = ours.into_iter().map(|row| mark(row, "ours", |c| c.ours));
        let mut out: Vec<Row> = ours.collect();
        out.extend(
            theirs
                .into_iter()
                .map(|row| mark(row, "theirs", |c| c.theirs)),
        );
        out
    }

    fn cell(&mut self, parts: Three<&Cell>) -> Cell {
        if let Some(cell) = pick(parts.base, parts.ours, parts.theirs) {
            return cell.clone();
        }
        let Three { base, ours, theirs } = parts;
        let frame = (
            merge_attr(&base.attr, &ours.attr, &theirs.attr),
            pick(base.align, ours.align, theirs.align),
        );
        if let (Some(attr), Some(align)) = frame {
            let contents = parts.map(|cell| cell.content.as_slice());
            let content = match (contents.base, contents.ours, contents.theirs) {
                ([base], [ours], [theirs]) => self.part(Three { base, ours, theirs }),
                (base, ours, theirs) => self.blocks(base, ours, theirs),
            };
            return Cell {
                attr,
                align,
                content,
                ..ours.clone()
            };
        }
        let text = |cell: &Cell| {
            let mut text = text_of(&cell.content);
            for (name, value) in &cell.attr.attributes {
                text.push_str(&format!(" {name}={value}"));
            }
            text
        };
        let kind = ConflictKind::EditEdit;
        let number = self.record(kind, parts.map(text));
        // The attributes of a cell can hold its formula.
        let side = |cell: &Cell| {
            let attributes: Vec<(Text, Text)> = cell.attr.attributes.clone();
            let attr = Attr::new("", vec!["cell".into()], attributes);
            vec![Block::div(attr, cell.content.clone())]
        };
        Cell {
            attr: base.attr.clone(),
            align: base.align,
            content: vec![block_marker(number, kind, parts.map(side))],
            ..ours.clone()
        }
    }
}

use weavon_ast::slicing::SliceExt as _;

use weavon_scene::tree::{PandocCell, Slot};
use weavon_scene::{Attach, Role};

use super::{Ctx, Groups, Job, Linker, UnitList, combine, key_of};
use crate::{Class, Gap};

/// The members of each cell of a table.
struct Cells<'g> {
    /// The index in `members` of the first cell of each row, and the end.
    starts: Vec<usize>,
    members: Vec<&'g [u32]>,
    cols: u32,
}

impl<'g> Cells<'g> {
    fn new(rows: &[u32], groups: &'g Groups) -> Self {
        let mut starts = vec![0];
        let mut end = 0;
        for &cols in rows {
            end += cols as usize;
            starts.push(end);
        }
        let mut cells = Self {
            starts,
            members: vec![&[]; end],
            cols: rows.iter().copied().max().unwrap_or(0),
        };
        for (slot, members) in groups {
            if let Slot::Cell { row, col } = *slot
                && let Some(at) = cells.index(row, col)
            {
                *cells.members.at_mut(at) = members;
            }
        }
        cells
    }

    fn index(&self, row: u32, col: u32) -> Option<usize> {
        let at = *self.starts.get(row as usize)? + col as usize;
        (at < *self.starts.get(row as usize + 1)?).then_some(at)
    }

    fn get(&self, row: u32, col: u32) -> &'g [u32] {
        self.index(row, col)
            .map_or(&[], |at| self.members.copy_at(at))
    }

    fn row(&self, row: usize) -> &[&'g [u32]] {
        self.members
            .at(self.starts.copy_at(row)..self.starts.copy_at(row + 1))
    }

    /// The units of the rows.
    fn rows(&self, keys: &[u64]) -> UnitList {
        let mut units = UnitList::default();
        for row in 0..self.starts.len() - 1 {
            add_unit(&mut units, self.row(row), keys);
        }
        units
    }

    /// The units of the columns, from the cells of some rows.
    fn columns(&self, rows: &[u32], keys: &[u64]) -> UnitList {
        let mut units = UnitList::default();
        for col in 0..self.cols {
            let cells: Vec<&[u32]> = rows.iter().map(|&row| self.get(row, col)).collect();
            add_unit(&mut units, &cells, keys);
        }
        units
    }
}

fn add_unit(units: &mut UnitList, cells: &[&[u32]], keys: &[u64]) {
    for cell in cells {
        units.members.extend_from_slice(cell);
    }
    let key = combine(cells.iter().map(|cell| key_of(cell, keys)));
    units.end(key, Role::Body);
}

/// The term and the definitions of an item of a definition list.
#[derive(Default)]
struct Entry {
    item: u32,
    term: Option<u32>,
    definitions: Groups,
}

fn entries(groups: &Groups) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for (slot, members) in groups {
        match *slot {
            Slot::Term { item } => out.push(Entry {
                item,
                term: members.first().copied(),
                definitions: Vec::new(),
            }),
            Slot::Definition { item, .. } => {
                if out.last().is_none_or(|last| last.item != item) {
                    out.push(Entry {
                        item,
                        ..Entry::default()
                    });
                }
                if let Some(last) = out.last_mut() {
                    last.definitions.push((*slot, members.clone()));
                }
            }
            _ => {}
        }
    }
    out
}

fn entry_units(entries: &[Entry], keys: &[u64]) -> UnitList {
    let mut units = UnitList::default();
    for entry in entries {
        let mut members: Vec<u32> = entry.term.into_iter().collect();
        for (_, definition) in &entry.definitions {
            members.extend_from_slice(definition);
        }
        units.members.extend_from_slice(&members);
        units.end(key_of(&members, keys), Role::Body);
    }
    units
}

impl Linker<'_, '_, '_> {
    pub(super) fn table(
        &mut self,
        src: Option<u32>,
        t: u32,
        tree_rows: &[u32],
        tree_groups: &Groups,
        src_groups: &Groups,
        ctx: Ctx,
    ) {
        let ctx = Ctx {
            class: Class::Cell,
            ..ctx
        };
        let scene = self.scene;
        let src_ix = src.and_then(|s| scene.node_ix(s as usize));
        let src_rows = src_ix.map_or(&[][..], |ix| scene.table_rows(ix));
        let tree_cells = Cells::new(tree_rows, tree_groups);
        let src_cells = Cells::new(src_rows, src_groups);
        let row_pairs = self
            .align_units(
                &src_cells.rows(&self.src_keys),
                &tree_cells.rows(&self.tree_keys),
            )
            .pairs;
        let (tree_paired, src_paired): (Vec<u32>, Vec<u32>) = (0..)
            .zip(&row_pairs)
            .filter_map(|(row, pair)| pair.map(|(source, _)| (row, source)))
            .unzip();
        let col_pairs = self
            .align_units(
                &src_cells.columns(&src_paired, &self.src_keys),
                &tree_cells.columns(&tree_paired, &self.tree_keys),
            )
            .pairs;
        let word_table = src.and_then(|s| match &scene.mirror().at(s as usize).attach {
            Some(Attach::Table { table }) => Some(*table),
            _ => None,
        });
        for (row, &row_pair) in row_pairs.iter().enumerate() {
            for (col, members) in tree_cells.row(row).iter().enumerate() {
                let source = row_pair
                    .zip(col_pairs.copy_at(col))
                    .map(|((row, _), (col, _))| (row, col))
                    .filter(|&(row, col)| src_cells.index(row, col).is_some());
                if let (Some((sr, sc)), Some(ix), Some(table)) = (source, src_ix, word_table)
                    && let Some(word) = scene.cell_source(ix, PandocCell::new(sr, sc))
                    && let Some(story) = scene.cell_story(table, word)
                {
                    let slot = Slot::Cell {
                        row: row as u32,
                        col: col as u32,
                    };
                    self.homes.push((story, Gap::start(t, slot)));
                }
                if !members.is_empty() {
                    self.jobs.push(Job::Blocks {
                        src: source
                            .map_or(Vec::new(), |(row, col)| src_cells.get(row, col).to_vec()),
                        tree: members.to_vec(),
                        ctx,
                    });
                }
            }
        }
    }

    pub(super) fn definitions(&mut self, tree_groups: &Groups, src_groups: &Groups, ctx: Ctx) {
        let tree = entries(tree_groups);
        let src = entries(src_groups);
        let pairs = self
            .align_units(
                &entry_units(&src, &self.src_keys),
                &entry_units(&tree, &self.tree_keys),
            )
            .pairs;
        let none = Entry::default();
        for (entry, pair) in tree.iter().zip(pairs) {
            let source = pair.map_or(&none, |(s, _)| src.at(s as usize));
            if let Some(term) = entry.term {
                self.link_one(term, source.term, ctx);
            }
            self.unit_jobs(&entry.definitions, &source.definitions, ctx);
        }
    }
}

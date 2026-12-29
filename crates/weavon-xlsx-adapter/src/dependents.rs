//! Finds the formulas that can read a refused cell.

use std::collections::VecDeque;

use crate::position::CellPos;

const MAX_INDEXED_COLUMNS: u32 = 64;

pub(crate) struct Node {
    pub(crate) sheet: usize,
    pub(crate) pos: CellPos,
    pub(crate) reads: Vec<Area>,
    pub(crate) reads_unnamed_cells: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Area {
    pub(crate) sheet: usize,
    pub(crate) first: CellPos,
    pub(crate) last: CellPos,
}

impl Area {
    fn contains(&self, pos: CellPos) -> bool {
        (self.first.row()..=self.last.row()).contains(&pos.row())
            && (self.first.column()..=self.last.column()).contains(&pos.column())
    }
}

#[inline(never)]
pub(crate) fn refusal_origins(nodes: &[Node], refused: &[usize]) -> Vec<Option<usize>> {
    let mut origins = vec![None; nodes.len()];
    let Some(&any_refused) = refused.first() else {
        return origins;
    };
    let mut queue = VecDeque::new();
    for &node in refused {
        mark(&mut origins, &mut queue, node, node);
    }
    for (node, info) in nodes.iter().enumerate() {
        if info.reads_unnamed_cells {
            mark(&mut origins, &mut queue, node, any_refused);
        }
    }

    let mut readers = Readers::new(nodes);
    while let Some((node, origin)) = queue.pop_front() {
        if let Some(node) = nodes.get(node) {
            for reader in readers.take_readers_of(node.sheet, node.pos) {
                mark(&mut origins, &mut queue, reader, origin);
            }
        }
    }
    origins
}

fn mark(
    origins: &mut [Option<usize>],
    queue: &mut VecDeque<(usize, usize)>,
    node: usize,
    origin: usize,
) {
    if let Some(slot @ None) = origins.get_mut(node) {
        *slot = Some(origin);
        queue.push_back((node, origin));
    }
}

type CellKey = (usize, CellPos);
type ColumnKey = (usize, u32);
type ColumnAreas = Vec<(Area, usize)>;

#[derive(Default)]
struct Readers {
    cells: Vec<(CellKey, Vec<usize>)>,
    columns: Vec<(ColumnKey, ColumnAreas)>,
    wide: Vec<(Area, usize)>,
}

fn push_grouped<K: Ord, V>(entries: &mut Vec<(K, Vec<V>)>, key: K, value: V) {
    match entries.binary_search_by(|(k, _)| k.cmp(&key)) {
        Ok(idx) => entries[idx].1.push(value),
        Err(idx) => entries.insert(idx, (key, vec![value])),
    }
}

impl Readers {
    #[inline(never)]
    fn new(nodes: &[Node]) -> Self {
        let mut readers = Self::default();
        for (index, node) in nodes.iter().enumerate() {
            for &area in &node.reads {
                let columns = area.first.column()..=area.last.column();
                if area.first == area.last {
                    push_grouped(&mut readers.cells, (area.sheet, area.first), index);
                } else if columns.end() - columns.start() < MAX_INDEXED_COLUMNS {
                    for column in columns {
                        push_grouped(&mut readers.columns, (area.sheet, column), (area, index));
                    }
                } else {
                    readers.wide.push((area, index));
                }
            }
        }
        readers
    }

    #[inline(never)]
    fn take_readers_of(&mut self, sheet: usize, pos: CellPos) -> Vec<usize> {
        let mut found = match self.cells.binary_search_by_key(&(sheet, pos), |(k, _)| *k) {
            Ok(idx) => std::mem::take(&mut self.cells[idx].1),
            Err(_) => Vec::new(),
        };
        let mut take_from = |ranges: &mut Vec<(Area, usize)>| {
            ranges.retain(|(area, node)| {
                let reads = area.sheet == sheet && area.contains(pos);
                if reads {
                    found.push(*node);
                }
                !reads
            });
        };
        if let Ok(idx) = self
            .columns
            .binary_search_by_key(&(sheet, pos.column()), |(k, _)| *k)
        {
            take_from(&mut self.columns[idx].1);
        }
        take_from(&mut self.wide);
        found
    }
}

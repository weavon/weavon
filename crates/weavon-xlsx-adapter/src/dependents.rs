//! Finds the formulas that can read a refused cell.

use std::collections::{HashMap, VecDeque};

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

pub(crate) fn refusal_origins(nodes: &[Node], refused: &[usize]) -> Vec<Option<usize>> {
    let mut origins = vec![None; nodes.len()];
    let Some(&any_refused) = refused.first() else {
        return origins;
    };
    let reads_unnamed = (0..nodes.len())
        .filter(|&node| nodes.get(node).is_some_and(|node| node.reads_unnamed_cells));
    let mut queue = VecDeque::new();
    let sources = refused.iter().map(|&node| (node, node));
    for (node, origin) in sources.chain(reads_unnamed.map(|node| (node, any_refused))) {
        mark(&mut origins, &mut queue, node, origin);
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

#[derive(Default)]
struct Readers {
    cells: HashMap<(usize, CellPos), Vec<usize>>,
    columns: HashMap<(usize, u32), Vec<(Area, usize)>>,
    wide: Vec<(Area, usize)>,
}

impl Readers {
    fn new(nodes: &[Node]) -> Self {
        let mut readers = Self::default();
        for (index, node) in nodes.iter().enumerate() {
            for &area in &node.reads {
                let columns = area.first.column()..=area.last.column();
                if area.first == area.last {
                    let key = (area.sheet, area.first);
                    readers.cells.entry(key).or_default().push(index);
                } else if columns.end() - columns.start() < MAX_INDEXED_COLUMNS {
                    for column in columns {
                        let key = (area.sheet, column);
                        readers.columns.entry(key).or_default().push((area, index));
                    }
                } else {
                    readers.wide.push((area, index));
                }
            }
        }
        readers
    }

    fn take_readers_of(&mut self, sheet: usize, pos: CellPos) -> Vec<usize> {
        let mut found = self.cells.remove(&(sheet, pos)).unwrap_or_default();
        let mut take_from = |ranges: &mut Vec<(Area, usize)>| {
            ranges.retain(|(area, node)| {
                let reads = area.sheet == sheet && area.contains(pos);
                if reads {
                    found.push(*node);
                }
                !reads
            });
        };
        if let Some(ranges) = self.columns.get_mut(&(sheet, pos.column())) {
            take_from(ranges);
        }
        take_from(&mut self.wide);
        found
    }
}

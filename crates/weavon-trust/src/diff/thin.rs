use std::collections::BTreeMap;

use weavon_cos::ObjRef;

use super::geometry::{Extent, Point, Side, length};
use crate::budget::Budget;
use crate::error::Result;

pub(super) const WIDE_LINE: f64 = 4.0;
/// A reader draws each line with one dot of the screen or more.
const LEAST_WIDTH: f64 = 0.75;
const CELL: f64 = 2.0;
const STEP: f64 = CELL / 2.0;
const PARTS: [Part; 3] = [
    Part::new(LETTER, LETTER, 0.6),
    Part::new(WORD, LETTER, 0.4),
    Part::new(LETTER, WORD, 0.4),
];
const LETTER: usize = 6;
const WORD: usize = 18;
const BLOCK: usize = WORD;
const CELLS: usize = BLOCK * BLOCK;
const VALUES_PER_POINT: usize = 8;
const SUMS: usize = 2 * BLOCK + 1;

#[derive(Debug, Clone, Copy)]
pub(super) struct ThinLine {
    side: Side,
    width: f64,
    stopped_light: f64,
}

/// A line of an object on a page.
pub(super) struct PlacedLine {
    pub(super) page: usize,
    pub(super) object: Option<ObjRef>,
    pub(super) line: ThinLine,
}

impl ThinLine {
    pub(super) fn new(side: Side, width: f64, stopped_light: f64) -> Self {
        ThinLine {
            side,
            width: width.max(LEAST_WIDTH),
            stopped_light,
        }
    }

    fn steps(&self) -> [usize; 2] {
        let [from, to] = self.side;
        let along = length([to[0] - from[0], to[1] - from[1]]);
        [along, self.width].map(|len| ((len / STEP).ceil() as usize).max(1))
    }

    fn points(&self) -> impl Iterator<Item = (Point, f64)> {
        let [from, to] = self.side;
        let [along, across] = self.steps();
        let way = [to[0] - from[0], to[1] - from[1]];
        let len = length(way);
        let side = match len > 0.0 {
            true => [-way[1] / len, way[0] / len],
            false => [0.0, 1.0],
        };
        let area = len.max(self.width) * self.width / (along * across) as f64;
        let width = self.width;
        (0..along * across).map(move |index| {
            let share = ((index / across) as f64 + 0.5) / along as f64;
            let shift = (((index % across) as f64 + 0.5) / across as f64 - 0.5) * width;
            let at = |axis: usize| from[axis] + share * way[axis] + shift * side[axis];
            ([at(0), at(1)], area)
        })
    }
}

pub(super) fn hidden_areas(
    lines: &[PlacedLine],
    budget: &mut Budget,
) -> Result<Vec<(Option<ObjRef>, Extent)>> {
    let mut grid = Grid::default();
    for PlacedLine { line, .. } in lines {
        let [along, across] = line.steps();
        budget.take(
            along
                .saturating_mul(across)
                .saturating_mul(VALUES_PER_POINT),
        )?;
        for (point, area) in line.points() {
            grid.paint(point, area * line.stopped_light, budget)?;
        }
    }
    grid.find_hidden(budget)?;
    let mut slots = Slots::default();
    let mut areas: Vec<(Option<ObjRef>, Extent)> = Vec::new();
    for PlacedLine { object, line, .. } in lines {
        for (point, _) in line.points() {
            if grid.is_hidden(point) {
                let dot = Extent {
                    low: point,
                    high: point,
                };
                let dot = dot.grown(STEP);
                let slot = slots.of(*object, block_and_cell(point).0);
                match areas.get_mut(slot) {
                    Some((_, area)) => *area = area.with(dot),
                    None => areas.push((*object, dot)),
                }
            }
        }
    }
    Ok(areas)
}

/// The size of a part of the grid, and the painted share that makes the text
/// in it unreadable.
struct Part {
    columns: usize,
    rows: usize,
    least_share: f64,
}

impl Part {
    const fn new(columns: usize, rows: usize, least_share: f64) -> Self {
        Part {
            columns,
            rows,
            least_share,
        }
    }
}

type Place = [i64; 2];

/// Gives the next free number to each new place of an object.
#[derive(Default)]
struct Slots(BTreeMap<(Option<ObjRef>, Place), usize>);

impl Slots {
    fn of(&mut self, object: Option<ObjRef>, place: Place) -> usize {
        let next = self.0.len();
        *self.0.entry((object, place)).or_insert(next)
    }

    fn get(&self, place: Place) -> Option<usize> {
        self.0.get(&(None, place)).copied()
    }

    fn places(&self) -> impl Iterator<Item = Place> {
        self.0.keys().map(|&(_, place)| place)
    }
}

#[derive(Default)]
struct Grid {
    slots: Slots,
    blocks: Vec<Block>,
}

struct Block {
    painted: [f64; CELLS],
    is_hidden: [bool; CELLS],
}

fn block_and_cell(point: Point) -> (Place, usize) {
    let cells = point.map(|at| (at / CELL).floor() as i64);
    let side = BLOCK as i64;
    let [column, row] = cells.map(|cell| cell.rem_euclid(side) as usize);
    (
        cells.map(|cell| cell.div_euclid(side)),
        row * BLOCK + column,
    )
}

impl Grid {
    fn paint(&mut self, point: Point, area: f64, budget: &mut Budget) -> Result<()> {
        let (place, cell) = block_and_cell(point);
        let slot = self.slots.of(None, place);
        if slot == self.blocks.len() {
            budget.take(4 * CELLS)?;
            self.blocks.push(Block {
                painted: [0.0; CELLS],
                is_hidden: [false; CELLS],
            });
        }
        let share = &mut self.blocks[slot].painted[cell];
        *share = (*share + area / (CELL * CELL)).min(1.0);
        Ok(())
    }

    fn is_hidden(&self, point: Point) -> bool {
        let (place, cell) = block_and_cell(point);
        let slot = self.slots.get(place);
        slot.is_some_and(|slot| self.blocks[slot].is_hidden[cell])
    }

    fn find_hidden(&mut self, budget: &mut Budget) -> Result<()> {
        let mut first_blocks_of_parts = Slots::default();
        for [x, y] in self.slots.places() {
            for place in [[x, y], [x - 1, y], [x, y - 1], [x - 1, y - 1]] {
                first_blocks_of_parts.of(None, place);
            }
        }
        for [x, y] in first_blocks_of_parts.places() {
            budget.take(4 * CELLS)?;
            let near = [[0, 0], [1, 0], [0, 1], [1, 1]];
            let near = near.map(|step| (step, self.slots.get([x + step[0], y + step[1]])));
            let mut painted = vec![0.0; SUMS * SUMS];
            for (step, slot) in near {
                let Some(slot) = slot else {
                    continue;
                };
                for (cell, share) in self.blocks[slot].painted.iter().enumerate() {
                    painted[sum_of(cell, step) + SUMS + 1] = *share;
                }
            }
            let Some(hidden) = hidden_cells(&sums(&painted, SUMS)) else {
                continue;
            };
            for (step, slot) in near {
                let Some(slot) = slot else {
                    continue;
                };
                for (cell, is_hidden) in self.blocks[slot].is_hidden.iter_mut().enumerate() {
                    *is_hidden |= hidden[sum_of(cell, step)] > 0.5;
                }
            }
        }
        Ok(())
    }
}

fn sum_of(cell: usize, [right, up]: Place) -> usize {
    let (column, row) = (cell % BLOCK, cell / BLOCK);
    (row + up as usize * BLOCK) * SUMS + column + right as usize * BLOCK
}

fn hidden_cells(painted: &[f64]) -> Option<Vec<f64>> {
    let mut parts = vec![0.0; SUMS * SUMS];
    let mut has_part = false;
    for part in PARTS {
        let (width, height) = (part.columns, part.rows);
        let least = part.least_share * (width * height) as f64;
        for first in (0..CELLS).map(|cell| sum_of(cell, [0, 0])) {
            let last = first + height * SUMS;
            let paint =
                painted[last + width] - painted[last] - painted[first + width] + painted[first];
            if paint > least {
                has_part = true;
                parts[first] += 1.0;
                parts[first + width] -= 1.0;
                parts[last] -= 1.0;
                parts[last + width] += 1.0;
            }
        }
    }
    has_part.then(|| sums(&parts, SUMS))
}

fn sums(cells: &[f64], columns: usize) -> Vec<f64> {
    let mut sums: Vec<f64> = Vec::with_capacity(cells.len());
    for row in cells.chunks(columns) {
        let below = sums.len().checked_sub(columns);
        let mut sum = 0.0;
        for (column, cell) in row.iter().enumerate() {
            sum += cell;
            sums.push(sum + below.map_or(0.0, |below| sums[below + column]));
        }
    }
    sums
}

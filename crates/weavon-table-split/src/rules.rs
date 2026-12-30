use crate::geometry::{Axis, GridLine, Interval};

pub(crate) const ALIGN_PT: f32 = 1.5;
const JOIN_PT: f32 = 1.5;
pub(crate) const CROSS_PT: f32 = 2.0;
const MAX_LINES: usize = 4096;

pub(crate) struct Region {
    pub(crate) x: Interval,
    pub(crate) y: Interval,
    pub(crate) across: Vec<GridLine>,
    pub(crate) walls: Vec<GridLine>,
}

pub(crate) fn regions(lines: &[GridLine]) -> (Vec<Region>, Vec<GridLine>) {
    let of_axis = |axis: Axis| {
        let usable = lines
            .iter()
            .filter(|line| line.axis == axis && line.is_usable());
        merge_collinear(usable.map(GridLine::ordered).collect())
    };
    let (across, down) = (of_axis(Axis::Horizontal), of_axis(Axis::Vertical));
    if across.len() > MAX_LINES || down.len() > MAX_LINES {
        return (Vec::new(), across);
    }
    let mut parent: Vec<usize> = (0..across.len() + down.len()).collect();
    for (h, horizontal) in across.iter().enumerate() {
        for (v, vertical) in down.iter().enumerate() {
            if reaches(horizontal, vertical.at) && reaches(vertical, horizontal.at) {
                let (a, b) = (root(&mut parent, h), root(&mut parent, across.len() + v));
                parent[a] = b;
            }
        }
    }
    let mut members: Vec<(Vec<GridLine>, Vec<GridLine>)> = vec![Default::default(); parent.len()];
    for (index, &line) in across.iter().chain(&down).enumerate() {
        let group = &mut members[root(&mut parent, index)];
        if index < across.len() {
            group.0.push(line);
        } else {
            group.1.push(line);
        }
    }
    let (mut regions, mut open) = (Vec::new(), Vec::new());
    for (across, down) in members {
        match region(&across, &down) {
            Some(region) => regions.push(region),
            None => open.extend(across),
        }
    }
    weavon_base::sort::sort_by(&mut open, |a, b| a.at.total_cmp(&b.at));
    weavon_base::sort::sort_by(&mut regions, |a, b| a.y.lo.total_cmp(&b.y.lo));
    (regions, open)
}

fn reaches(line: &GridLine, at: f32) -> bool {
    line.from - CROSS_PT <= at && at <= line.to + CROSS_PT
}

fn region(across: &[GridLine], down: &[GridLine]) -> Option<Region> {
    let first = across.first()?;
    let (mut x, mut y) = (first.extent(), Interval::new(first.at, first.at));
    for line in across {
        x = x.union(line.extent());
        y = y.union(Interval::new(line.at, line.at));
    }
    for line in down {
        x = x.union(Interval::new(line.at, line.at));
        y = y.union(line.extent());
    }
    let mut walls = down.to_vec();
    walls.retain(|wall| wall.at - x.lo > ALIGN_PT && x.hi - wall.at > ALIGN_PT);
    (!walls.is_empty()).then_some(Region {
        x,
        y,
        across: across.to_vec(),
        walls,
    })
}

fn root(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

fn merge_collinear(mut lines: Vec<GridLine>) -> Vec<GridLine> {
    weavon_base::sort::sort_by(&mut lines, |a, b| a.at.total_cmp(&b.at));
    let mut merged: Vec<GridLine> = Vec::new();
    let mut start = 0;
    while let Some(first) = lines.get(start).copied() {
        let end = start + lines[start..].partition_point(|line| line.at - first.at <= ALIGN_PT);
        let group = &mut lines[start..end];
        weavon_base::sort::sort_by(group, |a, b| a.from.total_cmp(&b.from));
        let in_group = merged.len();
        for line in group {
            match merged[in_group..].last_mut() {
                Some(last) if line.from <= last.to + JOIN_PT => last.to = last.to.max(line.to),
                _ => merged.push(GridLine {
                    at: first.at,
                    ..*line
                }),
            }
        }
        start = end;
    }
    merged
}

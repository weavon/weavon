use super::*;
use weavon_xlsx_calc_core::{MAX_COLS, MAX_ROWS};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Projection {
    Merged,
    ToBranch(Side),
    FromBranch(Side),
}

struct Breakpoint {
    base: u32,
    at: i64,
    count: i64,
    offset: i64,
}

#[derive(Default)]
pub(super) struct Layout {
    pub shifts: Vec<Shift>,
    paths: Map<(u32, Axis, Projection), Vec<Breakpoint>>,
    pub(super) names: Map<String, (u32, String)>,
    pub(super) deleted: Set<u32>,
    pub(super) renamed: Set<(u32, Side)>,
}
fn index(pos: CellPos, axis: Axis) -> u32 {
    match axis {
        Axis::Row => pos.row,
        Axis::Column => pos.col,
    }
}
fn lines(data: &Block, axis: Axis, f: &mut Fuel) -> Result<Map<u32, Digest32>> {
    let mut lines = Map::<u32, Sha256>::new();
    for row in data.kids.iter().filter(|n| n.tag.as_ref() == "row") {
        for cell in row.kids.iter().filter(|n| n.tag.as_ref() == "c") {
            let pos = position(cell)?;
            let Some(v) = cell
                .value("is")
                .or_else(|| cell.value("v"))
                .or_else(|| cell.value("f"))
            else {
                continue;
            };
            f.step(v.len() + 1)?;
            let h = lines.entry(index(pos, axis)).or_default();
            let value = if cell.child("f").is_some() {
                "=formula"
            } else {
                v
            };
            h.update(value.as_bytes());
            h.update(&[0]);
        }
    }
    Ok(lines.into_iter().map(|(i, h)| (i, h.finalize())).collect())
}
fn infer(a: &Block, b: &Block, axis: Axis, f: &mut Fuel) -> Result<Option<(u32, i32)>> {
    let a = lines(a, axis, f)?;
    let b = lines(b, axis, f)?;
    let (Some((&end, _)), Some((&new_end, _))) = (a.last_key_value(), b.last_key_value()) else {
        return Ok(None);
    };
    let diff = new_end as i32 - end as i32;
    if diff == 0 {
        return Ok(None);
    }
    let mut start = None;
    let mut equal = 0;
    for (&i, v) in &a {
        if let Some(j) = i.checked_add_signed(diff)
            && b.get(&j) == Some(v)
            && b.get(&i) != Some(v)
        {
            start.get_or_insert(i.min(j));
            equal += 1;
        }
    }
    let Some(first) = start else { return Ok(None) };
    if equal == 1 && diff > 0 && first == end && b.contains_key(&end) {
        return Ok(None);
    }
    if first < end
        && a.range(first..).any(|(&i, v)| {
            b.get(&i) == Some(v) && i.checked_add_signed(diff).and_then(|j| b.get(&j)) != Some(v)
        })
    {
        return Ok(None);
    }
    Ok(Some((first + 1, diff)))
}
impl Layout {
    pub fn derive(
        trees: &[Block; 3],
        tabs: &[Vec<Tab>; 3],
        options: &Options,
        fuel: &mut [Fuel; 3],
    ) -> Result<Self> {
        let n = options.shifts.len();
        fuel[0].reserve(n.saturating_mul(768))?;
        fuel[0].step(n.saturating_mul(8 + n.checked_ilog2().unwrap_or(0) as usize))?;
        let supplied: Set<_> = options
            .shifts
            .iter()
            .map(|s| (s.sheet_id, s.axis, s.side))
            .collect();
        let mut result = Self {
            shifts: options.shifts.clone(),
            ..Self::default()
        };
        for tab in &tabs[0] {
            let mut final_name = &tab.name;
            for i in 1..3 {
                let side = if i == 1 { Side::Ours } else { Side::Theirs };
                let Some(new) = tabs[i].iter().find(|t| t.id == tab.id) else {
                    result.deleted.insert(tab.id);
                    continue;
                };
                if new.name != tab.name {
                    if final_name != &tab.name && final_name != &new.name {
                        return Err(Error::Conflict(StyleRenameCollision));
                    }
                    result.renamed.insert((tab.id, side));
                    final_name = &new.name
                }
                let Some(a) = data(&trees[0], &tab.path) else {
                    continue;
                };
                let Some(b) = data(&trees[i], &tab.path) else {
                    continue;
                };
                for axis in [Axis::Row, Axis::Column] {
                    if !supplied.contains(&(tab.id, axis, side))
                        && let Some((first, count)) = infer(a, b, axis, &mut fuel[i])?
                    {
                        fuel[i].reserve(768)?;
                        result.shifts.push(Shift {
                            side,
                            sheet_id: tab.id,
                            axis,
                            first,
                            count,
                        })
                    }
                }
            }
            for t in tabs.iter().flatten().filter(|x| x.id == tab.id) {
                result
                    .names
                    .insert(t.name.to_lowercase(), (tab.id, final_name.clone()));
            }
        }
        result
            .shifts
            .sort_unstable_by_key(|s| (s.sheet_id, s.axis, s.first, s.side));
        result
            .shifts
            .dedup_by_key(|s| (s.sheet_id, s.axis, s.first, s.side, s.count));
        let mut start = 0;
        while start < result.shifts.len() {
            let s = result.shifts[start];
            let key = (s.sheet_id, s.axis);
            let mut end = start;
            let mut occupied = 0;
            let mut local = [0i64; 2];
            while end < result.shifts.len() {
                let s = result.shifts[end];
                if (s.sheet_id, s.axis) != key {
                    break;
                }
                fuel[0].step(1)?;
                let limit = if s.axis == Axis::Row {
                    MAX_ROWS
                } else {
                    MAX_COLS
                };
                if s.first == 0 || s.first > limit || s.count == 0 || s.count.unsigned_abs() > limit
                {
                    return Err(Invalid);
                }
                if s.first <= occupied {
                    return Err(Error::Conflict(MoveAnchorCollision));
                }
                occupied = if s.count < 0 {
                    s.first + s.count.unsigned_abs() - 1
                } else {
                    s.first
                };
                let at = i64::from(s.first - 1);
                let count = i64::from(s.count);
                let same = result.shifts.get(end + 1).is_some_and(|t| {
                    (t.sheet_id, t.axis, t.first, t.count) == (s.sheet_id, s.axis, s.first, s.count)
                        && t.side != s.side
                });
                let mut add = |projection, at| {
                    let path = result
                        .paths
                        .entry((s.sheet_id, s.axis, projection))
                        .or_default();
                    let offset = path.last().map_or(0, |p| p.offset) + count;
                    path.push(Breakpoint {
                        base: s.first - 1,
                        at,
                        count,
                        offset,
                    });
                };
                add(Projection::Merged, at);
                for (i, side) in [Side::Ours, Side::Theirs].into_iter().enumerate() {
                    if same || side == s.side {
                        add(Projection::ToBranch(side), at);
                        local[i] += count;
                    } else {
                        add(Projection::FromBranch(side), at + local[i]);
                    }
                }
                end += 1 + usize::from(same);
            }
            start = end;
        }
        Ok(result)
    }

    fn breakpoint(
        &self,
        sheet: u32,
        axis: Axis,
        projection: Projection,
        pos: u32,
    ) -> Option<&Breakpoint> {
        let path = self.paths.get(&(sheet, axis, projection))?;
        let end = path.partition_point(|s| s.at <= i64::from(pos));
        path[..end].last()
    }
    fn deleted_index(
        &self,
        sheet: u32,
        axis: Axis,
        projection: Projection,
        pos: u32,
    ) -> Result<u32> {
        let point = self
            .breakpoint(sheet, axis, projection, pos)
            .ok_or(Invalid)?;
        if point.count >= 0 || i64::from(pos) >= point.at - point.count {
            return Err(Error::Conflict(DeletedTarget));
        }
        Ok(point.base + (i64::from(pos) - point.at) as u32)
    }
    pub(super) fn coordinate(
        &self,
        sheet: u32,
        axis: Axis,
        projection: Projection,
        pos: u32,
        edge: i32,
    ) -> Result<Option<u32>> {
        let mut result = i64::from(pos);
        if let Some(s) = self.breakpoint(sheet, axis, projection, pos) {
            result += s.offset;
            if s.count < 0 && i64::from(pos) < s.at - s.count {
                if edge == 0 {
                    return Ok(None);
                }
                result = s.at + s.offset - s.count - i64::from(edge < 0);
            }
        }
        let limit = if axis == Axis::Row {
            MAX_ROWS
        } else {
            MAX_COLS
        };
        if result >= i64::from(limit) {
            return Err(Error::Conflict(DeletedTarget));
        }
        if result < 0 {
            return Ok(None);
        }
        Ok(Some(result as u32))
    }

    pub fn moved(
        &self,
        sheet: u32,
        projection: Projection,
        pos: CellPos,
    ) -> Result<Option<CellPos>> {
        let r = self.coordinate(sheet, Axis::Row, projection, pos.row, 0)?;
        let c = self.coordinate(sheet, Axis::Column, projection, pos.col, 0)?;
        Ok(r.zip(c).map(|(r, c)| CellPos::new(r, c)))
    }

    pub(super) fn changes_coordinates(&self) -> bool {
        !self.shifts.is_empty() || !self.renamed.is_empty() || !self.deleted.is_empty()
    }

    pub(super) fn replay(
        &self,
        base: &mut Block,
        tabs: &[Vec<Tab>; 3],
        order: [usize; 2],
        f: &mut Fuel,
    ) -> Result<()> {
        let first = [Side::Ours, Side::Theirs][order[0]];
        for projection in [Projection::ToBranch(first), Projection::FromBranch(first)] {
            transport(base, &tabs[0], self, projection, f)?;
        }
        Ok(())
    }
}

pub(super) fn transport(
    tree: &mut Block,
    tabs: &[Tab],
    layout: &Layout,
    side: Projection,
    f: &mut Fuel,
) -> Result<()> {
    for t in tabs {
        let Some(sheet) = tree.by_key_mut(&t.path).and_then(|p| p.kids.first_mut()) else {
            continue;
        };
        let Some(data) = sheet.child_mut("sheetData") else {
            continue;
        };
        for r in data.kids.iter_mut().filter(|r| r.tag.as_ref() == "row") {
            if r.key.starts_with("removed:") {
                continue;
            }
            let y = r
                .get("r")
                .and_then(|n| n.parse::<u32>().ok())
                .and_then(|n| n.checked_sub(1))
                .ok_or(Invalid)?;
            if let Some(next) = layout.coordinate(t.id, Axis::Row, side, y, 0)? {
                r.key = format!("xlsx_row:{}", next + 1).into();
                r.attr("r", Some(&(next + 1).to_string()), f)?;
            } else {
                let index = layout.deleted_index(t.id, Axis::Row, side, y)?;
                r.key = format!("removed:row:{index}").into();
                r.attr("r", Some(&(index + 1).to_string()), f)?;
                for cell in r.kids.iter_mut().filter(|c| c.tag.as_ref() == "c") {
                    let pos = CellPos::new(index, position(cell)?.col);
                    cell.key = format!("xlsx_cell:{pos}").into();
                    cell.attr("r", Some(&pos.to_string()), f)?;
                }
                continue;
            }
            for cell in r.kids.iter_mut().filter(|c| c.tag.as_ref() == "c") {
                if cell.key.starts_with("removed:") {
                    continue;
                }
                let pos = position(cell)?;
                if let Some(next) = layout.moved(t.id, side, pos)? {
                    cell.key = format!("xlsx_cell:{next}").into();
                    cell.attr("r", Some(&next.to_string()), f)?;
                } else {
                    let index = layout.deleted_index(t.id, Axis::Column, side, pos.col)?;
                    cell.key = format!("removed:cell:{index}").into();
                    cell.attr("r", Some(&CellPos::new(pos.row, index).to_string()), f)?;
                }
                if let Some(formula) = cell.child_mut("f") {
                    layout.rewrite(formula, t.id, side, f)?;
                }
            }
        }
        if !layout.shifts.is_empty() {
            references(sheet, t.id, side, layout, f)?
        }
    }
    if let Some(names) = tree
        .by_key_mut(BOOK)
        .and_then(|b| b.kids.first_mut())
        .and_then(|r| r.child_mut("definedNames"))
    {
        for n in names
            .kids
            .iter_mut()
            .filter(|n| n.tag.as_ref() == "definedName")
        {
            let scope = n
                .get("localSheetId")
                .and_then(|s| s.parse::<usize>().ok())
                .and_then(|i| tabs.get(i))
                .or_else(|| tabs.first())
                .map_or(0, |t| t.id);
            layout.rewrite(n, scope, side, f)?;
        }
    }
    Ok(())
}
fn references(
    node: &mut Block,
    id: u32,
    side: Projection,
    layout: &Layout,
    f: &mut Fuel,
) -> Result<()> {
    if node.tag.as_ref() == "sheetData" {
        return Ok(());
    }
    if node.tag.as_ref() == "formula" {
        let next = layout.formula(&node.skin.text, id, side, f)?;
        node.set_text(&next, f)?;
    }
    for attr in ["ref", "sqref"] {
        if let Some(value) = node.get(attr) {
            let shifted = layout.formula(value, id, side, f)?;
            if value != shifted {
                if !node.skin.head.trim_end().ends_with("/>") && node.kids.is_empty() {
                    return Err(uncertain());
                }
                node.attr(attr, Some(&shifted), f)?;
            }
        }
    }
    if node.tag.as_ref() == "cols" {
        let mut kept = Vec::new();
        for mut child in std::mem::take(&mut node.kids) {
            if child.tag.as_ref() == "col" {
                let bound = |key| {
                    child
                        .get(key)
                        .and_then(|s| s.parse::<u32>().ok())
                        .and_then(|n| n.checked_sub(1))
                        .ok_or(Invalid)
                };
                let first = layout.coordinate(id, Axis::Column, side, bound("min")?, 1)?;
                let last = layout.coordinate(id, Axis::Column, side, bound("max")?, -1)?;
                let Some((a, b)) = first.zip(last).filter(|(a, b)| a <= b) else {
                    continue;
                };
                child.attr("min", Some(&(a + 1).to_string()), f)?;
                child.attr("max", Some(&(b + 1).to_string()), f)?;
                child.key = format!("col:{a}:{b}").into();
            }
            kept.push(child);
        }
        node.kids = kept;
    }
    for child in &mut node.kids {
        references(child, id, side, layout, f)?
    }
    Ok(())
}

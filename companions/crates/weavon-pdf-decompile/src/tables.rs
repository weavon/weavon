use super::*;
use crate::join::Seam;
use crate::lines::{Gutter, Lexicon, Sheet, code};
use crate::roles::finished;
use alloc::collections::BTreeSet;
use alloc::{collections::BTreeMap, vec};
struct Grid {
    columns: usize,
    rows: usize,
    header: usize,
    slots: Vec<(usize, usize, usize, usize, Vec<usize>)>,
    rules: Vec<usize>,
}

fn decimal(b: &Block) -> Option<i32> {
    let value = b
        .text
        .trim()
        .trim_matches(['$', '£', '(', ')', '%', '+', '-']);
    if !value.chars().any(|c| c.is_ascii_digit())
        || !value
            .chars()
            .all(|c| c.is_ascii_digit() || ".,".contains(c))
    {
        return None;
    }
    let n = b.text.find('.').unwrap_or(b.text.len());
    let width = b
        .advances
        .iter()
        .take(b.text[..n].chars().count())
        .fold(0i32, |a, &v| a.saturating_add(v));
    Some(b.bounds.x.saturating_add(width))
}

fn pack(grid: Grid, lines: &mut Vec<Block>, lexicon: &Lexicon, f: &mut Fuel) -> Result<()> {
    let mut slots = grid.slots;
    slots.sort_unstable_by_key(|s| (s.0, s.1));
    let Some(first) = slots.iter().flat_map(|s| &s.4).next().copied() else {
        return Ok(());
    };
    let mut block = Block::new(lines[first].page, Kind::Paragraph, lines[first].bounds);
    let mut table = Table {
        rows: grid.rows,
        columns: grid.columns,
        header_rows: grid.header,
        cells: Vec::new(),
        decimal_columns: Vec::new(),
    };
    let mut removed = vec![false; lines.len()];
    let mut decimals = BTreeMap::<usize, Vec<i32>>::new();
    for (row, column, row_span, col_span, mut ids) in slots {
        f.step(ids.len() * 32 + 1)?;
        ids.sort_unstable_by_key(|&i| (lines[i].bounds.y, lines[i].bounds.x, i));
        let start = block.text.len();
        let mut bottom = 0;
        for i in ids {
            if core::mem::replace(&mut removed[i], true) {
                return Err(Error::Coverage);
            }
            let part = core::mem::replace(
                &mut lines[i],
                Block::new(0, Kind::Paragraph, Rect::default()),
            );
            if let Some(x) = decimal(&part) {
                decimals.entry(column).or_default().push(x)
            }
            if start == block.text.len() {
                block.append(part, (start > 0).then_some('\t'));
                bottom = block.bounds.bottom();
                continue;
            }
            let below = part.bounds.y > bottom - part.size / 2;
            let seam = if below {
                Seam::between(&block, &part, lexicon)
            } else {
                Seam::SPACE
            };
            bottom = part.bounds.bottom();
            block.join(part, seam)?;
        }
        let text = block.text[start..].trim_start_matches('\t').into();
        table.cells.push(Cell {
            row,
            column,
            row_span,
            col_span,
            text,
        })
    }
    for (col, xs) in decimals {
        if xs.len() >= 2
            && xs
                .iter()
                .all(|x| x.abs_diff(xs[0]) <= (block.size * 2) as u32)
        {
            table.decimal_columns.push(col)
        }
    }
    for id in grid.rules {
        block.add_mark(id)
    }
    block.kind = Kind::Table(table);
    let mut i = 0;
    lines.retain(|_| {
        i += 1;
        !removed[i - 1]
    });
    lines.push(block);
    Ok(())
}

fn ruled(
    lines: &mut Vec<Block>,
    page: &Page,
    em: i32,
    lexicon: &Lexicon,
    f: &mut Fuel,
) -> Result<()> {
    let mut rules: Vec<_> = page
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(id, a)| {
            let r = a.bounds;
            (matches!(a.paint, Paint::Rule) && r.w.max(r.h) >= em && r.w.min(r.h) <= 2000)
                .then_some((id, r))
        })
        .collect();
    let tol = (em / 6).min(1500);
    'cluster: while let Some(first) = rules.pop() {
        let mut group = vec![first];
        let mut i = 0;
        while i < group.len() {
            let r = group[i].1;
            f.step(rules.len() + 1)?;
            rules.retain(|&(id, q)| {
                let touch = q.x <= r.right() + tol
                    && r.x <= q.right() + tol
                    && q.y <= r.bottom() + tol
                    && r.y <= q.bottom() + tol;
                if touch {
                    group.push((id, q))
                }
                !touch
            });
            i += 1
        }
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for &(_, r) in &group {
            if r.h > r.w {
                xs.push(r.x)
            } else {
                ys.push(r.y)
            }
        }
        for list in [&mut xs, &mut ys] {
            list.sort_unstable();
            list.dedup_by(|a, b| (*a - *b).abs() <= tol);
        }
        if xs.len() < 3 || ys.len() < 3 {
            continue;
        }
        let cols = xs.len() - 1;
        let rows = ys.len() - 1;
        let n = cols.checked_mul(rows).ok_or(Error::Limit)?;
        if n > 100_000 {
            return Err(Error::Limit);
        }
        charge(f, n, 384, group.len() * 2 + lines.len() + 1)?;
        let mut occupied = vec![false; n];
        let mut slots = Vec::new();
        let mut used = 0;
        for row in 0..rows {
            for col in 0..cols {
                if occupied[row * cols + col] {
                    continue;
                }
                let cy = (ys[row] + ys[row + 1]) / 2;
                let cx = (xs[col] + xs[col + 1]) / 2;
                let mut end = col + 1;
                while end < cols
                    && !group.iter().any(|(_, r)| {
                        r.h > r.w && (r.x - xs[end]).abs() <= tol && r.y <= cy && cy <= r.bottom()
                    })
                {
                    end += 1
                }
                let mut bottom = row + 1;
                while bottom < rows
                    && !group.iter().any(|(_, r)| {
                        r.w > r.h && (r.y - ys[bottom]).abs() <= tol && r.x <= cx && cx <= r.right()
                    })
                {
                    bottom += 1
                }
                for y in row..bottom {
                    for x in col..end {
                        if core::mem::replace(&mut occupied[y * cols + x], true) {
                            continue 'cluster;
                        }
                    }
                }
                let mut ids = Vec::new();
                for (i, b) in lines.iter().enumerate() {
                    let r = b.bounds;
                    if b.kind == Kind::Paragraph
                        && (xs[col]..xs[end]).contains(&(r.x + r.w / 2))
                        && (ys[row]..ys[bottom]).contains(&(r.y + r.h / 2))
                    {
                        if r.x < xs[col] - em || r.right() > xs[end] + em {
                            continue 'cluster;
                        }
                        ids.push(i);
                        used += 1;
                    }
                }
                slots.push((row, col, bottom - row, end - col, ids));
            }
        }
        if used >= 3 {
            pack(
                Grid {
                    columns: cols,
                    rows,
                    header: 1,
                    slots,
                    rules: group.into_iter().map(|(i, _)| i).collect(),
                },
                lines,
                lexicon,
                f,
            )?;
        }
    }
    Ok(())
}

/// Find rows of short texts that align, with a number in each row.
fn open(lines: &[Block], ids: &[usize], em: i32, f: &mut Fuel) -> Result<Option<Grid>> {
    charge(f, ids.len(), 256, 48)?;
    let mut order = ids.to_vec();
    order.sort_unstable_by_key(|&i| (lines[i].bounds.y, lines[i].bounds.x, i));
    let mut rows = Vec::<Vec<usize>>::new();
    for i in order {
        if rows
            .last()
            .is_none_or(|r| (lines[r[0]].bounds.y - lines[i].bounds.y).abs() > em / 3)
        {
            rows.push(Vec::new())
        }
        if let Some(row) = rows.last_mut() {
            row.push(i)
        }
    }
    for row in &mut rows {
        row.sort_unstable_by_key(|&i| lines[i].bounds.x)
    }
    let mut start = 0;
    while start < rows.len() {
        let head = &rows[start];
        let n = head.len();
        let mut end = start + 1;
        while n >= 2 && end < rows.len() && rows[end].len() == n {
            let row = &rows[end];
            let mut numeric = false;
            let mut aligned = true;
            for (j, &id) in row.iter().enumerate() {
                let b = &lines[id];
                f.step(b.text.len() + 1)?;
                numeric |= j > 0 && decimal(b).is_some();
                let prev = &lines[rows[end - 1][j]];
                aligned &= (prev.bounds.x - b.bounds.x).abs() < em * 5
                    || decimal(prev)
                        .zip(decimal(b))
                        .is_some_and(|(x, y)| x.abs_diff(y) < em as u32);
            }
            if !aligned
                || !numeric
                || lines[row[0]].bounds.y - lines[rows[end - 1][0]].bounds.y > em * 3
            {
                break;
            }
            end += 1
        }
        if end - start >= 3 {
            let mut slots = Vec::new();
            for (r, row) in rows[start..end].iter().enumerate() {
                for (c, &i) in row.iter().enumerate() {
                    slots.push((r, c, 1, 1, vec![i]))
                }
            }
            return Ok(Some(Grid {
                columns: n,
                rows: end - start,
                header: 1,
                slots,
                rules: Vec::new(),
            }));
        }
        start = end;
    }
    Ok(None)
}

fn split(
    lines: &[Block],
    ids: &[usize],
    page: &Page,
    em: i32,
    f: &mut Fuel,
) -> Result<Option<Grid>> {
    use weavon_table_split::{Axis, GridLine, Options, SpanBox, extract_tables};
    let spans: Vec<_> = ids.iter().map(|&i| (i, &lines[i])).collect();
    if spans.len() < 4 {
        return Ok(None);
    }
    let rules = page
        .atoms
        .iter()
        .filter_map(|a| {
            if !matches!(a.paint, Paint::Rule) {
                return None;
            }
            let r = a.bounds;
            let (axis, at, from, to) = if r.w > r.h {
                (Axis::Horizontal, r.y, r.x, r.right())
            } else {
                (Axis::Vertical, r.x, r.y, r.bottom())
            };
            Some(GridLine {
                axis,
                at: at as f32 / 1000.,
                from: from as f32 / 1000.,
                to: to as f32 / 1000.,
            })
        })
        .collect::<Vec<_>>();
    let count = spans.len() + rules.len();
    if count > 4096 {
        return Ok(None);
    }
    charge(f, count, 4096, count * 6)?;
    let boxes = spans
        .iter()
        .map(|(_, b)| SpanBox {
            x0: b.bounds.x as f32 / 1000.,
            x1: b.bounds.right() as f32 / 1000.,
            y0: b.bounds.y as f32 / 1000.,
            y1: b.bounds.bottom() as f32 / 1000.,
            text: &b.text,
            font_size: b.size as f32 / 1000.,
        })
        .collect::<Vec<_>>();
    let result = extract_tables(
        &boxes,
        &rules,
        &Options {
            max_cells: count * 4,
            ..Default::default()
        },
    );
    for table in result.tables {
        if table.columns.len() < 2 || table.rows.len() < 2 {
            continue;
        }
        let mut slots = Vec::new();
        let mut seen = vec![false; spans.len()];
        let mut valid = true;
        let mut numeric = 0;
        for (r, row) in table.rows.iter().enumerate() {
            for c in &row.cells {
                let mut ids = Vec::new();
                for piece in &c.pieces {
                    let i = spans[piece.span].0;
                    if ids.last() == Some(&i) {
                        continue;
                    }
                    valid &= !core::mem::replace(&mut seen[piece.span], true);
                    if decimal(&lines[i]).is_some() {
                        numeric += 1
                    }
                    ids.push(i);
                }
                slots.push((r, c.column, 1, c.col_span, ids));
            }
        }
        let filled = slots.iter().filter(|s| !s.4.is_empty()).count();
        let dense = filled >= table.columns.len() * table.rows.len() * 3 / 4;
        if valid
            && dense
            && (numeric >= table.rows.len().max(3) - 1
                || rules.iter().any(|l| {
                    l.axis == Axis::Horizontal
                        && l.to - l.from > em as f32 / 250.
                        && l.at >= table.y.lo
                        && l.at <= table.y.hi
                }))
        {
            return Ok(Some(Grid {
                rows: table.rows.len(),
                columns: table.columns.len(),
                header: table.header_rows.max(1),
                slots,
                rules: Vec::new(),
            }));
        }
    }
    Ok(None)
}
/// The lines of a grid that stand in its rows. Text beside a table can change
/// its rows, so the caller reads these lines again on their own.
///
/// Two distant pieces at one height are not one cell, and a line of code alone
/// in its row ends a table of plain text.
fn level(grid: &Grid, lines: &[Block], page: &Page, em: i32, f: &mut Fuel) -> Result<Vec<usize>> {
    let base = |i: usize| lines[i].bounds.y + lines[i].size * 4 / 5;
    let across = |i: usize, j: usize| {
        let (a, b) = (lines[i].bounds, lines[j].bounds);
        a.x < b.right() && b.x < a.right()
    };
    let mut columns = vec![Vec::new(); grid.columns];
    for slot in &grid.slots {
        columns[slot.1].extend_from_slice(&slot.4);
    }
    let mut stray = BTreeSet::<usize>::new();
    for slot in grid.slots.iter().filter(|s| s.4.len() > 1) {
        let column = &columns[slot.1];
        f.step(slot.4.len() * (slot.4.len() + column.len()))?;
        stray.extend(slot.4.iter().filter(|&&i| {
            let apart = slot.4.iter().any(|&j| {
                let (a, b) = (lines[i].bounds, lines[j].bounds);
                let gap = a.x.max(b.x) - a.right().min(b.right());
                (base(i) - base(j)).abs() <= em / 3 && gap > em * 3 / 2
            });
            let known = |j: &usize| !slot.4.contains(j) && across(i, *j);
            apart && !column.iter().any(known)
        }));
    }
    for column in &mut columns {
        column.retain(|i| !stray.contains(i))
    }
    columns.retain(|c| !c.is_empty());
    outer(&mut columns, lines, page, em, f)?;
    let mut own = columns.concat();
    own.sort_unstable();
    charge(f, own.len(), 32, 24)?;
    let heights = own.iter().map(|&i| (base(i), i)).collect::<BTreeSet<_>>();
    let mono = |i: usize| code(&lines[i], false);
    if own.iter().filter(|&&i| mono(i)).count() * 2 < own.len() {
        let alone = |i: &usize| {
            let y = base(*i);
            let row = (y - em / 3, 0)..=(y + em / 3, usize::MAX);
            mono(*i) && heights.range(row).count() == 1
        };
        if let Some(cut) = own.iter().copied().filter(alone).map(base).min() {
            let above = own.iter().filter(|&&i| base(i) < cut).count();
            own.retain(|&i| {
                if above > 0 {
                    base(i) < cut
                } else {
                    base(i) > cut
                }
            });
        }
    }
    Ok(own)
}
/// Remove outer columns that belong to the text beside the table. Such a column
/// has few lines at the height of a row, and no rule leads to it.
fn outer(
    columns: &mut Vec<Vec<usize>>,
    lines: &[Block],
    page: &Page,
    em: i32,
    f: &mut Fuel,
) -> Result<()> {
    let base = |i: usize| lines[i].bounds.y + lines[i].size * 4 / 5;
    let area = |ids: &[usize]| {
        let boxes = ids.iter().map(|&i| lines[i].bounds);
        boxes.reduce(Rect::union).unwrap_or_default()
    };
    let foreign = |own: &[usize], next: &[usize], rest: &[Vec<usize>], f: &mut Fuel| {
        let count = rest.iter().map(Vec::len).sum::<usize>() + own.len();
        charge(f, count, 32, 24)?;
        f.step(page.atoms.len())?;
        let heights = rest.iter().flatten().map(|&i| base(i));
        let heights = heights.collect::<BTreeSet<_>>();
        let near = |&&i: &&usize| {
            let y = base(i);
            heights.range(y - em / 3..=y + em / 3).next().is_some()
        };
        let (a, b) = (area(own), area(next));
        let (from, to) = (a.right().min(b.right()), a.x.max(b.x));
        let joined = page.atoms.iter().any(|r| {
            let r = matches!(r.paint, Paint::Rule).then_some(r.bounds);
            r.is_some_and(|r| {
                r.x <= from && r.right() >= to && r.y > a.y - em * 2 && r.y < a.bottom() + em * 2
            })
        });
        Ok::<_, Error>(!joined && own.iter().filter(near).count() * 2 < own.len())
    };
    while let [rest @ .., next, own] = &columns[..]
        && foreign(own, next, &columns[..=rest.len()], f)?
    {
        columns.pop();
    }
    while let [own, next, ..] = &columns[..]
        && foreign(own, next, &columns[1..], f)?
    {
        columns.remove(0);
    }
    Ok(())
}
/// Whether a sentence runs from one line of a column into the next one.
fn flows(ids: &[usize], lines: &[Block], em: i32) -> bool {
    let right = ids.iter().map(|&i| lines[i].bounds.right()).max();
    ids.windows(2).any(|w| {
        let (a, b) = (&lines[w[0]], &lines[w[1]]);
        let next = b.text.split_whitespace().next().unwrap_or("");
        let word = next.chars().count() as i32 * b.size / 2;
        a.text.split_whitespace().nth(2).is_some()
            && !finished(&a.text)
            && next.starts_with(char::is_lowercase)
            && a.bounds.right() + word + em / 4 > right.unwrap_or(0)
    })
}
/// A gutter goes on above and below its text until a line runs into the column to
/// its right. A long line in the column to its left makes it narrower.
fn reach(g: Gutter, lines: &[Block], em: i32) -> Gutter {
    let boxes = || lines.iter().map(|b| b.bounds);
    let left = |r: &Rect| r.right() <= g.right - em * 7 / 10;
    let crossing = || boxes().filter(|r| !left(r) && r.x < g.right - em);
    let above = crossing().filter(|r| r.y < g.top).map(Rect::bottom).max();
    let below = crossing().filter(|r| r.y >= g.top).map(|r| r.y).min();
    let (top, bottom) = (above.unwrap_or(i32::MIN), below.unwrap_or(i32::MAX));
    let beside = boxes().filter(|r| left(r) && r.y >= top && r.bottom() <= bottom);
    Gutter {
        left: beside.map(Rect::right).max().unwrap_or(g.left).max(g.left),
        top,
        bottom,
        ..g
    }
}
/// Find a page gutter that a grid crosses or touches. On the other side of it,
/// the page has prose and not more cells. Prose in a farther column says nothing
/// about a strip inside the grid. A gutter that ends just above the grid counts,
/// and one further up does when a sentence above runs into the first row.
fn wall(
    grid: &Grid,
    lines: &[Block],
    gutters: &[Gutter],
    walls: &[usize],
    em: i32,
    f: &mut Fuel,
) -> Result<Option<usize>> {
    let mut inside = vec![false; lines.len()];
    let mut area: Option<Rect> = None;
    let mut columns = vec![Vec::new(); grid.columns];
    for slot in &grid.slots {
        for &i in &slot.4 {
            inside[i] = true;
            let r = lines[i].bounds;
            area = Some(area.map_or(r, |a| a.union(r)));
            columns[slot.1].push(i);
        }
    }
    let Some(area) = area else { return Ok(None) };
    let mono = |ids: &[usize]| ids.iter().filter(|&&i| code(&lines[i], false)).count();
    let faces = columns
        .windows(2)
        .filter(|w| !w[0].is_empty() && !w[1].is_empty())
        .filter(|w| {
            let (a, b) = (mono(&w[0]), mono(&w[1]));
            a == w[0].len() && b == 0 || a == 0 && b == w[1].len()
        })
        .map(|w| lines[w[1][0]].bounds.x)
        .collect::<Vec<_>>();
    let running = columns
        .iter()
        .filter(|ids| flows(ids, lines, em))
        .filter_map(|ids| ids.first().map(|&i| lines[i].bounds))
        .collect::<Vec<_>>();
    f.step(columns.len().saturating_mul(lines.len()))?;
    let continued = columns.iter().any(|ids| {
        let first = ids.iter().map(|&i| &lines[i]).min_by_key(|b| b.bounds.y);
        first.is_some_and(|b| {
            b.text.starts_with(char::is_lowercase)
                && lines.iter().zip(&inside).any(|(a, inside)| {
                    !inside
                        && a.bounds.x.abs_diff(b.bounds.x) <= em as u32 / 2
                        && (0..=em).contains(&(b.bounds.y - a.bounds.bottom()))
                        && a.text.split_whitespace().nth(3).is_some()
                        && !finished(&a.text)
                })
        })
    });
    for (index, g) in gutters.iter().enumerate() {
        let meets = |g: &Gutter| g.top < area.bottom() && g.bottom.saturating_add(em) > area.y;
        f.step(lines.len() * 2)?;
        let g = if continued && !meets(g) {
            reach(*g, lines, em)
        } else {
            *g
        };
        if walls.contains(&index) || !meets(&g) {
            continue;
        }
        f.step(lines.len() * 2 + running.len())?;
        let middle = (g.left + g.right) / 2;
        let mut sides = [area.right() <= middle, area.x >= middle];
        let crossed = sides == [false; 2];
        for (b, _) in lines.iter().zip(&inside).filter(|(_, inside)| !**inside) {
            let r = b.bounds;
            let beside = r.bottom() > g.top && r.y < g.bottom && !g.crossed(r);
            let right = r.x > middle;
            let next = !crossed || !right || r.x - g.right < em * 2;
            if beside && next && r.w > em * 5 && b.text.split_whitespace().nth(3).is_some() {
                sides[usize::from(right)] = true
            }
        }
        let next =
            |r: &Rect| r.x.abs_diff(g.right) < em as u32 || r.right().abs_diff(g.left) < em as u32;
        if sides == [true; 2]
            || crossed && running.iter().any(next)
            || crossed && faces.iter().any(|x| x.abs_diff(g.right) < em as u32)
        {
            return Ok(Some(index));
        }
    }
    Ok(None)
}
/// The free lines of a page, one list for each area between page gutters.
fn regions(
    lines: &[Block],
    gutters: &[Gutter],
    walls: &[usize],
    em: i32,
    f: &mut Fuel,
) -> Result<Vec<Vec<usize>>> {
    charge(f, lines.len(), 96, walls.len() * 8 + 8)?;
    let strips = walls
        .iter()
        .map(|&g| reach(gutters[g], lines, em))
        .collect::<Vec<_>>();
    let mut out = BTreeMap::<Vec<u8>, Vec<usize>>::new();
    for (i, b) in lines.iter().enumerate() {
        if b.kind == Kind::Paragraph {
            let r = b.bounds;
            let side = |g: &Gutter| {
                let beside = r.bottom() > g.top && r.y < g.bottom && !g.crossed(r);
                match (beside, r.x > (g.left + g.right) / 2) {
                    (false, _) => 0,
                    (true, false) => 1,
                    (true, true) => 2,
                }
            };
            out.entry(strips.iter().map(side).collect())
                .or_default()
                .push(i)
        }
    }
    Ok(out.into_values().collect())
}
pub(crate) fn detect(
    sheet: &mut Sheet,
    page: &Page,
    lexicon: &Lexicon,
    f: &mut Fuel,
) -> Result<()> {
    let Sheet {
        lines, gutters, em, ..
    } = sheet;
    let em = *em;
    ruled(lines, page, em, lexicon, f)?;
    let mut walls = Vec::new();
    'page: loop {
        for ids in regions(lines, gutters, &walls, em, f)? {
            let Some(mut grid) = split(lines, &ids, page, em, f)? else {
                continue;
            };
            let own = level(&grid, lines, page, em, f)?;
            if own.len() < ids.len() {
                match split(lines, &own, page, em, f)? {
                    Some(alone) => grid = alone,
                    None => continue,
                }
            }
            match wall(&grid, lines, gutters, &walls, em, f)? {
                Some(g) if walls.len() < 16 => {
                    walls.push(g);
                    continue 'page;
                }
                Some(_) => {}
                None => pack(grid, lines, lexicon, f)?,
            }
            break 'page;
        }
        break;
    }
    'open: loop {
        for ids in regions(lines, gutters, &walls, em, f)? {
            let Some(grid) = open(lines, &ids, em, f)? else {
                continue;
            };
            match wall(&grid, lines, gutters, &walls, em, f)? {
                Some(g) if walls.len() < 16 => walls.push(g),
                Some(_) => break 'open,
                None => pack(grid, lines, lexicon, f)?,
            }
            continue 'open;
        }
        return Ok(());
    }
    Ok(())
}

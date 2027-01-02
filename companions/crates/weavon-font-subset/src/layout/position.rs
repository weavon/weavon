use super::*;
pub(super) fn device(t: Data<'_>) -> Result<Vec<u8>> {
    let fmt = t.u(4)?;
    if !(1..=3).contains(&fmt) {
        return Err(Error::Invalid);
    }
    let n = t.n(2)?.checked_sub(t.n(0)?).ok_or(Error::Invalid)? + 1;
    t.cut(0, 6 + 2 * (n << fmt).div_ceil(16))?.copy()
}
fn adjust(dev: Data<'_>, v: &Instance<'_>, x: i32) -> Result<i32> {
    let delta = v
        .layout
        .as_ref()
        .ok_or(Error::Invalid)?
        .delta(dev.n(0)?, dev.n(2)?)?;
    x.checked_add(delta).ok_or(Error::Limit)
}
fn anchor(t: Data<'_>, v: &Instance<'_>, caret: bool) -> Result<Vec<u8>> {
    let n = if caret { 1 } else { 2 };
    match t.u(0)? {
        1 => t.cut(0, 2 + 2 * n)?.copy(),
        2 => t.cut(0, if caret { 4 } else { 8 })?.copy(),
        3 => {
            let mut b = t.cut(0, 2 + 4 * n)?.copy()?;
            let mut devices = false;
            for j in 0..n {
                let p = 2 + 2 * j;
                let pos = p + 2 * n;
                if let Some(dev) = t.opt(pos)? {
                    if dev.u(4)? == 0x8000 {
                        put(&mut b, p, signed(adjust(dev, v, t.i(p)?)?)? as u16)?;
                        put(&mut b, pos, 0)?
                    } else {
                        link(&mut b, pos, &device(dev)?)?;
                        devices = true
                    }
                }
            }
            if !devices {
                put(&mut b, 0, 1)?;
                b.truncate(2 + 2 * n)
            }
            Ok(b)
        }
        _ => Err(Error::Invalid),
    }
}
fn append_anchors(
    t: Data<'_>,
    v: &Instance<'_>,
    mut b: Vec<u8>,
    refs: Vec<(usize, usize)>,
) -> Result<Vec<u8>> {
    for (src, dst) in refs {
        if let Some(a) = t.opt(src)? {
            link(&mut b, dst, &anchor(a, v, false)?)?
        }
    }
    Ok(b)
}
fn attach(t: Data<'_>, map: &Gids, v: &Instance<'_>, lig: bool) -> Result<Vec<u8>> {
    let mut ids = Vec::new();
    let mut parts = Vec::new();
    for (i, g) in coverage(t.sub(0)?, map)? {
        let d = item(t, 2, i)?;
        ids.push(translated(map, g)?);
        let b = if lig {
            let mut list = Vec::new();
            for j in 0..d.n(0)? {
                list.push(anchor(item(d, 0, j)?, v, true)?)
            }
            array(vec![], &list)?
        } else {
            d.cut(0, 2 + d.n(0)? * 2)?.copy()?
        };
        parts.push(b)
    }
    let mut b = array(vec![0, 0], &parts)?;
    link(&mut b, 0, &cov(&ids)?)?;
    Ok(b)
}
#[derive(Default)]
pub(super) struct Filters {
    classes: Gids,
    sets: Gids,
}
impl Filters {
    pub fn flags(&self, lookup: Data<'_>) -> Result<(u16, Option<u16>)> {
        let flags = lookup.u(2)?;
        let mut new = flags & 255;
        if flags & 16 != 0 {
            let index = lookup.u(6 + 2 * lookup.n(4)?)?;
            if let Some(&id) = self.sets.get(&index) {
                return Ok((new, Some(id)));
            }
            new = (new & !16) | 8;
        } else if flags >> 8 != 0 {
            if let Some(&class) = self.classes.get(&(flags >> 8)) {
                new |= class << 8
            } else {
                new |= 8
            }
        }
        Ok((new, None))
    }
}
pub(super) fn gdef(
    t: Data<'_>,
    map: &Gids,
    v: &Instance<'_>,
    filters: &mut Filters,
) -> Result<Vec<u8>> {
    let mut b = words(&[1, 2, 0, 0, 0, 0, 0]);
    for p in [4, 10] {
        if let Some(d) = t.opt(p)? {
            let mut entries = Vec::new();
            for (&g, &new) in map {
                let mut k = class(d, g)?;
                if p == 10 && k != 0 {
                    let next = small(1 + filters.classes.len())?;
                    k = *filters.classes.entry(k).or_insert(next);
                    if k > 255 {
                        return Err(Error::Invalid);
                    }
                }
                entries.push((new, k))
            }
            link(&mut b, p, &classes(entries)?)?
        }
    }
    for p in [6, 8] {
        if let Some(d) = t.opt(p)? {
            link(&mut b, p, &attach(d, map, v, p == 8)?)?
        }
    }
    if t.long(0)? >= 0x10002
        && let Some(d) = t.opt(12)?
    {
        let n = d.n(2)?;
        d.work(n, 8)?;
        let mut sets = Vec::new();
        for j in 0..n {
            let ids = mapped(d.wide(4 + 4 * j)?, map)?;
            if ids.is_empty() {
                continue;
            }
            filters.sets.insert(small(j)?, small(sets.len())?);
            sets.push(cov(&ids)?)
        }
        if !sets.is_empty() {
            let mut s = words(&[1, small(sets.len())?]);
            s.resize(4 + 4 * sets.len(), 0);
            for (j, c) in sets.iter().enumerate() {
                let off = s.len() as u32;
                put32(&mut s, 4 + 4 * j, off)?;
                s.extend(c)
            }
            link(&mut b, 12, &s)?
        }
    }
    Ok(b)
}
fn size(f: u16) -> usize {
    f.count_ones() as usize * 2
}
fn format(f: u16) -> u16 {
    (f & 15) | (f >> 4)
}
fn output_format(f: u16, v: &Instance<'_>) -> u16 {
    if v.layout.is_some() {
        format(f)
    } else {
        format(f) | (f & 240)
    }
}
#[derive(Default)]
struct Values {
    bytes: Vec<u8>,
    devices: Vec<(usize, Vec<u8>)>,
}
impl Values {
    fn value(&mut self, t: Data<'_>, mut p: usize, f: u16, v: &Instance<'_>) -> Result<()> {
        let mut values = [0i32; 4];
        let mut devs = [None, None, None, None];
        for (i, x) in values.iter_mut().enumerate() {
            if f & (1 << i) != 0 {
                *x = t.i(p)?;
                p += 2
            }
        }
        for i in 0..4 {
            if f & (16 << i) != 0 {
                if let Some(d) = t.opt(p)? {
                    if d.u(4)? == 0x8000 {
                        values[i] = adjust(d, v, values[i])?
                    } else {
                        if v.layout.is_some() {
                            return Err(Error::Invalid);
                        }
                        devs[i] = Some(device(d)?)
                    }
                }
                p += 2
            }
        }
        for (i, &x) in values.iter().enumerate() {
            if format(f) & (1 << i) != 0 {
                push(&mut self.bytes, signed(x)? as u16)
            }
        }
        if v.layout.is_some() {
            return Ok(());
        }
        for (i, d) in devs.into_iter().enumerate() {
            if f & (16 << i) != 0 {
                if let Some(dev) = d {
                    self.devices.push((self.bytes.len(), dev))
                }
                push(&mut self.bytes, 0)
            }
        }
        Ok(())
    }
    fn finish(mut self) -> Result<Vec<u8>> {
        for (p, v) in self.devices {
            link(&mut self.bytes, p, &v)?
        }
        Ok(self.bytes)
    }
}
pub(super) fn pairs(t: Data<'_>, map: &Gids, v: &Instance<'_>) -> Result<Vec<Vec<u8>>> {
    let rows = coverage(t.sub(2)?, map)?;
    let mut pending = vec![rows.as_slice()];
    let mut parts = Vec::new();
    while let Some(slice) = pending.pop() {
        if slice.is_empty() {
            continue;
        }
        t.work(slice.len() + map.len(), 96)?;
        match pair(t, slice, map, v) {
            Ok(Some(b)) => parts.push(b),
            Ok(None) => (),
            Err(Error::Limit) if slice.len() > 1 => {
                let (left, right) = slice.split_at(slice.len() / 2);
                pending.extend([right, left]);
            }
            Err(e) => return Err(e),
        }
    }
    Ok(parts)
}
fn pair(
    t: Data<'_>,
    rows: &[(usize, u16)],
    map: &Gids,
    v: &Instance<'_>,
) -> Result<Option<Vec<u8>>> {
    let f = t.u(4)?;
    let h = t.u(6)?;
    if f | h > 255 {
        return Err(Error::Invalid);
    }
    let fmt = t.u(0)?;
    let stride = size(f) + size(h);
    let mut ids = Vec::new();
    let mut b = words(&[fmt, 0, output_format(f, v), output_format(h, v)]);
    if fmt == 1 {
        let mut sets = Map::<Vec<u8>, Vec<usize>>::new();
        for &(i, g) in rows {
            let d = item(t, 8, i)?;
            let mut set = Values {
                bytes: vec![0, 0],
                devices: Vec::new(),
            };
            let mut count = 0;
            for j in 0..d.n(0)? {
                let p = 2 + j * (stride + 2);
                if let Some(&second) = map.get(&d.u(p)?) {
                    d.work(1, 64)?;
                    count += 1;
                    push(&mut set.bytes, second);
                    set.value(d, p + 2, f, v)?;
                    set.value(d, p + 2 + size(f), h, v)?
                }
            }
            if count > 0 {
                put(&mut set.bytes, 0, count)?;
                sets.entry(set.finish()?)
                    .or_default()
                    .push(10 + ids.len() * 2);
                ids.push(translated(map, g)?)
            }
        }
        if sets.is_empty() {
            return Ok(None);
        }
        push(&mut b, small(ids.len())?);
        b.resize(10 + 2 * ids.len(), 0);
        let mut parts: Vec<_> = sets.into_iter().collect();
        parts.push((cov(&ids)?, vec![2]));
        parts.sort_unstable_by_key(|(bytes, _)| bytes.len());
        for (bytes, offsets) in parts {
            let off = small(b.len())?;
            for p in offsets {
                put(&mut b, p, off)?
            }
            b.extend(bytes);
        }
    } else if fmt == 2 {
        let left = class_def(t, 8)?;
        let right = class_def(t, 10)?;
        let mut first = Map::new();
        let mut second = Map::from([(0, 0)]);
        let mut a = Vec::new();
        let mut z = Vec::new();
        for &(_, g) in rows {
            let c = class(left, g)?;
            if c >= t.u(12)? {
                continue;
            }
            let new = small(first.len())?;
            let k = *first.entry(c).or_insert(new);
            let id = translated(map, g)?;
            a.push((id, k));
            ids.push(id)
        }
        let columns = t.u(14)?;
        if first.is_empty() || columns == 0 {
            return Ok(None);
        }
        for (&g, &id) in map {
            let c = class(right, g)?;
            let k = if c < columns {
                let new = small(second.len())?;
                *second.entry(c).or_insert(new)
            } else {
                c
            };
            z.push((id, k))
        }
        let sorted = |s: Map<u16, u16>| {
            let mut r: Vec<_> = s.into_iter().collect();
            r.sort_by_key(|p| p.1);
            r
        };
        let one = sorted(first);
        let two = sorted(second);
        b.extend(words(&[0, 0, small(one.len())?, small(two.len())?]));
        let mut matrix = Values {
            bytes: b,
            devices: Vec::new(),
        };
        t.work(
            one.len().checked_mul(two.len()).ok_or(Error::Limit)?,
            stride * 2 + 4,
        )?;
        for (x, _) in one {
            for &(y, _) in &two {
                let index = usize::from(x) * usize::from(columns) + usize::from(y);
                let p = 16
                    + index
                        .checked_mul(stride)
                        .filter(|&p| p <= t.0.len())
                        .ok_or(Error::Invalid)?;
                matrix.value(t, p, f, v)?;
                matrix.value(t, p + size(f), h, v)?
            }
        }
        b = matrix.finish()?;
        let mut parts = [(2, cov(&ids)?), (8, classes(a)?), (10, classes(z)?)];
        parts.sort_unstable_by_key(|(_, bytes)| bytes.len());
        for (pos, bytes) in parts {
            link(&mut b, pos, &bytes)?
        }
    } else {
        return Err(Error::Invalid);
    }
    Ok(Some(b))
}
fn marks(
    ty: u16,
    t: Data<'_>,
    rows: Rows,
    map: &Gids,
    v: &Instance<'_>,
) -> Result<Option<Vec<u8>>> {
    let n = t.n(6)?;
    let marks = t.sub(8)?;
    let bases = t.sub(10)?;
    let mut cls = Map::new();
    let mut ids = Vec::new();
    let mut m = words(&[small(rows.len())?]);
    let mut refs = Vec::new();
    for (i, g) in rows {
        if i >= marks.n(0)? {
            return Err(Error::Invalid);
        }
        let c = marks.n(2 + 4 * i)?;
        if c >= n {
            return Err(Error::Invalid);
        }
        let idx = small(cls.len())?;
        push(&mut m, *cls.entry(c).or_insert(idx));
        refs.push((4 + 4 * i, m.len()));
        push(&mut m, 0);
        ids.push(translated(map, g)?)
    }
    let m = append_anchors(marks, v, m, refs)?;
    let mut order: Vec<_> = cls.into_iter().collect();
    order.sort_by_key(|x| x.1);
    let mut base_ids = Vec::new();
    let mut body = vec![0, 0];
    let mut links = Vec::new();
    let mut ligs = Vec::new();
    for (i, g) in coverage(t.sub(4)?, map)? {
        if i >= bases.n(0)? {
            return Err(Error::Invalid);
        }
        let (d, first, last) = if ty == 5 {
            let lig = item(bases, 0, i)?;
            (lig, 0, lig.n(0)?)
        } else {
            (bases, i, i + 1)
        };
        let mut entry = Vec::new();
        let mut ptrs = Vec::new();
        d.work(
            (last - first)
                .checked_mul(order.len())
                .ok_or(Error::Limit)?,
            48,
        )?;
        if ty == 5 {
            push(&mut entry, small(last)?)
        }
        for row in first..last {
            for &(col, _) in &order {
                let off = (row * n + col)
                    .checked_mul(2)
                    .filter(|&x| x <= d.0.len())
                    .ok_or(Error::Invalid)?
                    + 2;
                if d.u(off)? != 0 {
                    ptrs.push((off, entry.len()))
                }
                push(&mut entry, 0)
            }
        }
        if ptrs.is_empty() {
            continue;
        }
        if ty == 5 {
            ligs.push(append_anchors(d, v, entry, ptrs)?)
        } else {
            links.extend(ptrs.into_iter().map(|(p, k)| (p, body.len() + k)));
            body.extend(entry)
        }
        base_ids.push(translated(map, g)?);
    }
    if base_ids.is_empty() {
        return Ok(None);
    }
    if ty == 5 {
        body = array(vec![], &ligs)?
    } else {
        put(&mut body, 0, small(base_ids.len())?)?;
        body = append_anchors(bases, v, body, links)?
    }
    let mut b = words(&[1, 0, 0, small(order.len())?, 0, 0]);
    link(&mut b, 2, &cov(&ids)?)?;
    link(&mut b, 4, &cov(&base_ids)?)?;
    link(&mut b, 8, &m)?;
    link(&mut b, 10, &body)?;
    Ok(Some(b))
}
pub(super) fn encode(
    ty: u16,
    t: Data<'_>,
    map: &Gids,
    v: &Instance<'_>,
) -> Result<Option<Vec<u8>>> {
    let rows = coverage(t.sub(2)?, map)?;
    if rows.is_empty() {
        return Ok(None);
    }
    let fmt = t.u(0)?;
    let mut b = words(&[fmt, 0]);
    let mut ids = Vec::new();
    match ty {
        1 => {
            let f = t.u(4)?;
            if f > 255 || !matches!(fmt, 1 | 2) {
                return Err(Error::Invalid);
            }
            push(&mut b, output_format(f, v));
            let mut values = Values {
                bytes: b,
                devices: Vec::new(),
            };
            if fmt == 1 {
                values.value(t, 6, f, v)?
            } else {
                push(&mut values.bytes, small(rows.len())?)
            }
            for (i, g) in rows {
                ids.push(translated(map, g)?);
                if fmt == 2 {
                    if i >= t.n(6)? {
                        return Err(Error::Invalid);
                    }
                    values.value(t, 8 + i * size(f), f, v)?
                }
            }
            b = values.finish()?;
        }
        3 if fmt == 1 => {
            let mut refs = Vec::new();
            push(&mut b, small(rows.len())?);
            for (i, g) in rows {
                if i >= t.n(4)? {
                    return Err(Error::Invalid);
                }
                ids.push(translated(map, g)?);
                for j in 0..2 {
                    refs.push((6 + i * 4 + j * 2, b.len()));
                    push(&mut b, 0)
                }
            }
            b = append_anchors(t, v, b, refs)?
        }
        4..=6 if fmt == 1 => return marks(ty, t, rows, map, v),
        _ => return Err(Error::Unsupported(*b"GPOS")),
    }
    link(&mut b, 2, &cov(&ids)?)?;
    Ok(Some(b))
}

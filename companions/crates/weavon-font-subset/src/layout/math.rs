use super::*;
fn devices(
    t: Data<'_>,
    b: &mut Vec<u8>,
    pairs: impl IntoIterator<Item = (usize, usize)>,
) -> Result<()> {
    for (src, dst) in pairs {
        if let Some(dev) = t.opt(src)? {
            link(b, dst, &position::device(dev)?)?
        }
    }
    Ok(())
}
fn info(t: Data<'_>, map: &Gids) -> Result<Vec<u8>> {
    let mut b = vec![0; 8];
    for p in [0, 2, 4, 6] {
        let Some(d) = t.opt(p)? else { continue };
        if p == 4 {
            let ids = mapped(d, map)?;
            if !ids.is_empty() {
                link(&mut b, p, &cov(&ids)?)?
            }
            continue;
        }
        let rows = coverage(d.sub(0)?, map)?;
        if rows.is_empty() {
            continue;
        }
        let mut ids = Vec::new();
        let mut part = words(&[0, small(rows.len())?]);
        let mut refs = Vec::new();
        let mut kern = Vec::new();
        for (i, g) in rows {
            if i >= d.n(2)? {
                return Err(Error::Invalid);
            }
            ids.push(translated(map, g)?);
            if p == 6 {
                for j in 0..4 {
                    if let Some(k) = d.opt(4 + 8 * i + 2 * j)? {
                        let count = k.n(0)? * 2 + 1;
                        let mut rec = k.cut(0, 2 + 4 * count)?.copy()?;
                        devices(k, &mut rec, (0..count).map(|i| (4 + 4 * i, 4 + 4 * i)))?;
                        kern.push((part.len(), rec))
                    }
                    push(&mut part, 0)
                }
            } else {
                refs.push((6 + i * 4, part.len() + 2));
                push(&mut part, d.u(4 + 4 * i)?);
                push(&mut part, 0)
            }
        }
        devices(d, &mut part, refs)?;
        for (pos, v) in kern {
            link(&mut part, pos, &v)?
        }
        link(&mut part, 0, &cov(&ids)?)?;
        link(&mut b, p, &part)?
    }
    Ok(b)
}
pub(super) fn variants(
    t: Data<'_>,
    map: &Gids,
    mut keep: Option<&mut Set<u16>>,
) -> Result<Vec<u8>> {
    let mut b = words(&[t.u(0)?, 0, 0, 0, 0]);
    let mut sets = [Vec::new(), Vec::new()];
    let mut parts = Vec::new();
    for (ax, ids) in sets.iter_mut().enumerate() {
        let Some(c) = t.opt(2 + 2 * ax)? else {
            continue;
        };
        for (i, g) in coverage(c, map)? {
            if i >= t.n(6 + 2 * ax)? {
                return Err(Error::Invalid);
            }
            let index = if ax == 0 { i } else { t.n(6)? + i };
            let d = t.sub(10 + index * 2)?;
            let mut v = words(&[0, d.u(2)?]);
            let mut glyph = |g| -> Result<u16> {
                if let Some(s) = keep.as_mut() {
                    t.work(1, 32)?;
                    s.insert(g);
                    Ok(g)
                } else {
                    translated(map, g)
                }
            };
            for j in 0..d.n(2)? {
                push(&mut v, glyph(d.u(4 + 4 * j)?)?);
                push(&mut v, d.u(6 + 4 * j)?)
            }
            if let Some(a) = d.opt(0)? {
                let mut assembly = words(&[a.u(0)?, 0, a.u(4)?]);
                for j in 0..a.n(4)? {
                    push(&mut assembly, glyph(a.u(6 + 10 * j)?)?);
                    assembly.extend(a.bytes(8 + 10 * j, 8)?)
                }
                devices(a, &mut assembly, [(2, 2)])?;
                if keep.is_none() {
                    link(&mut v, 0, &assembly)?
                }
            }
            ids.push(translated(map, g)?);
            parts.push(v);
            push(&mut b, 0)
        }
        put(&mut b, 6 + 2 * ax, small(ids.len())?)?;
    }
    if keep.is_none() {
        for (i, ids) in sets.iter().enumerate() {
            if !ids.is_empty() {
                link(&mut b, 2 + 2 * i, &cov(ids)?)?
            }
        }
        for (i, v) in parts.iter().enumerate() {
            link(&mut b, 10 + 2 * i, v)?
        }
    }
    Ok(b)
}
pub(super) fn encode(t: Data<'_>, map: &Gids) -> Result<Vec<u8>> {
    let mut b = words(&[1, 0, 0, 0, 0]);
    let d = t.sub(4)?;
    let mut constants = d.cut(0, 214)?.copy()?;
    devices(d, &mut constants, (0..51).map(|i| (10 + 4 * i, 10 + 4 * i)))?;
    link(&mut b, 4, &constants)?;
    link(&mut b, 6, &info(t.sub(6)?, map)?)?;
    link(&mut b, 8, &variants(t.sub(8)?, map, None)?)?;
    Ok(b)
}

use super::*;
use alloc::format;

fn checked<T>(tag: Tag, result: Result<T>) -> Result<T> {
    result.map_err(|e| match e {
        Error::Invalid | Error::Missing(_) => Error::Unsupported(tag),
        _ => e,
    })
}

fn strikes(t: Data<'_>) -> Result<Vec<Data<'_>>> {
    let n = t.long(4)? as usize;
    if t.u(0)? != 1 || n > t.0.len() / 4 {
        return Err(Error::Invalid);
    }
    t.work(n, 32)?;
    (0..n).map(|i| t.wide(8 + 4 * i)).collect()
}

fn image(strike: Data<'_>, glyph: u16) -> Result<Data<'_>> {
    let p = 4 + 4 * usize::from(glyph);
    let start = strike.w(p)?;
    let end = strike.w(p + 4)?;
    strike.cut(start, end.checked_sub(start).ok_or(Error::Invalid)?)
}

fn reference(data: Data<'_>) -> Result<Option<u16>> {
    if data.0.is_empty() {
        return Ok(None);
    }
    match &data.tag(4)? {
        b"dupe" | b"flip" => Ok(Some(data.u(8)?)),
        b"png " | b"jpg " | b"tiff" => Ok(None),
        _ => Err(Error::Unsupported(*b"sbix")),
    }
}

fn sbix(t: Data<'_>, map: &Gids) -> Result<Vec<u8>> {
    let strikes = strikes(t)?;
    let mut out = t.cut(0, 8 + 4 * strikes.len())?.copy()?;
    for (i, strike) in strikes.into_iter().enumerate() {
        let base = out.len();
        put32(&mut out, 8 + 4 * i, base as u32)?;
        out.extend(strike.bytes(0, 4)?);
        strike.work(map.len() + 1, 4)?;
        out.resize(base + 8 + 4 * map.len(), 0);
        for (&g, &id) in map {
            let start = out.len();
            put32(
                &mut out,
                base + 4 + 4 * usize::from(id),
                (start - base) as u32,
            )?;
            let data = image(strike, g)?;
            data.work(data.0.len(), 1)?;
            out.extend(data.0);
            if let Some(target) = reference(data)? {
                put(
                    &mut out,
                    start + 8,
                    *map.get(&target).ok_or(Error::Invalid)?,
                )?;
            }
        }
        let size = out.len() - base;
        put32(&mut out, base + 4 + 4 * map.len(), size as u32)?;
    }
    Ok(out)
}

fn layers(t: Data<'_>, mut visit: impl FnMut(u16, Data<'_>) -> Result<()>) -> Result<()> {
    if t.u(0)? > 1 {
        return Err(Error::Invalid);
    }
    let bases = t.wide(4)?;
    let layers = t.wide(8)?;
    for i in 0..t.n(2)? {
        let first = bases.n(6 * i + 2)?;
        let count = bases.n(6 * i + 4)?;
        if first + count > t.n(12)? {
            return Err(Error::Invalid);
        }
        visit(bases.u(i * 6)?, layers.cut(first * 4, count * 4)?)?;
    }
    Ok(())
}

pub(super) fn expand(face: &Face<'_>, keep: &mut Set<u16>) -> Result<()> {
    if let Some(&t) = face.tables.get(b"sbix") {
        let mut extra = Set::new();
        for strike in checked(*b"sbix", strikes(t))? {
            for &g in keep.iter() {
                if let Some(target) = checked(*b"sbix", image(strike, g).and_then(reference))? {
                    if target >= face.count {
                        return Err(Error::Unsupported(*b"sbix"));
                    }
                    strike.work(1, 48)?;
                    extra.insert(target);
                }
            }
        }
        keep.extend(extra);
    }
    if let Some(&t) = face.tables.get(b"COLR") {
        checked(
            *b"COLR",
            layers(t, |g, row| {
                if keep.contains(&g) {
                    row.work(row.0.len() / 4, 48)?;
                    for i in (0..row.0.len()).step_by(4) {
                        let layer = row.u(i)?;
                        if layer >= face.count {
                            return Err(Error::Invalid);
                        }
                        keep.insert(layer);
                    }
                }
                Ok(())
            }),
        )?;
    }
    Ok(())
}

fn colr(t: Data<'_>, map: &Gids) -> Result<Option<Vec<u8>>> {
    if t.u(0)? == 1 && t.w(14)? != 0 {
        let paints = t.wide(14)?;
        for i in 0..paints.long(0)? as usize {
            if map.contains_key(&paints.u(4 + i * 6)?) {
                return Err(Error::Unsupported(*b"COLR"));
            }
        }
    }
    let mut bases = words(&[0, 0, 0, 14, 0, 0, 0]);
    let mut records = Vec::new();
    layers(t, |g, row| {
        if let Some(&id) = map.get(&g) {
            row.work(row.0.len() + 6, 1)?;
            push(&mut bases, id);
            push(&mut bases, small(records.len() / 4)?);
            push(&mut bases, small(row.0.len() / 4)?);
            for i in (0..row.0.len()).step_by(4) {
                push(&mut records, *map.get(&row.u(i)?).ok_or(Error::Invalid)?);
                push(&mut records, row.u(i + 2)?);
            }
        }
        Ok(())
    })?;
    if bases.len() == 14 {
        return Ok(None);
    }
    let end = bases.len();
    put(&mut bases, 2, small((end - 14) / 6)?)?;
    put32(&mut bases, 8, end as u32)?;
    put(&mut bases, 12, small(records.len() / 4)?)?;
    bases.extend(records);
    Ok(Some(bases))
}

fn document(data: Data<'_>, map: &Gids) -> Result<Vec<u8>> {
    if data.0.starts_with(&[0x1f, 0x8b]) {
        if map.iter().all(|(g, n)| g == n) {
            return data.copy();
        }
        return Err(Error::Unsupported(*b"SVG "));
    }
    let xml = core::str::from_utf8(data.0).map_err(|_| Error::Invalid)?;
    data.work(xml.len(), 4)?;
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some((prefix, tail)) = rest.split_once("glyph") {
        out.extend(prefix.as_bytes());
        let n = tail.bytes().take_while(u8::is_ascii_digit).count();
        if n > 0 && (prefix.ends_with(['#', '\'', '"']) || prefix.ends_with("url(")) {
            let old = tail[..n].parse::<u16>().map_err(|_| Error::Invalid)?;
            if let Some(id) = map.get(&old) {
                out.extend(format!("glyph{id}").bytes());
            } else {
                out.extend(format!("unusedGlyph{old}").bytes());
            }
            rest = &tail[n..];
        } else {
            out.extend(b"glyph");
            rest = tail;
        }
    }
    out.extend(rest.as_bytes());
    Ok(out)
}

fn svg(t: Data<'_>, map: &Gids) -> Result<Option<Vec<u8>>> {
    if t.u(0)? != 0 {
        return Err(Error::Invalid);
    }
    let list = t.wide(2)?;
    let mut out = words(&[0, 0, 10, 0, 0, 0]);
    let mut docs = Vec::new();
    for i in 0..list.n(0)? {
        let p = 2 + 12 * i;
        let (a, b) = (list.u(p)?, list.u(p + 2)?);
        if a > b {
            return Err(Error::Invalid);
        }
        let mut ids = map.range(a..=b);
        let Some((_, &first)) = ids.next() else {
            continue;
        };
        let last = ids.next_back().map_or(first, |(_, &n)| n);
        let data = list.cut(list.w(p + 4)?, list.w(p + 8)?)?;
        t.work(1, 48)?;
        docs.push((first, last, document(data, map)?));
    }
    if docs.is_empty() {
        return Ok(None);
    }
    put(&mut out, 10, small(docs.len())?)?;
    out.resize(12 + 12 * docs.len(), 0);
    for (i, (a, b, bytes)) in docs.into_iter().enumerate() {
        let p = 12 + i * 12;
        let off = out.len() - 10;
        put(&mut out, p, a)?;
        put(&mut out, p + 2, b)?;
        put32(&mut out, p + 4, off as u32)?;
        put32(&mut out, p + 8, bytes.len() as u32)?;
        out.extend(bytes)
    }
    Ok(Some(out))
}

pub(super) fn write(face: &Face<'_>, map: &Gids, out: &mut Tables) -> Result<()> {
    if let Some(&d) = face.tables.get(b"sbix") {
        out.insert(*b"sbix", checked(*b"sbix", sbix(d, map))?);
    }
    if let Some(&d) = face.tables.get(b"COLR")
        && let Some(data) = checked(*b"COLR", colr(d, map))?
    {
        out.insert(*b"COLR", data);
    }
    if let Some(&d) = face.tables.get(b"SVG ")
        && let Some(data) = checked(*b"SVG ", svg(d, map))?
    {
        out.insert(*b"SVG ", data);
    }
    if (out.contains_key(b"COLR") || out.contains_key(b"SVG "))
        && let Some(p) = face.tables.get(b"CPAL")
    {
        out.insert(*b"CPAL", p.copy()?);
    }
    if let Some(&d) = face.tables.get(b"CBDT") {
        let loc = face
            .tables
            .get(b"CBLC")
            .copied()
            .ok_or(Error::Unsupported(*b"CBDT"))?;
        checked(*b"CBDT", bitmaps(d, loc, map, out))?;
    }
    Ok(())
}

fn bitmap_index(index: Data<'_>, first: u16, g: u16) -> Result<Option<(usize, usize)>> {
    let mut i = usize::from(g - first);
    let fmt = index.u(0)?;
    if matches!(fmt, 4 | 5) {
        let (p, stride) = if fmt == 4 { (8, 4) } else { (24, 2) };
        let mut lo = 0;
        let n = index.long(p - 4)? as usize;
        if n > index.0.len() / stride {
            return Err(Error::Invalid);
        }
        let mut hi = n;
        while lo < hi {
            let mid = (lo + hi) / 2;
            if index.u(p + mid * stride)? < g {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        if lo == n || index.u(p + lo * stride)? != g {
            return Ok(None);
        }
        i = lo;
    }
    let off = |j: usize| -> Result<usize> {
        match fmt {
            1 => Ok(index.long(8 + 4 * j)? as usize),
            2 | 5 => j.checked_mul(index.long(8)? as usize).ok_or(Error::Invalid),
            3 => index.n(8 + 2 * j),
            4 => index.n(10 + 4 * j),
            _ => Err(Error::Invalid),
        }
    };
    let start = off(i)?;
    let len = off(i + 1)?.checked_sub(start).ok_or(Error::Invalid)?;
    let base = (index.long(4)? as usize)
        .checked_add(start)
        .ok_or(Error::Invalid)?;
    Ok((len > 0).then_some((base, len)))
}

fn bitmaps(data: Data<'_>, loc: Data<'_>, map: &Gids, out: &mut Tables) -> Result<()> {
    if data.u(0)? != 3 || loc.u(0)? != 3 {
        return Err(Error::Invalid);
    }
    let mut images = data.cut(0, 4)?.copy()?;
    let mut sizes = loc.cut(0, 8)?.copy()?;
    let mut strikes = Vec::new();
    for i in 0..loc.long(4)? as usize {
        let size = loc.cut(8 + 48 * i, 48)?;
        let entries = loc.at(size.long(0)? as usize)?;
        let mut subs = Vec::new();
        for j in 0..size.long(8)? as usize {
            let a = entries.u(8 * j)?;
            let b = entries.u(8 * j + 2)?;
            if a > b {
                return Err(Error::Invalid);
            }
            for (&g, &id) in map.range(a..=b) {
                let index = entries.wide(8 * j + 4)?;
                let Some((offset, len)) = bitmap_index(index, a, g)? else {
                    continue;
                };
                let fmt = index.u(2)?;
                if !matches!(fmt, 17..=19) {
                    return Err(Error::Unsupported(*b"CBDT"));
                }
                let fixed = matches!(index.u(0)?, 2 | 5);
                if fmt == 19 && !fixed {
                    return Err(Error::Invalid);
                }
                index.work(1, 160)?;
                data.work(len, 1)?;
                let mut sub = words(&[if fixed { 2 } else { 1 }, fmt]);
                long(&mut sub, images.len() as u32);
                if fixed {
                    sub.extend(index.bytes(8, 12)?)
                } else {
                    long(&mut sub, 0);
                    long(&mut sub, len as u32)
                }
                subs.push((id, sub));
                images.extend(data.bytes(offset, len)?);
            }
        }
        if let (Some(first), Some(last)) = (subs.first(), subs.last()) {
            let mut record = size.copy()?;
            put(&mut record, 40, first.0)?;
            put(&mut record, 42, last.0)?;
            put32(&mut record, 8, subs.len() as u32)?;
            let mut array = vec![0; 8 * subs.len()];
            for (j, (g, d)) in subs.into_iter().enumerate() {
                let pos = array.len();
                put(&mut array, 8 * j, g)?;
                put(&mut array, 8 * j + 2, g)?;
                put32(&mut array, 8 * j + 4, pos as u32)?;
                array.extend(d);
            }
            put32(&mut record, 4, array.len() as u32)?;
            sizes.extend(record);
            strikes.push(array);
        }
    }
    if !strikes.is_empty() {
        put32(&mut sizes, 4, strikes.len() as u32)?;
        for (i, array) in strikes.into_iter().enumerate() {
            let offset = sizes.len();
            put32(&mut sizes, 8 + i * 48, offset as u32)?;
            sizes.extend(array);
        }
        out.insert(*b"CBDT", images);
        out.insert(*b"CBLC", sizes);
    }
    Ok(())
}

use super::*;

#[derive(Default)]
pub(super) struct Unicode {
    pub base: Map<u32, u16>,
    pub variants: Map<u32, Map<u32, Option<u16>>>,
}
fn find(t: Data<'_>, c: u32) -> Result<u16> {
    let x = c as usize;
    match t.u(0)? {
        0 if c < 256 => Ok(t.b(6 + x)? as u16),
        6 if x >= t.n(6)? && x - t.n(6)? < t.n(8)? => t.u(10 + 2 * (x - t.n(6)?)),
        4 if c < 65535 => {
            let n = t.n(6)? / 2;
            let mut a = 0;
            let mut b = n;
            while a < b {
                let j = (a + b) / 2;
                if t.n(14 + 2 * j)? < x {
                    a = j + 1
                } else {
                    b = j
                }
            }
            if a == n {
                return Ok(0);
            }
            let p = 16 + 2 * n + a * 2;
            let start = t.n(p)?;
            if x < start {
                return Ok(0);
            }
            let delta = t.u(p + 2 * n)?;
            let q = p + 4 * n;
            let off = t.n(q)?;
            if off == 0 {
                return Ok((x as u16).wrapping_add(delta));
            }
            let g = t.u(q + off + 2 * (x - start))?;
            Ok(if g == 0 { 0 } else { g.wrapping_add(delta) })
        }
        fmt @ (12 | 13) => {
            let mut a = 0;
            let mut b = t.long(12)? as usize;
            if b > t.0.len() / 12 {
                return Err(Error::Invalid);
            }
            while a < b {
                let j = (a + b) / 2;
                let p = 16 + 12 * j;
                let start = t.long(p)?;
                if c < start {
                    b = j
                } else if c > t.long(p + 4)? {
                    a = j + 1
                } else {
                    if fmt == 13 {
                        return small(t.w(p + 8)?);
                    }
                    return small(
                        (t.long(p + 8)? as usize)
                            .checked_add(x - start as usize)
                            .ok_or(Error::Invalid)?,
                    );
                }
            }
            Ok(0)
        }
        _ => Ok(0),
    }
}
fn read24(t: Data<'_>, p: usize) -> Result<u32> {
    Ok((t.n(p)? as u32) * 256 + t.b(p + 2)? as u32)
}
fn write24(b: &mut Vec<u8>, n: u32) {
    b.extend(&n.to_be_bytes()[1..])
}
impl Unicode {
    pub fn read(t: Data<'_>, chars: &Set<char>, glyphs: &Set<u16>) -> Result<Self> {
        let mut list = Vec::new();
        let mut uv = None;
        let mut roman = None;
        let mut symbol = None;
        let mut out = Self::default();
        t.work(t.n(2)?, 48)?;
        t.work(chars.len(), 128)?;
        for i in 0..t.n(2)? {
            let p = 4 + i * 8;
            let pair = (t.u(p)?, t.u(p + 2)?);
            if pair == (1, 0) {
                roman = Some(t.wide(p + 4)?);
                continue;
            }
            if !matches!(pair, (0, _) | (3, 0 | 1 | 10)) {
                continue;
            }
            let d = t.wide(p + 4)?;
            let fmt = d.u(0)?;
            match fmt {
                14 if pair != (3, 0) => uv = Some(d.cut(0, d.w(2)?)?),
                0 | 4 | 6 | 12 | 13 => {
                    let table = d.cut(0, if fmt >= 12 { d.w(4)? } else { d.n(2)? })?;
                    if pair == (3, 0) {
                        symbol = Some((fmt, table));
                    } else {
                        list.push((fmt, table));
                    }
                }
                _ => {}
            }
        }
        list.sort_by_key(|(f, _)| core::cmp::Reverse(*f));
        list.extend(symbol);
        if list.is_empty()
            && let Some(d) = roman
            && matches!(d.u(0)?, 0 | 4 | 6)
        {
            let d = d.cut(0, d.n(2)?)?;
            d.work(256, 96)?;
            for (i, c) in (0..128u32)
                .chain(MAC_ROMAN.into_iter().map(u32::from))
                .enumerate()
            {
                let g = find(d, i as u32)?;
                if g != 0
                    && (glyphs.contains(&g)
                        || char::from_u32(c).is_some_and(|ch| chars.contains(&ch)))
                {
                    out.base.insert(c, g);
                }
            }
        }
        for &ch in chars {
            for (_, s) in &list {
                let g = find(*s, ch as u32)?;
                if g != 0 {
                    out.base.insert(ch as u32, g);
                    break;
                }
            }
        }
        if !glyphs.is_empty() {
            t.work(glyphs.len(), 128)?;
            for (fmt, d) in list {
                match fmt {
                    12 | 13 => {
                        let n = d.long(12)? as usize;
                        if n > d.0.len() / 12 {
                            return Err(Error::Invalid);
                        }
                        for j in 0..n {
                            let p = 16 + 12 * j;
                            let first = d.long(p)?;
                            let last = d.long(p + 4)?;
                            let from = d.long(p + 8)?;
                            if first > last || last > 0x10ffff || from > 65535 {
                                return Err(Error::Invalid);
                            }
                            if fmt == 13 && first != last {
                                continue;
                            }
                            let to = (from + (last - first)).min(65535);
                            for &gid in glyphs.range(from as u16..=to as u16) {
                                let c = first + u32::from(gid) - from;
                                if gid != 0 && char::from_u32(c).is_some() {
                                    d.work(1, 80)?;
                                    out.base.entry(c).or_insert(gid);
                                }
                            }
                        }
                    }
                    0 | 4 | 6 => {
                        let mut range = |a: u32, b: u32| -> Result<()> {
                            for c in a..b {
                                let g = find(d, c)?;
                                if g != 0 && glyphs.contains(&g) && char::from_u32(c).is_some() {
                                    d.work(1, 80)?;
                                    out.base.entry(c).or_insert(g);
                                }
                            }
                            Ok(())
                        };
                        if fmt == 4 {
                            let n = d.n(6)? / 2;
                            for i in 0..n {
                                range(d.u(16 + 2 * n + 2 * i)? as u32, 1 + d.u(14 + 2 * i)? as u32)?
                            }
                        } else if fmt == 0 {
                            range(0, 256)?
                        } else {
                            let a = d.u(6)? as u32;
                            range(a, a + d.u(8)? as u32)?
                        }
                    }
                    _ => return Err(Error::Invalid),
                }
            }
        }
        if let Some((_, d)) = symbol {
            d.work(224, 160)?;
            let space_fallback = chars.contains(&'\u{a0}') || chars.contains(&'\u{ad}');
            let requested = |x| {
                (x == 0x20 && space_fallback)
                    || char::from_u32(x).is_some_and(|ch| chars.contains(&ch))
            };
            for c in 0x20..=0xff {
                let private = c + 0xf000;
                let low = find(d, c)?;
                let high = find(d, private)?;
                if requested(c)
                    || requested(private)
                    || glyphs.contains(&low)
                    || glyphs.contains(&high)
                {
                    for (key, g, other) in [(c, low, high), (private, high, low)] {
                        let id = if g != 0 { g } else { other };
                        if id != 0
                            && (requested(key) || glyphs.contains(&id) || low == 0 || high == 0)
                        {
                            out.base.entry(key).or_insert(id);
                        }
                    }
                }
            }
        }
        if let Some(d) = uv {
            let count = d.long(6)? as usize;
            if count > d.0.len() / 11 {
                return Err(Error::Invalid);
            }
            for i in 0..count {
                let p = 10 + i * 11;
                let sel = read24(d, p)?;
                if !char::from_u32(sel).is_some_and(|s| chars.contains(&s)) {
                    continue;
                }
                for (pos, width) in [(p + 3, 4), (p + 7, 5)] {
                    if d.w(pos)? == 0 {
                        continue;
                    }
                    let v = d.wide(pos)?;
                    let n = v.long(0)? as usize;
                    if n > v.0.len() / width {
                        return Err(Error::Invalid);
                    }
                    for j in 0..n {
                        let q = 4 + j * width;
                        let start = read24(v, q)?;
                        let (end, g) = if width == 5 {
                            (start, Some(v.u(q + 3)?))
                        } else {
                            (start + v.b(q + 3)? as u32, None)
                        };
                        for c in start..=end {
                            v.work(1, 0)?;
                            if char::from_u32(c).is_some_and(|x| chars.contains(&x))
                                && (g.is_some() || out.base.contains_key(&c))
                            {
                                v.work(1, 128)?;
                                out.variants.entry(sel).or_default().insert(c, g);
                            }
                        }
                    }
                }
            }
        }
        Ok(out)
    }
    pub fn encode(&self, map: &Gids, m: &Meter) -> Result<Vec<u8>> {
        charge(m, self.base.len() + 1, self.base.len() * 64 + 512)?;
        let mut spans = Vec::<(u32, u32, u16)>::new();
        for (&c, g) in &self.base {
            let gid = *map.get(g).ok_or(Error::Invalid)?;
            if let Some((a, b, k)) = spans.last_mut()
                && *b + 1 == c
                && c != 65535
                && *k as u32 + c - *a == gid as u32
            {
                *b = c;
                continue;
            }
            spans.push((c, c, gid))
        }
        let mut full = words(&[12, 0]);
        long(&mut full, (16 + 12 * spans.len()) as u32);
        long(&mut full, 0);
        long(&mut full, spans.len() as u32);
        for &(a, b, g) in &spans {
            long(&mut full, a);
            long(&mut full, b);
            long(&mut full, g as u32)
        }
        spans.retain(|s| s.0 < 65535);
        spans.push((65535, 65535, 0));
        let mut fmt4 = Vec::new();
        let n = spans.len();
        if n <= 8189 {
            fmt4 = words(&[4, small(16 + n * 8)?, 0]);
            fmt4.extend(header(n, 2)?);
            for s in &spans {
                push(&mut fmt4, s.1 as u16)
            }
            push(&mut fmt4, 0);
            for s in &spans {
                push(&mut fmt4, s.0 as u16)
            }
            for s in &spans {
                push(&mut fmt4, s.2.wrapping_sub(s.0 as u16))
            }
            fmt4.resize(16 + n * 8, 0)
        }
        let mut uvs = Vec::new();
        if !self.variants.is_empty() {
            push(&mut uvs, 14);
            long(&mut uvs, 0);
            long(&mut uvs, self.variants.len() as u32);
            uvs.resize(10 + 11 * self.variants.len(), 0);
            for (i, (sel, base)) in self.variants.iter().enumerate() {
                let p = 10 + 11 * i;
                uvs[p..p + 3].copy_from_slice(&sel.to_be_bytes()[1..]);
                charge(m, base.len(), base.len() * 32)?;
                for (non, loc) in [(false, p + 3), (true, p + 7)] {
                    let start = uvs.len();
                    long(&mut uvs, 0);
                    let mut count = 0;
                    for (&c, g) in base {
                        if g.is_some() != non {
                            continue;
                        }
                        count += 1;
                        write24(&mut uvs, c);
                        if let Some(old) = g {
                            push(&mut uvs, *map.get(old).ok_or(Error::Invalid)?)
                        } else {
                            uvs.push(0)
                        }
                    }
                    if count > 0 {
                        put32(&mut uvs, loc, start as u32)?;
                        put32(&mut uvs, start, count)?
                    } else {
                        uvs.truncate(start)
                    }
                }
            }
            let len = uvs.len();
            put32(&mut uvs, 2, len as u32)?
        }
        let mut records = vec![(0, 4, &full), (3, 10, &full)];
        if !fmt4.is_empty() {
            records.extend([(0, 3, &fmt4), (3, 1, &fmt4)])
        }
        if !uvs.is_empty() {
            records.push((0, 5, &uvs))
        }
        records.sort_by_key(|r| (r.0, r.1));
        let mut b = words(&[0, records.len() as u16]);
        let start = 4 + 8 * records.len();
        for (p, e, s) in records {
            push(&mut b, p);
            push(&mut b, e);
            let off = match s.first().zip(s.get(1)) {
                Some((_, 4)) => 0,
                Some((_, 12)) => fmt4.len(),
                _ => fmt4.len() + full.len(),
            };
            long(&mut b, (start + off) as u32)
        }
        b.extend(fmt4);
        b.extend(full);
        b.extend(uvs);
        Ok(b)
    }
}

const MAC_ROMAN: [u16; 128] = [
    0x00c4, 0x00c5, 0x00c7, 0x00c9, 0x00d1, 0x00d6, 0x00dc, 0x00e1, 0x00e0, 0x00e2, 0x00e4, 0x00e3,
    0x00e5, 0x00e7, 0x00e9, 0x00e8, 0x00ea, 0x00eb, 0x00ed, 0x00ec, 0x00ee, 0x00ef, 0x00f1, 0x00f3,
    0x00f2, 0x00f4, 0x00f6, 0x00f5, 0x00fa, 0x00f9, 0x00fb, 0x00fc, 0x2020, 0x00b0, 0x00a2, 0x00a3,
    0x00a7, 0x2022, 0x00b6, 0x00df, 0x00ae, 0x00a9, 0x2122, 0x00b4, 0x00a8, 0x2260, 0x00c6, 0x00d8,
    0x221e, 0x00b1, 0x2264, 0x2265, 0x00a5, 0x00b5, 0x2202, 0x2211, 0x220f, 0x03c0, 0x222b, 0x00aa,
    0x00ba, 0x03a9, 0x00e6, 0x00f8, 0x00bf, 0x00a1, 0x00ac, 0x221a, 0x0192, 0x2248, 0x2206, 0x00ab,
    0x00bb, 0x2026, 0x00a0, 0x00c0, 0x00c3, 0x00d5, 0x0152, 0x0153, 0x2013, 0x2014, 0x201c, 0x201d,
    0x2018, 0x2019, 0x00f7, 0x25ca, 0x00ff, 0x0178, 0x2044, 0x20ac, 0x2039, 0x203a, 0xfb01, 0xfb02,
    0x2021, 0x00b7, 0x201a, 0x201e, 0x2030, 0x00c2, 0x00ca, 0x00c1, 0x00cb, 0x00c8, 0x00cd, 0x00ce,
    0x00cf, 0x00cc, 0x00d3, 0x00d4, 0xf8ff, 0x00d2, 0x00da, 0x00db, 0x00d9, 0x0131, 0x02c6, 0x02dc,
    0x00af, 0x02d8, 0x02d9, 0x02da, 0x00b8, 0x02dd, 0x02db, 0x02c7,
];

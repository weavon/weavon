use super::*;
const ONE: i64 = 1 << 30;
fn round(n: i64, d: i64) -> i64 {
    (n + d / 2).div_euclid(d)
}
/// Match the renderer's 24-bit significand before snapping a 16.16 point to the grid.
fn static_coordinate(base: i32, delta: i64) -> Result<i32> {
    let position = (i64::from(base) << 16) + delta;
    let bits = i64::BITS - position.unsigned_abs().leading_zeros();
    let position = if bits > 24 {
        let step = 1i64 << (bits - 24);
        let lower = position.div_euclid(step);
        let remainder = position.rem_euclid(step);
        let up = remainder > step / 2 || (remainder == step / 2 && lower & 1 != 0);
        (lower + i64::from(up)) * step
    } else {
        position
    };
    i32::try_from(round(position, 65536)).map_err(|_| Error::Limit)
}
fn segment(x: i32, a: i32, b: i32, y: i32, z: i32) -> i32 {
    if a == b {
        return y;
    }
    (i64::from(y)
        + round(
            (i64::from(x) - i64::from(a)) * i64::from(z - y),
            i64::from(b) - i64::from(a),
        )) as i32
}
pub(crate) struct Instance<'a> {
    pub coords: Map<Tag, i32>,
    norm: Vec<i32>,
    pub layout: Option<Store<'a>>,
    hvar: Option<(Data<'a>, Store<'a>)>,
    gvar: Option<Data<'a>>,
}
fn region(x: i32, a: i32, p: i32, b: i32) -> i64 {
    if p == 0 || x == p || a > p || p > b || a < 0 && b > 0 {
        return ONE;
    }
    if x <= a || x >= b {
        return 0;
    }
    if x < p {
        round(i64::from(x - a) * ONE, i64::from(p - a))
    } else {
        round(i64::from(b - x) * ONE, i64::from(b - p))
    }
}
fn compose(a: i64, b: i64) -> i64 {
    round(a * b, ONE)
}
pub(crate) struct Store<'a> {
    data: Data<'a>,
    scales: Vec<i64>,
}
impl<'a> Store<'a> {
    fn parse(t: Data<'a>, axes: &[i32]) -> Result<Self> {
        if t.u(0)? != 1 {
            return Err(Error::Invalid);
        }
        let r = t.wide(2)?;
        if r.n(0)? != axes.len() {
            return Err(Error::Invalid);
        }
        let n = r.n(2)?;
        r.work(n, 8)?;
        let mut scales = Vec::with_capacity(n);
        let mut q = 4;
        for _ in 0..n {
            let mut s = ONE;
            for &x in axes {
                s = compose(s, region(x, r.i(q)?, r.i(q + 2)?, r.i(q + 4)?));
                q += 6
            }
            scales.push(s)
        }
        Ok(Self { data: t, scales })
    }
    pub fn delta(&self, outer: usize, inner: usize) -> Result<i32> {
        if outer == 65535 && inner == 65535 {
            return Ok(0);
        }
        if outer >= self.data.n(6)? {
            return Err(Error::Invalid);
        }
        let d = self.data.wide(8 + 4 * outer)?;
        if inner >= d.n(0)? {
            return Err(Error::Invalid);
        }
        let flags = d.n(2)?;
        let shorts = flags & 32767;
        let wide = flags & 32768 != 0;
        let count = d.n(4)?;
        if shorts > count {
            return Err(Error::Invalid);
        }
        let stride = (count + shorts) * if wide { 2 } else { 1 };
        let mut p = 6
            + 2 * count
            + inner
                .checked_mul(stride)
                .filter(|&x| x <= d.0.len())
                .ok_or(Error::Invalid)?;
        let mut total = 0i128;
        for i in 0..count {
            let scalar = *self.scales.get(d.n(6 + 2 * i)?).ok_or(Error::Invalid)?;
            let (x, k) = match (wide, i < shorts) {
                (true, true) => (d.long(p)? as i32, 4),
                (false, false) => (d.b(p)? as i8 as i32, 1),
                _ => (d.i(p)?, 2),
            };
            p += k;
            total += i128::from(x) * i128::from(scalar)
        }
        i32::try_from((total + i128::from(ONE / 2)).div_euclid(i128::from(ONE)))
            .map_err(|_| Error::Limit)
    }
    fn mapped(&self, t: Data<'a>, pos: usize, g: u16) -> Result<i32> {
        if t.w(pos)? == 0 {
            return self.delta(0, g.into());
        }
        let d = t.wide(pos)?;
        let (count, start) = match d.b(0)? {
            0 => (d.n(2)?, 4),
            1 => (d.long(2)? as usize, 6),
            _ => return Err(Error::Invalid),
        };
        if count == 0 {
            return Err(Error::Invalid);
        }
        let format = d.b(1)? as usize;
        let width = 1 + ((format >> 4) & 3);
        let bits = 1 + (format & 15);
        let p = start + width * (g as usize).min(count - 1);
        let mut v = 0usize;
        for &b in d.bytes(p, width)? {
            v = (v << 8) + b as usize
        }
        self.delta(v >> bits, v & ((1 << bits) - 1))
    }
}
impl<'a> Instance<'a> {
    pub fn new(face: &Face<'a>, req: &SubsetRequest, dropped: &mut Dropped) -> Result<Self> {
        let mut coords = Map::new();
        let mut norm = Vec::new();
        if let Some(&t) = face.tables.get(b"fvar") {
            let n = t.n(8)?;
            let size = t.n(10)?;
            if n > 128 || size < 20 {
                return Err(Error::Invalid);
            }
            let avar = face.tables.get(b"avar").copied();
            let mut q = 8;
            if let Some(a) = avar
                && (a.u(0)? != 1 || a.n(6)? != n)
            {
                return Err(Error::Unsupported(*b"avar"));
            }
            t.work(n, 128)?;
            for i in 0..n {
                let p = t.n(4)? + i * size;
                let tag = t.tag(p)?;
                let a = t.long(p + 4)? as i32;
                let d = t.long(p + 8)? as i32;
                let b = t.long(p + 12)? as i32;
                if a > d || d > b {
                    return Err(Error::Invalid);
                }
                let x = req.variations.get(&tag).copied().unwrap_or(d).clamp(a, b);
                coords.insert(tag, x);
                let mut y = if x < d {
                    segment(x, a, d, -16384, 0)
                } else {
                    segment(x, d, b, 0, 16384)
                };
                if let Some(v) = avar {
                    let len = v.n(q)?;
                    q += 2;
                    if len < 3 {
                        return Err(Error::Invalid);
                    }
                    let mut prev = (v.i(q)?, v.i(q + 2)?);
                    let mut mapped = None;
                    for j in 1..len {
                        let next = (v.i(q + 4 * j)?, v.i(q + 4 * j + 2)?);
                        if next.0 <= prev.0 {
                            return Err(Error::Invalid);
                        }
                        if prev.0 <= y && y <= next.0 {
                            mapped = Some(segment(y, prev.0, next.0, prev.1, next.1))
                        }
                        prev = next
                    }
                    q += 4 * len;
                    y = mapped.ok_or(Error::Invalid)?;
                }
                norm.push(y)
            }
        }
        if req.variations.keys().any(|k| !coords.contains_key(k)) {
            return Err(Error::Unsupported(*b"fvar"));
        }
        let layout = if let Some(&d) = face.tables.get(b"GDEF")
            && req.profile == SubsetProfile::FullLayout
        {
            let read = || {
                if d.long(0)? >= 0x10003 && d.w(14)? != 0 {
                    Ok(Some(Store::parse(d.wide(14)?, &norm)?))
                } else {
                    Ok(None)
                }
            };
            layout::optional_table(*b"GDEF", read(), dropped)?.flatten()
        } else {
            None
        };
        let hvar = match face.tables.get(b"HVAR") {
            Some(&v) => Some((v, Store::parse(v.wide(4)?, &norm)?)),
            None => None,
        };
        let gvar = face.tables.get(b"gvar").copied();
        if let Some(g) = gvar
            && (g.n(4)? != norm.len() || g.u(12)? != face.count)
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            coords,
            norm,
            layout,
            hvar,
            gvar,
        })
    }
    pub fn adjust(&self, g: u16, base: (u16, i16), phantom: [i32; 2]) -> Result<(u16, i16)> {
        let mut delta = phantom;
        if let Some((t, store)) = &self.hvar {
            delta[0] = store.mapped(*t, 8, g)?;
            if t.w(12)? != 0 {
                delta[1] = store.mapped(*t, 12, g)?
            }
        }
        let w = i64::from(base.0) + i64::from(delta[0]);
        let b = i64::from(base.1) + i64::from(delta[1]);
        Ok((
            u16::try_from(w).map_err(|_| Error::Limit)?,
            i16::try_from(b).map_err(|_| Error::Limit)?,
        ))
    }
    pub fn global(&self, face: &Face<'a>, tables: &mut Tables) -> Result<()> {
        if let Some(&d) = face.tables.get(b"MVAR") {
            let size = d.n(6)?;
            if size < 8 {
                return Err(Error::Invalid);
            }
            let store = Store::parse(d.sub(10)?, &self.norm)?;
            for j in 0..d.n(8)? {
                let p = 12 + j * size;
                let key = d.tag(p)?;
                let (tag, off) = match &key {
                    b"hasc" => (b"OS/2", 68),
                    b"hdsc" => (b"OS/2", 70),
                    b"hlgp" => (b"OS/2", 72),
                    b"hcla" => (b"OS/2", 74),
                    b"hcld" => (b"OS/2", 76),
                    b"xhgt" => (b"OS/2", 86),
                    b"cpht" => (b"OS/2", 88),
                    b"sbxs" => (b"OS/2", 10),
                    b"sbys" => (b"OS/2", 12),
                    b"sbxo" => (b"OS/2", 14),
                    b"sbyo" => (b"OS/2", 16),
                    b"spxs" => (b"OS/2", 18),
                    b"spys" => (b"OS/2", 20),
                    b"spxo" => (b"OS/2", 22),
                    b"spyo" => (b"OS/2", 24),
                    b"strs" => (b"OS/2", 26),
                    b"stro" => (b"OS/2", 28),
                    b"unds" => (b"post", 10),
                    b"undo" => (b"post", 8),
                    b"hcrs" => (b"hhea", 18),
                    b"hcrn" => (b"hhea", 20),
                    b"hcof" => (b"hhea", 22),
                    b"vasc" => (b"vhea", 4),
                    b"vdsc" => (b"vhea", 6),
                    b"vlgp" => (b"vhea", 8),
                    b"vcrs" => (b"vhea", 18),
                    b"vcrn" => (b"vhea", 20),
                    b"vcof" => (b"vhea", 22),
                    _ => continue,
                };
                let delta = store.delta(d.n(p + 4)?, d.n(p + 6)?)?;
                if let Some(b) = tables.get_mut(tag) {
                    let old = Data(b, d.1).u(off)?;
                    let val = if matches!(&key, b"hcla" | b"hcld") {
                        u16::try_from(i64::from(old) + i64::from(delta))
                            .map_err(|_| Error::Limit)?
                    } else {
                        i16::try_from(i64::from(old as i16) + i64::from(delta))
                            .map_err(|_| Error::Limit)? as u16
                    };
                    put(b, off, val)?;
                    if tag == b"OS/2"
                        && (68..=72).contains(&off)
                        && face.get(b"hhea")?.u(off - 64)? == old
                    {
                        put(
                            tables.get_mut(b"hhea").ok_or(Error::Invalid)?,
                            off - 64,
                            val,
                        )?
                    }
                }
            }
        }
        if let Some(os) = tables.get_mut(b"OS/2") {
            if let Some(&w) = self.coords.get(b"wght") {
                put(os, 4, round(w.into(), 65536).clamp(1, 1000) as u16)?
            }
            if let Some(&w) = self.coords.get(b"wdth") {
                let class = [200i64, 250, 300, 350, 400, 450, 500, 600, 800]
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| (**v * 16384 - i64::from(w)).abs())
                    .map_or(5, |(i, _)| i + 1);
                put(os, 6, class as u16)?
            }
        }
        if let Some(&a) = self.coords.get(b"slnt") {
            put32(tables.get_mut(b"post").ok_or(Error::Invalid)?, 4, a as u32)?
        }
        Ok(())
    }
    pub fn vary(&self, g: u16, pts: &mut [[i32; 2]], ends: &[u16]) -> Result<()> {
        let Some(t) = self.gvar else { return Ok(()) };
        let offset = |i: usize| -> Result<usize> {
            if t.u(14)? & 1 == 0 {
                Ok(t.n(20 + 2 * i)? * 2)
            } else {
                t.w(20 + 4 * i)
            }
        };
        let start = offset(g.into())?;
        let end = offset(g as usize + 1)?;
        if start == end {
            return Ok(());
        }
        let d = t.cut(
            t.w(16)? + start,
            end.checked_sub(start).ok_or(Error::Invalid)?,
        )?;
        self.tuples(d, Some(t), pts, ends)
    }
    pub fn control_values(&self, cvt: Data<'_>, var: Option<Data<'_>>) -> Result<Vec<u8>> {
        let Some(d) = var else { return cvt.copy() };
        if d.long(0)? != 0x10000 || !cvt.0.len().is_multiple_of(2) {
            return Err(Error::Invalid);
        }
        let n = cvt.0.len() / 2;
        cvt.work(n, 10)?;
        let mut values = (0..n)
            .map(|i| Ok([cvt.i(2 * i)?, 0]))
            .collect::<Result<Vec<_>>>()?;
        self.tuples(d, None, &mut values, &[])?;
        let mut out = Vec::new();
        for [x, _] in values {
            push(&mut out, signed(x)? as u16)
        }
        Ok(out)
    }
    fn tuples(
        &self,
        d: Data<'_>,
        shared_peaks: Option<Data<'_>>,
        pts: &mut [[i32; 2]],
        ends: &[u16],
    ) -> Result<()> {
        let start = if shared_peaks.is_some() { 0 } else { 4 };
        let flags = d.n(start)?;
        let n = flags & 4095;
        let mut pos = d.n(start + 2)?;
        if flags & 0x7000 != 0 || pos < start + 4 + 4 * n {
            return Err(Error::Invalid);
        }
        let header = d.cut(0, pos)?;
        let shared = if flags & 0x8000 != 0 {
            points(d, &mut pos, pts.len())?
        } else {
            Vec::new()
        };
        let mut p = start + 4;
        let axes = self.norm.len();
        d.work(pts.len(), 16)?;
        let mut sums = vec![[0i64; 2]; pts.len()];
        for _ in 0..n {
            let len = header.n(p)?;
            let idx = header.n(p + 2)?;
            p += 4;
            let peak = if idx & 0x8000 != 0 {
                let v = header.cut(p, 2 * axes)?;
                p += 2 * axes;
                v
            } else {
                let t = shared_peaks.ok_or(Error::Invalid)?;
                let ix = idx & 4095;
                if ix >= t.n(6)? {
                    return Err(Error::Invalid);
                }
                t.cut(t.w(8)? + ix * axes * 2, axes * 2)?
            };
            let mid = idx & 0x4000 != 0;
            let mut s = ONE;
            for (k, &x) in self.norm.iter().enumerate() {
                let h = peak.i(2 * k)?;
                let (a, b) = if mid {
                    (header.i(p + 2 * k)?, header.i(p + 2 * axes + 2 * k)?)
                } else {
                    (h.min(0), h.max(0))
                };
                s = compose(s, region(x, a, h, b));
            }
            if mid {
                p += axes * 4
            }
            let data = d.cut(pos, len)?;
            pos += len;
            if s == 0 {
                continue;
            }
            let mut q = 0;
            let private;
            let indices = if idx & 0x2000 != 0 {
                private = points(data, &mut q, pts.len())?;
                &private
            } else {
                &shared
            };
            let count = if indices.is_empty() {
                pts.len()
            } else {
                indices.len()
            };
            data.work(pts.len(), 32)?;
            for axis in 0..if shared_peaks.is_some() { 2 } else { 1 } {
                let values = deltas(data, &mut q, count)?;
                let mut v = vec![None; pts.len()];
                if indices.is_empty() {
                    for (dst, x) in v.iter_mut().zip(values) {
                        *dst = Some(i64::from(x) << 16)
                    }
                } else {
                    for (&j, x) in indices.iter().zip(values) {
                        v[j] = Some(i64::from(x) << 16)
                    }
                    let mut a = 0;
                    for &last in ends {
                        let b = last as usize + 1;
                        iup(&pts[a..b], &mut v[a..b], axis);
                        a = b
                    }
                }
                for (sum, val) in sums.iter_mut().zip(v) {
                    let delta = (i128::from(val.unwrap_or(0)) * i128::from(s) + (1 << 29)) >> 30;
                    sum[axis] += delta as i64
                }
            }
        }
        for (pt, sum) in pts.iter_mut().zip(sums) {
            for axis in 0..2 {
                pt[axis] = static_coordinate(pt[axis], sum[axis])?
            }
        }
        Ok(())
    }
}
fn points(d: Data<'_>, q: &mut usize, max: usize) -> Result<Vec<usize>> {
    let mut n = d.b(*q)? as usize;
    *q += 1;
    if n & 128 != 0 {
        n = (n & 127) * 256 + d.b(*q)? as usize;
        *q += 1
    }
    if n > max {
        return Err(Error::Invalid);
    }
    d.work(n, 8)?;
    let mut out = Vec::with_capacity(n);
    let mut last = 0;
    while out.len() < n {
        let h = d.b(*q)?;
        *q += 1;
        let len = (h & 127) as usize + 1;
        if len > n - out.len() {
            return Err(Error::Invalid);
        }
        for _ in 0..len {
            let inc = if h & 128 != 0 {
                *q += 2;
                d.n(*q - 2)?
            } else {
                *q += 1;
                d.b(*q - 1)? as usize
            };
            if inc == 0 && !out.is_empty() {
                return Err(Error::Invalid);
            }
            last += inc;
            if last >= max {
                return Err(Error::Invalid);
            }
            out.push(last)
        }
    }
    Ok(out)
}
fn deltas(d: Data<'_>, q: &mut usize, n: usize) -> Result<Vec<i32>> {
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let h = d.b(*q)?;
        *q += 1;
        let count = (h & 63) as usize + 1;
        if count > n - out.len() {
            return Err(Error::Invalid);
        }
        for _ in 0..count {
            out.push(if h & 128 != 0 {
                0
            } else if h & 64 != 0 {
                *q += 2;
                d.i(*q - 2)?
            } else {
                *q += 1;
                d.b(*q - 1)? as i8 as i32
            })
        }
    }
    Ok(out)
}
fn iup(pts: &[[i32; 2]], d: &mut [Option<i64>], axis: usize) {
    let Some(first) = d.iter().position(Option::is_some) else {
        return;
    };
    let mut a = first;
    for step in 1..=d.len() {
        let b = (first + step) % d.len();
        if d[b].is_none() {
            continue;
        }
        let (l, r) = if pts[a][axis] <= pts[b][axis] {
            (a, b)
        } else {
            (b, a)
        };
        let (u, v) = (pts[l][axis], pts[r][axis]);
        let (lo, hi) = (d[l].unwrap_or(0), d[r].unwrap_or(0));
        let mut i = (a + 1) % d.len();
        while i != b {
            let x = pts[i][axis];
            d[i] = Some(if u == v && lo != hi {
                0
            } else if x <= u {
                lo
            } else if x >= v {
                hi
            } else {
                lo + round(i64::from(x - u) * (hi - lo), i64::from(v - u))
            });
            i = (i + 1) % d.len()
        }
        a = b
    }
}
impl Instance<'_> {
    pub fn axis(&self, i: usize) -> Result<i32> {
        self.norm.get(i).copied().ok_or(Error::Invalid)
    }
    pub fn style(&self, face: &Face<'_>, out: &mut Tables, ids: &mut Set<u16>) -> Result<()> {
        if let Some(&d) = face.tables.get(b"trak") {
            for p in [6, 8] {
                if let Some(track) = d.opt(p)? {
                    for j in 0..track.n(0)? {
                        d.work(1, 48)?;
                        ids.insert(track.u(12 + 8 * j)?);
                    }
                }
            }
            out.insert(*b"trak", d.copy()?);
        }
        let Some(&d) = face.tables.get(b"STAT") else {
            return Ok(());
        };
        let header = if d.u(2)? == 0 {
            18
        } else {
            ids.insert(d.u(18)?);
            20
        };
        let mut b = d.cut(0, header)?.copy()?;
        let size = d.n(4)?;
        let n = d.n(6)?;
        if size < 8 {
            return Err(Error::Invalid);
        }
        let axes = d.wide(8)?;
        let mut tags = Vec::new();
        d.work(n, 64)?;
        for i in 0..n {
            let p = i * size;
            tags.push(axes.tag(p)?);
            ids.insert(axes.u(p + 4)?);
            b.extend(axes.bytes(p, 8)?)
        }
        put(&mut b, 4, 8)?;
        put32(&mut b, 8, header as u32)?;
        let values = d.wide(14)?;
        let mut kept = Vec::new();
        for i in 0..d.n(12)? {
            let rec = values.sub(2 * i)?;
            let fmt = rec.u(0)?;
            let axis = |idx| -> Result<Option<i32>> {
                Ok(self
                    .coords
                    .get(tags.get(idx).ok_or(Error::Invalid)?)
                    .copied())
            };
            let (matches, len) = match fmt {
                1 | 3 => {
                    let value = rec.long(8)? as i32;
                    (
                        axis(rec.n(2)?)?.is_none_or(|x| x == value),
                        if fmt == 1 { 12 } else { 16 },
                    )
                }
                2 => {
                    let min = rec.long(12)? as i32;
                    let max = rec.long(16)? as i32;
                    (axis(rec.n(2)?)?.is_none_or(|x| x >= min && x <= max), 20)
                }
                4 => {
                    let mut ok = true;
                    for j in 0..rec.n(2)? {
                        let x = rec.long(10 + j * 6)? as i32;
                        ok &= axis(rec.n(8 + j * 6)?)?.is_none_or(|v| v == x)
                    }
                    (ok, 8 + 6 * rec.n(2)?)
                }
                _ => return Err(Error::Invalid),
            };
            if matches {
                ids.insert(rec.u(6)?);
                kept.push(rec.cut(0, len)?.copy()?);
            }
        }
        put(&mut b, 12, small(kept.len())?)?;
        let start = b.len();
        put32(&mut b, 14, if kept.is_empty() { 0 } else { start as u32 })?;
        b.resize(start + kept.len() * 2, 0);
        for (i, v) in kept.iter().enumerate() {
            let offset = small(b.len() - start)?;
            put(&mut b, start + 2 * i, offset)?;
            b.extend(v)
        }
        out.insert(*b"STAT", b);
        Ok(())
    }
}

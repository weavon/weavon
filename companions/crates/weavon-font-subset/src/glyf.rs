use super::*;
type Point = [i32; 2];
struct Part {
    flags: u16,
    gid: u16,
    args: Point,
    matrix: [i32; 4],
}
fn components(d: Data<'_>) -> Result<(Vec<Part>, usize)> {
    let mut parts = Vec::new();
    let mut p = 10;
    loop {
        d.work(1, 80)?;
        let f = d.u(p)?;
        let gid = d.u(p + 2)?;
        p += 4;
        let mut args = [0, 0];
        for a in &mut args {
            *a = match f & 3 {
                0 => d.b(p)? as i32,
                1 => d.n(p)? as i32,
                2 => d.b(p)? as i8 as i32,
                _ => d.i(p)?,
            };
            p += 1 + (f & 1) as usize
        }
        let mut m = [16384, 0, 0, 16384];
        match f & 0xc8 {
            0 => {}
            8 => {
                m[0] = d.i(p)?;
                m[3] = m[0];
                p += 2
            }
            64 => {
                m[0] = d.i(p)?;
                m[3] = d.i(p + 2)?;
                p += 4
            }
            128 => {
                for v in &mut m {
                    *v = d.i(p)?;
                    p += 2
                }
            }
            _ => return Err(Error::Invalid),
        }
        parts.push(Part {
            flags: f,
            gid,
            args,
            matrix: m,
        });
        if f & 32 == 0 {
            break;
        }
        if parts.len() > 65535 {
            return Err(Error::Limit);
        }
    }
    Ok((parts, p))
}
fn glyph<'a>(face: &Face<'a>, gid: u16) -> Result<Data<'a>> {
    if gid >= face.count {
        return Err(Error::BadGlyph(gid));
    }
    let l = face.get(b"loca")?;
    let fmt = face.get(b"head")?.u(50)?;
    let off = |i: usize| -> Result<usize> {
        match fmt {
            0 => Ok(l.n(2 * i)? * 2),
            1 => Ok(l.long(4 * i)? as usize),
            _ => Err(Error::Invalid),
        }
    };
    let p = off(gid.into())?;
    let q = off(gid as usize + 1)?;
    face.get(b"glyf")?
        .cut(p, q.checked_sub(p).ok_or(Error::Invalid)?)
}
pub(super) fn expand(face: &Face<'_>, keep: &mut Set<u16>, seen: &mut Set<u16>) -> Result<()> {
    face.root.work(keep.len(), 8)?;
    let mut todo: Vec<_> = keep.difference(seen).copied().collect();
    while let Some(g) = todo.pop() {
        if !seen.insert(g) {
            continue;
        }
        let d = glyph(face, g)?;
        if !d.0.is_empty() && d.i(0)? < 0 {
            for part in components(d)?.0 {
                if keep.insert(part.gid) {
                    todo.push(part.gid)
                }
            }
        }
    }
    Ok(())
}
#[derive(Default)]
struct Outline {
    bytes: Vec<u8>,
    points: Vec<Point>,
    contours: usize,
    depth: usize,
    parts: usize,
    bbox: [i32; 4],
    instructions: usize,
    phantom: [i32; 4],
}
fn simple(d: Data<'_>, ends: &[u16]) -> Result<(Vec<Point>, Vec<u8>, usize)> {
    if ends.windows(2).any(|w| w[0] >= w[1]) {
        return Err(Error::Invalid);
    }
    let n = ends.last().map_or(0, |v| *v as usize + 1);
    d.work(n + 4, 40)?;
    let ip = 10 + 2 * ends.len();
    let mut p = ip + 2 + d.n(ip)?;
    d.bytes(0, p)?;
    let mut flags = Vec::with_capacity(n);
    while flags.len() < n {
        let f = d.b(p)?;
        p += 1;
        let count = if f & 8 != 0 {
            p += 1;
            1 + d.b(p - 1)? as usize
        } else {
            1
        };
        if count > n - flags.len() {
            return Err(Error::Invalid);
        }
        flags.resize(flags.len() + count, f & !8)
    }
    let mut pts = vec![[0, 0]; n + 4];
    for ax in 0..2 {
        let mut x = 0i32;
        for (pt, &f) in pts.iter_mut().zip(&flags) {
            let same = f & (16 << ax) != 0;
            let dx = if f & (2 << ax) != 0 {
                let v = d.b(p)? as i32;
                p += 1;
                if same { v } else { -v }
            } else if same {
                0
            } else {
                let v = d.i(p)?;
                p += 2;
                v
            };
            x += dx;
            signed(x)?;
            pt[ax] = x
        }
    }
    Ok((pts, flags, ip))
}
fn pack(b: &mut Vec<u8>, points: &[Point], flags: &[u8]) -> Result<()> {
    let mut coords = [Vec::new(), Vec::new()];
    let mut prev = [0, 0];
    let mut last = None;
    let mut run = 0;
    for (pt, &flag) in points.iter().zip(flags) {
        let mut f = flag & 65;
        for ax in 0..2 {
            signed(pt[ax])?;
            let delta = pt[ax] - prev[ax];
            prev[ax] = pt[ax];
            if delta == 0 {
                f |= 16 << ax
            } else if delta.abs() <= 255 {
                f |= 2 << ax;
                if delta > 0 {
                    f |= 16 << ax
                }
                coords[ax].push(delta.unsigned_abs() as u8)
            } else {
                push(&mut coords[ax], signed(delta)? as u16)
            }
        }
        if last == Some(f) && run < 256 {
            if run == 1 {
                let p = b.len() - 1;
                b[p] |= 8;
                b.push(1)
            } else {
                let p = b.len() - 1;
                b[p] += 1
            }
            run += 1
        } else {
            b.push(f);
            last = Some(f);
            run = 1
        }
    }
    for c in coords {
        b.extend(c)
    }
    Ok(())
}
fn transform(m: [i32; 4], p: Point) -> Point {
    let f = |i: usize| {
        ((i64::from(m[i]) * i64::from(p[0]) + i64::from(m[i + 2]) * i64::from(p[1]) + 8192) >> 14)
            as i32
    };
    [f(0), f(1)]
}
fn add_part(
    out: &mut Outline,
    part: &Part,
    child: &Outline,
    args: Point,
    new: u16,
    hints: bool,
) -> Result<()> {
    let mut f = part.flags;
    if !hints {
        f &= !256
    }
    let mut shift = args;
    if f & 2 == 0 {
        let a = *out.points.get(args[0] as usize).ok_or(Error::Invalid)?;
        let b = transform(
            part.matrix,
            *child.points.get(args[1] as usize).ok_or(Error::Invalid)?,
        );
        shift = [a[0] - b[0], a[1] - b[1]]
    } else {
        if args.iter().any(|v| i8::try_from(*v).is_err()) {
            f |= 1
        }
        if f & 2048 != 0 {
            shift = transform(part.matrix, args)
        }
    }
    for &p in &child.points {
        let [x, y] = transform(part.matrix, p);
        let pt = [x + shift[0], y + shift[1]];
        signed(pt[0])?;
        signed(pt[1])?;
        out.points.push(pt)
    }
    out.contours += child.contours;
    out.depth = out.depth.max(child.depth + 1);
    if out.depth > 32 || out.contours > 65535 || out.points.len() > 65535 {
        return Err(Error::Limit);
    }
    push(&mut out.bytes, f);
    push(&mut out.bytes, new);
    for a in args {
        if f & 1 != 0 {
            if f & 2 != 0 {
                signed(a)?;
            }
            push(&mut out.bytes, a as u16)
        } else {
            out.bytes.push(a as u8)
        }
    }
    for i in match f & 0xc8 {
        8 => &[0][..],
        64 => &[0, 3],
        128 => &[0, 1, 2, 3],
        _ => &[],
    } {
        push(&mut out.bytes, part.matrix[*i] as u16)
    }
    Ok(())
}
struct Builder<'a, 'b> {
    face: &'b Face<'a>,
    inst: &'b Instance<'a>,
    gids: &'b Gids,
    hints: bool,
    cache: Map<u16, Outline>,
    visiting: Set<u16>,
}
impl Builder<'_, '_> {
    fn visit(&mut self, g: u16) -> Result<()> {
        if self.cache.contains_key(&g) {
            return Ok(());
        }
        if !self.visiting.insert(g) {
            return Err(Error::Cycle);
        }
        let d = glyph(self.face, g)?;
        d.work(1, 512)?;
        let out = scoped(d.1, || self.read(g, d))?;
        self.visiting.remove(&g);
        self.cache.insert(g, out);
        Ok(())
    }
    fn read(&mut self, g: u16, d: Data<'_>) -> Result<Outline> {
        let mut out = Outline::default();
        if d.0.is_empty() {
            let mut p = [[0; 2]; 4];
            self.inst.vary(g, &mut p, &[])?;
            out.phantom = [p[1][0] - p[0][0], -p[0][0], p[2][1] - p[3][1], p[2][1]];
            return Ok(out);
        }
        let n = d.i(0)?;
        out.bytes = d.cut(0, 10)?.copy()?;
        let phantom;
        if n >= 0 {
            out.contours = n as usize;
            let ends = d.words(10, n as usize)?;
            let (mut pts, flags, ip) = simple(d, &ends)?;
            let len = flags.len();
            self.inst.vary(g, &mut pts, &ends)?;
            phantom = [
                pts[len][0],
                pts[len + 1][0],
                pts[len + 2][1],
                pts[len + 3][1],
            ];
            pts.truncate(len);
            out.points = pts;
            out.bytes.extend(words(&ends));
            if self.hints {
                out.instructions = d.n(ip)?;
                d.work(out.instructions, 2)?;
                out.bytes.extend(d.bytes(ip, 2 + out.instructions)?)
            } else {
                push(&mut out.bytes, 0)
            }
            pack(&mut out.bytes, &out.points, &flags)?;
        } else {
            let (parts, ip) = components(d)?;
            out.parts = parts.len();
            let len = parts.len();
            let mut args: Vec<_> = parts.iter().map(|p| p.args).collect();
            args.resize(len + 4, [0; 2]);
            self.inst.vary(g, &mut args, &[])?;
            phantom = [
                args[len][0],
                args[len + 1][0],
                args[len + 2][1],
                args[len + 3][1],
            ];
            for (part, &xy) in parts.iter().zip(&args) {
                self.visit(part.gid)?;
                let child = self.cache.get(&part.gid).ok_or(Error::Invalid)?;
                d.work(child.points.len(), 16)?;
                add_part(
                    &mut out,
                    part,
                    child,
                    if part.flags & 2 != 0 { xy } else { part.args },
                    *self.gids.get(&part.gid).ok_or(Error::Invalid)?,
                    self.hints,
                )?;
            }
            if self.hints && parts.iter().any(|p| p.flags & 256 != 0) {
                out.instructions = d.n(ip)?;
                d.work(out.instructions, 2)?;
                out.bytes.extend(d.bytes(ip, 2 + out.instructions)?)
            }
        }
        if let Some(&[x, y]) = out.points.first() {
            out.bbox = [x, y, x, y];
            for &[x, y] in &out.points {
                out.bbox[0] = out.bbox[0].min(x);
                out.bbox[1] = out.bbox[1].min(y);
                out.bbox[2] = out.bbox[2].max(x);
                out.bbox[3] = out.bbox[3].max(y)
            }
        }
        for (i, x) in out.bbox.iter().enumerate() {
            put(&mut out.bytes, 2 + 2 * i, signed(*x)? as u16)?
        }
        out.phantom = [
            phantom[1] - phantom[0],
            out.bbox[0] - d.i(2)? - phantom[0],
            phantom[2] - phantom[3],
            phantom[2] + d.i(8)? - out.bbox[3],
        ];
        Ok(out)
    }
}
pub(super) fn build<'a>(
    face: &Face<'a>,
    inst: &Instance<'a>,
    gids: &Gids,
    hints: bool,
    tables: &mut Tables,
) -> Result<Metrics> {
    let mut builder = Builder {
        face,
        inst,
        gids,
        hints,
        cache: Map::new(),
        visiting: Set::new(),
    };
    let mut metrics = Vec::new();
    let mut data = Vec::new();
    let mut offsets = vec![0];
    let mut limits = [0; 13];
    let mut bbox = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    let mut ext = [i32::MAX, i32::MAX, i32::MIN];
    for &g in gids.keys() {
        builder.visit(g)?;
        let o = builder.cache.get(&g).ok_or(Error::Invalid)?;
        let h = inst.adjust(g, face.metric(g, false)?, [o.phantom[0], o.phantom[1]])?;
        metrics.push(h);
        if !o.points.is_empty() {
            for (i, x) in o.bbox.iter().enumerate() {
                bbox[i] = if i < 2 {
                    bbox[i].min(*x)
                } else {
                    bbox[i].max(*x)
                }
            }
            let lsb = i32::from(h.1);
            let extent = lsb + o.bbox[2] - o.bbox[0];
            ext[0] = ext[0].min(lsb);
            ext[1] = ext[1].min(i32::from(h.0) - extent);
            ext[2] = ext[2].max(extent)
        }
        let index = if o.parts > 0 { 2 } else { 0 };
        limits[index] = limits[index].max(o.points.len());
        limits[index + 1] = limits[index + 1].max(o.contours);
        limits[10] = limits[10].max(o.instructions);
        limits[11] = limits[11].max(o.parts);
        limits[12] = limits[12].max(o.depth);
        face.root.work(o.bytes.len() + 1, 2)?;
        data.extend(&o.bytes);
        if data.len() % 2 == 1 {
            data.push(0)
        }
        offsets.push(data.len());
    }
    let long_loca = data.len() > 131070;
    let mut loc = Vec::new();
    for x in offsets {
        if long_loca {
            long(&mut loc, u32::try_from(x).map_err(|_| Error::Limit)?)
        } else {
            push(&mut loc, small(x / 2)?)
        }
    }
    let head = tables.get_mut(b"head").ok_or(Error::Invalid)?;
    put(head, 50, long_loca as u16)?;
    if bbox[0] == i32::MAX {
        bbox = [0; 4];
        ext = [0; 3]
    }
    for (i, &x) in bbox.iter().enumerate() {
        put(head, 36 + i * 2, signed(x)? as u16)?
    }
    let h = tables.get_mut(b"hhea").ok_or(Error::Invalid)?;
    for (i, &x) in ext.iter().enumerate() {
        put(h, 12 + 2 * i, signed(x)? as u16)?
    }
    let max = tables.get_mut(b"maxp").ok_or(Error::Invalid)?;
    if !hints {
        limits[4] = 1
    }
    for (i, &x) in limits.iter().enumerate() {
        if !hints || !(4..10).contains(&i) {
            put(max, 6 + 2 * i, small(x)?)?
        }
    }
    tables.insert(*b"glyf", data);
    tables.insert(*b"loca", loc);
    super::vertical(face, gids, tables, |g| {
        let o = builder.cache.get(&g).ok_or(Error::Invalid)?;
        Ok([o.phantom[2], o.phantom[3]])
    })?;
    if hints {
        if let Some(&cvt) = face.tables.get(b"cvt ") {
            tables.insert(
                *b"cvt ",
                inst.control_values(cvt, face.tables.get(b"cvar").copied())?,
            );
        }
        for k in [b"fpgm", b"prep", b"gasp"] {
            if let Some(d) = face.tables.get(k) {
                tables.insert(*k, d.copy()?);
            }
        }
    }
    Ok(metrics)
}

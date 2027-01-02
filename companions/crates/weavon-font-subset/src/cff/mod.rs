use super::*;
mod type2;
type Index<'a> = Vec<Data<'a>>;
fn index<'a>(d: Data<'a>, p: &mut usize) -> Result<Index<'a>> {
    let count = d.n(*p)?;
    *p += 2;
    if count == 0 {
        return Ok(Vec::new());
    }
    let size = d.b(*p)? as usize;
    *p += 1;
    if !(1..=4).contains(&size) {
        return Err(Error::Invalid);
    }
    let start = *p + (count + 1) * size;
    d.work(count, 32)?;
    let mut out = Vec::with_capacity(count);
    let mut last = 0;
    for i in 0..=count {
        let mut n = 0usize;
        for &x in d.bytes(*p, size)? {
            n = (n << 8) + x as usize
        }
        *p += size;
        if n == 0 || n > 1 + d.0.len() || i == 0 && n != 1 || n < last {
            return Err(Error::Invalid);
        }
        if i > 0 {
            out.push(d.cut(start + last - 1, n - last)?)
        }
        last = n
    }
    *p = start + last - 1;
    Ok(out)
}
fn pack(items: &[Vec<u8>]) -> Result<Vec<u8>> {
    let mut b = words(&[small(items.len())?]);
    if items.is_empty() {
        return Ok(b);
    }
    let end = items
        .iter()
        .try_fold(1usize, |a, s| a.checked_add(s.len()).ok_or(Error::Limit))?;
    let width = if end <= 255 {
        1
    } else if end <= 65535 {
        2
    } else if end <= 16777215 {
        3
    } else {
        4
    };
    b.push(width);
    let mut off = 1u32;
    b.extend(&off.to_be_bytes()[4 - width as usize..]);
    for s in items {
        off = off.checked_add(s.len() as u32).ok_or(Error::Limit)?;
        b.extend(&off.to_be_bytes()[4 - width as usize..]);
    }
    for s in items {
        b.extend(s)
    }
    Ok(b)
}
fn number(d: Data<'_>, p: &mut usize) -> Result<i32> {
    let b = d.b(*p)?;
    *p += 1;
    match b {
        28 => {
            *p += 2;
            d.i(*p - 2)
        }
        29 => {
            *p += 4;
            Ok(d.long(*p - 4)? as i32)
        }
        30 => {
            loop {
                let a = d.b(*p)?;
                *p += 1;
                if a & 15 == 15 || a >> 4 == 15 {
                    break;
                }
            }
            Ok(0)
        }
        32..=246 => Ok(b as i32 - 139),
        247..=250 => {
            *p += 1;
            Ok((b as i32 - 247) * 256 + 108 + d.b(*p - 1)? as i32)
        }
        251..=254 => {
            *p += 1;
            Ok(-(b as i32 - 251) * 256 - 108 - d.b(*p - 1)? as i32)
        }
        _ => Err(Error::Invalid),
    }
}
struct Dict {
    raw: Vec<u8>,
    args: Map<u16, Vec<i32>>,
}
impl Dict {
    fn parse(d: Data<'_>, remove: &[u16]) -> Result<Self> {
        let mut args = Map::new();
        let mut raw = Vec::new();
        let mut p = 0;
        let mut start = 0;
        let mut row = Vec::new();
        d.work(d.0.len(), 12)?;
        while p < d.0.len() {
            let b = d.b(p)?;
            if b >= 28 {
                if row.len() >= 48 {
                    return Err(Error::Invalid);
                }
                row.push(number(d, &mut p)?);
                continue;
            }
            p += 1;
            let op = if b == 12 {
                p += 1;
                0xc00 + u16::from(d.b(p - 1)?)
            } else {
                u16::from(b)
            };
            if !remove.contains(&op) {
                raw.extend(d.bytes(start, p - start)?)
            }
            d.work(1, 96)?;
            args.insert(op, core::mem::take(&mut row));
            start = p;
        }
        if start != p {
            return Err(Error::Invalid);
        }
        Ok(Self { raw, args })
    }
    fn get(&self, key: u16, i: usize) -> Result<usize> {
        let &v = self
            .args
            .get(&key)
            .and_then(|a| a.get(i))
            .ok_or(Error::Invalid)?;
        if !(0..=268435456).contains(&v) {
            return Err(Error::Invalid);
        }
        Ok(v as usize)
    }
    fn optional(&self, key: u16) -> Result<usize> {
        if self.args.contains_key(&key) {
            self.get(key, 0)
        } else {
            Ok(0)
        }
    }
}
fn operand(b: &mut Vec<u8>, v: usize) -> Result<()> {
    b.push(29);
    long(b, i32::try_from(v).map_err(|_| Error::Limit)? as u32);
    Ok(())
}
struct Strings<'a> {
    source: Index<'a>,
    used: Map<u16, u16>,
    items: Vec<Vec<u8>>,
}
impl Strings<'_> {
    fn remap(&mut self, id: u16) -> Result<u16> {
        if id < 391 {
            return Ok(id);
        }
        if let Some(&k) = self.used.get(&id) {
            return Ok(k);
        }
        let next = small(self.items.len() + 391)?;
        self.items.push(
            self.source
                .get(id as usize - 391)
                .ok_or(Error::Invalid)?
                .copy()?,
        );
        self.used.insert(id, next);
        Ok(next)
    }
    fn rewrite(&mut self, dict: &mut Dict) -> Result<()> {
        let mut fields = Vec::new();
        for code in [0xc1e, 0, 1, 2, 3, 4, 0xc00, 0xc15, 0xc16, 0xc26] {
            if let Some(row) = dict.args.get(&code) {
                for (i, &x) in row.iter().enumerate() {
                    if code == 0xc1e && i == 2 {
                        operand(&mut fields, x as usize)?
                    } else {
                        operand(
                            &mut fields,
                            self.remap(u16::try_from(x).map_err(|_| Error::Invalid)?)? as usize,
                        )?
                    }
                }
                if code > 255 {
                    fields.push(12)
                }
                fields.push(code as u8)
            }
        }
        fields.append(&mut dict.raw);
        dict.raw = fields;
        Ok(())
    }
}
struct Private<'a> {
    raw: Vec<u8>,
    local: Index<'a>,
}
fn private<'a>(d: Data<'a>, dict: &Dict, hints: bool) -> Result<Private<'a>> {
    if !dict.args.contains_key(&18) {
        return Ok(Private {
            raw: Vec::new(),
            local: Vec::new(),
        });
    }
    let size = dict.get(18, 0)?;
    let offset = dict.get(18, 1)?;
    let remove = if hints {
        &[19][..]
    } else {
        &[
            19, 6, 7, 8, 9, 10, 11, 0xc09, 0xc0a, 0xc0b, 0xc0c, 0xc0d, 0xc0e, 0xc11,
        ]
    };
    let priv_dict = Dict::parse(d.cut(offset, size)?, remove)?;
    let local = if priv_dict.args.contains_key(&19) {
        index(d, &mut (offset + priv_dict.get(19, 0)?))?
    } else {
        Vec::new()
    };
    Ok(Private {
        raw: priv_dict.raw,
        local,
    })
}
fn charset(d: Data<'_>, offset: usize, n: usize) -> Result<Vec<u16>> {
    d.work(n, 2)?;
    if offset == 0 {
        return (0..n).map(small).collect();
    }
    if offset <= 2 {
        let sids: &[u16] = if offset == 1 {
            &[
                1, 229, 230, 231, 232, 233, 234, 235, 236, 237, 238, 13, 14, 15, 99, 239, 240, 241,
                242, 243, 244, 245, 246, 247, 248, 27, 28, 249, 250, 251, 252, 253, 254, 255, 256,
                257, 258, 259, 260, 261, 262, 263, 264, 265, 266, 109, 110, 267, 268, 269, 270,
                271, 272, 273, 274, 275, 276, 277, 278, 279, 280, 281, 282, 283, 284, 285, 286,
                287, 288, 289, 290, 291, 292, 293, 294, 295, 296, 297, 298, 299, 300, 301, 302,
                303, 304, 305, 306, 307, 308, 309, 310, 311, 312, 313, 314, 315, 316, 317, 318,
                158, 155, 163, 319, 320, 321, 322, 323, 324, 325, 326, 150, 164, 169, 327, 328,
                329, 330, 331, 332, 333, 334, 335, 336, 337, 338, 339, 340, 341, 342, 343, 344,
                345, 346, 347, 348, 349, 350, 351, 352, 353, 354, 355, 356, 357, 358, 359, 360,
                361, 362, 363, 364, 365, 366, 367, 368, 369, 370, 371, 372, 373, 374, 375, 376,
                377, 378,
            ]
        } else {
            &[
                1, 231, 232, 235, 236, 237, 238, 13, 14, 15, 99, 239, 240, 241, 242, 243, 244, 245,
                246, 247, 248, 27, 28, 249, 250, 251, 253, 254, 255, 256, 257, 258, 259, 260, 261,
                262, 263, 264, 265, 266, 109, 110, 267, 268, 269, 270, 272, 300, 301, 302, 305,
                314, 315, 158, 155, 163, 320, 321, 322, 323, 324, 325, 326, 150, 164, 169, 327,
                328, 329, 330, 331, 332, 333, 334, 335, 336, 337, 338, 339, 340, 341, 342, 343,
                344, 345, 346,
            ]
        };
        let mut out = vec![0];
        out.extend(sids.get(..n.saturating_sub(1)).ok_or(Error::Invalid)?);
        return Ok(out);
    }
    let fmt = d.b(offset)?;
    let mut p = offset + 1;
    let mut s = vec![0];
    while s.len() < n {
        let first = d.u(p)?;
        p += 2;
        let len = match fmt {
            0 => 0,
            1 => {
                p += 1;
                d.b(p - 1)? as usize
            }
            2 => {
                p += 2;
                d.n(p - 2)?
            }
            _ => return Err(Error::Invalid),
        };
        if len >= n - s.len() {
            return Err(Error::Invalid);
        }
        for i in 0..=len {
            s.push(first.checked_add(i as u16).ok_or(Error::Invalid)?)
        }
    }
    Ok(s)
}
fn select(d: Data<'_>, n: usize) -> Result<Vec<u8>> {
    d.work(n, 1)?;
    match d.b(0)? {
        0 => Ok(d.bytes(1, n)?.to_vec()),
        3 => {
            let mut out = Vec::new();
            if d.n(3)? != 0 {
                return Err(Error::Invalid);
            }
            for i in 0..d.n(1)? {
                let p = 3 + 3 * i;
                let end = d.n(p + 3)?;
                if end <= out.len() || end > n {
                    return Err(Error::Invalid);
                }
                out.resize(end, d.b(p + 2)?)
            }
            if out.len() != n {
                return Err(Error::Invalid);
            }
            Ok(out)
        }
        _ => Err(Error::Invalid),
    }
}
fn encoding(d: Data<'_>, sids: &[u16], map: &Gids) -> Result<Vec<u8>> {
    let fmt = d.b(0)?;
    let mut codes = Map::new();
    d.work(256, 48)?;
    let mut p = 2;
    let mut g = 1;
    for _ in 0..d.b(1)? {
        let a = d.b(p)?;
        p += 1;
        let end = match fmt & 127 {
            0 => a,
            1 => {
                p += 1;
                a.checked_add(d.b(p - 1)?).ok_or(Error::Invalid)?
            }
            _ => return Err(Error::Invalid),
        };
        for c in a..=end {
            if map.contains_key(&small(g)?) {
                codes.insert(c, *sids.get(g).ok_or(Error::Invalid)?);
            }
            g += 1
        }
    }
    if fmt & 128 != 0 {
        let n = d.b(p)?;
        p += 1;
        for _ in 0..n {
            let sid = d.u(p + 1)?;
            d.work(map.len(), 0)?;
            if map.keys().any(|g| sids.get(*g as usize) == Some(&sid)) {
                codes.insert(d.b(p)?, sid);
            }
            p += 3
        }
    }
    if codes.is_empty() {
        return Ok(vec![0, 0]);
    }
    let mut b = vec![128, 0, u8::try_from(codes.len()).map_err(|_| Error::Limit)?];
    for (code, sid) in codes {
        b.push(code);
        push(&mut b, sid)
    }
    Ok(b)
}
fn add_private(raw: &[u8], size: usize, offset: usize) -> Result<Vec<u8>> {
    let mut b = raw.to_vec();
    operand(&mut b, size)?;
    operand(&mut b, offset)?;
    b.push(18);
    Ok(b)
}
fn standard(code: u8) -> Result<u16> {
    let c = code as u16;
    Ok(match code {
        32..=126 => c - 31,
        161..=175 => c - 65,
        177..=180 => c - 66,
        182..=189 => c - 67,
        191 => 123,
        193..=200 => c - 69,
        202..=203 => c - 70,
        205..=208 => c - 71,
        225 => 138,
        227 => 139,
        232..=235 => c - 92,
        241 => 144,
        245 => 145,
        248..=251 => c - 102,
        _ => return Err(Error::Invalid),
    })
}
pub(super) struct Cff<'a> {
    d: Data<'a>,
    name: Data<'a>,
    top: Dict,
    names_pool: Strings<'a>,
    globals: Index<'a>,
    chars: Index<'a>,
    sids: Vec<u16>,
    cid: bool,
    fds: Vec<Vec<u8>>,
    privates: Vec<Private<'a>>,
    ids: Vec<u8>,
    programs: Map<u16, type2::Program>,
    hints: bool,
}
impl<'a> Cff<'a> {
    pub fn parse(d: Data<'a>, hints: bool, count: u16) -> Result<Self> {
        if d.b(0)? != 1 || d.b(2)? < 4 || !(1..=4).contains(&d.b(3)?) {
            return Err(Error::Invalid);
        }
        let mut p = d.b(2)? as usize;
        let names = index(d, &mut p)?;
        let tops = index(d, &mut p)?;
        if names.len() != 1 || tops.len() != 1 {
            return Err(Error::Invalid);
        }
        let mut top = Dict::parse(
            tops[0],
            &[
                15, 16, 17, 18, 0xc24, 0xc25, 0xc22, 0xc1e, 0, 1, 2, 3, 4, 0xc00, 0xc15, 0xc16,
                0xc26,
            ],
        )?;
        let mut names_pool = Strings {
            source: index(d, &mut p)?,
            used: Map::new(),
            items: Vec::new(),
        };
        names_pool.rewrite(&mut top)?;
        let globals = index(d, &mut p)?;
        let mut pos = top.get(17, 0)?;
        let chars = index(d, &mut pos)?;
        let sids = charset(d, top.optional(15)?, chars.len())?;
        let cid = top.args.contains_key(&0xc1e);
        let mut fds = Vec::new();
        let mut privates = Vec::new();
        let ids = if cid {
            let mut fp = top.get(0xc24, 0)?;
            for fd in index(d, &mut fp)? {
                let mut dict = Dict::parse(fd, &[18, 0xc26])?;
                names_pool.rewrite(&mut dict)?;
                privates.push(private(d, &dict, hints)?);
                fds.push(dict.raw)
            }
            select(d.at(top.get(0xc25, 0)?)?, chars.len())?
        } else {
            privates.push(private(d, &top, hints)?);
            vec![0; chars.len()]
        };
        if chars.len() != usize::from(count) {
            return Err(Error::Invalid);
        }
        Ok(Self {
            d,
            name: names[0],
            top,
            names_pool,
            globals,
            chars,
            sids,
            cid,
            fds,
            privates,
            ids,
            programs: Map::new(),
            hints,
        })
    }
    pub fn expand(&mut self, keep: &mut Set<u16>) -> Result<()> {
        self.d.work(keep.len(), 4)?;
        let mut active = Set::new();
        for gid in keep.iter().copied().collect::<Vec<_>>() {
            self.visit(gid, keep, &mut active)?;
        }
        Ok(())
    }
    fn visit(&mut self, g: u16, keep: &mut Set<u16>, active: &mut Set<u16>) -> Result<()> {
        if self.programs.contains_key(&g) {
            return Ok(());
        }
        self.d.work(1, 192)?;
        let i = g as usize;
        let fd = *self.ids.get(i).ok_or(Error::BadGlyph(g))? as usize;
        let dict = self.privates.get(fd).ok_or(Error::Invalid)?;
        let program = type2::flatten(self.chars[i], &self.globals, &dict.local, self.hints, fd)?;
        if let Some(codes) = program.components {
            if self.cid {
                return Err(Error::Invalid);
            }
            if !active.insert(g) {
                return Err(Error::Cycle);
            }
            scoped(self.d.1, || {
                for c in codes {
                    let sid = standard(c)?;
                    self.d.work(self.sids.len(), 0)?;
                    let id = small(
                        self.sids
                            .iter()
                            .position(|&s| s == sid)
                            .ok_or(Error::Invalid)?,
                    )?;
                    keep.insert(id);
                    self.visit(id, keep, active)?;
                }
                Ok(())
            })?;
            active.remove(&g);
        }
        self.programs.insert(g, program);
        Ok(())
    }
    pub fn build(self, map: &Gids, pdf: bool) -> Result<(Vec<u8>, usize, usize)> {
        let Self {
            d,
            name,
            mut top,
            mut names_pool,
            globals,
            sids,
            cid,
            mut fds,
            mut privates,
            ids,
            programs,
            ..
        } = self;
        let new_chars: Vec<_> = programs.into_values().collect();
        let identity = pdf && new_chars.iter().all(|p| p.components.is_none());
        if identity {
            if !cid {
                fds.push(Vec::new())
            }
            if cid {
                let mut p = 0;
                let r = Data(&top.raw, d.1);
                for _ in 0..3 {
                    number(r, &mut p)?;
                }
                if r.u(p)? != 0x0c1e {
                    return Err(Error::Invalid);
                }
                top.raw.drain(..p + 2);
            }
            let mut ros = Vec::new();
            for label in [b"Adobe".as_slice(), b"Identity"] {
                operand(&mut ros, 391 + names_pool.items.len())?;
                names_pool.items.push(label.to_vec());
            }
            ros.extend([139, 12, 30]);
            ros.append(&mut top.raw);
            top.raw = ros;
        }
        let cid = cid || identity;
        if cid {
            operand(
                &mut top.raw,
                if identity {
                    map.len()
                } else {
                    sids.iter().copied().max().map_or(1, |s| s as usize + 1)
                },
            )?;
            top.raw.extend([12, 34]);
        }

        let mut cs = vec![0];
        let mut fdsel = vec![0];
        let mut used = Map::new();
        for &g in map.keys() {
            let i = g as usize;
            let fd = *ids.get(i).ok_or(Error::BadGlyph(g))? as usize;

            let next = used.len();
            let k = *used.entry(fd).or_insert(next);
            fdsel.push(u8::try_from(k).map_err(|_| Error::Limit)?);
            if g != 0 {
                push(
                    &mut cs,
                    if identity {
                        *map.get(&g).ok_or(Error::Invalid)?
                    } else if cid {
                        sids[i]
                    } else {
                        names_pool.remap(sids[i])?
                    },
                )
            }
        }
        let programs = type2::compact(d, &new_chars)?;
        let chars = pack(&programs.chars)?;
        let global = pack(&programs.global)?;
        let mut locals = Map::new();
        for (&id, codes) in &programs.locals {
            let dict = &mut privates.get_mut(id).ok_or(Error::Invalid)?.raw;
            let start = dict.len() + 6;
            operand(dict, start)?;
            dict.push(19);
            locals.insert(id, pack(codes)?);
        }
        let enc = top.optional(16)?;
        let mut custom = if enc > 1 && !cid {
            encoding(d.at(enc)?, &sids, map)?
        } else {
            Vec::new()
        };
        if custom.first() == Some(&128) {
            for pair in custom[3..].as_chunks_mut::<3>().0 {
                let new = names_pool.remap(u16::from_be_bytes([pair[1], pair[2]]))?;
                pair[1..].copy_from_slice(&new.to_be_bytes())
            }
        }
        let strings = pack(&names_pool.items)?;
        let mut prefix = vec![1, 0, 4, 4];
        prefix.extend(pack(&[name.copy()?])?);
        let mut offsets = [0; 5];
        let make_top = |offsets: [usize; 5]| -> Result<Vec<u8>> {
            let mut b = top.raw.clone();
            operand(&mut b, offsets[0])?;
            b.push(15);
            if !cid {
                operand(&mut b, if enc > 1 { offsets[1] } else { enc })?;
                b.push(16)
            }
            operand(&mut b, offsets[2])?;
            b.push(17);
            if cid {
                operand(&mut b, offsets[3])?;
                b.extend([12, 37]);
                operand(&mut b, offsets[4])?;
                b.extend([12, 36])
            } else {
                b = add_private(&b, privates[0].raw.len(), offsets[4])?
            }
            pack(&[b])
        };
        let base = prefix.len() + make_top(offsets)?.len() + strings.len() + global.len();
        offsets[0] = base;
        offsets[1] = base + cs.len();
        offsets[2] = offsets[1] + custom.len();
        offsets[3] = offsets[2] + chars.len();
        offsets[4] = offsets[3] + if cid { fdsel.len() } else { 0 };
        let mut out = prefix;
        out.extend(make_top(offsets)?);
        out.extend(strings);
        out.extend(global);
        out.extend(cs);
        out.extend(custom);
        out.extend(chars);
        let mut order: Vec<_> = used.into_iter().collect();
        order.sort_by_key(|p| p.1);
        if cid {
            out.extend(fdsel);
            let fd_array = |mut base: usize| -> Result<Vec<u8>> {
                let mut items = Vec::new();
                for &(id, _) in &order {
                    let n = privates[id].raw.len();
                    items.push(add_private(&fds[id], n, base)?);
                    base += n + locals.get(&id).map_or(0, Vec::len)
                }
                pack(&items)
            };
            let start = out.len() + fd_array(0)?.len();
            out.extend(fd_array(start)?)
        }
        for &(id, _) in &order {
            out.extend(&privates[id].raw);
            if let Some(index) = locals.get(&id) {
                out.extend(index)
            }
        }
        d.work(out.len(), 3)?;
        Ok((
            out,
            privates.iter().map(|p| p.local.len()).sum::<usize>()
                - programs.locals.values().map(Vec::len).sum::<usize>(),
            globals.len() - programs.global.len(),
        ))
    }
}

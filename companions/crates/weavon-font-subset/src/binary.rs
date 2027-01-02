use super::*;
#[derive(Clone, Copy)]
pub(crate) struct Data<'a>(pub &'a [u8], pub &'a Meter);
impl<'a> Data<'a> {
    pub fn work(self, n: usize, unit: usize) -> Result<()> {
        charge(self.1, n, n.checked_mul(unit).ok_or(Error::Limit)?)
    }
    pub fn bytes(self, p: usize, n: usize) -> Result<&'a [u8]> {
        self.work(1, 0)?;
        self.0
            .get(p..p.checked_add(n).ok_or(Error::Invalid)?)
            .ok_or(Error::Invalid)
    }
    pub fn at(self, p: usize) -> Result<Self> {
        self.work(1, 0)?;
        Ok(Self(self.0.get(p..).ok_or(Error::Invalid)?, self.1))
    }
    pub fn cut(self, p: usize, n: usize) -> Result<Self> {
        Ok(Self(self.bytes(p, n)?, self.1))
    }
    pub fn b(self, p: usize) -> Result<u8> {
        Ok(self.bytes(p, 1)?[0])
    }
    pub fn u(self, p: usize) -> Result<u16> {
        let b = self.bytes(p, 2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    pub fn i(self, p: usize) -> Result<i32> {
        Ok(self.u(p)? as i16 as i32)
    }
    pub fn n(self, p: usize) -> Result<usize> {
        Ok(self.u(p)? as usize)
    }
    pub fn tag(self, p: usize) -> Result<Tag> {
        self.bytes(p, 4)?.try_into().map_err(|_| Error::Invalid)
    }
    pub fn long(self, p: usize) -> Result<u32> {
        Ok(u32::from_be_bytes(self.tag(p)?))
    }
    pub fn w(self, p: usize) -> Result<usize> {
        let off = self.long(p)? as usize;
        if off > self.0.len() {
            return Err(Error::Invalid);
        }
        Ok(off)
    }
    pub fn sub(self, p: usize) -> Result<Self> {
        self.opt(p)?.ok_or(Error::Invalid)
    }
    pub fn opt(self, p: usize) -> Result<Option<Self>> {
        let x = self.n(p)?;
        if x == 0 {
            Ok(None)
        } else {
            self.at(x).map(Some)
        }
    }
    pub fn wide(self, p: usize) -> Result<Self> {
        self.at(self.w(p)?)
    }
    pub fn copy(self) -> Result<Vec<u8>> {
        self.work(self.0.len(), 1)?;
        Ok(self.0.to_vec())
    }
    pub fn words(self, p: usize, n: usize) -> Result<Vec<u16>> {
        self.work(n, 2)?;
        (0..n).map(|j| self.u(p + 2 * j)).collect()
    }
}
pub(crate) fn small(n: usize) -> Result<u16> {
    u16::try_from(n).map_err(|_| Error::Limit)
}
pub(crate) fn signed(n: i32) -> Result<i16> {
    i16::try_from(n).map_err(|_| Error::Limit)
}
pub(crate) fn put(b: &mut [u8], p: usize, v: u16) -> Result<()> {
    b.get_mut(p..p + 2)
        .ok_or(Error::Invalid)?
        .copy_from_slice(&v.to_be_bytes());
    Ok(())
}
pub(crate) fn put32(b: &mut [u8], p: usize, v: u32) -> Result<()> {
    b.get_mut(p..p + 4)
        .ok_or(Error::Invalid)?
        .copy_from_slice(&v.to_be_bytes());
    Ok(())
}
pub(crate) fn push(b: &mut Vec<u8>, v: u16) {
    b.extend(v.to_be_bytes())
}
pub(crate) fn long(b: &mut Vec<u8>, v: u32) {
    b.extend(v.to_be_bytes())
}
pub(crate) fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|x| x.to_be_bytes()).collect()
}
pub(crate) fn link(b: &mut Vec<u8>, p: usize, bytes: &[u8]) -> Result<()> {
    let pos = small(b.len())?;
    put(b, p, pos)?;
    b.extend(bytes);
    Ok(())
}
pub(crate) fn array(mut b: Vec<u8>, parts: &[Vec<u8>]) -> Result<Vec<u8>> {
    push(&mut b, small(parts.len())?);
    let start = b.len();
    b.resize(start + parts.len() * 2, 0);
    for (i, v) in parts.iter().enumerate() {
        if !v.is_empty() {
            link(&mut b, start + i * 2, v)?
        }
    }
    Ok(b)
}
pub(crate) struct Face<'a> {
    pub root: Data<'a>,
    pub tables: Map<Tag, Data<'a>>,
    pub count: u16,
    pub cff: bool,
}
impl<'a> Face<'a> {
    pub fn parse(root: Data<'a>, index: u32) -> Result<Self> {
        if root.0.len() > 256 * 1024 * 1024 {
            return Err(Error::Limit);
        }
        let d = if root.tag(0)? == *b"ttcf" {
            if !matches!(root.long(4)?, 65536 | 131072) || index >= root.long(8)? || index > 65535 {
                return Err(Error::Invalid);
            }
            root.wide(12 + index as usize * 4)?
        } else if index == 0 {
            root
        } else {
            return Err(Error::Invalid);
        };
        let cff = match &d.tag(0)? {
            b"OTTO" => true,
            b"true" | b"\0\x01\0\0" => false,
            _ => return Err(Error::Invalid),
        };
        let n = d.n(4)?;
        if n > 4095 {
            return Err(Error::Limit);
        }
        d.work(n, 128)?;
        let mut tables = Map::new();
        for i in 0..n {
            let p = 12 + i * 16;
            let tag = d.tag(p)?;
            let t = root.cut(d.long(p + 8)? as usize, d.long(p + 12)? as usize)?;
            if tables.insert(tag, t).is_some() {
                return Err(Error::Invalid);
            }
        }
        let count = tables.get(b"maxp").ok_or(Error::Missing(*b"maxp"))?.u(4)?;
        if count == 0 {
            return Err(Error::Invalid);
        }
        let face = Self {
            root,
            tables,
            count,
            cff,
        };
        let head = face.get(b"head")?;
        head.bytes(0, 54)?;
        if !(16..=16384).contains(&head.u(18)?) || head.long(12)? != 0x5f0f3cf5 {
            return Err(Error::Invalid);
        }
        Ok(face)
    }
    pub fn get(&self, k: &Tag) -> Result<Data<'a>> {
        self.tables.get(k).copied().ok_or(Error::Missing(*k))
    }
    pub fn metric(&self, g: u16, vertical: bool) -> Result<(u16, i16)> {
        let h = self.get(if vertical { b"vhea" } else { b"hhea" })?.n(34)?;
        if h == 0 || h > self.count as usize {
            return Err(Error::Invalid);
        }
        let b = self.get(if vertical { b"vmtx" } else { b"hmtx" })?;
        let i = g as usize;
        Ok((
            b.u(i.min(h - 1) * 4)?,
            b.u(if i < h {
                4 * i + 2
            } else {
                4 * h + 2 * (i - h)
            })? as i16,
        ))
    }
}
pub(crate) fn checksum(b: &[u8]) -> u32 {
    b.chunks(4).fold(0u32, |sum, c| {
        let mut a = [0; 4];
        a[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(a))
    })
}
pub(crate) fn header(n: usize, unit: usize) -> Result<Vec<u8>> {
    if n == 0 {
        return Err(Error::Invalid);
    }
    let l = n.ilog2();
    let r = unit << l;
    Ok(words(&[
        small(n * if unit == 2 { 2 } else { 1 })?,
        small(r)?,
        l as u16,
        small(n * unit - r)?,
    ]))
}
pub(crate) fn serialize(tables: &Tables, m: &Meter) -> Result<Vec<u8>> {
    let size = tables.values().try_fold(12usize, |a, b| {
        a.checked_add(19 + b.len()).ok_or(Error::Limit)
    })?;
    if size > 256 * 1024 * 1024 {
        return Err(Error::Limit);
    }
    charge(m, size * 3, size)?;
    let mut b = Vec::with_capacity(size);
    b.extend(if tables.contains_key(b"CFF ") {
        *b"OTTO"
    } else {
        *b"\0\x01\0\0"
    });
    b.extend(header(tables.len(), 16)?);
    b.resize(12 + tables.len() * 16, 0);
    let mut head = None;
    for (i, (tag, t)) in tables.iter().enumerate() {
        let p = 12 + i * 16;
        let off = b.len();
        b[p..p + 4].copy_from_slice(tag);
        put32(&mut b, p + 4, checksum(t))?;
        put32(&mut b, p + 8, off as u32)?;
        put32(&mut b, p + 12, t.len() as u32)?;
        if tag == b"head" {
            head = Some(off)
        }
        b.extend(t);
        while b.len() % 4 != 0 {
            b.push(0)
        }
    }
    let adjustment = 0xb1b0afbau32.wrapping_sub(checksum(&b));
    put32(&mut b, head.ok_or(Error::Invalid)? + 8, adjustment)?;
    Ok(b)
}

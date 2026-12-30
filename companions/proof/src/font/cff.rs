use super::*;

#[derive(Clone, Copy)]
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (left, right) = self.0.split_at_checked(n).ok_or(Invalid)?;
        self.0 = right;
        Ok(left)
    }
    fn num(&mut self, n: usize) -> Result<usize> {
        Ok(self
            .take(n)?
            .iter()
            .fold(0, |v, &x| (v << 8) | usize::from(x)))
    }
    fn index(&mut self, f: &mut Fuel) -> Result<Vec<&'a [u8]>> {
        let n = self.num(2)?;
        if n == 0 {
            return Ok(vec![]);
        }
        f.reserve(n * 16)?;
        f.step(n)?;
        let width = self.num(1)?;
        check((1..=4).contains(&width))?;
        let mut offsets = Cursor(self.take((n + 1) * width)?);
        let mut start = offsets.num(width)?;
        check(start == 1)?;
        let mut items = Vec::with_capacity(n);
        for _ in 0..n {
            let end = offsets.num(width)?;
            items.push(self.take(end.checked_sub(start).ok_or(Invalid)?)?);
            start = end;
        }
        Ok(items)
    }
}

#[derive(Default)]
struct Top {
    charset: usize,
    encoding: usize,
    chars: usize,
    cid: bool,
}
fn top(mut t: Cursor<'_>) -> Result<Top> {
    let mut out = Top::default();
    let mut operand = None;
    while !t.0.is_empty() {
        let op = t.num(1)?;
        operand = match op {
            28 => Some(t.num(2)?),
            29 => Some(t.num(4)?),
            30 => {
                loop {
                    let b = t.num(1)?;
                    if b & 15 == 15 || b >> 4 == 15 {
                        break;
                    }
                }
                None
            }
            32..=246 => op.checked_sub(139),
            247..=250 => Some(108 + 256 * (op - 247) + t.num(1)?),
            251..=254 => {
                t.num(1)?;
                None
            }
            _ => {
                match op {
                    12 => {
                        if t.num(1)? == 30 {
                            out.cid = true
                        }
                    }
                    15 => out.charset = operand.ok_or(Invalid)?,
                    16 => out.encoding = operand.ok_or(Invalid)?,
                    17 => out.chars = operand.ok_or(Invalid)?,
                    _ => {}
                }
                None
            }
        }
    }
    check(out.chars > 0)?;
    Ok(out)
}

pub(super) struct Face {
    pub sfnt: Vec<u8>,
    pub ids: BTreeMap<u16, u16>,
}
pub(super) fn adapt(data: &[u8], composite: bool, enc: &[u8], f: &mut Fuel) -> Result<Face> {
    check(data.first() == Some(&1))?;
    let at = |pos| data.get(pos..).map(Cursor).ok_or(Invalid);
    let mut c = at(usize::from(*data.get(2).ok_or(Invalid)?))?;
    c.index(f)?;
    let tops = c.index(f)?;
    let [dict] = tops.as_slice() else {
        return Err(Unsupported);
    };
    let d = top(Cursor(dict))?;
    let strings = c.index(f)?;
    let count = at(d.chars)?.num(2)?;
    check(count > 0)?;
    f.reserve(count * 96 + data.len() + 128)?;
    let mut keys = vec![0];
    if d.charset <= 2 {
        if d.charset != 0 || d.cid {
            return Err(Unsupported);
        }
        keys.extend(1..count as u16);
    } else {
        let mut set = at(d.charset)?;
        let format = set.num(1)?;
        check(format <= 2)?;
        while keys.len() < count {
            let first = set.num(2)?;
            let extra = set.num(format)?;
            check(first + extra <= 65535 && keys.len() + extra < count)?;
            keys.extend(first as u16..=(first + extra) as u16);
        }
    }
    let mut glyphs = BTreeMap::new();
    for (i, &key) in keys.iter().enumerate() {
        check(glyphs.insert(key, i as u16).is_none())?;
    }
    let ids = if composite {
        if d.cid {
            glyphs
        } else {
            (0..count as u16).map(|n| (n, n)).collect()
        }
    } else if enc == b"/Builtin" && d.encoding > 1 {
        let mut e = at(d.encoding)?;
        let format = e.num(1)?;
        check(format & 127 <= 1)?;
        let mut ids = BTreeMap::new();
        let mut gid = 1usize;
        for _ in 0..e.num(1)? {
            let start = e.num(1)?;
            let extra = e.num(format & 1)?;
            check(start + extra <= 255 && gid + extra < count)?;
            for code in start..=start + extra {
                check(ids.insert(code as u16, gid as u16).is_none())?;
                gid += 1;
            }
        }
        if format & 128 != 0 {
            for _ in 0..e.num(1)? {
                let code = e.num(1)? as u16;
                let sid = e.num(2)? as u16;
                ids.insert(code, *glyphs.get(&sid).ok_or(Invalid)?);
            }
        }
        ids
    } else {
        if d.cid || (enc == b"/Builtin" && d.encoding == 1) {
            return Err(Unsupported);
        }
        let mut ids = BTreeMap::new();
        let custom: BTreeMap<_, _> = strings
            .into_iter()
            .enumerate()
            .filter_map(|(i, s)| u16::try_from(i + 391).ok().map(|sid| (s, sid)))
            .collect();
        for (code, name) in encoding::names(enc)? {
            if let Some(sid) = encoding::sid(&name).or_else(|| custom.get(&name[1..]).copied())
                && let Some(gid) = glyphs.get(&sid)
            {
                ids.insert(code, *gid);
            }
        }
        ids
    };
    let mut sfnt = vec![0; 128];
    sfnt[..6].copy_from_slice(b"OTTO\0\x03");
    for (i, (tag, offset, length)) in [
        (b"CFF ", 128u32, data.len() as u32),
        (b"head", 60, 54),
        (b"maxp", 116, 6),
    ]
    .into_iter()
    .enumerate()
    {
        let n = 12 + i * 16;
        sfnt[n..n + 4].copy_from_slice(tag);
        sfnt[n + 8..n + 12].copy_from_slice(&offset.to_be_bytes());
        sfnt[n + 12..n + 16].copy_from_slice(&length.to_be_bytes());
    }
    sfnt[78..80].copy_from_slice(&1000u16.to_be_bytes());
    sfnt[120..122].copy_from_slice(&(count as u16).to_be_bytes());
    sfnt.extend_from_slice(data);
    Ok(Face { sfnt, ids })
}

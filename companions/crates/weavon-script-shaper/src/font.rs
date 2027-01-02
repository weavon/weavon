use super::*;
use layout::Class;

#[derive(Clone, Copy)]
pub(crate) struct Table<'a>(pub &'a [u8]);
impl<'a> Table<'a> {
    pub fn cut(self, p: usize, n: usize) -> Result<Self> {
        self.0
            .get(p..)
            .and_then(|b| b.get(..n))
            .map(Self)
            .ok_or(Error::Invalid)
    }
    pub fn at(self, p: usize) -> Result<Self> {
        self.0.get(p..).map(Self).ok_or(Error::Invalid)
    }
    pub fn u(self, p: usize) -> Result<u16> {
        let b = self.cut(p, 2)?.0;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    pub fn n(self, p: usize) -> Result<usize> {
        Ok(usize::from(self.u(p)?))
    }
    pub fn i(self, p: usize) -> Result<i32> {
        Ok(self.u(p)? as i16 as i32)
    }
    pub fn tag(self, p: usize) -> Result<Tag> {
        self.cut(p, 4)?.0.try_into().map_err(|_| Error::Invalid)
    }
    pub fn w(self, p: usize) -> Result<usize> {
        Ok(u32::from_be_bytes(self.tag(p)?) as usize)
    }
    pub fn opt(self, p: usize) -> Result<Option<Self>> {
        match self.n(p)? {
            0 => Ok(None),
            n => self.at(n).map(Some),
        }
    }
    pub fn sub(self, p: usize) -> Result<Self> {
        self.opt(p)?.ok_or(Error::Invalid)
    }
    pub fn wide(self, p: usize) -> Result<Self> {
        let n = self.w(p)?;
        if n == 0 {
            return Err(Error::Invalid);
        }
        self.at(n)
    }
    /// Follow a 32-bit offset that can be zero.
    pub fn far(self, p: usize) -> Result<Option<Self>> {
        match self.w(p)? {
            0 => Ok(None),
            n => self.at(n).map(Some),
        }
    }
    /// Search rows that start with a 24-bit value. A row covers `q` when `q`
    /// is at most `extra` above that value. The row count is at `count`.
    pub fn find24(
        self,
        count: usize,
        stride: usize,
        q: usize,
        extra: impl Fn(usize) -> Result<usize>,
    ) -> Result<Option<usize>> {
        let (mut a, mut b) = (0, self.w(count)?);
        let row = |i: usize| -> Result<(usize, usize)> {
            let p = i
                .checked_mul(stride)
                .and_then(|p| p.checked_add(count + 4))
                .ok_or(Error::Invalid)?;
            let v = self.cut(p, 3)?.0;
            Ok((p, u32::from_be_bytes([0, v[0], v[1], v[2]]) as usize))
        };
        while a < b {
            let m = a + (b - a) / 2;
            if row(m)?.1 <= q { a = m + 1 } else { b = m }
        }
        if a == 0 {
            return Ok(None);
        }
        let (p, first) = row(a - 1)?;
        Ok((q - first <= extra(p)?).then_some(p))
    }
    pub fn item(self, count: usize, index: usize) -> Result<Self> {
        if index >= self.n(count)? {
            return Err(Error::Invalid);
        }
        self.sub(count + 2 + index * 2)
    }
    pub fn search(self, start: usize, len: usize, stride: usize, q: usize) -> Result<usize> {
        if len == 0 {
            return Ok(0);
        }
        self.cut(
            start,
            (len - 1)
                .checked_mul(stride)
                .and_then(|x| x.checked_add(2))
                .ok_or(Error::Invalid)?,
        )?;
        let (mut a, mut b) = (0, len);
        while a < b {
            let m = (a + b) / 2;
            if self.n(start + stride * m)? < q {
                a = m + 1
            } else {
                b = m
            }
        }
        Ok(a)
    }
    pub fn coverage(self, g: u16) -> Result<Option<usize>> {
        let n = self.n(2)?;
        match self.u(0)? {
            1 => {
                let j = self.search(4, n, 2, g as usize)?;
                Ok((j < n && self.u(4 + 2 * j)? == g).then_some(j))
            }
            2 => {
                let j = self.search(6, n, 6, g as usize)?;
                if j == n {
                    return Ok(None);
                }
                let off = 4 + 6 * j;
                let base = self.n(off + 4)?;
                Ok(g.checked_sub(self.u(off)?).map(|v| v as usize + base))
            }
            _ => Err(Error::Invalid),
        }
    }
    pub fn class(self, g: u16) -> Result<u16> {
        match self.u(0)? {
            1 => {
                let Some(i) = g.checked_sub(self.u(2)?) else {
                    return Ok(0);
                };
                if i >= self.u(4)? {
                    return Ok(0);
                }
                self.u(6 + i as usize * 2)
            }
            2 => {
                let n = self.n(2)?;
                let j = self.search(6, n, 6, g as usize)?;
                if j == n || self.u(4 + 6 * j)? > g {
                    return Ok(0);
                }
                self.u(8 + 6 * j)
            }
            _ => Err(Error::Invalid),
        }
    }
    pub fn named(self, key: Tag) -> Result<Option<Self>> {
        let n = self.n(0)?;
        let (mut a, mut b) = (0, n);
        while a < b {
            let m = (a + b) / 2;
            let p = 2 + 6 * m;
            match self.tag(p)?.cmp(&key) {
                core::cmp::Ordering::Less => a = m + 1,
                core::cmp::Ordering::Greater => b = m,
                _ => return Ok(Some(self.sub(p + 4)?)),
            }
        }
        Ok(None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metrics {
    pub units_per_em: u16,
    pub glyphs: u16,
    pub ascender: i32,
    pub descender: i32,
    pub line_gap: i32,
    pub weight: Option<u16>,
    pub typo: Option<[i32; 3]>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caret {
    Coordinate(i32),
    Point(u16),
}

#[derive(Clone, Copy)]
enum Outlines<'a> {
    None,
    TrueType {
        offsets: Table<'a>,
        glyphs: Table<'a>,
        wide: bool,
    },
    Cff(Table<'a>),
}
#[derive(Clone, Copy)]
pub struct Font<'a> {
    pub(crate) metrics: Metrics,
    hmtx: Table<'a>,
    long: usize,
    cmap: Table<'a>,
    pub(crate) gdef: Option<Table<'a>>,
    pub(crate) gsub: Option<Table<'a>>,
    pub(crate) gpos: Option<Table<'a>>,
    pub(crate) math: Option<Table<'a>>,
    pub(crate) kern: Option<Table<'a>>,
    /// The variation sequences of the character map.
    variants: Option<Table<'a>>,
    outlines: Outlines<'a>,
}
impl<'a> Font<'a> {
    /// Borrow an SFNT face. Directory ranges, metrics and cmap bounds are checked here.
    /// Layout lookups and glyph-specific offsets are checked on use.
    pub fn parse(data: &'a [u8], f: &mut Fuel) -> Result<Self> {
        f.step(1)?;
        if data.len() > 0x1000_0000 {
            return Err(Error::Limit);
        }
        let t = Table(data);
        if !matches!(t.w(0)?, 0x10000 | 0x4f54544f | 0x74727565) {
            return Err(Error::Invalid);
        }
        let count = t.n(4)?;
        let base = 12 + count * 16;
        t.cut(0, base)?;
        f.step(count * (count.checked_ilog2().unwrap_or(0) as usize + 1))?;
        let mut ranges = buffer(count, f)?;
        let mut last = None;
        for j in 0..count {
            let p = 12 + j * 16;
            let key = t.tag(p)?;
            let start = t.w(p + 8)?;
            let size = t.w(p + 12)?;
            if last.is_some_and(|k| k >= key) || start < base || start % 4 != 0 {
                return Err(Error::Invalid);
            }
            last = Some(key);
            t.cut(start, size)?;
            if size > 0 {
                ranges.push((start, start + size))
            }
        }
        ranges.sort_unstable();
        if ranges.windows(2).any(|w| w[0].1 > w[1].0) {
            return Err(Error::Invalid);
        }
        let find = |key: &Tag| -> Result<Option<Table<'a>>> {
            let (mut a, mut b) = (0, count);
            while a < b {
                let m = (a + b) / 2;
                let p = 12 + 16 * m;
                match t.tag(p)?.cmp(key) {
                    core::cmp::Ordering::Less => a = m + 1,
                    core::cmp::Ordering::Greater => b = m,
                    _ => return Ok(Some(t.cut(t.w(p + 8)?, t.w(p + 12)?)?)),
                }
            }
            Ok(None)
        };
        let need = |k: &Tag| find(k)?.ok_or(Error::Missing(*k));
        let head = need(b"head")?;
        let h = need(b"hhea")?;
        let max = need(b"maxp")?;
        head.cut(0, 54)?;
        if head.w(0)? != 0x10000 || h.w(0)? != 0x10000 {
            return Err(Error::Invalid);
        }
        match max.w(0)? {
            0x10000 => {
                max.cut(0, 32)?;
            }
            0x5000 => {}
            _ => return Err(Error::Invalid),
        }
        let units_per_em = head.u(18)?;
        let glyphs = max.u(4)?;
        let long = h.n(34)?;
        if head.w(12)? != 0x5f0f3cf5
            || !(16..=16384).contains(&units_per_em)
            || long == 0
            || long > glyphs as usize
            || head.u(50)? > 1
        {
            return Err(Error::Invalid);
        }
        let hmtx = need(b"hmtx")?.cut(0, 2 * (long + glyphs as usize))?;
        let os = find(b"OS/2")?;
        let metrics = Metrics {
            units_per_em,
            glyphs,
            ascender: h.i(4)?,
            descender: h.i(6)?,
            line_gap: h.i(8)?,
            weight: os.map(|v| v.u(4)).transpose()?,
            typo: if let Some(v) = os {
                Some([v.i(68)?, v.i(70)?, v.i(72)?])
            } else {
                None
            },
        };
        let maps = need(b"cmap")?;
        let cmap = select_cmap(maps, glyphs, f)?;
        let variants = select_variants(maps, f)?;
        let gdef = find(b"GDEF")?;
        let gsub = find(b"GSUB")?;
        let gpos = find(b"GPOS")?;
        let math = find(b"MATH")?;
        let kern = find(b"kern")?;
        for l in [gsub, gpos, math].into_iter().flatten() {
            if l.u(0)? != 1 {
                return Err(Error::Unsupported);
            }
            for p in [4, 6, 8] {
                if let Some(t) = l.opt(p)? {
                    t.u(0)?;
                }
            }
        }
        if let Some(d) = gdef {
            if d.u(0)? != 1 {
                return Err(Error::Unsupported);
            }
            for p in [4, 6, 8, 10, 12] {
                if (p != 12 || d.u(2)? >= 2)
                    && let Some(c) = d.opt(p)?
                {
                    c.u(0)?;
                }
            }
        }
        let outlines = if let (Some(offsets), Some(glyphs)) = (find(b"loca")?, find(b"glyf")?) {
            Outlines::TrueType {
                offsets,
                glyphs,
                wide: head.u(50)? != 0,
            }
        } else {
            find(b"CFF ")?.map_or(Outlines::None, Outlines::Cff)
        };
        Ok(Self {
            metrics,
            hmtx,
            long,
            cmap,
            gdef,
            gsub,
            gpos,
            math,
            kern,
            variants,
            outlines,
        })
    }
    pub fn metrics(&self) -> Metrics {
        self.metrics
    }
    /// The width of a space of fixed width that the font lacks, as the Unicode
    /// Standard defines it. `plain` is the width of the word space.
    pub(crate) fn space(&self, c: char, plain: i32) -> Result<Option<i32>> {
        let em = i32::from(self.metrics.units_per_em);
        let part = |n: i32| (em + n / 2) / n;
        let width = match c {
            '\u{2001}' | '\u{2003}' | '\u{3000}' => em,
            '\u{2000}' | '\u{2002}' => part(2),
            '\u{2004}' => part(3),
            '\u{2005}' => part(4),
            '\u{2006}' => part(6),
            '\u{2009}' => part(5),
            '\u{200a}' => part(16),
            '\u{205f}' => (4 * em + 9) / 18,
            '\u{202f}' => plain / 2,
            '\u{2007}' => self.width_of('0'..='9', plain)?,
            '\u{2008}' => self.width_of(['.', ','], plain)?,
            _ => return Ok(None),
        };
        Ok((self.glyph(c)? == 0 && self.glyph(' ')? != 0).then_some(width))
    }
    /// The width of the first character that the font has.
    fn width_of(&self, characters: impl IntoIterator<Item = char>, plain: i32) -> Result<i32> {
        for c in characters {
            let id = self.glyph(c)?;
            if id != 0 {
                return Ok(self.horizontal(id)?.0);
            }
        }
        Ok(plain)
    }
    /// Map a Unicode scalar to a glyph ID. Zero denotes the missing glyph.
    pub fn glyph(&self, c: char) -> Result<u16> {
        let g = map(self.cmap, c as usize)?;
        if g >= self.metrics.glyphs {
            return Err(Error::Invalid);
        }
        Ok(g)
    }
    /// Map a character with a variation selector. A sequence that the font
    /// lists with its default glyph maps to that glyph.
    pub(crate) fn variant(&self, c: char, selector: char) -> Result<Option<u16>> {
        let Some(t) = self.variants else {
            return Ok(None);
        };
        let (c, selector) = (c as usize, selector as usize);
        let Some(p) = t.find24(6, 11, selector, |_| Ok(0))? else {
            return Ok(None);
        };
        if let Some(rows) = t.far(p + 3)?
            && rows
                .find24(0, 4, c, |p| Ok(rows.cut(p + 3, 1)?.0[0].into()))?
                .is_some()
        {
            return self
                .glyph(char::from_u32(c as u32).unwrap_or_default())
                .map(Some);
        }
        if let Some(rows) = t.far(p + 7)?
            && let Some(p) = rows.find24(0, 5, c, |_| Ok(0))?
        {
            let id = rows.u(p + 3)?;
            return if id < self.metrics.glyphs {
                Ok(Some(id))
            } else {
                Err(Error::Invalid)
            };
        }
        Ok(None)
    }
    /// Return the advance and left side bearing in design units.
    pub fn horizontal(&self, g: u16) -> Result<(i32, i32)> {
        if g >= self.metrics.glyphs {
            return Err(Error::Invalid);
        }
        let i = g as usize;
        let j = i.min(self.long - 1);
        Ok((
            i32::from(self.hmtx.u(4 * j)?),
            self.hmtx.i(2 * (i + j + 1))?,
        ))
    }
    /// Return the ink bounds in xMin, yMin, xMax, yMax order. A curve counts
    /// with its control points. A face without TrueType or CFF outlines uses
    /// the advance and the line metrics.
    pub fn bounds(&self, g: u16) -> Result<[i32; 4]> {
        self.ink(g, &mut Fuel::new(0, 1 << 20, 1))
    }
    /// Return the ink bounds and charge for the outline.
    pub(crate) fn ink(&self, g: u16, f: &mut Fuel) -> Result<[i32; 4]> {
        let (w, _) = self.horizontal(g)?;
        match self.outlines {
            Outlines::TrueType {
                offsets,
                glyphs,
                wide,
            } => {
                let position = |i: usize| {
                    if wide {
                        offsets.w(4 * i)
                    } else {
                        Ok(2 * offsets.n(2 * i)?)
                    }
                };
                let a = position(g.into())?;
                let b = position(usize::from(g) + 1)?;
                if a == b {
                    return Ok([0; 4]);
                }
                let s = glyphs.cut(a, b.checked_sub(a).ok_or(Error::Invalid)?)?;
                Ok([s.i(2)?, s.i(4)?, s.i(6)?, s.i(8)?])
            }
            Outlines::Cff(t) => cff::bounds(t, g, f),
            Outlines::None => Ok([0, self.metrics.descender, w, self.metrics.ascender]),
        }
    }
    fn class(&self, p: usize, g: u16) -> Result<u16> {
        if let Some(d) = self.gdef
            && let Some(c) = d.opt(p)?
        {
            return c.class(g);
        }
        Ok(0)
    }
    /// Return the class of a glyph, or `other` when the font has no classes.
    pub(crate) fn class_or(&self, g: u16, other: Class) -> Result<Class> {
        if g >= self.metrics.glyphs {
            return Err(Error::Invalid);
        }
        let Some(t) = self.gdef.map(|d| d.opt(4)).transpose()?.flatten() else {
            return Ok(other);
        };
        Ok(match t.class(g)? {
            1 => Class::Base,
            2 => Class::Ligature,
            3 => Class::Mark,
            4 => Class::Component,
            _ => Class::None,
        })
    }
    pub fn glyph_class(&self, g: u16) -> Result<u16> {
        self.class(4, g)
    }
    pub fn mark_class(&self, g: u16) -> Result<u16> {
        self.class(10, g)
    }
    /// Report whether a lookup with a mark filtering set sees a mark. A set
    /// that the font does not define hides nothing.
    pub fn mark_set(&self, set: u16, g: u16) -> Result<bool> {
        let Some(d) = self.gdef else {
            return Ok(true);
        };
        if d.u(2)? < 2 {
            return Ok(true);
        }
        let Some(s) = d.opt(12)? else {
            return Ok(true);
        };
        if s.u(0)? != 1 || set >= s.u(2)? {
            return Ok(true);
        }
        Ok(s.wide(4 + set as usize * 4)?.coverage(g)?.is_some())
    }
    fn gdef_entry(&self, p: usize, g: u16) -> Result<Option<Table<'a>>> {
        if let Some(d) = self.gdef
            && let Some(l) = d.opt(p)?
            && let Some(i) = l.sub(0)?.coverage(g)?
        {
            return Ok(Some(l.item(2, i)?));
        }
        Ok(None)
    }
    pub fn attachments(&self, g: u16, f: &mut Fuel) -> Result<Vec<u16>> {
        let Some(v) = self.gdef_entry(6, g)? else {
            return Ok(Vec::new());
        };
        let n = v.n(0)?;
        f.step(n)?;
        let mut out = buffer(n, f)?;
        for i in 0..n {
            out.push(v.u(2 + 2 * i)?)
        }
        Ok(out)
    }
    pub fn carets(&self, g: u16, f: &mut Fuel) -> Result<Vec<Caret>> {
        let Some(v) = self.gdef_entry(8, g)? else {
            return Ok(Vec::new());
        };
        let n = v.n(0)?;
        f.step(n)?;
        let mut out = buffer(n, f)?;
        for i in 0..n {
            let c = v.item(0, i)?;
            out.push(match c.u(0)? {
                1 | 3 => Caret::Coordinate(c.i(2)?),
                2 => Caret::Point(c.u(2)?),
                _ => return Err(Error::Invalid),
            })
        }
        Ok(out)
    }
}

fn select_cmap<'a>(t: Table<'a>, glyphs: u16, f: &mut Fuel) -> Result<Table<'a>> {
    let mut best = None;
    let mut score = 0;
    if t.u(0)? != 0 {
        return Err(Error::Invalid);
    }
    for j in 0..t.n(2)? {
        f.step(1)?;
        let p = 4 + j * 8;
        if !matches!((t.u(p)?, t.u(p + 2)?), (0, _) | (3, 1 | 10)) {
            continue;
        }
        let v = t.wide(p + 4)?;
        let fmt = v.u(0)?;
        if matches!(fmt, 4 | 12) && fmt > score {
            score = fmt;
            best = Some(v)
        }
    }
    let v = best.ok_or(Error::Unsupported)?;
    if score == 12 {
        let s = v.cut(0, v.w(4)?)?;
        let n = s.w(12)?;
        if n > (s.0.len() - 16) / 12 {
            return Err(Error::Invalid);
        }
        f.step(n)?;
        let mut next = 0;
        for i in 0..n {
            let p = 16 + i * 12;
            let a = s.w(p)?;
            let b = s.w(p + 4)?;
            if a < next
                || b < a
                || b > 0x10ffff
                || s.w(p + 8)?
                    .checked_add(b - a)
                    .is_none_or(|g| g >= glyphs as usize)
            {
                return Err(Error::Invalid);
            }
            next = b + 1
        }
        Ok(s)
    } else {
        let s = v.cut(0, v.n(2)?)?;
        let n = s.n(6)? / 2;
        if n == 0 || s.u(6)? % 2 != 0 || s.u(12 + 2 * n)? != 65535 {
            return Err(Error::Invalid);
        }
        s.cut(0, 16 + 8 * n)?;
        f.step(n)?;
        let mut next = 0;
        for i in 0..n {
            let a = s.n(16 + 2 * n + 2 * i)?;
            let b = s.n(14 + 2 * i)?;
            if a < next || b < a {
                return Err(Error::Invalid);
            }
            next = b + 1;
            let p = 16 + 6 * n + 2 * i;
            let r = s.n(p)?;
            if r != 0 {
                if r % 2 != 0 || p + r < 16 + 8 * n {
                    return Err(Error::Invalid);
                }
                s.u(p + r + 2 * (b - a))?;
            }
        }
        Ok(s)
    }
}
fn select_variants<'a>(t: Table<'a>, f: &mut Fuel) -> Result<Option<Table<'a>>> {
    for j in 0..t.n(2)? {
        f.step(1)?;
        let p = 4 + j * 8;
        if (t.u(p)?, t.u(p + 2)?) != (0, 5) {
            continue;
        }
        let v = t.wide(p + 4)?;
        if v.u(0)? == 14 {
            return v.cut(0, v.w(2)?).map(Some);
        }
    }
    Ok(None)
}
fn map(s: Table<'_>, q: usize) -> Result<u16> {
    if s.u(0)? == 12 {
        let n = s.w(12)?;
        if n == 0 {
            return Ok(0);
        }
        let (mut j, mut hi) = (0, n);
        while j < hi {
            let m = (j + hi) / 2;
            if s.w(20 + m * 12)? < q {
                j = m + 1
            } else {
                hi = m
            }
        }
        if j == n {
            return Ok(0);
        }
        let p = 16 + 12 * j;
        let a = s.w(p)?;
        return Ok(if a > q {
            0
        } else {
            (s.w(p + 8)? + q - a) as u16
        });
    }
    let n = s.n(6)? / 2;
    let j = s.search(14, n, 2, q)?;
    if j == n {
        return Ok(0);
    }
    let a = s.n(16 + 2 * n + 2 * j)?;
    if q < a {
        return Ok(0);
    }
    let p = 16 + 6 * n + 2 * j;
    let r = s.n(p)?;
    let g = if r == 0 {
        q as u16
    } else {
        s.u(p + r + 2 * (q - a))?
    };
    if r != 0 && g == 0 {
        return Ok(0);
    }
    Ok(g.wrapping_add(s.u(p - 2 * n)?))
}

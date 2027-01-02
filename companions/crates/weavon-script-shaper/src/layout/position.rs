use super::*;
fn add(a: i32, b: i32) -> Result<i32> {
    a.checked_add(b).ok_or(Error::Limit)
}
fn sub(a: i32, b: i32) -> Result<i32> {
    a.checked_sub(b).ok_or(Error::Limit)
}
fn size(mask: u16) -> Result<usize> {
    if mask > 255 {
        return Err(Error::Invalid);
    }
    Ok(mask.count_ones() as usize * 2)
}
fn device(d: Table<'_>, ppem: Option<u16>, em: u16) -> Result<i32> {
    let a = d.n(0)?;
    let b = d.n(2)?;
    let format = d.u(4)?;
    if format == 0x8000 {
        return Ok(0);
    }
    if !(1..=3).contains(&format) || b < a {
        return Err(Error::Invalid);
    }
    let bits = 1usize << format;
    d.cut(6, 2 * ((b - a + 1) * bits).div_ceil(16))?;
    let Some(px) = ppem.map(usize::from).filter(|&p| p > 0 && p >= a && p <= b) else {
        return Ok(0);
    };
    let bit = (px - a) * bits;
    let val = ((d.u(6 + (bit / 16) * 2)? << (bit % 16)) as i16) >> (16 - bits);
    Ok(i32::from(val) * i32::from(em) / px as i32)
}
fn visible(g: &Glyph) -> Result<bool> {
    Ok(g.state.veil == Veil::Visible)
}
impl<'a> Vm<'a, '_, '_> {
    fn value(&mut self, t: Table<'a>, mut p: usize, mask: u16, i: usize) -> Result<()> {
        size(mask)?;
        let g = &mut self.run.glyphs[i];
        for bit in 0..8 {
            if mask & (1 << bit) == 0 {
                continue;
            }
            let v = if bit < 4 {
                t.i(p)?
            } else if let Some(d) = t.opt(p)? {
                device(d, self.run.ppem, self.run.font.metrics.units_per_em)?
            } else {
                0
            };
            p += 2;
            let dst = match bit % 4 {
                0 => &mut g.x,
                1 => &mut g.y,
                2 => &mut g.advance,
                _ => continue,
            };
            *dst = add(*dst, v)?
        }
        Ok(())
    }
    fn anchor(&self, t: Table<'a>) -> Result<(i32, i32)> {
        let mut xy = [t.i(2)?, t.i(4)?];
        match t.u(0)? {
            1 => {}
            2 => {
                t.u(6)?;
            }
            3 => {
                for (i, k) in xy.iter_mut().enumerate() {
                    if let Some(d) = t.opt(6 + i * 2)? {
                        *k = add(
                            *k,
                            device(d, self.run.ppem, self.run.font.metrics.units_per_em)?,
                        )?
                    }
                }
            }
            _ => return Err(Error::Invalid),
        }
        Ok((xy[0], xy[1]))
    }
    pub(super) fn position(
        &mut self,
        kind: u16,
        h: Hit<'a>,
        f: &mut Fuel,
    ) -> Result<Option<usize>> {
        let Hit { l, t, at, ix } = h;
        let fmt = t.u(0)?;
        match (kind, fmt) {
            (1, 1 | 2) => {
                let mask = t.u(4)?;
                let p = if fmt == 1 {
                    6
                } else {
                    if ix >= t.n(6)? {
                        return Ok(None);
                    }
                    8 + ix * size(mask)?
                };
                self.value(t, p, mask, at)?
            }
            (2, 1 | 2) => {
                let Some(next) = self.seek(l, Step::input(at), f, visible)? else {
                    return Ok(None);
                };
                let id = self.run.glyphs[next].id;
                let (a, b) = (t.u(4)?, t.u(6)?);
                let width = size(a)? + size(b)?;
                let (base, p) = if fmt == 1 {
                    let s = t.item(8, ix)?;
                    let n = s.n(0)?;
                    let j = s.search(2, n, 2 + width, id as usize)?;
                    let p = 2 + j * (2 + width);
                    if j == n || s.u(p)? != id {
                        return Ok(None);
                    }
                    (s, p + 2)
                } else {
                    let x = t.sub(8)?.class(self.run.glyphs[at].id)? as usize;
                    let y = t.sub(10)?.class(id)? as usize;
                    let cols = t.n(14)?;
                    if x >= t.n(12)? || y >= cols {
                        return Ok(None);
                    }
                    let p = (x * cols + y)
                        .checked_mul(width)
                        .filter(|p| *p <= t.0.len())
                        .ok_or(Error::Invalid)?;
                    (t, 16 + p)
                };
                self.value(base, p, a, at)?;
                self.value(base, p + size(a)?, b, next)?;
                return Ok(Some(if b == 0 { next } else { next + 1 }));
            }
            (3, 1) => {
                let back = Step {
                    back: true,
                    ..Step::input(at)
                };
                let Some(before) = self.seek(l, back, f, visible)? else {
                    return Ok(None);
                };
                let Some(j) = t.sub(2)?.coverage(self.run.glyphs[before].id)? else {
                    return Ok(None);
                };
                if ix.max(j) >= t.n(4)? {
                    return Ok(None);
                }
                let (Some(exit), Some(entry)) = (t.opt(8 + 4 * j)?, t.opt(6 + 4 * ix)?) else {
                    return Ok(None);
                };
                let (x, y) = self.anchor(exit)?;
                let (u, v) = self.anchor(entry)?;
                let glyphs = &mut self.run.glyphs;
                if self.run.rtl {
                    let delta = add(x, glyphs[before].x)?;
                    glyphs[before].advance = sub(glyphs[before].advance, delta)?;
                    glyphs[before].x = sub(glyphs[before].x, delta)?;
                    glyphs[at].advance = add(u, glyphs[at].x)?
                } else {
                    glyphs[before].advance = add(x, glyphs[before].x)?;
                    let delta = add(u, glyphs[at].x)?;
                    glyphs[at].advance = sub(glyphs[at].advance, delta)?;
                    glyphs[at].x = sub(glyphs[at].x, delta)?
                }
                let rise = sub(y, v)?;
                if l.flags & 1 != 0 {
                    self.join(before, at, sub(0, rise)?, f)?
                } else {
                    self.join(at, before, rise, f)?
                }
            }
            (4..=6, 1) => return self.attach(kind, h, f),
            _ => return Err(Error::Unsupported),
        }
        Ok(Some(at + 1))
    }

    /// Hang a glyph from its cursive neighbor. Its former chain turns around,
    /// so that every connection in it survives.
    fn join(&mut self, child: usize, parent: usize, rise: i32, f: &mut Fuel) -> Result<()> {
        let glyphs = &mut self.run.glyphs;
        let mut above = child;
        let mut link = glyphs[child].state.link.take();
        let mut offset = glyphs[child].y;
        while let Some(Link {
            parent: old,
            mark: false,
        }) = link
        {
            f.step(1)?;
            if old == parent {
                break;
            }
            let next = glyphs[old].state.link.take();
            let height = glyphs[old].y;
            glyphs[old].y = sub(0, offset)?;
            glyphs[old].state.link = Some(Link {
                parent: above,
                mark: false,
            });
            (above, link, offset) = (old, next, height)
        }
        let mut top = parent;
        while let Some(link) = glyphs[top].state.link {
            f.step(1)?;
            top = link.parent;
            if top == child {
                glyphs[parent].state.link = None;
                break;
            }
        }
        glyphs[child].y = rise;
        glyphs[child].state.link = Some(Link {
            parent,
            mark: false,
        });
        Ok(())
    }

    /// Find the glyph that carries a mark. A letter that a lookup expanded
    /// offers each of its parts, from the last to the first. A mark for a
    /// ligature may also pass over the later parts to an earlier letter.
    fn carrier(
        &self,
        kind: u16,
        h: Hit<'a>,
        coverage: Table<'a>,
        f: &mut Fuel,
    ) -> Result<Option<(usize, usize)>> {
        let glyphs = &self.run.glyphs;
        let mut step = Step {
            back: true,
            ..Step::input(h.at)
        };
        let flags = if kind == 6 { h.l.flags & !0xe } else { 8 };
        let lookup = Lookup { flags, ..h.l };
        let mut after: Option<&Glyph> = None;
        loop {
            let Some(i) = self.seek(lookup, step, f, visible)? else {
                return Ok(None);
            };
            let g = &glyphs[i];
            let other = kind == 4
                && after.is_some_and(|a| {
                    !g.state.expanded || g.ligature != a.ligature || g.component >= a.component
                });
            if other || kind == 6 && g.state.class != Class::Mark {
                return Ok(None);
            }
            if let Some(j) = coverage.coverage(g.id)? {
                return Ok(Some((i, j)));
            }
            if kind == 6 || !g.state.expanded || g.component < 2 {
                return Ok(None);
            }
            after = Some(g);
            step.at = i
        }
    }

    fn attach(&mut self, kind: u16, h: Hit<'a>, f: &mut Fuel) -> Result<Option<usize>> {
        let Hit { t, at, ix, .. } = h;
        let Some((i, j)) = self.carrier(kind, h, t.sub(4)?, f)? else {
            return Ok(None);
        };
        let base = self.run.glyphs[i];
        let g = self.run.glyphs[at];
        if kind == 6 {
            let whole = |g: Glyph| g.ligature != 0 && g.component == 0;
            let joins = if g.ligature == base.ligature {
                let after = whole(base) && g.component >= base.components;
                g.ligature == 0 || g.component == base.component || after
            } else {
                whole(g) || whole(base)
            };
            if !joins {
                return Ok(None);
            }
        }
        let cols = t.n(6)?;
        let marks = t.sub(8)?;
        let array = t.sub(10)?;
        if ix >= marks.n(0)? || j >= array.n(0)? {
            return Err(Error::Invalid);
        }
        let col = marks.n(2 + 4 * ix)?;
        if col >= cols {
            return Err(Error::Invalid);
        }
        let (arr, row) = if kind == 5 {
            let lig = array.item(0, j)?;
            let count = lig.n(0)?;
            if count == 0 {
                return Ok(None);
            }
            let k = g.component as usize;
            let inner =
                g.ligature == base.ligature && (1..usize::from(base.components)).contains(&k);
            let k = if inner { k.min(count) } else { count };
            (lig, k - 1)
        } else {
            (array, j)
        };
        let off = (row * cols + col)
            .checked_mul(2)
            .filter(|p| *p < arr.0.len())
            .ok_or(Error::Invalid)?;
        let Some(anchor) = arr.opt(2 + off)? else {
            return Ok(None);
        };
        let (x, y) = self.anchor(anchor)?;
        let (u, v) = self.anchor(marks.sub(4 + ix * 4)?)?;
        let g = &mut self.run.glyphs[at];
        g.x = sub(x, u)?;
        g.y = sub(y, v)?;
        g.state.link = Some(Link {
            parent: i,
            mark: true,
        });
        Ok(Some(at + 1))
    }
}
impl Run<'_, '_> {
    /// Turn every attachment into an offset from the pen, once all advances
    /// and placements are final.
    pub fn resolve(&mut self, f: &mut Fuel) -> Result<()> {
        let glyphs = &mut self.glyphs;
        f.step(glyphs.len())?;
        if glyphs.iter().all(|g| g.state.link.is_none()) {
            return Ok(());
        }
        let mut pens = buffer(glyphs.len(), f)?;
        let mut pen = 0;
        for g in glyphs.iter() {
            if self.rtl {
                pen = sub(pen, g.advance)?
            }
            pens.push(pen);
            if !self.rtl {
                pen = add(pen, g.advance)?
            }
        }
        let mut chain = Vec::new();
        for i in 0..glyphs.len() {
            let mut at = i;
            while let Some(link) = glyphs[at].state.link {
                push(&mut chain, (at, link), f)?;
                f.step(1)?;
                glyphs[at].state.link = None;
                at = link.parent
            }
            while let Some((at, link)) = chain.pop() {
                let base = glyphs[link.parent];
                let g = &mut glyphs[at];
                g.y = add(g.y, base.y)?;
                if link.mark {
                    let distance = sub(pens[link.parent], pens[at])?;
                    g.x = add(add(g.x, base.x)?, distance)?
                }
            }
        }
        Ok(())
    }
}

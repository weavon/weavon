use super::*;
use Command::*;

const USE_MY_METRICS: u16 = 0x0200;

pub(super) struct Bearings<'a> {
    pub full_count: u16,
    pub values: Cursor<'a>,
}
impl Bearings<'_> {
    fn get(&self, id: u16) -> Option<i16> {
        let index = usize::from(id);
        let n = usize::from(self.full_count);
        let offset = if index < n {
            4 * index + 2
        } else {
            4 * n + 2 * (index - n)
        };
        self.values.at(offset).ok()?.signed().ok()
    }
}
pub(super) struct TrueType<'a> {
    pub metrics: Option<Bearings<'a>>,
    pub glyf: Cursor<'a>,
    pub loca: Cursor<'a>,
    pub long: bool,
    pub count: u16,
}
#[derive(Clone, Copy, Default)]
struct Node {
    pos: Point,
    flag: u8,
}
#[derive(Default)]
struct GlyphData {
    nodes: BoundedVec<Node>,
    ends: BoundedVec<usize>,
}
impl GlyphData {
    fn simple(&mut self, n: usize, mut cur: Cursor<'_>, f: &mut Fuel) -> Result<()> {
        let base = self.nodes.len();
        let mut count = 0;
        f.step(n)?;
        for _ in 0..n {
            let end = usize::from(cur.word()?) + 1;
            if end <= count {
                return Err(Error::Font);
            }
            count = end;
            self.ends
                .push(base.checked_add(end).ok_or(BudgetError::Overflow)?, f)?;
        }
        let instructions = cur.word()?;
        cur.take(usize::from(instructions))?;
        f.step(3 * count)?;
        self.nodes.try_reserve_exact(count, f)?;
        while self.nodes.len() - base < count {
            let flag = cur.byte()?;
            let repeats = if flag & 8 != 0 {
                usize::from(cur.byte()?) + 1
            } else {
                1
            };
            if repeats > count - (self.nodes.len() - base) {
                return Err(Error::Font);
            }
            for _ in 0..repeats {
                self.nodes.push(
                    Node {
                        flag,
                        ..Node::default()
                    },
                    f,
                )?;
            }
        }
        for axis in 0..2 {
            let mut value = 0.;
            for node in &mut self.nodes[base..] {
                let positive = node.flag & (16 << axis) != 0;
                let delta = if node.flag & (2 << axis) != 0 {
                    let d = f64::from(cur.byte()?);
                    if positive { d } else { -d }
                } else if positive {
                    0.
                } else {
                    f64::from(cur.signed()?)
                };
                value += delta;
                if axis == 0 {
                    node.pos.0 = value
                } else {
                    node.pos.1 = value
                }
            }
        }
        Ok(())
    }
    fn commands(&self, f: &mut Fuel) -> Result<Vec<Command>> {
        let mut out = BoundedVec::new();
        let mut start = 0;
        for &end in self.ends.iter() {
            let pts = &self.nodes[start..end];
            f.step(pts.len())?;
            let first = pts[0];
            let last = pts[pts.len() - 1];
            let (origin, body) = if first.flag & 1 != 0 {
                (first.pos, &pts[1..])
            } else if last.flag & 1 != 0 {
                (last.pos, &pts[..pts.len() - 1])
            } else {
                ((first.pos + last.pos) * 0.5, pts)
            };
            out.push(MoveTo(origin), f)?;
            let mut off = None;
            for &Node { pos, flag } in body {
                if flag & 1 != 0 {
                    out.push(
                        match off.take() {
                            Some(p) => QuadTo(p, pos),
                            None => LineTo(pos),
                        },
                        f,
                    )?;
                } else if let Some(p) = off.replace(pos) {
                    out.push(QuadTo(p, (p + pos) * 0.5), f)?;
                }
            }
            if let Some(p) = off {
                out.push(QuadTo(p, origin), f)?;
            }
            out.push(Close, f)?;
            start = end;
        }
        Ok(out.into_vec())
    }
}
impl TrueType<'_> {
    pub fn outline(&self, id: u16, f: &mut Fuel) -> Result<Vec<Command>> {
        let mut data = GlyphData::default();
        let (metrics_id, xmin) = self.append(id, &mut data, &mut [0; 32], 0, f)?;
        if let Some(bearing) = self.metrics.as_ref().and_then(|m| m.get(metrics_id)) {
            let shift = f64::from(bearing) - f64::from(xmin);
            if shift != 0. {
                f.step(data.nodes.len())?;
                for node in data.nodes.iter_mut() {
                    node.pos.0 += shift;
                }
            }
        }
        data.commands(f)
    }
    fn append(
        &self,
        id: u16,
        data: &mut GlyphData,
        stack: &mut [u16; 32],
        depth: usize,
        f: &mut Fuel,
    ) -> Result<(u16, i16)> {
        if id >= self.count {
            return Err(Error::Font);
        }
        if depth == stack.len() || stack[..depth].contains(&id) {
            return Err(BudgetError::DepthExceeded.into());
        }
        stack[depth] = id;
        f.step(1)?;
        let mut index = self
            .loca
            .at(usize::from(id) * if self.long { 4 } else { 2 })?;
        let mut read = || {
            if self.long {
                index.long()
            } else {
                Ok(2 * usize::from(index.word()?))
            }
        };
        let start = read()?;
        let end = read()?;
        let mut cur = Cursor(self.glyf.0.get(start..end).ok_or(Error::Font)?);
        if cur.0.is_empty() {
            return Ok((id, 0));
        }
        let n = cur.signed()?;
        let mut metrics = (id, cur.signed()?);
        cur.take(6)?;
        if n == 0 {
            return Ok(metrics);
        }
        if n > 0 {
            data.simple(n as usize, cur, f)?;
            return Ok(metrics);
        }
        let base = data.nodes.len();
        loop {
            let flags = cur.word()?;
            let child = cur.word()?;
            let xy = flags & 2 != 0;
            let mut arg = || -> Result<i32> {
                Ok(match (flags & 1 != 0, xy) {
                    (true, true) => i32::from(cur.signed()?),
                    (true, false) => i32::from(cur.word()?),
                    (false, true) => i32::from(cur.byte()? as i8),
                    (false, false) => i32::from(cur.byte()?),
                })
            };
            let x = arg()?;
            let y = arg()?;
            let mut scale = || -> Result<f64> { Ok(f64::from(cur.signed()?) / 16384.) };
            let m = match flags & 0xc8 {
                0 => Affine::IDENTITY,
                8 => {
                    let k = scale()?;
                    Affine::scale(k, k)
                }
                64 => Affine::scale(scale()?, scale()?),
                128 => Affine([scale()?, scale()?, scale()?, scale()?, 0., 0.]),
                _ => return Err(Error::Font),
            };
            let split = data.nodes.len();
            f.enter()?;
            let result = self.append(child, data, stack, depth + 1, f);
            f.leave()?;
            let child_metrics = result?;
            if flags & USE_MY_METRICS != 0 {
                metrics = child_metrics;
            }
            f.step(data.nodes.len() - split)?;
            let offset = if xy {
                let mut p = Point(x as f64, y as f64);
                if flags & 0x800 != 0 {
                    p = m.map(p);
                }
                if flags & 4 != 0 {
                    p = Point(floor(p.0 + 0.5), floor(p.1 + 0.5));
                }
                p
            } else {
                let a = data.nodes[base..split].get(x as usize).ok_or(Error::Font)?;
                let b = data.nodes[split..].get(y as usize).ok_or(Error::Font)?;
                a.pos - m.map(b.pos)
            };
            for node in &mut data.nodes[split..] {
                node.pos = (m.map(node.pos) + offset).valid()?;
            }
            if flags & 32 == 0 {
                if flags & 256 != 0 {
                    let len = cur.word()?;
                    cur.take(usize::from(len))?;
                }
                break;
            }
        }
        Ok(metrics)
    }
}

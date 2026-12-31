use super::*;
use Command::*;

#[derive(Clone, Copy, Default)]
struct Index<'a> {
    width: usize,
    offsets: &'a [u8],
    data: &'a [u8],
    count: usize,
}
impl<'a> Index<'a> {
    fn parse(c: &mut Cursor<'a>) -> Result<Self> {
        let count = usize::from(c.word()?);
        if count == 0 {
            return Ok(Self::default());
        }
        let width = usize::from(c.byte()?);
        if !(1..=4).contains(&width) {
            return Err(Error::Font);
        }
        let offsets = c.take(width * (count + 1))?;
        let mut index = Self {
            width,
            offsets,
            data: &[],
            count,
        };
        if index.offset(0)? != 0 {
            return Err(Error::Font);
        }
        index.data = c.take(index.offset(count)?)?;
        Ok(index)
    }
    fn offset(self, i: usize) -> Result<usize> {
        let bytes = Cursor(self.offsets).at(i * self.width)?.take(self.width)?;
        bytes
            .iter()
            .fold(0usize, |n, &b| (n << 8) + usize::from(b))
            .checked_sub(1)
            .ok_or(Error::Font)
    }
    fn get(self, i: usize) -> Result<Cursor<'a>> {
        if i >= self.count {
            return Err(Error::Font);
        }
        Ok(Cursor(
            self.data
                .get(self.offset(i)?..self.offset(i + 1)?)
                .ok_or(Error::Font)?,
        ))
    }
    fn sub(self, index: f64) -> Result<Cursor<'a>> {
        let bias = if self.count < 1240 {
            107.
        } else if self.count < 33900 {
            1131.
        } else {
            32768.
        };
        let i = index + bias;
        if i < 0. || floor(i) != i {
            return Err(Error::Font);
        }
        self.get(i as usize)
    }
}
fn number(op: u8, c: &mut Cursor<'_>) -> Result<i32> {
    let x = i32::from(op);
    match op {
        28 => Ok(i32::from(c.signed()?)),
        32..=246 => Ok(x - 139),
        247..=250 => Ok((x - 247) * 256 + 108 + i32::from(c.byte()?)),
        251..=254 => Ok(-(x - 251) * 256 - 108 - i32::from(c.byte()?)),
        _ => Err(Error::Font),
    }
}
#[derive(Default)]
struct Dict {
    chars: Option<usize>,
    private: Option<(usize, usize)>,
    subrs: Option<usize>,
    array: Option<usize>,
    select: Option<usize>,
}
fn dict(mut c: Cursor<'_>, f: &mut Fuel) -> Result<Dict> {
    f.step(c.0.len())?;
    let mut result = Dict::default();
    let mut args = [0; 48];
    let mut n = 0;
    while !c.0.is_empty() {
        let op = c.byte()?;
        if op >= 28 {
            let v = match op {
                29 => c.long()? as i32,
                30 => {
                    loop {
                        let b = c.byte()?;
                        if b & 15 == 15 || b >> 4 == 15 {
                            break;
                        }
                    }
                    -1
                }
                _ => number(op, &mut c)?,
            };
            *args.get_mut(n).ok_or(Error::Font)? = v;
            n += 1;
            continue;
        }
        let arg = |i: usize| {
            usize::try_from(*args[..n].get(i).ok_or(Error::Font)?).map_err(|_| Error::Font)
        };
        match op {
            17 => result.chars = Some(arg(0)?),
            18 => result.private = Some((arg(0)?, arg(1)?)),
            19 => result.subrs = Some(arg(0)?),
            12 => match c.byte()? {
                36 => result.array = Some(arg(0)?),
                37 => result.select = Some(arg(0)?),
                _ => {}
            },
            _ => {}
        }
        n = 0;
    }
    Ok(result)
}
fn locals<'a>(data: Cursor<'a>, d: &Dict, f: &mut Fuel) -> Result<Index<'a>> {
    if let Some((length, start)) = d.private {
        let private = data.at(start)?;
        let mut source = private;
        let bytes = Cursor(source.take(length)?);
        if let Some(offset) = dict(bytes, f)?.subrs {
            return Index::parse(&mut private.at(offset)?);
        }
    }
    Ok(Index::default())
}
pub(super) struct Cff<'a> {
    data: Cursor<'a>,
    chars: Index<'a>,
    global: Index<'a>,
    local: Index<'a>,
    cid: Option<(Index<'a>, Cursor<'a>)>,
}
impl<'a> Cff<'a> {
    pub fn parse(data: Cursor<'a>, count: u16, f: &mut Fuel) -> Result<Self> {
        let mut header = data;
        if header.byte()? != 1 {
            return Err(Error::Unsupported);
        }
        header.byte()?;
        let mut c = data.at(usize::from(header.byte()?))?;
        Index::parse(&mut c)?;
        let top = dict(Index::parse(&mut c)?.get(0)?, f)?;
        Index::parse(&mut c)?;
        let global = Index::parse(&mut c)?;
        let chars = Index::parse(&mut data.at(top.chars.ok_or(Error::Font)?)?)?;
        if chars.count != usize::from(count) {
            return Err(Error::Font);
        }
        let local = locals(data, &top, f)?;
        let cid = match (top.array, top.select) {
            (Some(a), Some(s)) => Some((Index::parse(&mut data.at(a)?)?, data.at(s)?)),
            (None, None) => None,
            _ => return Err(Error::Font),
        };
        Ok(Self {
            data,
            chars,
            global,
            local,
            cid,
        })
    }
    pub fn outline(&self, id: u16, f: &mut Fuel) -> Result<Vec<Command>> {
        let local = if let Some((fds, mut sel)) = self.cid {
            let fd = match sel.byte()? {
                0 => sel.at(usize::from(id))?.byte()?,
                3 => {
                    let n = sel.word()?;
                    let mut start = sel.word()?;
                    let mut found = None;
                    for _ in 0..n {
                        f.step(1)?;
                        let fd = sel.byte()?;
                        let next = sel.word()?;
                        if start <= id && id < next {
                            found = Some(fd);
                            break;
                        }
                        start = next;
                    }
                    found.ok_or(Error::Font)?
                }
                _ => return Err(Error::Font),
            };
            locals(self.data, &dict(fds.get(usize::from(fd))?, f)?, f)?
        } else {
            self.local
        };
        let mut vm = Machine {
            args: [0.; 48],
            n: 0,
            transient: [0.; 32],
            pos: Point(0., 0.),
            open: false,
            width_seen: false,
            stems: 0,
            local,
            global: self.global,
            path: BoundedVec::new(),
        };
        vm.run(self.chars.get(usize::from(id))?, 0, f)?;
        Ok(vm.path.into_vec())
    }
}
struct Machine<'a> {
    args: [f64; 48],
    n: usize,
    transient: [f64; 32],
    pos: Point,
    open: bool,
    width_seen: bool,
    stems: usize,
    local: Index<'a>,
    global: Index<'a>,
    path: BoundedVec<Command>,
}
impl Machine<'_> {
    fn push(&mut self, v: f64) -> Result<()> {
        if !v.is_finite() {
            return Err(Error::Font);
        }
        *self.args.get_mut(self.n).ok_or(Error::Font)? = v;
        self.n += 1;
        Ok(())
    }
    fn pop(&mut self) -> Result<f64> {
        self.n = self.n.checked_sub(1).ok_or(Error::Font)?;
        Ok(self.args[self.n])
    }
    fn integer(&mut self) -> Result<usize> {
        let x = self.pop()?;
        if !(0.0..=i32::MAX as f64).contains(&x) || floor(x) != x {
            return Err(Error::Font);
        }
        Ok(x as usize)
    }
    fn close(&mut self, f: &mut Fuel) -> Result<()> {
        if self.open {
            self.path.push(Close, f)?;
            self.open = false;
        }
        Ok(())
    }
    fn line(&mut self, x: f64, y: f64, f: &mut Fuel) -> Result<()> {
        self.pos = (self.pos + Point(x, y)).valid()?;
        self.path.push(LineTo(self.pos), f)?;
        Ok(())
    }
    fn cubic(&mut self, d: [f64; 6], f: &mut Fuel) -> Result<()> {
        let a = (self.pos + Point(d[0], d[1])).valid()?;
        let b = (a + Point(d[2], d[3])).valid()?;
        self.pos = (b + Point(d[4], d[5])).valid()?;
        self.path.push(CubicTo(a, b, self.pos), f)?;
        Ok(())
    }
    fn curves(&mut self, op: u8, mut d: &[f64], f: &mut Fuel) -> Result<()> {
        let mut horiz = op == 27 || op == 31;
        let alternating = op >= 30;
        let extra = d.len() % 4 == 1;
        if d.len() < 4 || d.len() % 4 > 1 {
            return Err(Error::Font);
        }
        let mut first = 0.;
        if extra && !alternating {
            first = d[0];
            d = &d[1..];
        }
        while d.len() >= 4 {
            let last = if d.len() == 5 { d[4] } else { 0. };
            let (x, y) = match (horiz, alternating) {
                (true, true) => (last, d[3]),
                (false, true) => (d[3], last),
                (true, false) => (d[3], 0.),
                (false, false) => (0., d[3]),
            };
            let (a, b) = if horiz { (d[0], first) } else { (first, d[0]) };
            self.cubic([a, b, d[1], d[2], x, y], f)?;
            if alternating {
                horiz = !horiz;
            }
            first = 0.;
            d = &d[4..];
        }
        Ok(())
    }
    fn flex(&mut self, op: u8, d: &[f64], f: &mut Fuel) -> Result<()> {
        if !self.open {
            return Err(Error::Font);
        }
        let (a, b) = match (op, d.len()) {
            (34, 7) => (
                [d[0], 0., d[1], d[2], d[3], 0.],
                [d[4], 0., d[5], -d[2], d[6], 0.],
            ),
            (35, 13) => (
                [d[0], d[1], d[2], d[3], d[4], d[5]],
                [d[6], d[7], d[8], d[9], d[10], d[11]],
            ),
            (36, 9) => (
                [d[0], d[1], d[2], d[3], d[4], 0.],
                [d[5], 0., d[6], d[7], d[8], -d[1] - d[3] - d[7]],
            ),
            (37, 11) => {
                let x = d[0] + d[2] + d[4] + d[6] + d[8];
                let y = d[1] + d[3] + d[5] + d[7] + d[9];
                let (u, v) = if x.abs() > y.abs() {
                    (d[10], -y)
                } else {
                    (-x, d[10])
                };
                (
                    [d[0], d[1], d[2], d[3], d[4], d[5]],
                    [d[6], d[7], d[8], d[9], u, v],
                )
            }
            _ => return Err(Error::Font),
        };
        self.cubic(a, f)?;
        self.cubic(b, f)
    }
    fn escaped(&mut self, op: u8, f: &mut Fuel) -> Result<()> {
        match op {
            0 => {}
            3 | 4 | 10 | 11 | 12 | 15 | 24 => {
                let b = self.pop()?;
                let a = self.pop()?;
                self.push(match op {
                    3 => u8::from(a != 0. && b != 0.) as f64,
                    4 => u8::from(a != 0. || b != 0.) as f64,
                    10 => a + b,
                    11 => a - b,
                    12 => a / b,
                    15 => u8::from(a == b) as f64,
                    _ => a * b,
                })?;
            }
            5 | 9 | 14 | 26 => {
                let a = self.pop()?;
                self.push(match op {
                    5 => u8::from(a == 0.) as f64,
                    9 => a.abs(),
                    14 => -a,
                    _ => math::sqrt(a),
                })?;
            }
            18 => {
                self.pop()?;
            }
            20 => {
                let i = self.integer()?;
                let a = self.pop()?;
                *self.transient.get_mut(i).ok_or(Error::Font)? = a;
            }
            21 => {
                let i = self.integer()?;
                self.push(*self.transient.get(i).ok_or(Error::Font)?)?;
            }
            22 => {
                let y = self.pop()?;
                let x = self.pop()?;
                let b = self.pop()?;
                let a = self.pop()?;
                self.push(if x <= y { a } else { b })?;
            }
            27 => {
                let x = self.pop()?;
                self.push(x)?;
                self.push(x)?;
            }
            28 => {
                let y = self.pop()?;
                let x = self.pop()?;
                self.push(y)?;
                self.push(x)?;
            }
            29 => {
                let i = self.pop()?.max(0.) as usize;
                let j = self.n.checked_sub(1).ok_or(Error::Font)?;
                self.push(self.args[j.saturating_sub(i)])?;
            }
            30 => {
                let shift = self.pop()? as i64;
                let len = self.integer()?;
                if len == 0 || len > self.n {
                    return Err(Error::Font);
                }
                self.args[self.n - len..self.n].rotate_right(shift.rem_euclid(len as i64) as usize);
            }
            34..=37 => {
                let args = self.args;
                self.flex(op, &args[..self.n], f)?;
                self.n = 0;
            }
            _ => return Err(Error::Unsupported),
        }
        Ok(())
    }
    fn draw(&mut self, op: u8, d: &[f64], f: &mut Fuel) -> Result<()> {
        if !self.open || d.is_empty() {
            return Err(Error::Font);
        }
        match op {
            5 if d.len().is_multiple_of(2) => {
                for p in d.as_chunks::<2>().0 {
                    self.line(p[0], p[1], f)?;
                }
            }
            6 | 7 => {
                for (i, &v) in d.iter().enumerate() {
                    if (i % 2 == 0) == (op == 6) {
                        self.line(v, 0., f)?;
                    } else {
                        self.line(0., v, f)?;
                    }
                }
            }
            8 | 24 | 25 => {
                let (lines, curves) = match op {
                    24 if d.len() >= 8 => (&d[d.len() - 2..], &d[..d.len() - 2]),
                    25 if d.len() >= 8 => (&d[..d.len() - 6], &d[d.len() - 6..]),
                    8 => (&d[..0], d),
                    _ => return Err(Error::Font),
                };
                if lines.len() % 2 != 0 || curves.len() % 6 != 0 {
                    return Err(Error::Font);
                }
                if op == 25 {
                    self.draw(5, lines, f)?;
                }
                for chunk in curves.as_chunks::<6>().0 {
                    self.cubic(*chunk, f)?;
                }
                if op == 24 {
                    self.draw(5, lines, f)?;
                }
            }
            26 | 27 | 30 | 31 => self.curves(op, d, f)?,
            _ => return Err(Error::Font),
        }
        Ok(())
    }
    fn run(&mut self, mut c: Cursor<'_>, depth: u8, f: &mut Fuel) -> Result<bool> {
        while !c.0.is_empty() {
            f.step(1)?;
            let op = c.byte()?;
            match op {
                28 | 32..=254 => self.push(number(op, &mut c)? as f64)?,
                255 => self.push(c.long()? as i32 as f64 / 65536.)?,
                10 | 29 => {
                    if depth >= 10 {
                        return Err(BudgetError::DepthExceeded.into());
                    }
                    let sub = if op == 10 { self.local } else { self.global }.sub(self.pop()?)?;
                    f.enter()?;
                    let result = self.run(sub, depth + 1, f);
                    f.leave()?;
                    if result? {
                        return Ok(true);
                    }
                }
                11 if depth != 0 => return Ok(false),
                12 => self.escaped(c.byte()?, f)?,
                _ => {
                    let args = self.args;
                    let skip = !self.width_seen
                        && match op {
                            4 | 22 => self.n == 2,
                            21 => self.n == 3,
                            1 | 3 | 18 | 19 | 20 | 23 | 14 => self.n % 2 == 1,
                            _ => false,
                        };
                    self.width_seen = true;
                    let d = &args[usize::from(skip)..self.n];
                    self.n = 0;
                    match op {
                        1 | 3 | 18 | 19 | 20 | 23 => {
                            if d.len() % 2 == 1 {
                                return Err(Error::Font);
                            }
                            self.stems += d.len() / 2;
                            if self.stems > 96 {
                                return Err(Error::Font);
                            }
                            if op == 19 || op == 20 {
                                c.take(self.stems.div_ceil(8))?;
                            }
                        }
                        4 | 21 | 22 => {
                            self.close(f)?;
                            let delta = match (op, d) {
                                (4, [y]) => Point(0., *y),
                                (21, [x, y]) => Point(*x, *y),
                                (22, [x]) => Point(*x, 0.),
                                _ => return Err(Error::Font),
                            };
                            self.pos = (self.pos + delta).valid()?;
                            self.path.push(MoveTo(self.pos), f)?;
                            self.open = true;
                        }
                        14 => {
                            if !d.is_empty() {
                                return Err(Error::Unsupported);
                            }
                            self.close(f)?;
                            return Ok(true);
                        }
                        _ => self.draw(op, d, f)?,
                    }
                }
            }
        }
        Err(Error::Font)
    }
}

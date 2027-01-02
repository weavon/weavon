//! Ink bounds from the Type 2 charstrings of a CFF table.
use super::*;

#[derive(Clone, Copy)]
struct Index<'a> {
    table: Table<'a>,
    count: usize,
    size: usize,
}
impl<'a> Index<'a> {
    /// Read the index at `p`. The second value is the position after it.
    fn read(table: Table<'a>, p: usize) -> Result<(Self, usize)> {
        let table = table.at(p)?;
        let count = table.n(0)?;
        if count == 0 {
            return Ok((
                Self {
                    table,
                    count,
                    size: 1,
                },
                p + 2,
            ));
        }
        let size = usize::from(table.cut(2, 1)?.0[0]);
        if !(1..=4).contains(&size) {
            return Err(Error::Invalid);
        }
        let index = Self { table, count, size };
        let end = index.offset(count)?;
        Ok((index, p + end))
    }
    /// The position of an item from the start of the index.
    fn offset(self, i: usize) -> Result<usize> {
        let value = self
            .table
            .cut(3 + i * self.size, self.size)?
            .0
            .iter()
            .fold(0, |v, &b| v << 8 | usize::from(b));
        value
            .checked_add(2 + (self.count + 1) * self.size)
            .ok_or(Error::Invalid)
    }
    fn get(self, i: usize) -> Result<Table<'a>> {
        if i >= self.count {
            return Err(Error::Invalid);
        }
        let (a, b) = (self.offset(i)?, self.offset(i + 1)?);
        self.table.cut(a, b.checked_sub(a).ok_or(Error::Invalid)?)
    }
    /// Subroutine numbers are relative to the middle of the index.
    fn routine(self, number: i64) -> Result<Table<'a>> {
        let bias = match self.count {
            0..1240 => 107,
            1240..33900 => 1131,
            _ => 32768,
        };
        self.get(usize::try_from(number + bias).map_err(|_| Error::Invalid)?)
    }
}

/// Reads the bytes of a DICT or a charstring.
#[derive(Clone, Copy)]
struct Code<'a>(&'a [u8]);
impl Code<'_> {
    fn next(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }
    fn byte(&mut self) -> Result<i64> {
        self.next().map(i64::from).ok_or(Error::Invalid)
    }
    /// Decode an integer that starts with `b`, or return nothing for an operator.
    fn integer(&mut self, b: u8) -> Result<Option<i64>> {
        let first = i64::from(b);
        Ok(Some(match b {
            28 => i64::from((self.byte()? << 8 | self.byte()?) as i16),
            32..=246 => first - 139,
            247..=250 => (first - 247) * 256 + self.byte()? + 108,
            251..=254 => (251 - first) * 256 - self.byte()? - 108,
            _ => return Ok(None),
        }))
    }
}
/// Return the last two operands of a DICT operator. Operators that follow the
/// escape byte 12 have 256 added.
fn entry(dict: Table<'_>, operator: u16, f: &mut Fuel) -> Result<Option<[usize; 2]>> {
    let mut code = Code(dict.0);
    let mut last = [0; 2];
    while let Some(b) = code.next() {
        f.step(1)?;
        let value = match b {
            0..=21 => {
                let found = match b {
                    12 => 256 + code.byte()? as u16,
                    _ => b.into(),
                };
                if found == operator {
                    let [a, b] = last.map(|v| usize::try_from(v).map_err(|_| Error::Invalid));
                    return Ok(Some([a?, b?]));
                }
                last = [0; 2];
                continue;
            }
            29 => {
                let mut v = 0;
                for _ in 0..4 {
                    v = v << 8 | code.byte()?
                }
                i64::from(v as i32)
            }
            30 => {
                while code.byte()? & 15 != 15 {}
                0
            }
            _ => code.integer(b)?.ok_or(Error::Invalid)?,
        };
        last = [last[1], value]
    }
    Ok(None)
}

/// The path of a charstring. Coordinates have 16 fraction bits.
#[derive(Default)]
struct Pen {
    at: [i64; 2],
    /// The least and greatest coordinates of the drawn points.
    ink: Option<[[i64; 2]; 2]>,
}
impl Pen {
    fn reach(&mut self) {
        let [low, high] = self.ink.get_or_insert([self.at; 2]);
        for i in 0..2 {
            low[i] = low[i].min(self.at[i]);
            high[i] = high[i].max(self.at[i])
        }
    }
    fn shift(&mut self, x: i64, y: i64) {
        self.at = [self.at[0].wrapping_add(x), self.at[1].wrapping_add(y)]
    }
    fn line(&mut self, x: i64, y: i64) {
        self.reach();
        self.shift(x, y);
        self.reach()
    }
    fn curve(&mut self, d: [i64; 6]) {
        self.reach();
        for &[x, y] in d.as_chunks().0 {
            self.shift(x, y);
            self.reach()
        }
    }
    /// Draw curves that start in turn along each axis.
    fn waves(&mut self, mut v: &[i64], mut flat: bool) {
        while let [a, b, c, d, rest @ ..] = v {
            let extra = match rest {
                [e] => *e,
                _ => 0,
            };
            self.curve(if flat {
                [*a, 0, *b, *c, extra, *d]
            } else {
                [0, *a, *b, *c, *d, extra]
            });
            flat = !flat;
            v = rest
        }
    }
    fn curves(&mut self, v: &[i64]) {
        for &d in v.as_chunks().0 {
            self.curve(d)
        }
    }
    fn lines(&mut self, v: &[i64]) {
        for &[x, y] in v.as_chunks().0 {
            self.line(x, y)
        }
    }
    /// Draw a path operator. Report false for an operator that is not one.
    fn draw(&mut self, operator: u16, v: &[i64]) -> Result<bool> {
        let count = v.len();
        match operator {
            5 => self.lines(v),
            6 | 7 => {
                for (i, &d) in v.iter().enumerate() {
                    if (operator == 6) == (i % 2 == 0) {
                        self.line(d, 0)
                    } else {
                        self.line(0, d)
                    }
                }
            }
            8 => self.curves(v),
            24 => {
                let split = count.saturating_sub(2);
                self.curves(&v[..split]);
                self.lines(&v[split..])
            }
            25 => {
                let split = count.saturating_sub(6);
                self.lines(&v[..split]);
                self.curves(&v[split..])
            }
            26 | 27 => {
                let (mut side, rest) = v.split_at(count % 4 % 2);
                for &[a, b, c, d] in rest.as_chunks().0 {
                    let first = side.first().copied().unwrap_or(0);
                    side = &[];
                    self.curve(if operator == 26 {
                        [first, a, b, c, 0, d]
                    } else {
                        [a, first, b, c, d, 0]
                    })
                }
            }
            30 | 31 => self.waves(v, operator == 31),
            HFLEX => {
                if let [a, b, c, d, e, g, h] = *v {
                    self.curve([a, 0, b, c, d, 0]);
                    self.curve([e, 0, g, -c, h, 0])
                }
            }
            FLEX => self.curves(v),
            HFLEX1 => {
                if let [a, b, c, d, e, g, h, i, j] = *v {
                    self.curve([a, b, c, d, e, 0]);
                    self.curve([g, 0, h, i, j, -(b + d + i)])
                }
            }
            FLEX1 => {
                if let [a, b, c, d, e, g, h, i, j, k, last] = *v {
                    let (x, y) = (a + c + e + h + j, b + d + g + i + k);
                    self.curve([a, b, c, d, e, g]);
                    self.curve(if x.abs() > y.abs() {
                        [h, i, j, k, last, -y]
                    } else {
                        [h, i, j, k, -x, last]
                    })
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
const HFLEX: u16 = 256 + 34;
const FLEX: u16 = 256 + 35;
const HFLEX1: u16 = 256 + 36;
const FLEX1: u16 = 256 + 37;

const ONE: i64 = 1 << 16;
struct Stack {
    values: [i64; 48],
    count: usize,
}
impl Stack {
    fn push(&mut self, v: i64) -> Result<()> {
        *self.values.get_mut(self.count).ok_or(Error::Invalid)? = v;
        self.count += 1;
        Ok(())
    }
    fn pop(&mut self) -> Result<i64> {
        self.count = self.count.checked_sub(1).ok_or(Error::Invalid)?;
        Ok(self.values[self.count])
    }
    fn arithmetic(&mut self, operator: u16) -> Result<()> {
        let b = self.pop()?;
        let unary = match operator - 256 {
            9 => Some(b.abs()),
            14 => Some(-b),
            18 => return Ok(()),
            27 => {
                self.push(b)?;
                Some(b)
            }
            _ => None,
        };
        if let Some(v) = unary {
            return self.push(v);
        }
        let a = self.pop()?;
        let v = match operator - 256 {
            10 => a + b,
            11 => a - b,
            12 => (a * ONE).checked_div(b).ok_or(Error::Invalid)?,
            24 => ((i128::from(a) * i128::from(b)) >> 16) as i64,
            28 => {
                self.push(b)?;
                a
            }
            _ => return Err(Error::Unsupported),
        };
        self.push(i64::from(v as i32))
    }
}

struct Program<'a> {
    glyphs: Index<'a>,
    global: Index<'a>,
    local: Option<Index<'a>>,
}
impl<'a> Program<'a> {
    fn new(t: Table<'a>, glyph: u16, f: &mut Fuel) -> Result<Self> {
        let header = t.cut(0, 4)?.0;
        if header[0] != 1 {
            return Err(Error::Unsupported);
        }
        let (_, p) = Index::read(t, header[2].into())?;
        let (tops, p) = Index::read(t, p)?;
        let (_, p) = Index::read(t, p)?;
        let (global, _) = Index::read(t, p)?;
        let top = tops.get(0)?;
        let [_, p] = entry(top, 17, f)?.ok_or(Error::Invalid)?;
        let (glyphs, _) = Index::read(t, p)?;
        let mut dict = top;
        if let Some([_, p]) = entry(top, 256 + 36, f)? {
            let (fonts, _) = Index::read(t, p)?;
            let [_, p] = entry(top, 256 + 37, f)?.ok_or(Error::Invalid)?;
            let select = t.at(p)?;
            let i = match select.cut(0, 1)?.0[0] {
                0 => 1 + usize::from(glyph),
                3 => {
                    let after = select.search(3, select.n(1)?, 3, usize::from(glyph) + 1)?;
                    after.checked_sub(1).ok_or(Error::Invalid)? * 3 + 5
                }
                _ => return Err(Error::Unsupported),
            };
            dict = fonts.get(select.cut(i, 1)?.0[0].into())?
        }
        let mut local = None;
        if let Some([size, p]) = entry(dict, 18, f)?
            && let Some([_, offset]) = entry(t.cut(p, size)?, 19, f)?
        {
            local = Some(Index::read(t.at(p)?, offset)?.0)
        }
        Ok(Self {
            glyphs,
            global,
            local,
        })
    }

    fn run(&self, glyph: u16, f: &mut Fuel) -> Result<Pen> {
        let mut pen = Pen::default();
        let mut stack = Stack {
            values: [0; 48],
            count: 0,
        };
        let mut hints = 0;
        let mut code = Code(self.glyphs.get(glyph.into())?.0);
        let mut callers = [Code(&[]); 10];
        let mut depth = 0;
        loop {
            f.step(1)?;
            let Some(b) = code.next() else {
                if depth == 0 {
                    return Ok(pen);
                }
                depth -= 1;
                code = callers[depth];
                continue;
            };
            if b == 255 {
                let mut v = 0;
                for _ in 0..4 {
                    v = v << 8 | code.byte()?
                }
                stack.push(i64::from(v as i32))?;
                continue;
            }
            if let Some(v) = code.integer(b)? {
                stack.push(v * ONE)?;
                continue;
            }
            let operator = match b {
                12 => 256 + code.byte()? as u16,
                _ => b.into(),
            };
            match operator {
                1 | 3 | 18 | 23 => hints += stack.count / 2,
                19 | 20 => {
                    hints += stack.count / 2;
                    let mask = hints.div_ceil(8);
                    code.0 = code.0.get(mask..).ok_or(Error::Invalid)?
                }
                21 => {
                    let y = stack.pop()?;
                    pen.shift(stack.pop()?, y)
                }
                22 => pen.shift(stack.pop()?, 0),
                4 => pen.shift(0, stack.pop()?),
                10 | 29 => {
                    let number = stack.pop()? >> 16;
                    let index = if operator == 10 {
                        self.local.ok_or(Error::Invalid)?
                    } else {
                        self.global
                    };
                    *callers.get_mut(depth).ok_or(Error::Limit)? = code;
                    depth += 1;
                    code = Code(index.routine(number)?.0);
                    continue;
                }
                11 => {
                    code = Code(&[]);
                    continue;
                }
                14 if stack.count >= 4 => return Err(Error::Unsupported),
                14 => return Ok(pen),
                _ if pen.draw(operator, &stack.values[..stack.count])? => {}
                265..=284 => {
                    stack.arithmetic(operator)?;
                    continue;
                }
                _ => return Err(Error::Unsupported),
            }
            stack.count = 0
        }
    }
}

/// Return the box around the points of a glyph, or zeros when it has no ink.
pub(crate) fn bounds(t: Table<'_>, glyph: u16, f: &mut Fuel) -> Result<[i32; 4]> {
    let pen = Program::new(t, glyph, f)?.run(glyph, f)?;
    let Some([low, high]) = pen.ink else {
        return Ok([0; 4]);
    };
    let whole = |v: i64| i32::try_from(v >> 16).map_err(|_| Error::Limit);
    Ok([
        whole(low[0])?,
        whole(low[1])?,
        whole(high[0] + ONE - 1)?,
        whole(high[1] + ONE - 1)?,
    ])
}

use super::*;
mod cff;
mod glyf;
use cff::Cff;
use glyf::TrueType;

#[derive(Clone, Copy)]
struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a> {
    fn at(self, pos: usize) -> Result<Self> {
        Ok(Self(self.0.get(pos..).ok_or(Error::Font)?))
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n).ok_or(Error::Font)?;
        self.0 = tail;
        Ok(head)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn word(&mut self) -> Result<u16> {
        let v = self.take(2)?;
        Ok(u16::from_be_bytes([v[0], v[1]]))
    }
    fn signed(&mut self) -> Result<i16> {
        Ok(self.word()? as i16)
    }
    fn long(&mut self) -> Result<usize> {
        let v = self.take(4)?;
        Ok(u32::from_be_bytes([v[0], v[1], v[2], v[3]]) as usize)
    }
}
enum Outlines<'a> {
    TrueType(TrueType<'a>),
    Cff(Cff<'a>),
}
/// A borrowed SFNT face with unhinted outlines.
pub struct Font<'a> {
    units: u16,
    count: u16,
    outlines: Outlines<'a>,
}
impl<'a> Font<'a> {
    pub fn parse(bytes: &'a [u8], f: &mut Fuel) -> Result<Self> {
        let mut dir = Cursor(bytes);
        match dir.take(4)? {
            b"OTTO" | b"true" | b"\0\x01\0\0" => {}
            _ => return Err(Error::Font),
        }
        let n = dir.word()?;
        f.step(1 + n as usize)?;
        dir.take(6)?;
        let mut head = None;
        let mut maxp = None;
        let mut glyf = None;
        let mut loca = None;
        let mut cff = None;
        let mut hhea = None;
        let mut hmtx = None;
        for _ in 0..n {
            let tag = dir.take(4)?;
            dir.take(4)?;
            let start = dir.long()?;
            let len = dir.long()?;
            let slot = match tag {
                b"head" => &mut head,
                b"maxp" => &mut maxp,
                b"hhea" => &mut hhea,
                b"hmtx" => &mut hmtx,
                b"glyf" => &mut glyf,
                b"loca" => &mut loca,
                b"CFF " => &mut cff,
                _ => continue,
            };
            if slot.replace((start, len)).is_some() {
                return Err(Error::Font);
            }
        }
        let table = |(start, len)| -> Result<_> { Ok(Cursor(Cursor(bytes).at(start)?.take(len)?)) };
        let head = table(head.ok_or(Error::Font)?)?;
        let units = head.at(18)?.word()?;
        let count = table(maxp.ok_or(Error::Font)?)?.at(4)?.word()?;
        if !(16..=16384).contains(&units) || count == 0 {
            return Err(Error::Font);
        }
        let outlines = if let Some(data) = cff {
            Outlines::Cff(Cff::parse(table(data)?, count, f)?)
        } else {
            let long = match head.at(50)?.word()? {
                0 => false,
                1 => true,
                _ => return Err(Error::Font),
            };
            let loca = table(loca.ok_or(Error::Font)?)?;
            if loca.0.len() < (usize::from(count) + 1) * if long { 4 } else { 2 } {
                return Err(Error::Font);
            }
            let metrics = match (hhea, hmtx) {
                (Some(header), Some(values)) => {
                    let n = table(header)?.at(34)?.word()?;
                    (1..=count).contains(&n).then_some(glyf::Bearings {
                        full_count: n,
                        values: table(values)?,
                    })
                }
                _ => None,
            };
            Outlines::TrueType(TrueType {
                glyf: table(glyf.ok_or(Error::Font)?)?,
                metrics,
                loca,
                long,
                count,
            })
        };
        Ok(Self {
            units,
            count,
            outlines,
        })
    }
    pub fn units_per_em(&self) -> u16 {
        self.units
    }
    pub fn glyph_count(&self) -> u16 {
        self.count
    }
    pub fn outline(&self, id: u16, f: &mut Fuel) -> Result<Vec<Command>> {
        if id >= self.count {
            return Err(Error::Font);
        }
        f.step(1)?;
        match &self.outlines {
            Outlines::TrueType(t) => t.outline(id, f),
            Outlines::Cff(c) => c.outline(id, f),
        }
    }
}
/// Baseline positions in points, relative to the text origin, positive down.
#[derive(Debug, Copy, Clone)]
pub struct Glyph {
    pub id: u16,
    pub x: f64,
    pub y: f64,
}
#[derive(Debug, Clone, Copy)]
pub struct Text {
    pub origin: Point,
    pub size: f64,
    pub dpi: f64,
    pub color: Color,
    pub composite: Composite,
}
impl Default for Text {
    fn default() -> Self {
        Self {
            origin: Point(0., 0.),
            size: 12.,
            dpi: 72.,
            color: Color::BLACK,
            composite: Composite::default(),
        }
    }
}
impl Canvas {
    pub fn glyphs(
        &mut self,
        font: &Font<'_>,
        glyphs: impl IntoIterator<Item = Glyph>,
        text: Text,
        f: &mut Fuel,
    ) -> Result<()> {
        if !(text.size > 0. && text.dpi > 0.) {
            return Err(Error::Geometry);
        }
        let scale = text.dpi / 72.;
        let unit = scale * text.size / f64::from(font.units);
        for g in glyphs {
            let Point(x, y) = (text.origin + Point(g.x, g.y)) * scale;
            let matrix = Affine([unit, 0., 0., -unit, x, y]);
            let commands = font.outline(g.id, f)?;
            self.fill(
                &commands,
                matrix,
                FillRule::NonZero,
                text.color.into(),
                text.composite,
                f,
            )?;
        }
        Ok(())
    }
    /// Accept (id, x, y, advance, y_advance) in the shaper's design units.
    pub fn shaped(
        &mut self,
        font: &Font<'_>,
        run: impl IntoIterator<Item = (u16, i32, i32, i32, i32)>,
        text: Text,
        f: &mut Fuel,
    ) -> Result<()> {
        let k = text.size / f64::from(font.units);
        let mut pen = Point(0., 0.);
        self.glyphs(
            font,
            run.into_iter().map(|(id, x, y, dx, dy)| {
                let p = (pen + Point(x as f64, y as f64)) * k;
                pen = pen + Point(dx as f64, dy as f64);
                Glyph {
                    id,
                    x: p.0,
                    y: -p.1,
                }
            }),
            text,
            f,
        )
    }
}

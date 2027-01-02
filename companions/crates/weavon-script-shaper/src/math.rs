use super::*;
mod boxes;
pub use boxes::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Constant {
    ScriptPercentScaleDown,
    ScriptScriptPercentScaleDown,
    DelimitedSubFormulaMinHeight,
    DisplayOperatorMinHeight,
    MathLeading,
    AxisHeight,
    AccentBaseHeight,
    FlattenedAccentBaseHeight,
    SubscriptShiftDown,
    SubscriptTopMax,
    SubscriptBaselineDropMin,
    SuperscriptShiftUp,
    SuperscriptShiftUpCramped,
    SuperscriptBottomMin,
    SuperscriptBaselineDropMax,
    SubSuperscriptGapMin,
    SuperscriptBottomMaxWithSubscript,
    SpaceAfterScript,
    UpperLimitGapMin,
    UpperLimitBaselineRiseMin,
    LowerLimitGapMin,
    LowerLimitBaselineDropMin,
    StackTopShiftUp,
    StackTopDisplayStyleShiftUp,
    StackBottomShiftDown,
    StackBottomDisplayStyleShiftDown,
    StackGapMin,
    StackDisplayStyleGapMin,
    StretchStackTopShiftUp,
    StretchStackBottomShiftDown,
    StretchStackGapAboveMin,
    StretchStackGapBelowMin,
    FractionNumeratorShiftUp,
    FractionNumeratorDisplayStyleShiftUp,
    FractionDenominatorShiftDown,
    FractionDenominatorDisplayStyleShiftDown,
    FractionNumeratorGapMin,
    FractionNumDisplayStyleGapMin,
    FractionRuleThickness,
    FractionDenominatorGapMin,
    FractionDenomDisplayStyleGapMin,
    SkewedFractionHorizontalGap,
    SkewedFractionVerticalGap,
    OverbarVerticalGap,
    OverbarRuleThickness,
    OverbarExtraAscender,
    UnderbarVerticalGap,
    UnderbarRuleThickness,
    UnderbarExtraDescender,
    RadicalVerticalGap,
    RadicalDisplayStyleVerticalGap,
    RadicalRuleThickness,
    RadicalExtraAscender,
    RadicalKernBeforeDegree,
    RadicalKernAfterDegree,
    RadicalDegreeBottomRaisePercent,
}
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct MathConstants(pub [i32; 56]);
impl core::ops::Index<Constant> for MathConstants {
    type Output = i32;
    fn index(&self, k: Constant) -> &i32 {
        &self.0[k as usize]
    }
}
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Corner {
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct MathInfo {
    pub italic: i32,
    pub accent: i32,
    pub extended: bool,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Variant {
    pub glyph: u16,
    pub advance: u16,
}
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Part {
    pub glyph: u16,
    pub start: u16,
    pub end: u16,
    pub advance: u16,
    pub extender: bool,
}
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Construction {
    pub overlap: u16,
    pub variants: Vec<Variant>,
    pub italic: i32,
    pub parts: Vec<Part>,
}
#[derive(Clone, Copy)]
pub struct Math<'a> {
    font: Font<'a>,
    info: Table<'a>,
    variants: Table<'a>,
    constants: MathConstants,
}

impl<'a> Font<'a> {
    pub fn math(&self, f: &mut Fuel) -> Result<Math<'a>> {
        f.step(56)?;
        let t = self.math.ok_or(Error::Missing(*b"MATH"))?;
        let c = t.sub(4)?;
        let mut values = [0; 56];
        for (i, v) in values.iter_mut().enumerate() {
            *v = match i {
                0 | 1 => c.i(2 * i)?,
                2 | 3 => c.u(2 * i)? as i32,
                55 => c.u(212)? as i32,
                _ => c.i(8 + 4 * (i - 4))?,
            }
        }
        if !(1..=100).contains(&values[0]) || !(1..=100).contains(&values[1]) {
            return Err(Error::Invalid);
        }
        Ok(Math {
            font: *self,
            info: t.opt(6)?.unwrap_or(ABSENT),
            variants: t.opt(8)?.unwrap_or(ABSENT),
            constants: MathConstants(values),
        })
    }
}
/// A MATH subtable that the font leaves out. Each of its offsets is empty.
const ABSENT: Table<'static> = Table(&[0; 10]);
fn covered(t: Table<'_>, id: u16) -> Result<Option<usize>> {
    let i = t.sub(0)?.coverage(id)?;
    if let Some(j) = i
        && j >= t.n(2)?
    {
        return Err(Error::Invalid);
    }
    Ok(i)
}
impl<'a> Math<'a> {
    pub fn constants(&self) -> &MathConstants {
        &self.constants
    }
    pub fn info(&self, id: u16) -> Result<MathInfo> {
        let (w, _) = self.font.horizontal(id)?;
        let value = |offset, default| -> Result<i32> {
            if let Some(t) = self.info.opt(offset)?
                && let Some(i) = covered(t, id)?
            {
                return t.i(4 + i * 4);
            }
            Ok(default)
        };
        Ok(MathInfo {
            italic: value(0, 0)?,
            accent: value(2, w / 2)?,
            extended: match self.info.opt(4)? {
                Some(t) => t.coverage(id)?.is_some(),
                None => false,
            },
        })
    }
    pub fn kern(&self, id: u16, corner: Corner, height: i64) -> Result<i32> {
        let Some(t) = self.info.opt(6)? else {
            return Ok(0);
        };
        let Some(j) = covered(t, id)? else {
            return Ok(0);
        };
        let Some(k) = t.opt(4 + j * 8 + corner as usize * 2)? else {
            return Ok(0);
        };
        let n = k.n(0)?;
        k.cut(2, 8 * n + 4)?;
        let (mut lo, mut hi) = (0, n);
        while lo < hi {
            let m = (lo + hi) / 2;
            if i64::from(k.i(2 + 4 * m)?) <= height {
                lo = m + 1
            } else {
                hi = m
            }
        }
        k.i(2 + 4 * (n + lo))
    }
    pub fn construction(&self, id: u16, vertical: bool, f: &mut Fuel) -> Result<Construction> {
        let mut out = Construction {
            overlap: self.variants.u(0)?,
            ..Construction::default()
        };
        if let Some(t) = self.recipe(id, vertical, f)? {
            out.variants = self.sizes(t, f)?;
            (out.italic, out.parts) = self.assembly(t, f)?
        }
        Ok(out)
    }
    /// Find the table that lists the larger forms of a glyph.
    fn recipe(&self, id: u16, vertical: bool, f: &mut Fuel) -> Result<Option<Table<'a>>> {
        f.step(1)?;
        let t = self.variants;
        let p = if vertical { 2 } else { 4 };
        let Some(c) = t.opt(p)? else { return Ok(None) };
        let Some(i) = c.coverage(id)? else {
            return Ok(None);
        };
        if i >= t.n(p + 4)? {
            return Err(Error::Invalid);
        }
        let before = if vertical { 0 } else { t.n(6)? };
        t.sub(10 + 2 * (i + before)).map(Some)
    }
    fn sizes(&self, t: Table<'a>, f: &mut Fuel) -> Result<Vec<Variant>> {
        let n = t.n(2)?;
        t.cut(4, n * 4)?;
        f.step(n)?;
        let mut variants = buffer(n, f)?;
        for k in 0..n {
            let glyph = t.u(4 + 4 * k)?;
            self.font.horizontal(glyph)?;
            variants.push(Variant {
                glyph,
                advance: t.u(6 + 4 * k)?,
            })
        }
        Ok(variants)
    }
    /// Read the italic correction and the parts of an assembly.
    fn assembly(&self, t: Table<'a>, f: &mut Fuel) -> Result<(i32, Vec<Part>)> {
        let Some(a) = t.opt(0)? else {
            return Ok((0, Vec::new()));
        };
        let count = a.n(4)?;
        a.cut(6, count * 10)?;
        f.step(count)?;
        let mut parts = buffer(count, f)?;
        for k in 0..count {
            let p = 6 + 10 * k;
            let glyph = a.u(p)?;
            self.font.horizontal(glyph)?;
            parts.push(Part {
                glyph,
                start: a.u(p + 2)?,
                end: a.u(p + 4)?,
                advance: a.u(p + 6)?,
                extender: a.u(p + 8)? & 1 != 0,
            })
        }
        Ok((a.i(0)?, parts))
    }
}

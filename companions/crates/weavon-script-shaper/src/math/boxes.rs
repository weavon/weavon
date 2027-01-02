use super::*;
use Constant::*;

/// The four sizes and spacings of mathematical text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathStyle {
    /// A formula on a line of its own.
    Display,
    /// A formula inside a line of text, or a part of a display fraction.
    Text,
    Script,
    ScriptScript,
}
#[derive(Debug, Clone, Copy)]
/// A borrowed formula in display style. Atoms and delimiters take font glyph
/// IDs. SubSup arguments are the base, subscript and superscript. Matrix rows
/// must have the same nonzero number of cells.
pub enum MathNode<'a> {
    Atom(u16),
    Row(&'a [Self]),
    Sup(&'a Self, &'a Self),
    Sub(&'a Self, &'a Self),
    SubSup(&'a Self, &'a Self, &'a Self),
    Frac(&'a Self, &'a Self),
    /// A fraction without a rule, such as the inside of a binomial.
    Stack(&'a Self, &'a Self),
    Radical(&'a Self),
    /// A radical with a degree. The degree comes first.
    Root(&'a Self, &'a Self),
    /// A large operator grows in display style only.
    LargeOp {
        glyph: u16,
        lower: Option<&'a Self>,
        upper: Option<&'a Self>,
    },
    Delimited(u16, &'a Self, u16),
    Accent(&'a Self, u16),
    Matrix(&'a [&'a [Self]]),
    /// A part with a style of its own.
    Styled(MathStyle, &'a Self),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MathGlyph {
    pub id: u16,
    pub x: i64,
    pub y: i64,
    pub percent: i64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rule {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}
#[derive(Debug, Default, Eq, PartialEq)]
/// Design units with a left baseline origin and positive y pointing up.
/// Descent is a positive distance. Each glyph carries its scale in percent.
pub struct MathBox {
    pub width: i64,
    pub ascent: i64,
    pub descent: i64,
    pub italic: i64,
    pub accent: i64,
    pub glyphs: Vec<MathGlyph>,
    pub rules: Vec<Rule>,
}

const MAX: i64 = 1 << 36;
impl MathBox {
    fn place(&mut self, mut b: Self, x: i64, y: i64, f: &mut Fuel) -> Result<()> {
        f.step(1 + b.glyphs.len() + b.rules.len())?;
        grow(&mut self.glyphs, b.glyphs.len(), f)?;
        grow(&mut self.rules, b.rules.len(), f)?;
        self.width = self.width.max(x + b.width);
        self.ascent = self.ascent.max(y + b.ascent);
        self.descent = self.descent.max(b.descent - y);
        for g in &mut b.glyphs {
            g.x += x;
            g.y += y
        }
        for r in &mut b.rules {
            r.x += x;
            r.y += y
        }
        self.glyphs.append(&mut b.glyphs);
        self.rules.append(&mut b.rules);
        self.accent = self.width / 2;
        self.italic = 0;
        self.check()
    }
    fn check(&self) -> Result<()> {
        if self.width.max(self.ascent).max(self.descent) > MAX || self.width < 0 {
            return Err(Error::Limit);
        }
        Ok(())
    }
    fn single(&self) -> Option<MathGlyph> {
        if self.glyphs.len() == 1 && self.rules.is_empty() {
            self.glyphs.first().copied()
        } else {
            None
        }
    }
}
#[derive(Clone, Copy)]
struct Style<'a, 'b> {
    m: &'b Math<'a>,
    pct: i64,
    style: MathStyle,
    cramped: bool,
}

impl Math<'_> {
    pub fn layout(&self, node: &MathNode<'_>, f: &mut Fuel) -> Result<MathBox> {
        Style::new(self).layout(node, f)
    }
    /// Choose a variant or assemble parts. The target is a design-unit extent.
    /// A glyph that cannot grow further stops at its largest form.
    pub fn stretch(&self, id: u16, vertical: bool, target: i64, f: &mut Fuel) -> Result<MathBox> {
        Style::new(self).stretch(id, vertical, target, f)
    }
}
impl<'a, 'b> Style<'a, 'b> {
    fn new(m: &'b Math<'a>) -> Self {
        Self {
            m,
            pct: 100,
            style: MathStyle::Display,
            cramped: false,
        }
    }
    fn display(self) -> bool {
        self.style == MathStyle::Display
    }
    fn with(self, style: MathStyle) -> Self {
        let pct = match style {
            MathStyle::Display | MathStyle::Text => 100,
            MathStyle::Script => self.m.constants[ScriptPercentScaleDown],
            MathStyle::ScriptScript => self.m.constants[ScriptScriptPercentScaleDown],
        };
        Self {
            pct: pct.into(),
            style,
            ..self
        }
    }
    fn cramped(self) -> Self {
        Self {
            cramped: true,
            ..self
        }
    }
    fn scale(self, v: i64) -> i64 {
        v * self.pct / 100
    }
    fn c(self, k: Constant) -> i64 {
        self.scale(self.m.constants[k] as i64)
    }
    /// The style of a subscript or a superscript.
    fn smaller(self) -> Self {
        self.with(match self.style {
            MathStyle::Display | MathStyle::Text => MathStyle::Script,
            _ => MathStyle::ScriptScript,
        })
    }
    fn atom(self, id: u16, f: &mut Fuel) -> Result<MathBox> {
        f.step(1)?;
        let info = self.m.info(id)?;
        let bounds = self.m.font.ink(id, f)?;
        let mut glyphs = buffer(1, f)?;
        glyphs.push(MathGlyph {
            id,
            x: 0,
            y: 0,
            percent: self.pct,
        });
        Ok(MathBox {
            glyphs,
            rules: Vec::new(),
            width: self.scale(self.m.font.horizontal(id)?.0 as i64),
            ascent: self.scale(bounds[3].max(0) as i64),
            descent: self.scale(-i64::from(bounds[1].min(0))),
            italic: self.scale(info.italic as i64),
            accent: self.scale(info.accent as i64),
        })
    }
    fn stretch(self, id: u16, vertical: bool, target: i64, f: &mut Fuel) -> Result<MathBox> {
        if !(0..=MAX).contains(&target) {
            return Err(Error::Limit);
        }
        let Some(recipe) = self.m.recipe(id, vertical, f)? else {
            return self.atom(id, f);
        };
        let need = (target * 100 + self.pct - 1) / self.pct;
        let mut largest = id;
        for v in self.m.sizes(recipe, f)? {
            largest = v.glyph;
            if i64::from(v.advance) >= need {
                return self.atom(largest, f);
            }
        }
        let (italic, pieces) = self.m.assembly(recipe, f)?;
        if pieces.is_empty() {
            return self.atom(largest, f);
        }
        let least = self.m.variants.u(0)?;
        let joint = |a: &Part, b: &Part| {
            let most = a.end.min(b.start).min(a.advance).min(b.advance);
            (i64::from(most.min(least)), i64::from(most))
        };
        let parts = |copies: usize| {
            pieces
                .iter()
                .flat_map(move |p| core::iter::repeat_n(p, if p.extender { copies } else { 1 }))
        };
        let length = |copies| {
            let mut previous = None;
            parts(copies).fold(0, |total, part| {
                let overlap = previous.map_or(0, |p| joint(p, part).0);
                previous = Some(part);
                total + i64::from(part.advance) - overlap
            })
        };
        let growth: i64 = pieces
            .iter()
            .filter(|p| p.extender)
            .map(|p| i64::from(p.advance) - joint(p, p).0)
            .sum();
        let extenders = pieces.iter().filter(|p| p.extender).count();
        let copies = if extenders < pieces.len() && need <= length(0) {
            0
        } else {
            let missing = (need - length(1)).max(0);
            1 + if growth > 0 {
                (missing + growth - 1) / growth
            } else {
                0
            }
        };
        let count = (pieces.len() - extenders) as i64 + extenders as i64 * copies;
        if count > 1_000_000 {
            return Err(Error::Limit);
        }
        let (copies, count) = (copies as usize, count as usize);
        f.step(count + 3 * pieces.len())?;
        let mut joints = buffer(count, f)?;
        let mut spare = 0;
        let mut previous = None;
        for part in parts(copies) {
            let (overlap, most) = previous.map_or((0, 0), |p| joint(p, part));
            joints.push((overlap, most - overlap));
            spare += most - overlap;
            previous = Some(part)
        }
        let maximum = length(copies);
        let mut shorten = (maximum - need).clamp(0, spare);
        let span = self.scale(maximum - shorten);
        let mut b = MathBox {
            glyphs: buffer(count, f)?,
            italic: self.scale(italic.into()),
            ..MathBox::default()
        };
        let mut cursor = 0;
        let bottom = if vertical {
            self.c(AxisHeight) - span / 2
        } else {
            0
        };
        for (part, (overlap, capacity)) in parts(copies).zip(joints) {
            let extra = if spare == 0 {
                0
            } else {
                (i128::from(shorten) * i128::from(capacity) / i128::from(spare)) as i64
            };
            spare -= capacity;
            shorten -= extra;
            cursor -= overlap + extra;
            let pos = self.scale(cursor);
            let mut g = MathGlyph {
                id: part.glyph,
                x: 0,
                y: 0,
                percent: self.pct,
            };
            let bounds = self.m.font.ink(g.id, f)?;
            if vertical {
                g.y = bottom + pos - self.scale(i64::from(bounds[1]));
                b.width = b
                    .width
                    .max(self.scale(self.m.font.horizontal(g.id)?.0 as i64));
            } else {
                g.x = pos;
                b.ascent = b.ascent.max(self.scale(bounds[3] as i64));
                b.descent = b.descent.max(-self.scale(bounds[1] as i64))
            }
            b.glyphs.push(g);
            cursor += i64::from(part.advance)
        }
        if vertical {
            b.ascent = (bottom + span).max(0);
            b.descent = (-bottom).max(0)
        } else {
            b.width = span
        }
        b.accent = b.width / 2;
        b.check()?;
        Ok(b)
    }

    fn fit(self, base: &MathBox, script: &MathBox, dy: i64, upper: bool) -> Result<i64> {
        let (Some(a), Some(b)) = (base.single(), script.single()) else {
            return Ok(0);
        };
        let (first, second, ca, cb) = if upper {
            (
                dy - script.descent,
                base.ascent,
                Corner::TopRight,
                Corner::BottomLeft,
            )
        } else {
            (
                dy + script.ascent,
                -base.descent,
                Corner::BottomRight,
                Corner::TopLeft,
            )
        };
        let at = |h: i64| -> Result<i64> {
            let x = self
                .m
                .kern(a.id, ca, ((h - a.y) * 100).div_euclid(a.percent))?;
            let y = self
                .m
                .kern(b.id, cb, ((h - dy - b.y) * 100).div_euclid(b.percent))?;
            Ok(i64::from(x) * a.percent / 100 + i64::from(y) * b.percent / 100)
        };
        Ok(at(first)?.min(at(second)?))
    }

    fn scripts(
        self,
        base: &MathNode<'_>,
        sub: Option<&MathNode<'_>>,
        sup: Option<&MathNode<'_>>,
        f: &mut Fuel,
    ) -> Result<MathBox> {
        let mut b = self.layout(base, f)?;
        let lo = sub
            .map(|n| self.smaller().cramped().layout(n, f))
            .transpose()?;
        let hi = sup.map(|n| self.smaller().layout(n, f)).transpose()?;
        let mut up = self.c(if self.cramped {
            SuperscriptShiftUpCramped
        } else {
            SuperscriptShiftUp
        });
        let mut down = self.c(SubscriptShiftDown);
        if let Some(h) = &hi {
            up = up.max(self.c(SuperscriptBottomMin) + h.descent)
        }
        if let Some(l) = &lo {
            down = down.max(l.ascent - self.c(SubscriptTopMax))
        }
        if b.single().is_none() || self.m.info(b.glyphs[0].id)?.extended {
            up = up.max(b.ascent - self.c(SuperscriptBaselineDropMax));
            down = down.max(b.descent + self.c(SubscriptBaselineDropMin))
        }
        if let (Some(l), Some(h)) = (&lo, &hi) {
            let deficit =
                (self.c(SubSuperscriptGapMin) - (up + down - h.descent - l.ascent)).max(0);
            let rise =
                (self.c(SuperscriptBottomMaxWithSubscript) + h.descent - up).clamp(0, deficit);
            up += rise;
            down += deficit - rise
        }
        let mut low = b.width;
        let mut high = b.width + b.italic;
        if let Some(l) = &lo {
            low += self.fit(&b, l, -down, false)?
        }
        if let Some(h) = &hi {
            high += self.fit(&b, h, up, true)?
        }
        if let Some(l) = lo {
            b.place(l, low, -down, f)?
        }
        if let Some(h) = hi {
            b.place(h, high, up, f)?
        }
        b.width += self.c(SpaceAfterScript);
        Ok(b)
    }

    /// Lay out the two parts of a fraction, with or without a rule.
    fn fraction(
        self,
        over: &MathNode<'_>,
        under: &MathNode<'_>,
        ruled: bool,
        f: &mut Fuel,
    ) -> Result<MathBox> {
        let child = if self.display() {
            self.with(MathStyle::Text)
        } else {
            self.smaller()
        };
        let a = child.layout(over, f)?;
        let d = child.cramped().layout(under, f)?;
        let width = a.width.max(d.width);
        let choose = |display, text| self.c(if self.display() { display } else { text });
        let rule = self.c(FractionRuleThickness);
        let y = self.c(AxisHeight) - rule / 2;
        let (up, down) = if ruled {
            let above = choose(FractionNumDisplayStyleGapMin, FractionNumeratorGapMin);
            let below = choose(FractionDenomDisplayStyleGapMin, FractionDenominatorGapMin);
            (
                choose(
                    FractionNumeratorDisplayStyleShiftUp,
                    FractionNumeratorShiftUp,
                )
                .max(y + rule + a.descent + above),
                choose(
                    FractionDenominatorDisplayStyleShiftDown,
                    FractionDenominatorShiftDown,
                )
                .max(d.ascent - y + below),
            )
        } else {
            let up = choose(StackTopDisplayStyleShiftUp, StackTopShiftUp);
            let down = choose(StackBottomDisplayStyleShiftDown, StackBottomShiftDown);
            let gap = choose(StackDisplayStyleGapMin, StackGapMin);
            let missing = (gap - (up - a.descent + down - d.ascent)).max(0);
            (up + missing / 2, down + missing - missing / 2)
        };
        let mut b = MathBox {
            width,
            ..MathBox::default()
        };
        let x = (width - a.width) / 2;
        b.place(a, x, up, f)?;
        let x = (width - d.width) / 2;
        b.place(d, x, -down, f)?;
        if ruled {
            push(
                &mut b.rules,
                Rule {
                    x: 0,
                    y,
                    width,
                    height: rule,
                },
                f,
            )?
        }
        Ok(b)
    }

    fn radical(
        self,
        degree: Option<&MathNode<'_>>,
        inner: &MathNode<'_>,
        f: &mut Fuel,
    ) -> Result<MathBox> {
        let mut b = MathBox::default();
        let inner = self.cramped().layout(inner, f)?;
        let thickness = self.c(RadicalRuleThickness);
        let gap = self.c(if self.display() {
            RadicalDisplayStyleVerticalGap
        } else {
            RadicalVerticalGap
        });
        let id = self.m.font.glyph('√')?;
        if id == 0 {
            return Err(Error::Missing(*b"surd"));
        }
        let sign = self.stretch(id, true, inner.ascent + inner.descent + gap + thickness, f)?;
        let y = inner.ascent + gap;
        let shift = y + thickness - sign.ascent;
        let mut x = 0;
        if let Some(n) = degree {
            let degree = self.with(MathStyle::ScriptScript).layout(n, f)?;
            let raise = i64::from(self.m.constants[RadicalDegreeBottomRaisePercent]);
            let bottom = shift - sign.descent + (sign.ascent + sign.descent) * raise / 100;
            let before = self.c(RadicalKernBeforeDegree).max(0);
            x = (before + degree.width + self.c(RadicalKernAfterDegree)).max(0);
            let height = bottom + degree.descent;
            b.place(degree, before, height, f)?
        }
        let end = x + sign.width;
        let width = inner.width;
        b.place(sign, x, shift, f)?;
        b.place(inner, end, 0, f)?;
        b.width = end + width;
        push(
            &mut b.rules,
            Rule {
                x: end,
                y,
                width,
                height: thickness,
            },
            f,
        )?;
        b.ascent = b.ascent.max(y + thickness + self.c(RadicalExtraAscender));
        Ok(b)
    }

    fn matrix(self, rows: &[&[MathNode<'_>]], f: &mut Fuel) -> Result<MathBox> {
        let cols = rows.first().map_or(0, |r| r.len());
        if cols == 0 || rows.is_empty() {
            return Err(Error::Invalid);
        }
        let count = cols.checked_mul(rows.len()).ok_or(Error::Limit)?;
        f.step(count)?;
        let mut cells = buffer(count, f)?;
        let mut widths = buffer(cols, f)?;
        widths.resize(cols, 0);
        let mut heights = buffer(rows.len(), f)?;
        let gap = self.c(StackGapMin).max(0);
        let space = self.scale(self.m.font.metrics.units_per_em as i64) / 2;
        let mut total = 0;
        for row in rows {
            if row.len() != cols {
                return Err(Error::Invalid);
            }
            let (mut h, mut d) = (0, 0);
            for (j, n) in row.iter().enumerate() {
                let b = self.layout(n, f)?;
                widths[j] = widths[j].max(b.width);
                h = h.max(b.ascent);
                d = d.max(b.descent);
                cells.push(b)
            }
            heights.push((h, d));
            total += h + d + gap;
            if total > MAX {
                return Err(Error::Limit);
            }
        }
        let mut y = (total - gap) / 2 + self.c(AxisHeight);
        let mut cells = cells.into_iter();
        let mut b = MathBox::default();
        for (h, d) in heights {
            y -= h;
            let mut x = 0;
            for &w in &widths {
                let cell = cells.next().ok_or(Error::Invalid)?;
                let left = x + (w - cell.width) / 2;
                b.place(cell, left, y, f)?;
                x += w + space;
                if x > MAX {
                    return Err(Error::Limit);
                }
            }
            b.width = x - space;
            y -= d + gap
        }
        b.accent = b.width / 2;
        Ok(b)
    }

    fn layout(self, n: &MathNode<'_>, f: &mut Fuel) -> Result<MathBox> {
        nested(f, |f| {
            use MathNode::*;
            let mut b = MathBox::default();
            match *n {
                Atom(g) => b = self.atom(g, f)?,
                Row(items) => {
                    for item in items {
                        b.place(self.layout(item, f)?, b.width, 0, f)?
                    }
                }
                Sup(a, h) => b = self.scripts(a, None, Some(h), f)?,
                Sub(a, l) => b = self.scripts(a, Some(l), None, f)?,
                SubSup(a, l, h) => b = self.scripts(a, Some(l), Some(h), f)?,
                Frac(a, d) => b = self.fraction(a, d, true, f)?,
                Stack(a, d) => b = self.fraction(a, d, false, f)?,
                Radical(n) => b = self.radical(None, n, f)?,
                Root(degree, n) => b = self.radical(Some(degree), n, f)?,
                Styled(style, n) => b = self.with(style).layout(n, f)?,
                LargeOp {
                    glyph,
                    lower,
                    upper,
                } => {
                    let op = if self.display() {
                        self.stretch(glyph, true, self.c(DisplayOperatorMinHeight), f)?
                    } else {
                        self.atom(glyph, f)?
                    };
                    let top = upper.map(|n| self.smaller().layout(n, f)).transpose()?;
                    let bottom = lower
                        .map(|n| self.smaller().cramped().layout(n, f))
                        .transpose()?;
                    let shift = op.italic / 2;
                    let width = op
                        .width
                        .max(top.as_ref().map_or(0, |a| a.width + 2 * shift.abs()))
                        .max(bottom.as_ref().map_or(0, |a| a.width + 2 * shift.abs()));
                    let center = self.c(AxisHeight) - (op.ascent - op.descent) / 2;
                    let (up, down) = (center + op.ascent, center - op.descent);
                    let x = (width - op.width) / 2;
                    b.width = width;
                    b.place(op, x, center, f)?;
                    if let Some(t) = top {
                        let y = up
                            + self
                                .c(UpperLimitBaselineRiseMin)
                                .max(self.c(UpperLimitGapMin) + t.descent);
                        let x = (width - t.width) / 2 + shift;
                        b.place(t, x, y, f)?
                    }
                    if let Some(d) = bottom {
                        let y = down
                            - self
                                .c(LowerLimitBaselineDropMin)
                                .max(self.c(LowerLimitGapMin) + d.ascent);
                        let x = (width - d.width) / 2 - shift;
                        b.place(d, x, y, f)?
                    }
                }
                Delimited(l, n, r) => {
                    let inner = self.layout(n, f)?;
                    let axis = self.c(AxisHeight);
                    let target = self
                        .c(DelimitedSubFormulaMinHeight)
                        .max(2 * (inner.ascent - axis).max(inner.descent + axis));
                    let left = self.stretch(l, true, target, f)?;
                    let right = self.stretch(r, true, target, f)?;
                    let y = axis - (left.ascent - left.descent) / 2;
                    b.place(left, 0, y, f)?;
                    b.place(inner, b.width, 0, f)?;
                    let y = axis - (right.ascent - right.descent) / 2;
                    b.place(right, b.width, y, f)?
                }
                Accent(n, id) => {
                    b = self.cramped().layout(n, f)?;
                    let accent = self.stretch(id, false, b.width, f)?;
                    let x = b.accent - accent.accent;
                    let y = (b.ascent - self.c(AccentBaseHeight)).max(0);
                    let original = (b.width, b.accent, b.italic);
                    b.place(accent, x, y, f)?;
                    (b.width, b.accent, b.italic) = original
                }
                Matrix(rows) => b = self.matrix(rows, f)?,
            }
            b.check()?;
            Ok(b)
        })
    }
}

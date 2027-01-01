//! The box layout of the expression tree, after the TeX rules for math
//! styles, atom spacing, scripts, fractions, radicals and delimiters.

use super::boxes::{Elem, Font, LayoutBox};
use super::metrics::{MathFont, MathMetrics};
use super::{metrics, shapes};
use crate::render::{self, Unsupported};
use crate::tree::{Alphabet, Class, Exp, Mark};

mod fences;
mod style;

use style::{Atom, Ctx, Level, atom, gap, single_letter, space_width, variant_font};

/// The largest number of SVG primitives in one formula.
pub(super) const MAX_ELEMS: usize = 16_384;

/// Places boxes side by side with the TeX spaces between the atoms. `lead`
/// is the atom before the first item, if any.
fn join(
    items: &[Exp],
    classes: &[Class],
    boxes: Vec<LayoutBox>,
    lead: Option<Atom>,
    ctx: Ctx,
) -> LayoutBox {
    let atoms = items
        .iter()
        .zip(classes)
        .zip(boxes)
        .map(|((exp, class), b)| (atom(exp, *class), b));
    join_atoms(atoms, lead, ctx)
}

fn join_atoms(
    atoms: impl IntoIterator<Item = (Option<Atom>, LayoutBox)>,
    lead: Option<Atom>,
    ctx: Ctx,
) -> LayoutBox {
    let mut out = LayoutBox::default();
    let mut prev = lead;
    for (atom, b) in atoms {
        if let (Some(left), Some(right)) = (prev, atom) {
            out.width += gap(left, right, ctx);
        }
        prev = atom;
        append(&mut out, b);
    }
    out
}

pub(super) fn is_rtl_char(c: char) -> bool {
    matches!(
        u32::from(c),
        0x0590..=0x08FF
            | 0xFB1D..=0xFDFF
            | 0xFE70..=0xFEFF
            | 0x10800..=0x10FFF
            | 0x1E800..=0x1EFFF
    )
}

pub(super) fn first_strong_is_rtl(text: &str) -> bool {
    for c in text.chars() {
        if is_rtl_char(c) {
            return true;
        }
        if c.is_alphabetic() {
            return false;
        }
    }
    false
}

#[cfg(test)]
std::thread_local! {
    static BIDI_INSPECTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_bidi_inspections() -> usize {
    BIDI_INSPECTIONS.with(|count| count.replace(0))
}

fn bidi_run_text(exp: &Exp, styled: bool) -> Option<(&str, bool)> {
    #[cfg(test)]
    BIDI_INSPECTIONS.with(|count| count.set(count.get() + 1));
    match exp {
        Exp::Sym(Class::Ident | Class::Ord | Class::IdentUpright, text) => {
            let rtl = !text.is_ascii() && text.chars().any(is_rtl_char);
            (rtl || styled || !single_letter(text)).then_some((text.as_str(), rtl))
        }
        Exp::Num(text) => Some((text.as_str(), false)),
        _ => None,
    }
}

/// Appends `b` at the end of `out` with no space.
fn append(out: &mut LayoutBox, b: LayoutBox) {
    let x = out.width;
    out.ascent = out.ascent.max(b.ascent);
    out.descent = out.descent.max(b.descent);
    out.width += b.width;
    out.put(b, x, 0.0);
}

/// Attaches scripts at the side of a base.
fn attach(
    base: LayoutBox,
    sub: Option<LayoutBox>,
    sup: Option<LayoutBox>,
    simple: bool,
    integral: bool,
    ctx: Ctx,
) -> LayoutBox {
    let s = ctx.s();
    let mut sup_shift = 0.0;
    if let Some(sup) = &sup {
        let drop = if simple { 0.0 } else { base.ascent - 0.27 * s };
        let least = if ctx.level == Level::Display {
            0.413
        } else {
            0.363
        };
        sup_shift = drop.max(least * s).max(sup.descent + 0.108 * s);
    }
    let mut sub_shift = 0.0;
    if let Some(sub) = &sub {
        let drop = if simple { 0.0 } else { base.descent + 0.05 * s };
        sub_shift = match &sup {
            Some(sup) => {
                let shift = drop.max(0.247 * s);
                // Keep a gap of 4 rule widths between the two scripts.
                let gap = (sup_shift - sup.descent) - (sub.ascent - shift);
                shift + (0.16 * s - gap).max(0.0)
            }
            None => drop.max(0.15 * s).max(sub.ascent - 0.344 * s),
        };
    }
    let x = base.width;
    // A subscript tucks under the slant of an integral sign.
    let sub_x = if integral { x - 0.3 * base.width } else { x };
    let after = 0.05 * s;
    let italic = matches!(
        base.elems.last(),
        Some(Elem::Text {
            math_font: MathFont::Italic | MathFont::BoldItalic,
            ..
        })
    );
    let italic_correction = 0.2125 * base.ascent.min(s);
    let sup_x = if italic { x + italic_correction } else { x };
    let mut out = LayoutBox {
        width: base.width,
        ascent: base.ascent,
        descent: base.descent,
        elems: Vec::new(),
    };
    out.put(base, 0.0, 0.0);
    if let Some(sup) = sup {
        out.width = out.width.max(sup_x + sup.width + after);
        out.ascent = out.ascent.max(sup_shift + sup.ascent);
        out.descent = out.descent.max(sup.descent - sup_shift);
        out.put(sup, sup_x, -sup_shift);
    }
    if let Some(sub) = sub {
        out.width = out.width.max(sub_x + sub.width + after);
        out.ascent = out.ascent.max(sub.ascent - sub_shift);
        out.descent = out.descent.max(sub_shift + sub.descent);
        out.put(sub, sub_x, sub_shift);
    }
    out
}

/// Centres `over` above and `under` below a base.
fn stack_boxes(
    base: LayoutBox,
    under: Option<LayoutBox>,
    over: Option<LayoutBox>,
    s: f64,
) -> LayoutBox {
    let gap = 0.12 * s;
    let extra = 0.05 * s;
    let width = [Some(&base), under.as_ref(), over.as_ref()]
        .into_iter()
        .flatten()
        .map(|b| b.width)
        .fold(0.0, f64::max);
    let mut out = LayoutBox {
        width,
        ascent: base.ascent,
        descent: base.descent,
        elems: Vec::new(),
    };
    if let Some(over) = over {
        let y = -(base.ascent + gap + over.descent);
        out.ascent = over.ascent - y + extra;
        let x = (width - over.width) / 2.0;
        out.put(over, x, y);
    }
    if let Some(under) = under {
        let y = base.descent + gap + under.ascent;
        out.descent = y + under.descent + extra;
        let x = (width - under.width) / 2.0;
        out.put(under, x, y);
    }
    let x = (width - base.width) / 2.0;
    out.put(base, x, 0.0);
    out
}

/// The layout engine: the primitive count, the depth limit, and the metrics provider.
pub(super) struct Layout<'a> {
    elems: usize,
    max_depth: usize,
    metrics: &'a dyn MathMetrics,
}

impl<'a> Layout<'a> {
    pub(super) fn new(max_depth: usize, metrics: &'a dyn MathMetrics) -> Self {
        Layout {
            elems: 0,
            max_depth,
            metrics,
        }
    }

    /// Lays out a formula in display or text style.
    pub(super) fn formula(
        &mut self,
        items: &[Exp],
        display: bool,
    ) -> Result<LayoutBox, Unsupported> {
        let level = if display { Level::Display } else { Level::Text };
        let ctx = Ctx {
            level,
            alphabet: None,
            depth: 0,
        };
        self.list(items, ctx)
    }

    /// Counts `n` new primitives against the limit.
    fn emit(&mut self, n: usize) -> Result<(), Unsupported> {
        self.elems = self.elems.saturating_add(n);
        if self.elems > MAX_ELEMS {
            Err(Unsupported)
        } else {
            Ok(())
        }
    }

    fn list(&mut self, items: &[Exp], ctx: Ctx) -> Result<LayoutBox, Unsupported> {
        self.list_after(items, None, ctx)
    }

    /// Lays out a list after an atom `lead` that is not in the list.
    fn list_after(
        &mut self,
        items: &[Exp],
        lead: Option<Atom>,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let classes = render::classes(items);
        let mut parts = Vec::with_capacity(items.len());
        let styled = ctx.alphabet.is_some();
        let mut i = 0;
        while i < items.len() {
            let mut end = i;
            let mut any_rtl = false;
            while let Some((_, rtl)) = items.get(end).and_then(|e| bidi_run_text(e, styled)) {
                any_rtl |= rtl;
                end += 1;
            }
            if any_rtl && end - i >= 2 {
                let mut merged = String::new();
                for item in &items[i..end] {
                    if let Some((text, _)) = bidi_run_text(item, styled) {
                        merged.push_str(text);
                    }
                }
                let other = ctx.alphabet.map(Alphabet::other);
                let b = self.glyph(&merged, other, false, ctx.s())?;
                parts.push((Some(Atom::Ord), b));
                i = end;
                continue;
            }
            let stop = end.max(i + 1);
            for k in i..stop {
                let b = self.exp(&items[k], classes[k], ctx)?;
                parts.push((atom(&items[k], classes[k]), b));
            }
            i = stop;
        }
        Ok(join_atoms(parts, lead, ctx))
    }

    /// Lays out one item. `class` is its class in the list around it.
    fn exp(&mut self, exp: &Exp, class: Class, ctx: Ctx) -> Result<LayoutBox, Unsupported> {
        if ctx.depth >= self.max_depth {
            return Err(Unsupported);
        }
        let ctx = Ctx {
            depth: ctx.depth + 1,
            ..ctx
        };
        let other = ctx.alphabet.map(Alphabet::other);
        match exp {
            Exp::Num(n) => self.glyph(n, other, false, ctx.s()),
            Exp::Sym(sym, text) => self.sym(*sym, class, text, ctx),
            Exp::Group(items) | Exp::PaddedText(items) => self.list(items, ctx),
            Exp::Scripts {
                base,
                sub,
                sup,
                limits,
            } => self.scripts(base, sub.as_deref(), sup.as_deref(), *limits, ctx),
            Exp::Frac { num, den, line } => self.fraction(num, den, *line, ctx),
            Exp::Sqrt(body) => self.radical(body, None, ctx),
            Exp::Root(body, index) => self.radical(body, Some(index), ctx),
            Exp::Fenced { open, body, close } => {
                self.fenced(open.as_deref(), body, close.as_deref(), ctx)
            }
            Exp::Middle(text) => self.delimiter(text, 0.0, ctx),
            Exp::Accent { body, mark } => self.accent(body, mark, ctx),
            Exp::Stack { base, under, over } => {
                self.stack(base, under.as_deref(), over.as_deref(), ctx)
            }
            Exp::Space(space) => Ok(LayoutBox::space(space_width(&space.width) * ctx.s())),
            Exp::Text(style, text) => self.text(*style, text, ctx),
            Exp::Styled(alphabet, items) => {
                let effective = ctx.alphabet.map_or(*alphabet, |outer| {
                    crate::render::compose_style(outer, *alphabet)
                });
                self.list(
                    items,
                    Ctx {
                        alphabet: Some(effective),
                        ..ctx
                    },
                )
            }
            Exp::Limits(base) => self.exp(base, class, ctx),
            Exp::Sized(percent, delimiter) => self.sized(percent, delimiter, ctx),
            Exp::Display(on, body) => {
                let level = if *on { Level::Display } else { Level::Text };
                self.exp(body, class, ctx.at(level))
            }
            Exp::Enclose(notation, body) => self.enclose(notation, body, ctx),
            Exp::Phantom(body) => {
                let shape = self.exp(body, Class::Ord, ctx)?;
                Ok(LayoutBox {
                    elems: Vec::new(),
                    ..shape
                })
            }
            Exp::Table { aligns, rows, .. } => self.table(aligns, rows, ctx),
        }
    }

    fn sym(
        &mut self,
        sym: Class,
        class: Class,
        text: &str,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        let ident = ctx.alphabet.map(Alphabet::ident);
        let other = ctx.alphabet.map(Alphabet::other);
        match sym {
            Class::Ident => self.glyph(text, ident, text.chars().count() == 1, s),
            Class::Ord => self.glyph(text, ident, single_letter(text), s),
            Class::Bin if class == Class::Ord => self.glyph(text, ident, false, s),
            Class::Text => self.text(None, text, ctx),
            Class::Op if metrics::is_large_op(text) => self.large_op(text, other, ctx),
            Class::IdentUpright
            | Class::Func
            | Class::FuncLimits
            | Class::Bin
            | Class::Rel
            | Class::Punct
            | Class::Op
            | Class::Open
            | Class::Close => self.glyph(text, other, false, s),
        }
    }

    /// A glyph run. With no `variant`, `italic` selects the slant.
    fn glyph(
        &mut self,
        text: &str,
        variant: Option<&str>,
        italic: bool,
        size: f64,
    ) -> Result<LayoutBox, Unsupported> {
        let (font, math_font, pairs) = match variant {
            Some(variant) => variant_font(variant),
            None => (
                Font {
                    italic,
                    ..Font::default()
                },
                if italic {
                    MathFont::Italic
                } else {
                    MathFont::Roman
                },
                &[][..],
            ),
        };
        let rendered: String = text
            .chars()
            .map(|c| render::variant_char(pairs, c))
            .collect();
        let m = self.measure_glyph_run(text, &rendered, math_font, size);
        let mut out = LayoutBox {
            width: m.width,
            ascent: m.ascent,
            descent: m.descent,
            elems: Vec::new(),
        };
        if !rendered.is_empty() {
            self.emit(1)?;
            out.elems.push(Elem::Text {
                x: m.width / 2.0,
                y: 0.0,
                width: m.width,
                size,
                stretch: 1.0,
                font,
                math_font,
                text: rendered,
            });
        }
        Ok(out)
    }

    /// Measures a glyph run, keeping pre-mapping heuristic spacing for
    /// [`metrics::EstimatedMetrics`] (for example `\mathbb{i}` stays `0.32` em
    /// instead of falling into the `0.72` em U+1D400..U+1D7FF bucket) while
    /// passing the mapped Unicode characters to font-backed [`MathMetrics`].
    fn measure_glyph_run(
        &self,
        source: &str,
        rendered: &str,
        math_font: MathFont,
        size: f64,
    ) -> metrics::GlyphMetrics {
        let measured = self.metrics.measure(math_font, rendered, size);
        if rendered != source
            && measured == metrics::EstimatedMetrics.measure(math_font, rendered, size)
        {
            self.metrics.measure(math_font, source, size)
        } else {
            measured
        }
    }

    fn text(
        &mut self,
        style: Option<Alphabet>,
        text: &str,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let variant = style.or(ctx.alphabet).map_or("normal", Alphabet::other);
        self.glyph(text, Some(variant), false, ctx.s())
    }

    /// A large operator, larger in display style and centred on the axis.
    fn large_op(
        &mut self,
        text: &str,
        variant: Option<&str>,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        let size = if ctx.level == Level::Display {
            1.4 * s
        } else {
            s
        };
        let glyph = self.glyph(text, variant, false, size)?;
        let shift = (glyph.ascent - glyph.descent) / 2.0 - ctx.axis();
        let mut out = LayoutBox {
            width: glyph.width,
            ascent: glyph.ascent - shift,
            descent: glyph.descent + shift,
            elems: Vec::new(),
        };
        out.put(glyph, 0.0, shift);
        Ok(out)
    }

    fn scripts(
        &mut self,
        base: &Exp,
        sub: Option<&Exp>,
        sup: Option<&Exp>,
        limits: Option<bool>,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let braces = matches!(base, Exp::Accent { mark, .. } if matches!(mark.mathml, "\u{23de}" | "\u{23df}"));
        let limits =
            limits.unwrap_or(braces || (ctx.level == Level::Display && render::has_limits(base)));
        let base_box = self.exp(base, Class::Ord, ctx)?;
        let script = ctx.at(ctx.level.script());
        let sub = sub.map(|e| self.exp(e, Class::Ord, script)).transpose()?;
        let sup = sup.map(|e| self.exp(e, Class::Ord, script)).transpose()?;
        if limits {
            return Ok(stack_boxes(base_box, sub, sup, ctx.s()));
        }
        let simple = match base {
            Exp::Num(_) => true,
            Exp::Sym(_, text) => !metrics::is_large_op(text),
            _ => false,
        };
        let integral = matches!(base, Exp::Sym(_, text) if metrics::is_integral(text));
        Ok(attach(base_box, sub, sup, simple, integral, ctx))
    }

    fn fraction(
        &mut self,
        num: &Exp,
        den: &Exp,
        line: bool,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        let inner = ctx.at(ctx.level.fraction());
        let num = self.exp(num, Class::Ord, inner)?;
        let den = self.exp(den, Class::Ord, inner)?;
        let display = ctx.level == Level::Display;
        let thickness = if line { shapes::rule(s) } else { 0.0 };
        let clear = match (line, display) {
            (true, true) => 0.15,
            (true, false) => 0.08,
            (false, true) => 0.3,
            (false, false) => 0.15,
        } * s;
        // The least shifts of TeX for the two parts.
        let (num_least, den_least) = if display {
            (0.677, 0.686)
        } else {
            (0.394, 0.345)
        };
        let pad = 0.1 * s;
        let width = num.width.max(den.width) + 2.0 * pad;
        let bar = -ctx.axis();
        let num_y = (bar - thickness / 2.0 - clear - num.descent).min(-num_least * s);
        let den_y = (bar + thickness / 2.0 + clear + den.ascent).max(den_least * s);
        let mut out = LayoutBox {
            width,
            ascent: num.ascent - num_y,
            descent: den_y + den.descent,
            elems: Vec::new(),
        };
        if line {
            self.emit(1)?;
            out.elems.push(Elem::Line {
                x1: pad,
                y1: bar,
                x2: width - pad,
                y2: bar,
                stroke: thickness,
            });
        }
        let (num_x, den_x) = ((width - num.width) / 2.0, (width - den.width) / 2.0);
        out.put(num, num_x, num_y);
        out.put(den, den_x, den_y);
        Ok(out)
    }

    fn radical(
        &mut self,
        body: &Exp,
        index: Option<&Exp>,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        let body = self.exp(body, Class::Ord, ctx)?;
        let index = index
            .map(|e| self.exp(e, Class::Ord, ctx.at(Level::ScriptScript)))
            .transpose()?;
        let t = shapes::rule(s);
        let clear = if ctx.level == Level::Display {
            0.15
        } else {
            0.1
        } * s;
        let top = -(body.ascent + clear + t / 2.0);
        let bottom = body.descent + 0.05 * s;
        let height = bottom - top;
        let sign = (0.45 * s + 0.08 * height).min(1.0 * s);
        let pad = 0.05 * s;
        let mut ascent = -top + t / 2.0 + 0.05 * s;
        let mut x0 = 0.0;
        let mut index_at = None;
        if let Some(index) = &index {
            let anchor = 0.55 * sign;
            x0 = (index.width - anchor).max(0.0);
            let y = bottom - 0.6 * height - index.descent;
            ascent = ascent.max(index.ascent - y);
            index_at = Some((x0 + anchor - index.width, y));
        }
        self.emit(1)?;
        let mut out = LayoutBox {
            width: x0 + sign + body.width + pad,
            ascent,
            descent: body.descent.max(bottom + t),
            elems: vec![shapes::radical(sign, body.width + pad, top, bottom, s)],
        };
        for elem in &mut out.elems {
            elem.shift(x0, 0.0);
        }
        out.put(body, x0 + sign, 0.0);
        if let (Some(index), Some((x, y))) = (index, index_at) {
            out.put(index, x, y);
        }
        Ok(out)
    }

    fn accent(&mut self, body: &Exp, mark: &Mark, ctx: Ctx) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        let italic = ctx.alphabet.is_none()
            && matches!(body, Exp::Sym(Class::Ident, text) if text.chars().count() == 1);
        // The mark of a slanted letter sits a little to the right.
        let (skew, correction) = if italic {
            (0.06 * s, 0.04 * s)
        } else {
            (0.0, 0.0)
        };
        let body = self.exp(body, Class::Ord, ctx)?;
        let under =
            mark.under || weavon_ast::is_name!(mark.mathml, "\u{20ee}" | "\u{20ef}" | "\u{330}");
        let shape = match shapes::accent(mark.mathml, body.width - correction, s) {
            Some(shape) => {
                self.emit(shape.elems.len())?;
                if under { shape.flip() } else { shape }
            }
            None => self.glyph(mark.mathml, None, false, s)?,
        };
        let clear = 0.06 * s;
        let width = body.width.max(shape.width);
        let body_x = (width - body.width) / 2.0;
        let shape_x = body_x + (body.width - correction) / 2.0 + skew - shape.width / 2.0;
        let mut out = LayoutBox {
            width,
            ascent: body.ascent,
            descent: body.descent,
            elems: Vec::new(),
        };
        if under {
            let y = body.descent + clear + shape.ascent;
            out.descent = y + shape.descent;
            out.put(shape, shape_x, y);
        } else {
            let y = -(body.ascent + clear + shape.descent);
            out.ascent = shape.ascent - y;
            out.put(shape, shape_x, y);
        }
        out.put(body, body_x, 0.0);
        Ok(out)
    }

    fn stack(
        &mut self,
        base: &Exp,
        under: Option<&Exp>,
        over: Option<&Exp>,
        ctx: Ctx,
    ) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        let script = ctx.at(ctx.level.script());
        let under = under.map(|e| self.exp(e, Class::Ord, script)).transpose()?;
        let over = over.map(|e| self.exp(e, Class::Ord, script)).transpose()?;
        let arrow = match base {
            Exp::Sym(_, text) if text == "\u{2192}" => Some(true),
            Exp::Sym(_, text) if text == "\u{2190}" => Some(false),
            _ => None,
        };
        let base = match arrow {
            // An arrow with a label grows to the width of the label.
            Some(right) if under.is_some() || over.is_some() => {
                let label = [under.as_ref(), over.as_ref()]
                    .into_iter()
                    .flatten()
                    .map(|b| b.width)
                    .fold(0.0, f64::max);
                let shape = shapes::arrow((label + 0.5 * s).max(s), right, s);
                self.emit(shape.elems.len())?;
                shape
            }
            _ => self.exp(base, Class::Ord, ctx)?,
        };
        Ok(stack_boxes(base, under, over, s))
    }

    fn enclose(&mut self, notation: &str, body: &Exp, ctx: Ctx) -> Result<LayoutBox, Unsupported> {
        let s = ctx.s();
        let body = self.exp(body, Class::Ord, ctx)?;
        let boxed = notation.split_whitespace().any(|n| n == "box");
        let t = shapes::rule(s);
        let inset = if boxed { 0.15 * s } else { 0.05 * s } + t;
        let width = body.width + 2.0 * inset;
        let ascent = body.ascent + inset;
        let descent = body.descent + inset;
        let mut out = LayoutBox {
            width,
            ascent,
            descent,
            elems: Vec::new(),
        };
        let (left, right, top, bottom) = (
            t / 2.0,
            width - t / 2.0,
            -ascent + t / 2.0,
            descent - t / 2.0,
        );
        for name in notation.split_whitespace() {
            let elem = weavon_ast::match_name! { name,
                "box" => Elem::Rect {
                    x: left,
                    y: top,
                    width: right - left,
                    height: bottom - top,
                    stroke: t,
                },
                "updiagonalstrike" => Elem::Line {
                    x1: left,
                    y1: bottom,
                    x2: right,
                    y2: top,
                    stroke: t,
                },
                "downdiagonalstrike" => Elem::Line {
                    x1: left,
                    y1: top,
                    x2: right,
                    y2: bottom,
                    stroke: t,
                },
                _ => continue,
            };
            self.emit(1)?;
            out.elems.push(elem);
        }
        out.put(body, inset, 0.0);
        Ok(out)
    }
}

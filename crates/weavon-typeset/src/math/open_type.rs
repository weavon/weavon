//! Formula layout with the `MATH` table of a font.
//!
//! The rules come from the OpenType `MATH` table specification and from
//! MathML Core. The spaces between the symbols are the spaces of TeX.

use weavon_ast::slicing::SliceExt as _;
use weavon_font::{Face, GlyphId, MathConstants, MathCorner, MathStretch, MathTable};
use weavon_math::layout::{MathFont, MathMetrics as _};

use super::FaceMetrics;
use super::glyphs::Target;
use super::symbols::{Class, Mark, class_of, italic, mark, source, space};
use super::tree::{Align, Cell, Enclosure, Form, Node, Operator, OperatorSize};
use crate::font::Fonts;

/// One positioned piece of a formula. The lengths are in em, and the block
/// axis goes up.
#[derive(Clone, Debug)]
pub(super) struct Item {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) ink: Ink,
}

#[derive(Clone, Debug)]
pub(super) enum Ink {
    Glyphs {
        size: f64,
        glyphs: Vec<(GlyphId, char)>,
    },
    Assembly {
        size: f64,
        symbol: char,
        parts: Vec<(f64, f64, GlyphId)>,
    },
    Text {
        size: f64,
        text: String,
    },
    Rule {
        width: f64,
        height: f64,
    },
    Line {
        to: (f64, f64),
        width: f64,
    },
}

/// A laid-out part of a formula with its origin on the baseline.
#[derive(Clone, Debug, Default)]
pub(super) struct MathBox {
    pub(super) width: f64,
    pub(super) ascent: f64,
    pub(super) descent: f64,
    pub(super) items: Vec<Item>,
    pub(super) italics_correction: f64,
}

impl MathBox {
    pub(super) fn one(x: f64, y: f64, ink: Ink) -> Self {
        Self {
            items: vec![Item { x, y, ink }],
            ..Self::default()
        }
    }

    fn space(width: f64) -> Self {
        Self {
            width,
            ..Self::default()
        }
    }

    fn place(&mut self, other: Self, x: f64, y: f64) {
        self.ascent = self.ascent.max(other.ascent + y);
        self.descent = self.descent.max(other.descent - y);
        self.items.extend(other.items.into_iter().map(|item| Item {
            x: item.x + x,
            y: item.y + y,
            ..item
        }));
    }

    fn append(&mut self, other: Self) {
        let (x, width) = (self.width, other.width);
        self.place(other, x, 0.0);
        self.width += width;
    }

    fn raise(mut self, by: f64) -> Self {
        for item in &mut self.items {
            item.y += by;
        }
        self.ascent += by;
        self.descent -= by;
        self
    }

    fn height(&self) -> f64 {
        self.ascent + self.descent
    }

    fn nucleus(&self) -> Option<(GlyphId, f64)> {
        match self.items.as_slice() {
            [
                Item {
                    ink: Ink::Glyphs { size, glyphs },
                    ..
                },
            ] => match glyphs.as_slice() {
                [(glyph, _)] => Some((*glyph, *size)),
                _ => None,
            },
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Style {
    display: bool,
    level: u8,
    cramped: bool,
}

impl Style {
    fn inline(self) -> Self {
        Self {
            display: false,
            ..self
        }
    }

    fn script(self) -> Self {
        Self {
            display: false,
            level: (self.level + 1).min(2),
            ..self
        }
    }

    fn cramped(self) -> Self {
        Self {
            cramped: true,
            ..self
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Over,
    Under,
}

pub(super) struct Engine<'a> {
    fonts: &'a Fonts,
    pub(super) face: Face<'a>,
    pub(super) table: MathTable<'a>,
    constants: MathConstants,
    pub(super) units_per_em: f64,
}

impl<'a> Engine<'a> {
    pub(super) fn new(fonts: &'a Fonts) -> Option<Self> {
        let face = fonts.math_face()?;
        let table = face.math().ok()??;
        Some(Self {
            fonts,
            face,
            constants: *table.constants()?,
            table,
            units_per_em: f64::from(face.units_per_em().max(1)),
        })
    }

    pub(super) fn formula(&self, node: &Node, display: bool) -> Option<MathBox> {
        let style = Style {
            display,
            level: 0,
            cramped: false,
        };
        self.node(node, style)
    }

    fn size(&self, style: Style) -> f64 {
        let percent = match style.level {
            0 => return 1.0,
            1 => self.constants.script_percent_scale_down,
            _ => self.constants.script_script_percent_scale_down,
        };
        f64::from(percent.clamp(20, 100)) / 100.0
    }

    fn em(&self, value: i16, style: Style) -> f64 {
        f64::from(value) / self.units_per_em * self.size(style)
    }

    fn axis(&self, style: Style) -> f64 {
        self.em(self.constants.axis_height, style)
    }

    fn node(&self, node: &Node, style: Style) -> Option<MathBox> {
        match node {
            Node::Row(nodes) => self.row(nodes, style),
            Node::Identifier { text, italic: true } => {
                let c = text.chars().next()?;
                self.characters(&[(italic(c), c), (c, c)], style)
            }
            Node::Identifier { text, .. } | Node::Number(text) => self.word(text, style),
            Node::Text(text) if text.chars().any(|c| c >= '\u{1D400}') => self.word(text, style),
            Node::Text(text) => Some(self.body_text(text, style)),
            Node::Operator(operator) => self.operator(operator, None, style),
            Node::Space(width) => Some(MathBox::space(width * self.size(style))),
            Node::Fraction {
                numerator,
                denominator,
                bar,
            } => self.fraction(numerator, denominator, *bar, style),
            Node::Radical { body, degree } => self.radical(body, degree.as_deref(), style),
            Node::Scripts { base, sub, sup } => {
                self.scripts(base, sub.as_deref(), sup.as_deref(), style)
            }
            Node::Limits { base, under, over } => {
                self.limits(base, under.as_deref(), over.as_deref(), style)
            }
            Node::Styled { display, body } => {
                let level = if *display { 0 } else { style.level };
                let style = Style {
                    display: *display,
                    level,
                    ..style
                };
                self.node(body, style)
            }
            Node::Phantom(body) => {
                let mut out = self.node(body, style)?;
                out.items.clear();
                Some(out)
            }
            Node::Enclosed(enclosure, body) => self.enclosed(*enclosure, body, style),
            Node::Table(rows) => self.table(rows, style),
        }
    }

    fn optional(&self, node: Option<&Node>, style: Style) -> Option<Option<MathBox>> {
        match node {
            Some(node) => self.node(node, style).map(Some),
            None => Some(None),
        }
    }

    fn body_text(&self, text: &str, style: Style) -> MathBox {
        let size = self.size(style);
        let metrics = FaceMetrics(self.fonts).measure(MathFont::Roman, text, size);
        MathBox {
            width: metrics.width,
            ascent: metrics.ascent,
            descent: metrics.descent.max(0.0),
            ..MathBox::one(
                0.0,
                0.0,
                Ink::Text {
                    size,
                    text: text.to_owned(),
                },
            )
        }
    }

    fn word(&self, text: &str, style: Style) -> Option<MathBox> {
        if crate::layout::has_rtl(text) {
            return Some(self.body_text(text, style));
        }
        let mut out = MathBox::default();
        let mut run = Vec::new();
        let size = self.size(style);
        for c in text.chars() {
            let Some(glyph) = self.face.glyph(c) else {
                return Some(self.body_text(text, style));
            };
            let part = self.glyph(glyph, c, size);
            out.width += part.width;
            out.ascent = out.ascent.max(part.ascent);
            out.descent = out.descent.max(part.descent);
            out.italics_correction = part.italics_correction;
            run.push((glyph, source(c)));
        }
        out.items.push(Item {
            x: 0.0,
            y: 0.0,
            ink: Ink::Glyphs { size, glyphs: run },
        });
        Some(out)
    }

    /// Each choice is a character of the math face and the character that it
    /// stands for.
    fn characters(&self, choices: &[(char, char)], style: Style) -> Option<MathBox> {
        let size = self.size(style);
        let found = choices
            .iter()
            .find_map(|&(form, text)| Some(self.glyph(self.face.glyph(form)?, text, size)));
        found.map(from_baseline).or_else(|| {
            let (_, text) = choices.last()?;
            Some(self.body_text(text.encode_utf8(&mut [0; 4]), style))
        })
    }

    /// `fence` is the height above and below the axis that a fence of the row
    /// covers.
    fn operator(&self, operator: &Operator, fence: Option<f64>, style: Style) -> Option<MathBox> {
        let size = self.size(style);
        let symbol = operator.symbol;
        let height = match operator.size {
            OperatorSize::Fixed(height) => Some(height * size),
            OperatorSize::Fence => fence.map(|half| 2.0 * half),
            OperatorSize::Normal => None,
        };
        if let Some(height) = height {
            // The rule of TeX: a delimiter covers this part of the height, and
            // at most half an em stays uncovered.
            let target = (0.901 * height).max(height - 0.5 * size);
            if let Some(out) =
                self.stretched(symbol, MathStretch::Vertical, Target::AtLeast(target), size)
            {
                return Some(self.centered(out, style));
            }
        }
        if class_of(operator) == Class::Large {
            let least = f64::from(self.constants.display_operator_min_height) / self.units_per_em;
            let target = if style.display { least * size } else { 0.0 };
            if let Some(out) =
                self.stretched(symbol, MathStretch::Vertical, Target::Glyph(target), size)
            {
                return Some(self.centered(out, style));
            }
        }
        let star = [('\u{2217}', '*'), ('*', '*')];
        match symbol {
            '*' => self.characters(&star, style),
            c => self.characters(&[(c, c)], style),
        }
    }

    fn centered(&self, out: MathBox, style: Style) -> MathBox {
        let by = self.axis(style) - (out.ascent - out.descent) / 2.0;
        out.raise(by)
    }

    fn row(&self, nodes: &[Node], style: Style) -> Option<MathBox> {
        fn bidi_run_text(node: &Node) -> Option<(&str, bool)> {
            match node {
                Node::Identifier { text, italic } => {
                    let rtl = crate::layout::has_rtl(text);
                    (rtl || !italic).then_some((text.as_str(), rtl))
                }
                Node::Number(text) => Some((text.as_str(), false)),
                _ => None,
            }
        }
        let is_fence = |node: &Node| {
            matches!(
                node,
                Node::Operator(Operator {
                    size: OperatorSize::Fence,
                    ..
                })
            )
        };
        let mut parts: Vec<(Option<Class>, Option<MathBox>, Option<&Operator>)> =
            Vec::with_capacity(nodes.len());
        let axis = self.axis(style);
        let mut half = 0.0f64;
        let mut i = 0;
        while i < nodes.len() {
            let mut end = i;
            let mut any_rtl = false;
            while let Some((_, rtl)) = nodes.get(end).and_then(bidi_run_text) {
                any_rtl |= rtl;
                end += 1;
            }
            if any_rtl && end - i >= 2 {
                let mut merged = String::new();
                for node in &nodes[i..end] {
                    if let Some((text, _)) = bidi_run_text(node) {
                        merged.push_str(text);
                    }
                }
                let part = self.body_text(&merged, style);
                half = half.max(part.ascent - axis).max(part.descent + axis);
                parts.push((Some(Class::Ordinary), Some(part), None));
                i = end;
                continue;
            }
            let node = &nodes[i];
            i += 1;
            if is_fence(node) {
                let op = match node {
                    Node::Operator(op) => Some(op),
                    _ => None,
                };
                parts.push((node_class(node), None, op));
            } else {
                let part = self.node(node, style)?;
                half = half.max(part.ascent - axis).max(part.descent + axis);
                parts.push((node_class(node), Some(part), None));
            }
        }
        let mut out = MathBox::default();
        let mut before: Option<Class> = None;
        for (class, part, op) in parts {
            let part = match (part, op) {
                (Some(part), _) => part,
                (None, Some(operator)) => self.operator(operator, Some(half), style)?,
                (None, None) => continue,
            };
            if let Some(class) = class {
                if let Some(before) = before {
                    out.width += space(before, class, style.level > 0) * self.size(style);
                }
                before = Some(class);
            }
            // Only the last glyph keeps the room for its slant.
            out.italics_correction = part.italics_correction;
            out.append(part);
        }
        Some(out)
    }

    fn fraction(&self, top: &Node, bottom: &Node, bar: bool, style: Style) -> Option<MathBox> {
        let c = &self.constants;
        let inner = if style.display {
            style.inline()
        } else {
            style.script()
        };
        let top = self.node(top, inner)?;
        let bottom = self.node(bottom, inner.cramped())?;
        let axis = self.axis(style);
        let pick =
            |display: i16, text: i16| self.em(if style.display { display } else { text }, style);
        let mut up = if bar {
            pick(
                c.fraction_numerator_display_style_shift_up,
                c.fraction_numerator_shift_up,
            )
        } else {
            pick(c.stack_top_display_style_shift_up, c.stack_top_shift_up)
        };
        let mut down = if bar {
            pick(
                c.fraction_denominator_display_style_shift_down,
                c.fraction_denominator_shift_down,
            )
        } else {
            pick(
                c.stack_bottom_display_style_shift_down,
                c.stack_bottom_shift_down,
            )
        };
        let rule = self.em(c.fraction_rule_thickness, style);
        if bar {
            let above = pick(
                c.fraction_num_display_style_gap_min,
                c.fraction_numerator_gap_min,
            );
            let below = pick(
                c.fraction_denom_display_style_gap_min,
                c.fraction_denominator_gap_min,
            );
            up = up.max(axis + rule / 2.0 + above + top.descent);
            down = down.max(bottom.ascent + below + rule / 2.0 - axis);
        } else {
            let least = pick(c.stack_display_style_gap_min, c.stack_gap_min);
            let gap = (up - top.descent) - (bottom.ascent - down);
            let missing = (least - gap).max(0.0) / 2.0;
            up += missing;
            down += missing;
        }
        // TeX puts a space of 1.2 pt on each side of a fraction in 10 pt text.
        let side = if bar { 0.12 * self.size(style) } else { 0.0 };
        let inner = top.width.max(bottom.width);
        let mut out = MathBox::space(inner + 2.0 * side);
        let x = |part: &MathBox| side + (inner - part.width) / 2.0;
        let at = x(&top);
        out.place(top, at, up);
        if bar {
            out.items
                .push(rule_item(side, axis - rule / 2.0, inner, rule));
        }
        let at = x(&bottom);
        out.place(bottom, at, -down);
        Some(out)
    }

    fn radical(&self, body: &Node, degree: Option<&Node>, style: Style) -> Option<MathBox> {
        let c = &self.constants;
        let size = self.size(style);
        let body = self.node(body, style.cramped())?;
        let rule = self.em(c.radical_rule_thickness, style);
        let mut gap = self.em(
            if style.display {
                c.radical_display_style_vertical_gap
            } else {
                c.radical_vertical_gap
            },
            style,
        );
        let target = body.height() + gap + rule;
        let vertical = MathStretch::Vertical;
        let sign = self.stretched('\u{221A}', vertical, Target::AtLeast(target), size)?;
        gap += (sign.height() - target).max(0.0) / 2.0;
        let top = body.ascent + gap + rule;
        let sign = sign.clone().raise(top - sign.ascent);

        let mut out = MathBox::default();
        if let Some(degree) = degree {
            let small = Style { level: 2, ..style }.inline();
            let degree = self.node(degree, small)?;
            let before = self.em(c.radical_kern_before_degree, style).max(0.0);
            let after = self
                .em(c.radical_kern_after_degree, style)
                .max(-(before + degree.width));
            let raise = f64::from(c.radical_degree_bottom_raise_percent) / 100.0 * sign.height();
            let y = raise - sign.descent + degree.descent;
            out.width = before + degree.width + after;
            out.place(degree, before, y);
        }
        let width = body.width;
        out.append(sign);
        out.items
            .push(rule_item(out.width, top - rule, width, rule));
        out.append(body);
        out.ascent = out
            .ascent
            .max(top + self.em(c.radical_extra_ascender, style));
        Some(out)
    }

    /// `corners` are the corner of the base and the corner of the script, and
    /// `shift` is the distance that the script moves up.
    fn kern(
        &self,
        base: &MathBox,
        script: &MathBox,
        corners: (MathCorner, MathCorner),
        shift: f64,
    ) -> f64 {
        let (Some(base_glyph), Some(script_glyph)) = (base.nucleus(), script.nucleus()) else {
            return 0.0;
        };
        let value = |(glyph, size): (GlyphId, f64), corner, height: f64| {
            let unit = size / self.units_per_em;
            self.table.kern(glyph, corner).map_or(0.0, |kern| {
                f64::from(kern.value_at((height / unit) as i32)) * unit
            })
        };
        let at = |height: f64| {
            value(base_glyph, corners.0, height) + value(script_glyph, corners.1, height - shift)
        };
        if shift > 0.0 {
            at(shift - script.descent).min(at(base.ascent))
        } else {
            at(shift + script.ascent).min(at(-base.descent))
        }
    }

    fn scripts(
        &self,
        base_node: &Node,
        sub: Option<&Node>,
        sup: Option<&Node>,
        style: Style,
    ) -> Option<MathBox> {
        let c = &self.constants;
        let em = |value: i16| self.em(value, style);
        let base = self.node(base_node, style)?;
        // TeX moves the scripts of one letter by a constant distance. A tall
        // base moves them with its own height.
        let tall = base
            .nucleus()
            .is_none_or(|(glyph, _)| self.table.is_extended_shape(glyph))
            || node_class(base_node) == Some(Class::Large);
        let small = style.script();
        let sub = self.optional(sub, small.cramped())?;
        let prime = sup.and_then(|node| self.prime(node, style));
        let raised = prime.is_some();
        let sup = if raised {
            prime
        } else {
            self.optional(sup, small)?
        };

        let mut up = 0.0f64;
        if let Some(sup) = &sup
            && !raised
        {
            up = em(if style.cramped {
                c.superscript_shift_up_cramped
            } else {
                c.superscript_shift_up
            });
            up = up.max(sup.descent + em(c.superscript_bottom_min));
            if tall {
                up = up.max(base.ascent - em(c.superscript_baseline_drop_max));
            }
        }
        let mut down = 0.0f64;
        if let Some(sub) = &sub {
            down = em(c.subscript_shift_down).max(sub.ascent - em(c.subscript_top_max));
            if tall {
                down = down.max(base.descent + em(c.subscript_baseline_drop_min));
            }
            if let Some(sup) = &sup {
                let gap = (up - sup.descent) - (sub.ascent - down);
                let missing = (em(c.sub_superscript_gap_min) - gap).max(0.0);
                let room = em(c.superscript_bottom_max_with_subscript) - (up - sup.descent);
                let raise = if raised {
                    0.0
                } else {
                    missing.min(room.max(0.0))
                };
                up += raise;
                down += missing - raise;
            }
        }

        let large = node_class(base_node) == Some(Class::Large);
        let (sup_x, sub_x) = if large {
            (base.width, base.width - base.italics_correction)
        } else {
            (base.width + base.italics_correction, base.width)
        };
        let sup_x = sup.as_ref().map(|sup| {
            let corners = (MathCorner::TopRight, MathCorner::BottomLeft);
            sup_x + self.kern(&base, sup, corners, up)
        });
        let sub_x = sub.as_ref().map(|sub| {
            let corners = (MathCorner::BottomRight, MathCorner::TopLeft);
            sub_x + self.kern(&base, sub, corners, -down)
        });
        let mut out = base;
        out.italics_correction = 0.0;
        let mut end = out.width;
        for (script, x, y) in [(sub, sub_x, -down), (sup, sup_x, up)] {
            if let (Some(script), Some(x)) = (script, x) {
                end = end.max(x + script.width);
                out.place(script, x, y);
            }
        }
        out.width = end + em(c.space_after_script);
        Some(out)
    }

    /// Returns the primes of a superscript at the size of the base, when the
    /// math face draws them at the height of a superscript.
    fn prime(&self, node: &Node, style: Style) -> Option<MathBox> {
        let Node::Operator(operator) = node else {
            return None;
        };
        let symbol = operator.symbol;
        if !matches!(symbol, '\u{2032}'..='\u{2034}' | '\u{2057}') {
            return None;
        }
        let glyph = self.glyph(self.face.glyph(symbol)?, symbol, self.size(style));
        (glyph.descent < -0.2 * self.size(style)).then(|| from_baseline(glyph))
    }

    fn limits(
        &self,
        base: &Node,
        under: Option<&Node>,
        over: Option<&Node>,
        style: Style,
    ) -> Option<MathBox> {
        let c = &self.constants;
        let em = |value: i16| self.em(value, style);
        let size = self.size(style);
        let covers = |node: Option<&Node>, side| match node {
            Some(Node::Operator(operator)) if operator.accent => {
                mark(operator.symbol, side == Side::Under)
            }
            _ => None,
        };
        let (mark_under, mark_over) = (covers(under, Side::Under), covers(over, Side::Over));
        let small = style.script();
        let under = under.filter(|_| mark_under.is_none());
        let under = self.optional(under, small.cramped())?;
        let over = over.filter(|_| mark_over.is_none());
        let over = self.optional(over, small)?;

        let needed = [&under, &over]
            .into_iter()
            .flatten()
            .fold(0.0f64, |width, part| width.max(part.width));
        let arrow = match base {
            Node::Operator(operator) if needed > 0.0 && is_arrow(operator.symbol) => self
                .stretched(
                    operator.symbol,
                    MathStretch::Horizontal,
                    Target::AtLeast(needed + 0.6 * size),
                    size,
                ),
            _ => None,
        };
        let mut out = match arrow {
            Some(arrow) => from_baseline(arrow),
            None => self.node(
                base,
                if mark_over.is_some() {
                    style.cramped()
                } else {
                    style
                },
            )?,
        };
        if let Some(mark) = mark_over {
            out = self.marked(out, mark, Side::Over, style)?;
        }
        if let Some(mark) = mark_under {
            out = self.marked(out, mark, Side::Under, style)?;
        }
        let lean = if node_class(base) == Some(Class::Large) {
            out.italics_correction / 2.0
        } else {
            0.0
        };
        if let Some(over) = over {
            let gap = em(c.upper_limit_gap_min) + over.descent;
            let y = out.ascent + gap.max(em(c.upper_limit_baseline_rise_min));
            out = stacked(out, over, lean, y);
        }
        if let Some(under) = under {
            let gap = em(c.lower_limit_gap_min) + under.ascent;
            let y = out.descent + gap.max(em(c.lower_limit_baseline_drop_min));
            out = stacked(out, under, -lean, -y);
        }
        Some(out)
    }

    fn marked(&self, base: MathBox, mark: Mark, side: Side, style: Style) -> Option<MathBox> {
        let c = &self.constants;
        let em = |value: i16| self.em(value, style);
        let size = self.size(style);
        let nucleus = base.nucleus();
        let horizontal = MathStretch::Horizontal;
        match mark {
            Mark::Accent { symbol, text } if nucleus.is_some() || symbol != '\u{304}' => {
                let target = match nucleus {
                    Some(_) => Target::Glyph(0.0),
                    None if is_arrow(text) => Target::AtLeast(base.width),
                    None => Target::AtMost(base.width),
                };
                let accent = self.stretched(symbol, horizontal, target, size)?;
                let own = accent.nucleus();
                let accent = with_text(accent, text);
                let ink = |part: &MathBox| part.width / 2.0;
                let attachment = |glyph: Option<(GlyphId, f64)>| {
                    let (glyph, size) = glyph?;
                    let value = self.table.top_accent_attachment(glyph)?;
                    Some(f64::from(value) / self.units_per_em * size)
                };
                let center = |glyph: Option<(GlyphId, f64)>| {
                    let (glyph, size) = glyph?;
                    let bbox = self.face.ink_box(glyph)?;
                    let middle = f64::from(bbox.x_min) + f64::from(bbox.x_max);
                    Some(middle / 2.0 / self.units_per_em * size)
                };
                let base_x = attachment(nucleus)
                    .unwrap_or_else(|| ink(&base) + base.italics_correction / 2.0);
                let own_x = attachment(own)
                    .or_else(|| center(own))
                    .unwrap_or_else(|| ink(&accent));
                let y = match side {
                    Side::Over => (base.ascent - em(c.accent_base_height)).max(0.0),
                    Side::Under => -base.descent,
                };
                let mut out = base;
                out.place(accent, base_x - own_x, y);
                Some(out)
            }
            Mark::Accent { .. } | Mark::Bar => {
                let mut out = base;
                match side {
                    Side::Over => {
                        let rule = em(c.overbar_rule_thickness);
                        let y = out.ascent + em(c.overbar_vertical_gap);
                        out.items.push(rule_item(0.0, y, out.width, rule));
                        out.ascent = y + rule + em(c.overbar_extra_ascender);
                    }
                    Side::Under => {
                        let rule = em(c.underbar_rule_thickness);
                        let y = out.descent + em(c.underbar_vertical_gap) + rule;
                        out.items.push(rule_item(0.0, -y, out.width, rule));
                        out.descent = y + em(c.underbar_extra_descender);
                    }
                }
                Some(out)
            }
            Mark::Wide(symbol) => {
                let brace =
                    self.stretched(symbol, horizontal, Target::AtLeast(base.width), size)?;
                let y = match side {
                    Side::Over => base.ascent + em(c.stretch_stack_gap_above_min) + brace.descent,
                    Side::Under => {
                        -(base.descent + em(c.stretch_stack_gap_below_min) + brace.ascent)
                    }
                };
                Some(stacked(base, brace, 0.0, y))
            }
        }
    }

    fn enclosed(&self, enclosure: Enclosure, body: &Node, style: Style) -> Option<MathBox> {
        let size = self.size(style);
        let body = self.node(body, style)?;
        let line = 0.04 * size;
        let pad = if enclosure.frame { 0.3 * size } else { 0.0 };
        let mut out = MathBox::space(body.width + 2.0 * pad);
        let (width, ascent, descent) = (out.width, body.ascent + pad, body.descent + pad);
        out.place(body, pad, 0.0);
        (out.ascent, out.descent) = (ascent, descent);
        if enclosure.frame {
            let height = ascent + descent;
            for (x, y, width, height) in [
                (0.0, ascent - line, width, line),
                (0.0, -descent, width, line),
                (0.0, -descent, line, height),
                (width - line, -descent, line, height),
            ] {
                out.items.push(rule_item(x, y, width, height));
            }
        }
        for (drawn, from, to) in [
            (enclosure.rising, -descent, ascent),
            (enclosure.falling, ascent, -descent),
        ] {
            if drawn {
                out.items.push(Item {
                    x: 0.0,
                    y: from,
                    ink: Ink::Line {
                        to: (width, to),
                        width: line,
                    },
                });
            }
        }
        Some(out)
    }

    fn table(&self, rows: &[Vec<Cell>], style: Style) -> Option<MathBox> {
        let size = self.size(style);
        let paired = rows.iter().flatten().any(|cell| cell.paired);
        let inner = Style {
            display: paired,
            ..style
        };
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0.0f64; columns];
        let mut lines = Vec::with_capacity(rows.len());
        for row in rows {
            let mut line = Vec::with_capacity(row.len());
            for (cell, width) in row.iter().zip(&mut widths) {
                let mut part = self.row(&cell.body, inner)?;
                // The relation at the start of a right column has an empty
                // symbol before it.
                if paired
                    && cell.align == Align::Left
                    && let Some(class) = cell.body.first().and_then(node_class)
                {
                    let mut lead =
                        MathBox::space(space(Class::Ordinary, class, style.level > 0) * size);
                    lead.append(part);
                    part = lead;
                }
                *width = width.max(part.width);
                line.push((cell, part));
            }
            lines.push(line);
        }
        let mut lefts = Vec::with_capacity(columns);
        let mut total = 0.0;
        for (index, width) in widths.iter().enumerate() {
            if index > 0 && !(paired && index % 2 == 1) {
                total += size;
            }
            lefts.push(total);
            total += width;
        }

        let leading = self.em(self.constants.math_leading, style).max(0.0);
        let line_height = if paired { 1.5 } else { 1.2 } * size;
        let mut out = MathBox::space(total);
        let mut baseline = 0.0;
        let mut depth: Option<f64> = None;
        for line in lines {
            let (ascent, descent) = line
                .iter()
                .fold((0.7 * size, 0.3 * size), |(a, d), (_, part)| {
                    (a.max(part.ascent), d.max(part.descent))
                });
            if let Some(depth) = depth {
                baseline -= line_height.max(depth + leading + ascent);
            } else {
                out.ascent = ascent;
            }
            depth = Some(descent);
            for (index, (cell, part)) in line.into_iter().enumerate() {
                let room = widths.copy_at(index) - part.width;
                let shift = match cell.align {
                    Align::Left => 0.0,
                    Align::Center => room / 2.0,
                    Align::Right => room,
                };
                out.place(part, lefts.copy_at(index) + shift, baseline);
            }
            out.descent = out.descent.max(descent - baseline);
        }
        Some(self.centered(out, style))
    }
}

fn node_class(node: &Node) -> Option<Class> {
    Some(match node {
        Node::Space(_) => return None,
        Node::Operator(operator) => class_of(operator),
        Node::Identifier { text, .. } if text.chars().nth(1).is_some() => Class::Function,
        Node::Row(nodes) => match nodes.first() {
            Some(Node::Operator(Operator {
                size: OperatorSize::Fence,
                form: Some(Form::Prefix),
                ..
            })) => Class::Inner,
            _ => Class::Ordinary,
        },
        Node::Scripts { base, .. } | Node::Limits { base, .. } => return node_class(base),
        Node::Styled { body, .. } | Node::Phantom(body) => return node_class(body),
        Node::Identifier { .. }
        | Node::Number(_)
        | Node::Text(_)
        | Node::Fraction { .. }
        | Node::Radical { .. }
        | Node::Enclosed(..)
        | Node::Table(_) => Class::Ordinary,
    })
}

fn is_arrow(symbol: char) -> bool {
    matches!(
        symbol,
        '\u{20D0}' | '\u{20D1}' | '\u{20D6}' | '\u{20D7}' | '\u{20E1}' | '\u{20EC}'..='\u{20EF}'
            | '\u{2190}'..='\u{21FF}' | '\u{27F0}'..='\u{27FF}' | '\u{2900}'..='\u{297F}'
    )
}

fn from_baseline(mut out: MathBox) -> MathBox {
    out.ascent = out.ascent.max(0.0);
    out.descent = out.descent.max(0.0);
    out
}

fn with_text(mut out: MathBox, text: char) -> MathBox {
    for item in &mut out.items {
        match &mut item.ink {
            Ink::Glyphs { glyphs, .. } => glyphs.iter_mut().for_each(|(_, c)| *c = text),
            Ink::Assembly { symbol, .. } => *symbol = text,
            Ink::Text { .. } | Ink::Rule { .. } | Ink::Line { .. } => {}
        }
    }
    out
}

fn rule_item(x: f64, y: f64, width: f64, height: f64) -> Item {
    Item {
        x,
        y,
        ink: Ink::Rule { width, height },
    }
}

/// `lean` moves `script` to the end.
fn stacked(base: MathBox, script: MathBox, lean: f64, y: f64) -> MathBox {
    let middle = base.width / 2.0;
    let start = (middle + lean - script.width / 2.0).min(0.0);
    let end = (middle + lean + script.width / 2.0).max(base.width);
    let mut out = MathBox {
        width: end - start,
        italics_correction: base.italics_correction,
        ..MathBox::default()
    };
    let x = middle + lean - script.width / 2.0 - start;
    out.place(base, -start, 0.0);
    out.place(script, x, y);
    out
}

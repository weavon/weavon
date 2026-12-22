//! The layout of the parts of a formula, from the rules 9 to 19 of appendix G
//! of the TeXbook. The comments name these rules.

use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::fonts::{FontDimen, NULL_FONT, family_index};
use crate::node::{
    Atom, BoxKind, BoxNode, Delimiter, Field, Fraction, GlueKind, Glyph, KernKind, List, MathChar,
    Noad, Node, RUNNING, Rule, Style, StyleSize,
};
use crate::pack::BoxSpec;
use crate::primitives::{DimenParam, MathFont};
use crate::scaled::{Glue, Order, Scaled, UNITY};
use crate::store::Scalars;
use crate::tfm::{CharInfo, Pair, Tag};

/// The parameters of a font for symbols.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Symbol {
    XHeight = 5,
    Quad = 6,
    NumeratorDisplay = 8,
    Numerator,
    NumeratorNoRule,
    DenominatorDisplay,
    Denominator,
    SupDisplay,
    Sup,
    SupCramped,
    Sub,
    SubWithSup,
    SupDrop,
    SubDrop,
    DelimiterDisplay,
    Delimiter,
    Axis,
}

/// The parameters of a font for large characters.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Extension {
    RuleThickness = 8,
    LimitAboveGap,
    LimitBelowGap,
    LimitAbove,
    LimitBelow,
    LimitMargin,
}

pub(crate) const SYMBOL_FAMILY: u8 = 2;
pub(crate) const EXTENSION_FAMILY: u8 = 3;

/// A character of a math font.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Found {
    pub(crate) font: u16,
    pub(crate) code: u8,
    pub(crate) info: CharInfo,
}

pub(crate) fn rule(thickness: Scaled) -> Node {
    Node::Rule(Rule {
        width: RUNNING,
        height: thickness,
        depth: Scaled::ZERO,
    })
}

pub(crate) fn kern(size: Scaled) -> Node {
    Node::Kern(size, KernKind::Font)
}

pub(crate) fn abs(size: Scaled) -> Scaled {
    Scaled(size.0.saturating_abs())
}

impl Engine<'_> {
    pub(crate) fn math_font(&self, family: u8, size: StyleSize) -> u16 {
        let table = match size {
            StyleSize::Display | StyleSize::Text => MathFont::Text,
            StyleSize::Script => MathFont::Script,
            StyleSize::ScriptScript => MathFont::ScriptScript,
        };
        let index = family_index(table, u32::from(family));
        self.vars.scalar(Scalars::MathFont, index) as u16
    }

    pub(crate) fn symbol(&self, style: Style, parameter: Symbol) -> Scaled {
        self.font(self.math_font(SYMBOL_FAMILY, style.size))
            .dimen(parameter as usize)
    }

    pub(crate) fn extension(&self, style: Style, parameter: Extension) -> Scaled {
        self.font(self.math_font(EXTENSION_FAMILY, style.size))
            .dimen(parameter as usize)
    }

    pub(crate) fn math_quad(&self, size: StyleSize) -> Scaled {
        self.symbol(Style::new(size), Symbol::Quad)
    }

    pub(crate) fn math_unit(&self, style: Style) -> Scaled {
        Scaled(self.math_quad(style.size).0 / 18)
    }

    /// Finds the character of a field. A field whose character does not exist
    /// becomes empty.
    pub(crate) fn find_char(&mut self, field: &mut Field, style: Style) -> Run<Option<Found>> {
        let (Field::Char(ch) | Field::Text(ch)) = *field else {
            return Ok(None);
        };
        let font = self.math_font(ch.family, style.size);
        if let Some(info) = self.font(font).metrics.char(ch.code) {
            return Ok(Some(Found {
                font,
                code: ch.code,
                info,
            }));
        }
        if u32::from(font) == NULL_FONT {
            self.report(Problem::UndefinedFamily, ch.family.to_string())?;
        } else {
            self.report_missing_char(font, u32::from(ch.code))?;
        }
        *field = Field::Empty;
        Ok(None)
    }

    /// Makes a box of a field with no shift.
    pub(crate) fn clean_box(&mut self, field: Field, style: Style) -> Run<BoxNode> {
        let nodes = match field {
            Field::Empty => return Ok(BoxNode::empty(BoxKind::Horizontal)),
            Field::Box(boxed) => {
                let mut nodes = self.nodes();
                nodes.push(Node::Box(boxed))?;
                nodes
            }
            Field::List(list) => self.convert_formula(list, style, false)?,
            Field::Char(_) | Field::Text(_) => {
                let mut noad = Noad::new(Atom::Ord);
                noad.nucleus = field;
                let mut nodes = self.nodes();
                nodes.push(Node::Noad(self.hold(noad)?))?;
                let list = self.freeze(nodes)?;
                self.convert_formula(list, style, false)?
            }
        };
        let mut boxed = match &nodes[..] {
            [Node::Box(boxed)] if boxed.shift == Scaled::ZERO => boxed.clone().take(),
            _ => self.hpack(nodes, BoxSpec::Natural)?,
        };
        // The width of the box has the italic correction of its only
        // character, so the kern is not necessary.
        if let [Node::Char(_), Node::Kern(..)] = boxed.list.nodes() {
            let mut nodes = std::mem::take(&mut boxed.list).thaw(&self.meter)?;
            nodes.pop();
            boxed.list = self.freeze(nodes)?;
        }
        Ok(boxed)
    }

    /// Centers the contents of a box in a width.
    fn rebox(&mut self, mut boxed: BoxNode, width: Scaled) -> Run<BoxNode> {
        if boxed.width == width || boxed.list.is_empty() {
            boxed.width = width;
            return Ok(boxed);
        }
        let mut nodes = self.nodes();
        let centered = Glue {
            stretch: Scaled(UNITY as i32),
            stretch_order: Order::Fil,
            shrink: Scaled(UNITY as i32),
            shrink_order: Order::Fil,
            ..Glue::default()
        };
        nodes.push(Node::Glue(centered, GlueKind::Normal))?;
        if boxed.kind == BoxKind::Vertical {
            nodes.push(Node::Box(self.boxed(boxed)?))?;
        } else {
            self.charge(boxed.list.nodes().len())?;
            let old_width = boxed.width;
            let mut inner = boxed.list.thaw(&self.meter)?;
            if let [Node::Char(glyph)] = &inner[..] {
                let missing = old_width - self.char_info(*glyph).width;
                if missing != Scaled::ZERO {
                    inner.push(kern(missing))?;
                }
            }
            nodes.extend(inner.drain(..))?;
        }
        nodes.push(Node::Glue(centered, GlueKind::Normal))?;
        self.hpack(nodes, BoxSpec::To(width))
    }

    fn stacked(&mut self, stack: impl IntoIterator<Item = Node>) -> Run<List> {
        let mut nodes = self.nodes();
        nodes.extend(stack)?;
        self.freeze(nodes)
    }

    fn vpack_stack(&mut self, stack: impl IntoIterator<Item = Node>) -> Run<BoxNode> {
        let mut nodes = self.nodes();
        nodes.extend(stack)?;
        self.vpack(nodes, BoxSpec::Natural, Scaled::MAX)
    }

    /// Adds a rule above a box, with the space `gap` between them.
    pub(crate) fn with_rule_above(
        &mut self,
        boxed: BoxNode,
        gap: Scaled,
        thickness: Scaled,
    ) -> Run<BoxNode> {
        let boxed = Node::Box(self.boxed(boxed)?);
        self.vpack_stack([kern(thickness), rule(thickness), kern(gap), boxed])
    }

    /// Adds a rule below a box (rule 10).
    pub(crate) fn underlined(&mut self, boxed: BoxNode, style: Style) -> Run<Field> {
        let thickness = self.extension(style, Extension::RuleThickness);
        let height = boxed.height;
        let inner = Node::Box(self.boxed(boxed)?);
        let mut boxed = self.vpack_stack([inner, kern(thickness.times(3)), rule(thickness)])?;
        let size = boxed.height + boxed.depth + thickness;
        boxed.height = height;
        boxed.depth = size - height;
        Ok(Field::Box(self.boxed(boxed)?))
    }

    /// Rule 11.
    pub(crate) fn convert_radical(
        &mut self,
        delimiter: Delimiter,
        nucleus: Field,
        style: Style,
    ) -> Run<BoxNode> {
        let boxed = self.clean_box(nucleus, style.cramped())?;
        let thickness = self.extension(style, Extension::RuleThickness);
        let basis = match style.is_display() {
            true => self.symbol(style, Symbol::XHeight),
            false => thickness,
        };
        let mut gap = thickness + Scaled(abs(basis).0 / 4);
        let size = boxed.height + boxed.depth;
        let mut sign = self.delimiter_box(delimiter, style, size + gap + thickness)?;
        let rest = sign.depth - (size + gap);
        if rest > Scaled::ZERO {
            gap += rest.half();
        }
        sign.shift = -(boxed.height + gap);
        let boxed = self.with_rule_above(boxed, gap, sign.height)?;
        let mut nodes = self.nodes();
        nodes.push(Node::Box(self.boxed(sign)?))?;
        nodes.push(Node::Box(self.boxed(boxed)?))?;
        self.hpack(nodes, BoxSpec::Natural)
    }

    /// Rule 12.
    pub(crate) fn convert_accent(
        &mut self,
        accent: MathChar,
        noad: &mut Noad,
        style: Style,
    ) -> Run<()> {
        let mut accent = Field::Char(accent);
        let Some(accent) = self.find_char(&mut accent, style)? else {
            return Ok(());
        };
        let mut skew = Scaled::ZERO;
        if let Field::Char(_) = noad.nucleus
            && let Some(found) = self.find_char(&mut noad.nucleus, style)?
        {
            let font = self.font(found.font);
            if let Ok(skew_char) = u8::try_from(font.skew_char) {
                let (pair, read) = font.metrics.pair(Some(found.code), skew_char);
                if let Some(Pair::Kern(size)) = pair {
                    skew = size;
                }
                self.charge(read)?;
            }
        }
        let mut boxed = self.clean_box(noad.nucleus.clone(), style.cramped())?;
        let (width, height) = (boxed.width, boxed.height);
        let has_scripts = !noad.sub.is_empty() || !noad.sup.is_empty();
        if has_scripts && matches!(noad.nucleus, Field::Char(_)) {
            let mut inner = Noad::new(Atom::Ord);
            std::mem::swap(&mut inner.nucleus, &mut noad.nucleus);
            std::mem::swap(&mut inner.sub, &mut noad.sub);
            std::mem::swap(&mut inner.sup, &mut noad.sup);
            let inner = Node::Noad(self.hold(inner)?);
            let list = self.stacked([inner])?;
            boxed = self.clean_box(Field::List(list), style)?;
        }
        let stack = self.with_accent_above(boxed, accent, (width, height), skew)?;
        noad.nucleus = Field::Box(self.boxed(stack)?);
        Ok(())
    }

    /// Puts the largest form of an accent that is not wider than its nucleus
    /// above `boxed`. The nucleus has the size `width` and `height`, and
    /// `boxed` can also have its scripts.
    fn with_accent_above(
        &mut self,
        boxed: BoxNode,
        mut accent: Found,
        (width, height): (Scaled, Scaled),
        skew: Scaled,
    ) -> Run<BoxNode> {
        while let Tag::Larger(code) = accent.info.tag {
            self.charge(1)?;
            match self.font(accent.font).metrics.char(code) {
                Some(info) if info.width <= width => {
                    accent = Found {
                        code,
                        info,
                        ..accent
                    };
                }
                _ => break,
            }
        }
        let x_height = self.font(accent.font).text_dimen(FontDimen::XHeight);
        let overlap = height.min(x_height) + (boxed.height - height);
        let height = boxed.height;
        let mut top = self.char_box(accent)?;
        top.shift = skew + (width - top.width).half();
        top.width = Scaled::ZERO;
        let full_width = boxed.width;
        let top = Node::Box(self.boxed(top)?);
        let inner = Node::Box(self.boxed(boxed)?);
        let mut stack = self.vpack_stack([top, kern(-overlap), inner])?;
        stack.width = full_width;
        if stack.height < height {
            let missing = height - stack.height;
            let mut nodes = std::mem::take(&mut stack.list).thaw(&self.meter)?;
            nodes.reverse();
            nodes.push(kern(missing))?;
            nodes.reverse();
            stack.list = self.freeze(nodes)?;
            stack.height = height;
        }
        Ok(stack)
    }

    /// Makes the box of a large operator (rule 13). The second value is its
    /// italic correction.
    pub(crate) fn convert_operator(
        &mut self,
        noad: &mut Noad,
        has_limits: bool,
        style: Style,
    ) -> Run<(BoxNode, Scaled)> {
        let Field::Char(ch) = noad.nucleus else {
            let nucleus = std::mem::take(&mut noad.nucleus);
            return match (nucleus, has_limits) {
                (Field::Box(boxed), false) => Ok((boxed.take(), Scaled::ZERO)),
                (Field::List(list), false) => {
                    let nodes = self.convert_formula(list, style, false)?;
                    Ok((self.hpack(nodes, BoxSpec::Natural)?, Scaled::ZERO))
                }
                (nucleus, _) => Ok((self.clean_box(nucleus, style)?, Scaled::ZERO)),
            };
        };
        let mut correction = Scaled::ZERO;
        if let Some(found) = self.find_char(&mut noad.nucleus, style)? {
            correction = found.info.italic;
            if let Tag::Larger(code) = found.info.tag
                && style.is_display()
                && let Some(info) = self.font(found.font).metrics.char(code)
            {
                correction = info.italic;
                noad.nucleus = Field::Char(MathChar { code, ..ch });
            }
        }
        let mut boxed = self.clean_box(std::mem::take(&mut noad.nucleus), style)?;
        if !noad.sub.is_empty() && !has_limits {
            boxed.width -= correction;
        }
        boxed.shift = (boxed.height - boxed.depth).half() - self.symbol(style, Symbol::Axis);
        Ok((boxed, correction))
    }

    /// Puts limits above and below an operator (rule 13a).
    pub(crate) fn add_limits(
        &mut self,
        operator: BoxNode,
        above: Field,
        below: Field,
        correction: Scaled,
        style: Style,
    ) -> Run<BoxNode> {
        let (has_above, has_below) = (!above.is_empty(), !below.is_empty());
        let above = self.clean_box(above, style.superscript())?;
        let operator = match operator.shift {
            Scaled::ZERO => operator,
            _ => {
                let mut nodes = self.nodes();
                nodes.push(Node::Box(self.boxed(operator)?))?;
                self.hpack(nodes, BoxSpec::Natural)?
            }
        };
        let below = self.clean_box(below, style.subscript())?;
        let width = operator.width.max(above.width).max(below.width);
        let mut above = self.rebox(above, width)?;
        let operator = self.rebox(operator, width)?;
        let mut below = self.rebox(below, width)?;
        above.shift = correction.half();
        below.shift = -above.shift;
        let gap = |engine: &Self, least, size, edge| {
            let size = engine.extension(style, size) - edge;
            size.max(engine.extension(style, least))
        };
        let margin = self.extension(style, Extension::LimitMargin);
        let mut boxed = BoxNode {
            width,
            height: operator.height,
            depth: operator.depth,
            ..BoxNode::empty(BoxKind::Vertical)
        };
        let mut nodes = self.nodes();
        if has_above {
            let gap = gap(
                self,
                Extension::LimitAboveGap,
                Extension::LimitAbove,
                above.depth,
            );
            boxed.height += margin + above.height + above.depth + gap;
            nodes.extend([kern(margin), Node::Box(self.boxed(above)?), kern(gap)])?;
        }
        nodes.push(Node::Box(self.boxed(operator)?))?;
        if has_below {
            let gap = gap(
                self,
                Extension::LimitBelowGap,
                Extension::LimitBelow,
                below.height,
            );
            boxed.depth += margin + below.height + below.depth + gap;
            nodes.extend([kern(gap), Node::Box(self.boxed(below)?), kern(margin)])?;
        }
        boxed.list = self.freeze(nodes)?;
        Ok(boxed)
    }

    /// Rule 15.
    pub(crate) fn convert_fraction(&mut self, fraction: Fraction, style: Style) -> Run<BoxNode> {
        let thickness = fraction
            .thickness
            .unwrap_or_else(|| self.extension(style, Extension::RuleThickness));
        let above = self.clean_box(Field::List(fraction.numerator), style.numerator())?;
        let below = self.clean_box(Field::List(fraction.denominator), style.denominator())?;
        let width = above.width.max(below.width);
        let (above, below) = match above.width < below.width {
            true => (self.rebox(above, width)?, below),
            false => (above, self.rebox(below, width)?),
        };
        let has_rule = thickness != Scaled::ZERO;
        let (up, down) = match (style.is_display(), has_rule) {
            (true, _) => (Symbol::NumeratorDisplay, Symbol::DenominatorDisplay),
            (false, true) => (Symbol::Numerator, Symbol::Denominator),
            (false, false) => (Symbol::NumeratorNoRule, Symbol::Denominator),
        };
        let mut up = self.symbol(style, up);
        let mut down = self.symbol(style, down);
        let axis = self.symbol(style, Symbol::Axis);
        let half = thickness.half();
        if has_rule {
            let least = thickness.times(if style.is_display() { 3 } else { 1 });
            up += (least - (up - above.depth - (axis + half))).max(Scaled::ZERO);
            down += (least - (axis - half - (below.height - down))).max(Scaled::ZERO);
        } else {
            let rule = self.extension(style, Extension::RuleThickness);
            let least = rule.times(if style.is_display() { 7 } else { 3 });
            let missing = (least - (up - above.depth - (below.height - down))).half();
            up += missing.max(Scaled::ZERO);
            down += missing.max(Scaled::ZERO);
        }
        let mut boxed = BoxNode {
            width,
            height: up + above.height,
            depth: below.depth + down,
            ..BoxNode::empty(BoxKind::Vertical)
        };
        let (bottom, top) = (up - above.depth, below.height - down);
        let above = Node::Box(self.boxed(above)?);
        let below = Node::Box(self.boxed(below)?);
        boxed.list = if has_rule {
            let (over, under) = (kern(bottom - (axis + half)), kern(axis - half - top));
            self.stacked([above, over, rule(thickness), under, below])?
        } else {
            self.stacked([above, kern(bottom - top), below])?
        };
        let size = self.symbol(
            style,
            match style.is_display() {
                true => Symbol::DelimiterDisplay,
                false => Symbol::Delimiter,
            },
        );
        let left = self.delimiter_box(fraction.left, style, size)?;
        let right = self.delimiter_box(fraction.right, style, size)?;
        let mut nodes = self.nodes();
        for boxed in [left, boxed, right] {
            nodes.push(Node::Box(self.boxed(boxed)?))?;
        }
        self.hpack(nodes, BoxSpec::Natural)
    }

    /// Makes the box of the scripts of an atom (rule 18). `shifts` has the
    /// least move of the superscript up and of the subscript down.
    pub(crate) fn convert_scripts(
        &mut self,
        sup: Field,
        sub: Field,
        shifts: (Scaled, Scaled),
        correction: Scaled,
        style: Style,
    ) -> Run<BoxNode> {
        let above = self.script_box(sup, style.superscript())?;
        let below = self.script_box(sub, style.subscript())?;
        self.place_scripts(above, below, shifts, correction, style)
    }

    fn script_box(&mut self, script: Field, style: Style) -> Run<Option<BoxNode>> {
        if script.is_empty() {
            return Ok(None);
        }
        let mut boxed = self.clean_box(script, style)?;
        boxed.width += self.vars.size(DimenParam::ScriptSpace);
        Ok(Some(boxed))
    }

    fn place_scripts(
        &mut self,
        above: Option<BoxNode>,
        below: Option<BoxNode>,
        (mut up, mut down): (Scaled, Scaled),
        correction: Scaled,
        style: Style,
    ) -> Run<BoxNode> {
        let x_height = self.symbol(style, Symbol::XHeight);
        let four_fifths = Scaled(abs(x_height.times(4)).0 / 5);
        let Some(mut above) = above else {
            let mut below = below.unwrap_or_else(|| BoxNode::empty(BoxKind::Horizontal));
            below.shift = down
                .max(self.symbol(style, Symbol::Sub))
                .max(below.height - four_fifths);
            return Ok(below);
        };
        let least = match style.cramped {
            true => Symbol::SupCramped,
            false if style.is_display() => Symbol::SupDisplay,
            false => Symbol::Sup,
        };
        up = up
            .max(self.symbol(style, least))
            .max(above.depth + Scaled(abs(x_height).0 / 4));
        let Some(below) = below else {
            above.shift = -up;
            return Ok(above);
        };
        down = down.max(self.symbol(style, Symbol::SubWithSup));
        let thickness = self.extension(style, Extension::RuleThickness);
        let missing = thickness.times(4) - (up - above.depth - (below.height - down));
        if missing > Scaled::ZERO {
            down += missing;
            let missing = four_fifths - (up - above.depth);
            if missing > Scaled::ZERO {
                up += missing;
                down -= missing;
            }
        }
        above.shift = correction;
        let gap = kern(up - above.depth - (below.height - down));
        let above = Node::Box(self.boxed(above)?);
        let below = Node::Box(self.boxed(below)?);
        let mut boxed = self.vpack_stack([above, gap, below])?;
        boxed.shift = down;
        Ok(boxed)
    }

    fn char_box(&mut self, found: Found) -> Run<BoxNode> {
        let Found { font, code, info } = found;
        Ok(BoxNode {
            width: info.width + info.italic,
            height: info.height,
            depth: info.depth,
            list: self.stacked([Node::Char(Glyph { font, code })])?,
            ..BoxNode::empty(BoxKind::Horizontal)
        })
    }

    /// Finds the first character of a delimiter whose size is at least `size`,
    /// or its largest character.
    fn find_delimiter(
        &mut self,
        delimiter: Delimiter,
        style: Style,
        size: Scaled,
    ) -> Run<Option<Found>> {
        let mut best: Option<Found> = None;
        let mut best_size = Scaled::ZERO;
        let sizes = match style.size {
            StyleSize::ScriptScript => {
                &[StyleSize::ScriptScript, StyleSize::Script, StyleSize::Text][..]
            }
            StyleSize::Script => &[StyleSize::Script, StyleSize::Text][..],
            StyleSize::Display | StyleSize::Text => &[StyleSize::Text][..],
        };
        for part in [delimiter.small, delimiter.large] {
            if part == MathChar::default() {
                continue;
            }
            for font_size in sizes {
                let font = self.math_font(part.family, *font_size);
                let mut code = part.code;
                while let Some(info) = self.font(font).metrics.char(code) {
                    self.charge(1)?;
                    let found = Found { font, code, info };
                    if let Tag::Extensible(_) = info.tag {
                        return Ok(Some(found));
                    }
                    let own = info.height + info.depth;
                    if own > best_size {
                        best = Some(found);
                        best_size = own;
                        if own >= size {
                            return Ok(best);
                        }
                    }
                    match info.tag {
                        Tag::Larger(larger) => code = larger,
                        _ => break,
                    }
                }
            }
        }
        Ok(best)
    }

    /// Makes the box of a delimiter with at least the size `size`, centered on
    /// the axis (rule 19).
    pub(crate) fn delimiter_box(
        &mut self,
        delimiter: Delimiter,
        style: Style,
        size: Scaled,
    ) -> Run<BoxNode> {
        let mut boxed = match self.find_delimiter(delimiter, style, size)? {
            None => BoxNode {
                width: self.vars.size(DimenParam::NullDelimiterSpace),
                ..BoxNode::empty(BoxKind::Horizontal)
            },
            Some(found) => match found.info.tag {
                Tag::Extensible(recipe) => self.extended(found, recipe, size)?,
                _ => self.char_box(found)?,
            },
        };
        let axis = self.symbol(style, Symbol::Axis);
        boxed.shift = (boxed.height - boxed.depth).half() - axis;
        Ok(boxed)
    }

    /// Builds a character from the parts of its recipe.
    fn extended(&mut self, found: Found, recipe: u8, size: Scaled) -> Run<BoxNode> {
        let font = found.font;
        let Some(recipe) = self.font(font).metrics.recipe(recipe) else {
            return self.char_box(found);
        };
        let info = |engine: &Self, code| engine.char_info(Glyph { font, code });
        let height_of = |engine: &Self, code| {
            let info = info(engine, code);
            info.height + info.depth
        };
        let repeated = info(self, recipe.repeated);
        let step = repeated.height + repeated.depth;
        let mut total = Scaled::ZERO;
        for code in [recipe.top, recipe.middle, recipe.bottom]
            .into_iter()
            .flatten()
        {
            total += height_of(self, code);
        }
        let mut count = 0;
        let turn = step.times(if recipe.middle.is_some() { 2 } else { 1 });
        if step > Scaled::ZERO {
            while total < size {
                self.charge(1)?;
                total += turn;
                count += 1;
            }
        }
        let below_middle = if recipe.middle.is_some() { count } else { 0 };
        let codes = (recipe.top.into_iter())
            .chain(std::iter::repeat_n(recipe.repeated, count))
            .chain(recipe.middle)
            .chain(std::iter::repeat_n(recipe.repeated, below_middle))
            .chain(recipe.bottom);
        let mut nodes = self.nodes();
        let mut height = Scaled::ZERO;
        for code in codes {
            self.charge(1)?;
            let info = info(self, code);
            if nodes.is_empty() {
                height = info.height;
            }
            let part = self.char_box(Found { font, code, info })?;
            nodes.push(Node::Box(self.boxed(part)?))?;
        }
        Ok(BoxNode {
            width: repeated.width + repeated.italic,
            height,
            depth: total - height,
            list: self.freeze(nodes)?,
            ..BoxNode::empty(BoxKind::Vertical)
        })
    }
}

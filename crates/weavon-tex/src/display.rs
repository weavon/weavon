//! The formulas in a paragraph and the displays, as the TeXbook describes them
//! in chapters 18 and 19.

use crate::engine::{Cmd, Engine, Run};
use crate::error::Problem;
use crate::fonts::FontDimen;
use crate::formula::{EXTENSION_FAMILY, SYMBOL_FAMILY};
use crate::list::{EquationNumber, GroupData, GroupKind, Mode};
use crate::node::{BoxNode, GlueSet, KernKind, List, MathEdge, Node, Nodes, Style, StyleSize};
use crate::pack::{BoxSpec, Totals};
use crate::paragraph::NO_BREAK;
use crate::primitives::{DimenParam, GlueParam, IntParam, ToksParam};
use crate::scaled::Scaled;
use crate::store::Value;
use crate::token::{Cat, Token};

/// The smallest number of parameters of a font for symbols and of a font for
/// large characters, from the TeXbook, appendix G.
const SYMBOL_DIMENS: usize = 22;
const EXTENSION_DIMENS: usize = 13;

impl Engine<'_> {
    /// Runs a math shift character.
    pub(crate) fn run_math_shift(&mut self, token: Token) -> Run<()> {
        if self.list.mode.is_vertical() {
            return self.start_paragraph(Some(token), true);
        }
        if self.list.mode.is_math() {
            return match self.innermost() {
                Some(GroupKind::MathShift) => self.end_formula(),
                _ => self.close_other_group(token),
            };
        }
        let next = self.fetch()?;
        if self.list.mode == Mode::Horizontal && self.is_math_shift(next) {
            return self.begin_display();
        }
        self.back_some(next)?;
        self.begin_formula(Mode::Math, GroupData::None)?;
        self.push_list(self.vars.toks(ToksParam::EveryMath))
    }

    fn is_math_shift(&self, token: Option<Token>) -> bool {
        matches!(
            token.map(|token| self.cmd(token)),
            Some(Cmd::Char(_, Cat::MathShift))
        )
    }

    fn begin_display(&mut self) -> Run<()> {
        let size = if self.list.nodes.is_empty() {
            self.pop_level();
            -Scaled::MAX
        } else {
            self.break_paragraph(true)?;
            self.last_line_size()?
        };
        let (width, indent) = self
            .line_shape()
            .line(self.list.prev_graf.saturating_add(2));
        self.begin_formula(Mode::DisplayMath, GroupData::None)?;
        for (param, size) in [
            (DimenParam::PreDisplaySize, size),
            (DimenParam::DisplayWidth, width),
            (DimenParam::DisplayIndent, indent),
        ] {
            self.vars.set(param.into(), Value::Dimen(size.0), false)?;
        }
        self.push_list(self.vars.toks(ToksParam::EveryDisplay))?;
        if self.nest.len() == 1 {
            self.build_page()?;
        }
        Ok(())
    }

    /// The distance from the left edge to the end of the text of the last line
    /// of the paragraph, with two quads. It is the largest dimension when the
    /// glue before the end of the text is not rigid.
    fn last_line_size(&mut self) -> Run<Scaled> {
        let Some(line) = self.last_line.clone() else {
            return Ok(-Scaled::MAX);
        };
        self.charge(line.list.nodes().len())?;
        let quad = self
            .font(self.current_font() as u16)
            .text_dimen(FontDimen::Quad);
        let mut end = Some(line.shift + quad.times(2));
        let mut size = -Scaled::MAX;
        for node in line.list.nodes() {
            let is_visible = matches!(
                node,
                Node::Char(_) | Node::Ligature(_) | Node::Box(_) | Node::Rule(_) | Node::Leaders(_)
            );
            if let Some(glue) = node.glue() {
                let moves = match line.glue {
                    GlueSet::Natural => false,
                    GlueSet::Stretch(order, _) => {
                        order == glue.stretch_order && glue.stretch != Scaled::ZERO
                    }
                    GlueSet::Shrink(order, _) => {
                        order == glue.shrink_order && glue.shrink != Scaled::ZERO
                    }
                };
                if moves {
                    end = None;
                }
            }
            let width = match node.glue() {
                Some(glue) => glue.width,
                None => self.width_of(node),
            };
            end = end.map(|end| end + width);
            if is_visible {
                match end {
                    Some(end) => size = end,
                    None => return Ok(Scaled::MAX),
                }
            }
        }
        Ok(size)
    }

    /// Checks the fonts of the families 2 and 3. The engine deletes a formula
    /// when they do not have the sizes for its layout.
    fn has_math_fonts(&mut self) -> Run<bool> {
        for (family, count, name) in [
            (SYMBOL_FAMILY, SYMBOL_DIMENS, "symbol fonts"),
            (EXTENSION_FAMILY, EXTENSION_DIMENS, "extension fonts"),
        ] {
            let sizes = [StyleSize::Text, StyleSize::Script, StyleSize::ScriptScript];
            let complete = sizes
                .into_iter()
                .all(|size| self.font(self.math_font(family, size)).dimens.len() >= count);
            if !complete {
                self.report(Problem::MissingMathFonts, name)?;
                self.clear_formula();
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Reads the second math shift character at the end of a display.
    fn scan_second_shift(&mut self) -> Run<()> {
        let next = self.next_expanded()?;
        if !self.is_math_shift(next) {
            self.report_token(Problem::MissingMathShift, next)?;
            self.back_some(next)?;
        }
        Ok(())
    }

    fn end_formula(&mut self) -> Run<()> {
        let mut has_fonts = self.has_math_fonts()?;
        let mode = self.list.mode;
        let mut list = self.pop_formula()?;
        let mut number = None;
        let data = self.groups.last().map(|group| &group.data);
        if let Some(GroupData::EquationNumber(on_left)) = data {
            let on_left = *on_left;
            self.scan_second_shift()?;
            let nodes = self.convert_formula(list, Style::new(StyleSize::Text), false)?;
            let mut boxed = self.hpack(nodes, BoxSpec::Natural)?;
            boxed.is_display = true;
            number = Some(EquationNumber { boxed, on_left });
            self.leave_group()?;
            has_fonts = self.has_math_fonts()?;
            list = self.pop_formula()?;
        } else if mode == Mode::Math {
            let surround = self.vars.size(DimenParam::MathSurround);
            self.list.nodes.push(Node::Math(MathEdge::On, surround))?;
            let penalties = self.list.mode == Mode::Horizontal;
            let mut nodes = self.convert_formula(list, Style::new(StyleSize::Text), penalties)?;
            self.list.nodes.extend(nodes.drain(..))?;
            self.list.nodes.push(Node::Math(MathEdge::Off, surround))?;
            self.list.space_factor = 1000;
            self.leave_group()?;
            return Ok(());
        } else {
            self.scan_second_shift()?;
        }
        self.finish_display(list, number, has_fonts)
    }

    fn append_penalty(&mut self, param: IntParam) -> Run<()> {
        let penalty = Node::Penalty(self.vars.int(param));
        self.list.nodes.push(penalty)
    }

    fn append_display_box(&mut self, mut boxed: BoxNode, shift: Scaled) -> Run<()> {
        boxed.shift = self.vars.size(DimenParam::DisplayIndent) + shift;
        let boxed = self.boxed(boxed)?;
        self.append_line(boxed)
    }

    /// Adds a display to the vertical list, with its equation number, as the
    /// TeXbook tells in chapter 19.
    fn finish_display(
        &mut self,
        list: List,
        number: Option<EquationNumber>,
        has_fonts: bool,
    ) -> Run<()> {
        let nodes = self.convert_formula(list, Style::new(StyleSize::Display), false)?;
        let mut moved = self.nodes();
        let mut boxed = self.hpack_line(nodes, BoxSpec::Natural, &mut moved)?;
        let starts_with_glue = boxed
            .list
            .nodes()
            .first()
            .is_some_and(|node| node.glue().is_some());
        let space = self.vars.size(DimenParam::DisplayWidth);
        let mut number_width = Scaled::ZERO;
        let mut number_space = Scaled::ZERO;
        let on_left = number.as_ref().is_some_and(|number| number.on_left);
        if has_fonts && let Some(number) = &number {
            number_width = number.boxed.width;
            number_space = number_width + self.math_quad(StyleSize::Text);
        }
        if boxed.width + number_space > space {
            self.charge(boxed.list.nodes().len())?;
            let shrink = Totals::of(boxed.list.nodes()).shrink;
            let fits =
                boxed.width - shrink[0] + number_space <= space || shrink[1..] != [Scaled::ZERO; 3];
            let size = if number_width != Scaled::ZERO && fits {
                Some(space - number_space)
            } else {
                number_width = Scaled::ZERO;
                (boxed.width > space).then_some(space)
            };
            if let Some(size) = size {
                let nodes = boxed.list.thaw(&self.meter)?;
                boxed = self.hpack(nodes, BoxSpec::To(size))?;
            }
        }
        boxed.is_display = true;
        let width = boxed.width;
        let mut shift = (space - width).half();
        if number_width > Scaled::ZERO && shift < number_width.times(2) {
            shift = match starts_with_glue {
                true => Scaled::ZERO,
                false => (space - width - number_width).half(),
            };
        }
        let indent = self.vars.size(DimenParam::DisplayIndent);
        self.append_penalty(IntParam::PreDisplayPenalty)?;
        let is_long = shift + indent <= self.vars.size(DimenParam::PreDisplaySize) || on_left;
        let (above, mut below) = match is_long {
            true => (
                GlueParam::AboveDisplaySkip,
                Some(GlueParam::BelowDisplaySkip),
            ),
            false => (
                GlueParam::AboveDisplayShortSkip,
                Some(GlueParam::BelowDisplayShortSkip),
            ),
        };
        let mut own_line = None;
        let mut same_line = None;
        match number {
            Some(number) if number_width == Scaled::ZERO => own_line = Some(number.boxed),
            Some(number) => same_line = Some(number.boxed),
            None => {}
        }
        if on_left && let Some(number) = own_line.take() {
            self.append_display_box(number, Scaled::ZERO)?;
            self.list.nodes.push(Node::Penalty(NO_BREAK))?;
        } else {
            self.append_param_glue(above)?;
        }
        if let Some(number) = same_line {
            let gap = space - width - number_width - shift;
            let gap = Node::Kern(gap, KernKind::Font);
            let boxed_nodes = [
                Node::Box(self.boxed(boxed)?),
                Node::Box(self.boxed(number)?),
            ];
            let [boxed_node, number] = boxed_nodes;
            let mut line = self.nodes();
            if on_left {
                shift = Scaled::ZERO;
                line.extend([number, gap, boxed_node])?;
            } else {
                line.extend([boxed_node, gap, number])?;
            }
            boxed = self.hpack(line, BoxSpec::Natural)?;
        }
        self.append_display_box(boxed, shift)?;
        if let Some(number) = own_line {
            self.list.nodes.push(Node::Penalty(NO_BREAK))?;
            let shift = space - number.width;
            self.append_display_box(number, shift)?;
            below = None;
        }
        self.list.nodes.extend(moved.drain(..))?;
        self.append_penalty(IntParam::PostDisplayPenalty)?;
        if let Some(below) = below {
            self.append_param_glue(below)?;
        }
        self.resume_paragraph()
    }

    fn append_param_glue(&mut self, param: GlueParam) -> Run<()> {
        let glue = Node::param(self.vars.glue(param), param);
        self.list.nodes.push(glue)
    }

    /// Ends the group of a display and starts the rest of the paragraph.
    fn resume_paragraph(&mut self) -> Run<()> {
        self.leave_group()?;
        let lines = self.list.prev_graf.saturating_add(3);
        self.list.prev_graf = lines;
        self.push_level(Mode::Horizontal)?;
        self.set_first_language();
        self.skip_space()?;
        if self.nest.len() == 1 {
            self.build_page()?;
        }
        Ok(())
    }

    /// Adds the rows of an alignment that is a display.
    pub(crate) fn finish_display_alignment(
        &mut self,
        mut nodes: Nodes,
        prev_depth: Scaled,
    ) -> Run<()> {
        self.run_assignments()?;
        let next = self.next_expanded()?;
        if self.is_math_shift(next) {
            self.scan_second_shift()?;
        } else {
            self.report_token(Problem::MissingMathShift, next)?;
            self.back_some(next)?;
        }
        self.pop_level();
        self.append_penalty(IntParam::PreDisplayPenalty)?;
        self.append_param_glue(GlueParam::AboveDisplaySkip)?;
        self.charge(nodes.len())?;
        self.list.nodes.extend(nodes.drain(..))?;
        self.append_penalty(IntParam::PostDisplayPenalty)?;
        self.append_param_glue(GlueParam::BelowDisplaySkip)?;
        self.list.prev_depth = prev_depth;
        self.resume_paragraph()
    }
}

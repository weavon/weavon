//! The commands that make boxes and that take lists out of boxes.

use crate::engine::{Cmd, Engine, Run};
use crate::error::Problem;
use crate::list::{BoxUse, GroupData, GroupKind, Mode, NO_DEPTH};
use crate::node::Atom;
use crate::node::{
    BoxKind, BoxNode, BoxRef, Discretionary, Field, Insert, LeaderItem, LeaderKind, Leaders, List,
    Noad, Node, RUNNING, Rule,
};
use crate::pack::BoxSpec;
use crate::page::{LastNode, PAGE_BOX};
use crate::primitives::{Command, DimenParam, GlueParam, IntParam, Primitive, ToksParam};
use crate::scaled::{Glue, Order, Scaled};

/// The largest number of nodes that a break at a discretionary replaces.
const MAX_REPLACED: usize = 255;

impl Engine<'_> {
    /// Reads a box, as the TeXbook defines it in chapter 24.
    pub(crate) fn scan_box(&mut self, box_use: BoxUse) -> Run<()> {
        use Command::*;
        let token = self.next_after_filler()?;
        if let Some(Cmd::Primitive(Primitive::Command(command))) =
            token.map(|token| self.cmd(token))
        {
            match (command, box_use) {
                (Box | Copy | LastBox | VSplit | VTop | VBox | HBox, _) => {
                    return self.begin_box(command, box_use);
                }
                (HRule | VRule, BoxUse::Leaders(kind)) => {
                    let rule = self.scan_rule(command)?;
                    return self.append_leaders(kind, LeaderItem::Rule(rule));
                }
                _ => {}
            }
        }
        self.report_token(Problem::MissingBox, token)?;
        self.back_some(token)
    }

    pub(crate) fn begin_box(&mut self, command: Command, box_use: BoxUse) -> Run<()> {
        let boxed = match command {
            Command::Box => {
                let register = self.scan_register()?;
                self.vars.replace_box(register, None)?
            }
            Command::Copy => {
                let register = self.scan_register()?;
                self.vars.boxed(register).cloned()
            }
            Command::LastBox => self.take_last_box()?,
            Command::VSplit => {
                let register = self.scan_register()?;
                if !self.keyword("to")? {
                    self.report(Problem::MissingTo, "")?;
                }
                let height = Scaled(self.scan_dimen()?);
                self.split_box(register, height)?
            }
            _ => return self.begin_new_box(command, box_use),
        };
        self.end_box(box_use, boxed)
    }

    fn begin_new_box(&mut self, command: Command, box_use: BoxUse) -> Run<()> {
        let (kind, mode, every) = match command {
            Command::VBox => (
                GroupKind::VBox,
                Mode::InternalVertical,
                ToksParam::EveryVBox,
            ),
            Command::VTop => (
                GroupKind::VTop,
                Mode::InternalVertical,
                ToksParam::EveryVBox,
            ),
            _ => {
                let moves_inserts =
                    matches!(box_use, BoxUse::Append(_)) && self.list.mode.is_vertical();
                let kind = if moves_inserts {
                    GroupKind::AdjustedHBox
                } else {
                    GroupKind::HBox
                };
                (kind, Mode::RestrictedHorizontal, ToksParam::EveryHBox)
            }
        };
        let spec = self.scan_box_spec()?;
        self.enter_group(kind, GroupData::Box(box_use, spec))?;
        self.scan_left_brace()?;
        if mode == Mode::InternalVertical {
            self.reset_paragraph()?;
        }
        self.push_level(mode)?;
        self.push_list(self.vars.toks(every))
    }

    pub(crate) fn scan_box_spec(&mut self) -> Run<BoxSpec> {
        Ok(if self.keyword("to")? {
            BoxSpec::To(Scaled(self.scan_dimen()?))
        } else if self.keyword("spread")? {
            BoxSpec::Spread(Scaled(self.scan_dimen()?))
        } else {
            BoxSpec::Natural
        })
    }

    /// Completes the box of a group that ends.
    pub(crate) fn finish_box_group(&mut self, kind: GroupKind) -> Run<()> {
        let max_depth = self.vars.size(DimenParam::BoxMaxDepth);
        let Some(group) = self.leave_group()? else {
            return Ok(());
        };
        let GroupData::Box(box_use, spec) = group.data else {
            return Ok(());
        };
        let nodes = self.pop_level();
        let mut moved = self.nodes();
        let mut boxed = match kind {
            GroupKind::AdjustedHBox => self.hpack_line(nodes, spec, &mut moved)?,
            GroupKind::HBox => self.hpack(nodes, spec)?,
            _ => self.vpack(nodes, spec, max_depth)?,
        };
        if kind == GroupKind::VTop {
            // The reference point of `\vtop` is the one of its first box.
            let height = match boxed.list.nodes().first() {
                Some(Node::Box(first)) => first.height,
                Some(Node::Rule(rule)) => rule.height,
                _ => Scaled::ZERO,
            };
            boxed.depth = boxed.depth - height + boxed.height;
            boxed.height = height;
        }
        let boxed = self.boxed(boxed)?;
        if moved.is_empty() {
            return self.end_box(box_use, Some(boxed));
        }
        if let BoxUse::Append(shift) = box_use {
            self.append_box(boxed, shift)?;
            self.list.nodes.extend(moved.drain(..))?;
            self.build_page_after_list()?;
        }
        Ok(())
    }

    /// Uses a complete box as the command before it told.
    pub(crate) fn end_box(&mut self, box_use: BoxUse, boxed: Option<BoxRef>) -> Run<()> {
        match (box_use, boxed) {
            (BoxUse::Register { register, global }, boxed) => {
                self.vars.set_box(register, boxed, global)
            }
            (_, None) => Ok(()),
            (BoxUse::Append(shift), Some(boxed)) => {
                self.append_box(boxed, shift)?;
                self.build_page_after_list()
            }
            (BoxUse::ShipOut, Some(boxed)) => self.ship_out(&boxed),
            (BoxUse::Leaders(kind), Some(boxed)) => {
                self.append_leaders(kind, LeaderItem::Box(boxed))
            }
        }
    }

    pub(crate) fn build_page_after_list(&mut self) -> Run<()> {
        if self.list.mode == Mode::Vertical {
            return self.build_page();
        }
        Ok(())
    }

    /// Gives a box a shift. A box with a second owner gets a new node.
    pub(crate) fn shifted(&self, boxed: BoxRef, shift: Scaled) -> Run<BoxRef> {
        if boxed.shift == shift {
            return Ok(boxed);
        }
        let mut node = boxed.take();
        node.shift = shift;
        self.boxed(node)
    }

    fn append_box(&mut self, boxed: BoxRef, shift: Scaled) -> Run<()> {
        let boxed = self.shifted(boxed, shift)?;
        if self.list.mode.is_vertical() {
            return self.append_line(boxed);
        }
        if self.list.mode.is_math() {
            let mut noad = Noad::new(Atom::Ord);
            noad.nucleus = Field::Box(boxed);
            return self.append_noad(noad);
        }
        self.list.space_factor = 1000;
        self.list.nodes.push(Node::Box(boxed))
    }

    /// Adds a box to a vertical list, with the glue between lines before it.
    pub(crate) fn append_line(&mut self, boxed: BoxRef) -> Run<()> {
        let (height, depth) = (boxed.height, boxed.depth);
        self.append_line_node(Node::Box(boxed), height, depth)
    }

    pub(crate) fn append_line_node(
        &mut self,
        node: Node,
        height: Scaled,
        depth: Scaled,
    ) -> Run<()> {
        if self.list.prev_depth > NO_DEPTH {
            let glue = self.vars.glue(GlueParam::BaselineSkip);
            let width = glue.width - self.list.prev_depth - height;
            let skip = if width < self.vars.size(DimenParam::LineSkipLimit) {
                Node::param(self.vars.glue(GlueParam::LineSkip), GlueParam::LineSkip)
            } else {
                Node::param(Glue { width, ..glue }, GlueParam::BaselineSkip)
            };
            self.list.nodes.push(skip)?;
        }
        self.list.prev_depth = depth;
        self.list.nodes.push(node)
    }

    fn append_leaders(&mut self, kind: LeaderKind, item: LeaderItem) -> Run<()> {
        let token = self.next_after_filler()?;
        let glue = match token.map(|token| self.cmd(token)) {
            Some(Cmd::Primitive(Primitive::Command(command))) => {
                let vertical = self.list.mode.is_vertical();
                self.scan_direct_glue(command, vertical)?
            }
            _ => None,
        };
        let Some(glue) = glue else {
            self.report_token(Problem::LeadersWithoutGlue, token)?;
            return self.back_some(token);
        };
        let leaders = self.hold(Leaders { kind, glue, item })?;
        self.list.nodes.push(Node::Leaders(leaders))
    }

    /// Reads the operand of a glue command for a list of one direction.
    pub(crate) fn scan_direct_glue(
        &mut self,
        command: Command,
        vertical: bool,
    ) -> Run<Option<Glue>> {
        use Command::*;
        let infinite = |stretch: i32, shrink: i32, order| Glue {
            width: Scaled::ZERO,
            stretch: Scaled(stretch << 16),
            stretch_order: order,
            shrink: Scaled(shrink << 16),
            shrink_order: order,
            is_new: true,
        };
        Ok(Some(match (command, vertical) {
            (HSkip, false) | (VSkip, true) => self.scan_glue(false)?,
            (HFil, false) | (VFil, true) => infinite(1, 0, Order::Fil),
            (HFill, false) | (VFill, true) => infinite(1, 0, Order::Fill),
            (HSs, false) | (VSs, true) => infinite(1, 1, Order::Fil),
            (HFilNeg, false) | (VFilNeg, true) => infinite(-1, 0, Order::Fil),
            _ => return Ok(None),
        }))
    }

    pub(crate) fn scan_rule(&mut self, command: Command) -> Run<Rule> {
        // The TeXbook, chapter 21: a rule is 0.4 points thick by default.
        const THICKNESS: Scaled = Scaled(26_214);
        let mut rule = match command {
            Command::VRule => Rule {
                width: THICKNESS,
                height: RUNNING,
                depth: RUNNING,
            },
            _ => Rule {
                width: RUNNING,
                height: THICKNESS,
                depth: Scaled::ZERO,
            },
        };
        loop {
            let size = if self.keyword("width")? {
                &mut rule.width
            } else if self.keyword("height")? {
                &mut rule.height
            } else if self.keyword("depth")? {
                &mut rule.depth
            } else {
                return Ok(rule);
            };
            *size = Scaled(self.scan_dimen()?);
        }
    }

    /// Tells if the last node is a part of the text that a discretionary
    /// replaces. No command can remove such a node.
    fn last_node_is_replaced(&mut self) -> Run<bool> {
        let before = self.list.nodes.len().saturating_sub(1);
        let nearest = self.list.nodes[..before]
            .iter()
            .rev()
            .take(MAX_REPLACED)
            .position(|node| matches!(node, Node::Discretionary(_)));
        self.charge(nearest.unwrap_or(MAX_REPLACED).min(before))?;
        Ok(match nearest {
            Some(distance) => match &self.list.nodes[before - 1 - distance] {
                Node::Discretionary(parts) => parts.replace > distance,
                _ => false,
            },
            None => false,
        })
    }

    fn take_last_box(&mut self) -> Run<Option<BoxRef>> {
        if self.list.mode.is_math()
            || self.list.mode == Mode::Vertical && self.list.nodes.is_empty()
        {
            self.report(Problem::NotAllowed, "lastbox")?;
            return Ok(None);
        }
        if !matches!(self.list.nodes.last(), Some(Node::Box(_))) || self.last_node_is_replaced()? {
            return Ok(None);
        }
        match self.list.nodes.pop() {
            Some(Node::Box(boxed)) => self.shifted(boxed, Scaled::ZERO).map(Some),
            _ => Ok(None),
        }
    }

    /// Runs `\unpenalty`, `\unkern` or `\unskip`.
    pub(crate) fn remove_last(&mut self, command: Command) -> Run<()> {
        if self.list.mode == Mode::Vertical && self.list.nodes.is_empty() {
            if command != Command::UnSkip || matches!(self.page.last, LastNode::Glue(_)) {
                self.report(Problem::NotAllowed, command.name())?;
            }
            return Ok(());
        }
        let agrees = match self.list.nodes.last() {
            Some(Node::Penalty(_)) => command == Command::UnPenalty,
            Some(Node::Kern(..)) => command == Command::UnKern,
            Some(Node::Glue(..) | Node::Leaders(_)) => command == Command::UnSkip,
            _ => false,
        };
        if agrees && !self.last_node_is_replaced()? {
            self.list.nodes.pop();
        }
        Ok(())
    }

    /// Runs a command that adds the contents of a box to the current list.
    pub(crate) fn unbox(&mut self, command: Command) -> Run<()> {
        let list = match command {
            Command::PageDiscards => self.take_discards(true)?,
            Command::SplitDiscards => self.take_discards(false)?,
            _ => {
                let register = self.scan_register()?;
                let copies = matches!(command, Command::UnHCopy | Command::UnVCopy);
                let Some(boxed) = self.vars.boxed(register) else {
                    return Ok(());
                };
                let agrees = match boxed.kind {
                    BoxKind::Horizontal => self.list.mode.is_horizontal(),
                    BoxKind::Vertical => self.list.mode.is_vertical(),
                };
                if !agrees {
                    return self.report(Problem::IncompatibleList, "");
                }
                if copies {
                    boxed.list.clone()
                } else {
                    let boxed = self.vars.replace_box(register, None)?;
                    boxed.map(|boxed| boxed.take().list).unwrap_or_default()
                }
            }
        };
        self.append_list(list)
    }

    pub(crate) fn append_list(&mut self, list: List) -> Run<()> {
        if self.list.nodes.is_empty() {
            self.charge(list.nodes().len())?;
            let mut nodes = list.thaw(&self.meter)?;
            self.remove_margin_kerns(&mut nodes)?;
            self.list.nodes = nodes;
            return Ok(());
        }
        self.charge(list.nodes().len())?;
        let mut nodes = list.thaw(&self.meter)?;
        self.remove_margin_kerns(&mut nodes)?;
        self.list.nodes.extend(nodes.drain(..))
    }

    pub(crate) fn begin_insert(&mut self, command: Command) -> Run<()> {
        let class = if command == Command::Insert {
            let class = self.scan_range(255, Problem::BadRegister)?;
            if class == PAGE_BOX {
                self.report(Problem::InsertPage, "")?;
            }
            Some(if class == PAGE_BOX { 0 } else { class as u8 })
        } else {
            None
        };
        self.enter_group(GroupKind::Insert, GroupData::Insert(class))?;
        self.scan_left_brace()?;
        self.reset_paragraph()?;
        self.push_level(Mode::InternalVertical)
    }

    pub(crate) fn finish_insert_group(&mut self) -> Run<()> {
        let split_top = self.vars.glue(GlueParam::SplitTopSkip);
        let max_depth = self.vars.size(DimenParam::SplitMaxDepth);
        let cost = self.vars.int(IntParam::FloatingPenalty);
        let Some(group) = self.leave_group()? else {
            return Ok(());
        };
        let nodes = self.pop_level();
        let boxed = self.vpack(nodes, BoxSpec::Natural, Scaled::MAX)?;
        let node = match group.data {
            GroupData::Insert(Some(class)) => Node::Insert(self.hold(Insert {
                class,
                size: boxed.height + boxed.depth,
                max_depth,
                split_top,
                cost,
                list: boxed.list,
            })?),
            _ => Node::Adjust(boxed.list),
        };
        self.list.nodes.push(node)?;
        if self.nest.is_empty() {
            self.build_page()?;
        }
        Ok(())
    }

    pub(crate) fn begin_discretionary(&mut self) -> Run<()> {
        self.begin_discretionary_part(Vec::new())
    }

    fn begin_discretionary_part(&mut self, parts: Vec<List>) -> Run<()> {
        self.enter_group(GroupKind::Discretionary, GroupData::Parts(parts))?;
        self.scan_left_brace()?;
        self.push_level(Mode::RestrictedHorizontal)
    }

    /// Runs `\-`.
    pub(crate) fn append_hyphen(&mut self) -> Run<()> {
        let font = self.current_font() as u16;
        let mut pre = self.nodes();
        if let Ok(code) = u8::try_from(self.font(font).hyphen_char) {
            pre.extend(self.new_glyph(font, code)?)?;
        }
        let parts = self.hold(Discretionary {
            pre: self.freeze(pre)?,
            post: List::default(),
            replace: 0,
        })?;
        self.list.nodes.push(Node::Discretionary(parts))
    }

    pub(crate) fn finish_discretionary_group(&mut self) -> Run<()> {
        let Some(group) = self.leave_group()? else {
            return Ok(());
        };
        let GroupData::Parts(mut parts) = group.data else {
            return Ok(());
        };
        let mut nodes = self.pop_level();
        self.charge(nodes.len())?;
        let improper = nodes.iter().position(|node| {
            !matches!(
                node,
                Node::Char(_) | Node::Ligature(_) | Node::Kern(..) | Node::Box(_) | Node::Rule(_)
            )
        });
        if let Some(improper) = improper {
            self.report(Problem::ImproperDiscretionary, "")?;
            nodes.truncate(improper);
        }
        if parts.len() < 2 {
            parts.push(self.freeze(nodes)?);
            return self.begin_discretionary_part(parts);
        }
        if !nodes.is_empty() && self.list.mode.is_math() {
            self.report(Problem::MathDiscretionary, "")?;
            nodes.truncate(0);
        }
        let mut replace = nodes.len();
        if replace > MAX_REPLACED {
            self.report(Problem::LongDiscretionary, "")?;
            replace = 0;
        }
        let post = parts.pop().unwrap_or_default();
        let pre = parts.pop().unwrap_or_default();
        let parts = self.hold(Discretionary { pre, post, replace })?;
        self.list.nodes.push(Node::Discretionary(parts))?;
        self.list.nodes.extend(nodes.drain(..))
    }

    pub(crate) fn finish_vcenter_group(&mut self) -> Run<()> {
        let Some(group) = self.leave_group()? else {
            return Ok(());
        };
        let GroupData::Spec(spec) = group.data else {
            return Ok(());
        };
        let nodes = self.pop_level();
        let boxed = self.vpack(nodes, spec, Scaled::MAX)?;
        let mut noad = Noad::new(Atom::VCenter);
        noad.nucleus = Field::Box(self.boxed(boxed)?);
        self.append_noad(noad)
    }

    /// Runs `\indent` in a list that is not vertical, and makes the box at the
    /// start of a paragraph.
    pub(crate) fn append_indent(&mut self) -> Run<()> {
        let mut node = BoxNode::empty(BoxKind::Horizontal);
        node.width = self.vars.size(DimenParam::ParIndent);
        let boxed = self.boxed(node)?;
        if self.list.mode.is_math() {
            let mut noad = Noad::new(Atom::Ord);
            noad.nucleus = Field::Box(boxed);
            return self.append_noad(noad);
        }
        self.list.space_factor = 1000;
        self.list.nodes.push(Node::Box(boxed))
    }
}

use crate::engine::{Engine, Run};
use crate::error::{Halt, Limit};
use crate::node::{
    BoxKind, BoxNode, BoxRef, GlueSet, Held, LeaderItem, List, Node, Nodes, RUNNING, Rule,
};
use crate::primitives::{DimenParam, IntParam};
use crate::scaled::{Glue, INFINITELY_BAD, Order, Scaled, badness};

/// The size that a box command asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum BoxSpec {
    /// The natural size.
    #[default]
    Natural,
    /// `to`: this size.
    To(Scaled),
    /// `spread`: the natural size and this size together.
    Spread(Scaled),
}

/// A box whose contents do not agree with its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadBox {
    /// `true` for a `\vbox`, and `false` for an `\hbox`.
    pub vertical: bool,
    /// The difference between the contents and the size.
    pub fault: BoxFault,
    /// The first and the last input line of the paragraph or of the alignment
    /// that has the box. For a different box, both are the line of its end.
    pub lines: (u32, u32),
}

/// The difference between the contents and the size of a [`BadBox`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxFault {
    /// The contents are larger than the box by this size.
    Overfull(Scaled),
    /// The glue shrinks too much, with this badness.
    Tight(i32),
    /// The glue stretches too much, with this badness.
    Loose(i32),
    /// The glue stretches much too much, with this badness.
    Underfull(i32),
}

/// The value of `\badness` after an overfull box.
const OVERFULL: i32 = 1_000_000;

/// The sum of the glue of a list, with one component for each [`Order`].
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Totals {
    pub(crate) stretch: [Scaled; 4],
    pub(crate) shrink: [Scaled; 4],
}

impl Totals {
    pub(crate) fn add(&mut self, glue: Glue) {
        self.stretch[glue.stretch_order as usize] += glue.stretch;
        self.shrink[glue.shrink_order as usize] += glue.shrink;
    }

    /// The sum of the glue of a list.
    pub(crate) fn of(nodes: &[Node]) -> Totals {
        let mut totals = Totals::default();
        for glue in nodes.iter().filter_map(Node::glue) {
            totals.add(glue);
        }
        totals
    }

    /// The strongest component that is not zero.
    pub(crate) fn strongest(sizes: [Scaled; 4]) -> (Scaled, Order) {
        [Order::Filll, Order::Fill, Order::Fil]
            .into_iter()
            .map(|order| (sizes[order as usize], order))
            .find(|(size, _)| *size != Scaled::ZERO)
            .unwrap_or((sizes[0], Order::Normal))
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Natural {
    width: Scaled,
    height: Scaled,
    depth: Scaled,
    totals: Totals,
}

impl Natural {
    fn grow(&mut self, height: Scaled, depth: Scaled) {
        self.height = self.height.max(height);
        self.depth = self.depth.max(depth);
    }
}

/// The width, the height, the depth and the shift of a node that has a size in
/// each direction.
fn outer_size(node: &Node) -> Option<(Rule, Scaled)> {
    Some(match node {
        Node::Rule(rule) => (*rule, Scaled::ZERO),
        Node::Box(boxed) => (
            Rule {
                width: boxed.width,
                height: boxed.height,
                depth: boxed.depth,
            },
            boxed.shift,
        ),
        Node::Unset(unset) => (
            Rule {
                width: unset.width,
                height: unset.height,
                depth: unset.depth,
            },
            Scaled::ZERO,
        ),
        _ => return None,
    })
}

pub(crate) fn leader_size(item: &LeaderItem) -> Rule {
    match item {
        LeaderItem::Rule(rule) => *rule,
        LeaderItem::Box(boxed) => Rule {
            width: boxed.width,
            height: boxed.height,
            depth: boxed.depth,
        },
    }
}

impl Engine<'_> {
    pub(crate) fn nodes(&self) -> Nodes {
        Nodes::new(&self.meter)
    }

    /// Completes a list. The limit of its level keeps each walk over boxes in
    /// boxes safe on the stack.
    pub(crate) fn freeze(&self, nodes: Nodes) -> Run<List> {
        if nodes.level() >= self.config.limits.box_nesting {
            return Err(Halt::Limit(Limit::BoxNesting));
        }
        List::of(nodes, &self.meter)
    }

    pub(crate) fn hold<T>(&self, value: T) -> Run<Held<T>> {
        Held::new(value, &self.meter)
    }

    pub(crate) fn boxed(&self, node: BoxNode) -> Run<BoxRef> {
        self.hold(node)
    }

    fn measure_horizontal(&self, nodes: &[Node]) -> Natural {
        let mut sum = Natural::default();
        for node in nodes {
            match node {
                Node::Char(glyph) => {
                    let info = self.char_info(*glyph);
                    sum.width += info.width;
                    sum.grow(info.height, info.depth);
                }
                Node::Ligature(ligature) => {
                    let info = self.char_info(ligature.glyph);
                    sum.width += info.width;
                    sum.grow(info.height, info.depth);
                }
                Node::Glue(glue, _) => {
                    sum.width += glue.width;
                    sum.totals.add(*glue);
                }
                Node::Leaders(leaders) => {
                    sum.width += leaders.glue.width;
                    sum.totals.add(leaders.glue);
                    let size = leader_size(&leaders.item);
                    sum.grow(size.height, size.depth);
                }
                Node::Kern(width, _) | Node::Math(_, width) => sum.width += *width,
                _ => {
                    if let Some((size, shift)) = outer_size(node) {
                        sum.width += size.width;
                        sum.grow(size.height - shift, size.depth + shift);
                    }
                }
            }
        }
        sum
    }

    /// The height and the depth of an `\hbox` with these nodes.
    pub(crate) fn height_and_depth(&self, nodes: &[Node]) -> (Scaled, Scaled) {
        let natural = self.measure_horizontal(nodes);
        (natural.height, natural.depth)
    }

    /// Makes an `\hbox`.
    pub(crate) fn hpack(&mut self, nodes: Nodes, spec: BoxSpec) -> Run<BoxNode> {
        let rule = self.vars.size(DimenParam::OverfullRule);
        self.hpack_with_rule(nodes, spec, rule)
    }

    /// Makes an `\hbox`. An overfull box gets a rule of the width
    /// `overfull_rule`.
    pub(crate) fn hpack_with_rule(
        &mut self,
        mut nodes: Nodes,
        spec: BoxSpec,
        overfull_rule: Scaled,
    ) -> Run<BoxNode> {
        self.charge(nodes.len())?;
        let natural = self.measure_horizontal(&nodes);
        let (width, excess) = apply_spec(spec, natural.width);
        let (glue, overfull) = self.set_glue(natural.totals, excess, nodes.is_empty());
        let fuzz = Scaled(self.vars.dimen(DimenParam::HFuzz));
        let limit = self.vars.int(IntParam::HBadness);
        if let Some(amount) = overfull {
            if amount > fuzz || limit < 100 {
                if overfull_rule > Scaled::ZERO && amount > fuzz {
                    nodes.push(Node::Rule(Rule {
                        width: overfull_rule,
                        height: RUNNING,
                        depth: RUNNING,
                    }))?;
                }
                self.add_bad_box(false, BoxFault::Overfull(amount))?;
            }
        } else {
            self.check_badness(false, excess, limit)?;
        }
        Ok(BoxNode {
            kind: BoxKind::Horizontal,
            width,
            height: natural.height,
            depth: natural.depth,
            shift: Scaled::ZERO,
            glue,
            is_display: false,
            list: self.freeze(nodes)?,
        })
    }

    /// Makes an `\hbox` and moves its inserts, its marks and the material of
    /// `\vadjust` to `moved`.
    pub(crate) fn hpack_line(
        &mut self,
        nodes: Nodes,
        spec: BoxSpec,
        moved: &mut Nodes,
    ) -> Run<BoxNode> {
        let moves = |node: &Node| matches!(node, Node::Insert(_) | Node::Mark(_) | Node::Adjust(_));
        if !nodes.iter().any(moves) {
            return self.hpack(nodes, spec);
        }
        self.charge(nodes.len())?;
        let mut rest = self.nodes();
        let mut nodes = nodes;
        for node in nodes.drain(..) {
            match node {
                Node::Adjust(list) => {
                    self.charge(list.nodes().len())?;
                    moved.extend(list.nodes().iter().cloned())?;
                }
                node if moves(&node) => moved.push(node)?,
                node => rest.push(node)?,
            }
        }
        self.hpack(rest, spec)
    }

    /// Makes a `\vbox` whose depth is not larger than `max_depth`.
    pub(crate) fn vpack(&mut self, nodes: Nodes, spec: BoxSpec, max_depth: Scaled) -> Run<BoxNode> {
        self.charge(nodes.len())?;
        let mut natural = Natural::default();
        for node in &*nodes {
            match node {
                Node::Glue(..) | Node::Leaders(_) => {
                    let glue = node.glue().unwrap_or_default();
                    natural.height += natural.depth + glue.width;
                    natural.depth = Scaled::ZERO;
                    natural.totals.add(glue);
                    if let Node::Leaders(leaders) = node {
                        let size = leader_size(&leaders.item);
                        natural.width = natural.width.max(size.width);
                    }
                }
                Node::Kern(size, _) => {
                    natural.height += natural.depth + *size;
                    natural.depth = Scaled::ZERO;
                }
                _ => {
                    if let Some((size, shift)) = outer_size(node) {
                        natural.height += natural.depth + size.height;
                        natural.depth = size.depth;
                        natural.width = natural.width.max(size.width + shift);
                    }
                }
            }
        }
        if natural.depth > max_depth {
            natural.height += natural.depth - max_depth;
            natural.depth = max_depth;
        }
        let (height, excess) = apply_spec(spec, natural.height);
        let (glue, overfull) = self.set_glue(natural.totals, excess, nodes.is_empty());
        let limit = self.vars.int(IntParam::VBadness);
        if let Some(amount) = overfull {
            if amount.0 > self.vars.dimen(DimenParam::VFuzz) || limit < 100 {
                self.add_bad_box(true, BoxFault::Overfull(amount))?;
            }
        } else {
            self.check_badness(true, excess, limit)?;
        }
        Ok(BoxNode {
            kind: BoxKind::Vertical,
            width: natural.width,
            height,
            depth: natural.depth,
            shift: Scaled::ZERO,
            glue,
            is_display: false,
            list: self.freeze(nodes)?,
        })
    }

    /// Finds the glue set of a box, and sets `\badness`. The second value is
    /// the size by which the contents are too large.
    fn set_glue(
        &mut self,
        totals: Totals,
        excess: Scaled,
        is_empty: bool,
    ) -> (GlueSet, Option<Scaled>) {
        self.last_badness = 0;
        if excess == Scaled::ZERO {
            return (GlueSet::Natural, None);
        }
        let grows = excess > Scaled::ZERO;
        let need = if grows { excess } else { -excess };
        let (total, order) = Totals::strongest(if grows { totals.stretch } else { totals.shrink });
        let ratio = f64::from(need.0) / f64::from(total.0);
        let set = match (total, grows) {
            (Scaled::ZERO, _) => GlueSet::Natural,
            (_, true) => GlueSet::Stretch(order, ratio),
            (_, false) => GlueSet::Shrink(order, ratio),
        };
        if order != Order::Normal || is_empty {
            return (set, None);
        }
        if !grows && total < need {
            self.last_badness = OVERFULL;
            let set = match set {
                GlueSet::Natural => set,
                _ => GlueSet::Shrink(order, 1.0),
            };
            return (set, Some(need - total));
        }
        self.last_badness = badness(need, total);
        (set, None)
    }

    fn check_badness(&mut self, vertical: bool, excess: Scaled, limit: i32) -> Run<()> {
        let badness = self.last_badness;
        if badness > limit {
            let fault = match badness {
                _ if excess < Scaled::ZERO => BoxFault::Tight(badness),
                101.. => BoxFault::Underfull(badness),
                _ => BoxFault::Loose(badness),
            };
            self.add_bad_box(vertical, fault)?;
        }
        Ok(())
    }

    fn add_bad_box(&mut self, vertical: bool, fault: BoxFault) -> Run<()> {
        if self.bad_boxes.len() < self.config.limits.problems {
            let line = self.line_number()?;
            self.bad_boxes.push(BadBox {
                vertical,
                fault,
                lines: (self.pack_line.unwrap_or(line), line),
            });
        }
        Ok(())
    }
}

fn apply_spec(spec: BoxSpec, natural: Scaled) -> (Scaled, Scaled) {
    let size = match spec {
        BoxSpec::Natural => natural,
        BoxSpec::To(size) => size,
        BoxSpec::Spread(size) => natural + size,
    };
    (size, size - natural)
}

const _: () = assert!(INFINITELY_BAD < OVERFULL, "an overfull box is worst");

//! The conversion of a formula to a horizontal list, as the TeXbook defines it
//! in appendix G. The comments name the rules of that appendix.

use crate::budget::{Meter, MeteredVec};
use crate::engine::{Engine, Run};
use crate::error::Halt;
use crate::fonts::FontDimen;
use crate::formula::{Extension, Found, Symbol, kern};
use crate::node::{
    Atom, BoxNode, Delimiter, Field, GlueKind, Glyph, KernKind, List, MathChar, Noad, Node, Nodes,
    OpLimits, Style, StyleSize,
};
use crate::pack::BoxSpec;
use crate::paragraph::NO_BREAK;
use crate::primitives::{DimenParam, GlueParam, IntParam};
use crate::scaled::{Glue, MAX_DIMEN, Order, Scaled, UNITY, within};
use crate::tfm::Pair;

/// The class of an atom, which gives the space around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    Inner,
}

impl Class {
    fn of(atom: &Atom) -> Class {
        match atom {
            Atom::Op(_) => Class::Op,
            Atom::Bin => Class::Bin,
            Atom::Rel => Class::Rel,
            Atom::Open | Atom::Left(_) => Class::Open,
            Atom::Close | Atom::Middle(_) | Atom::Right(_) => Class::Close,
            Atom::Punct => Class::Punct,
            Atom::Inner | Atom::Fraction(_) => Class::Inner,
            _ => Class::Ord,
        }
    }

    /// A binary operator cannot come after an atom of such a class.
    fn stops_binary(self) -> bool {
        use Class::*;
        matches!(self, Bin | Op | Rel | Open | Punct)
    }

    /// The space after an atom of this class and before an atom of the class
    /// `next`, from the table of the TeXbook in chapter 18.
    fn space_before(self, next: Class, style: Style) -> Option<GlueParam> {
        const SPACES: [&[u8; 8]; 8] = [
            b"02340001",
            b"22-40001",
            b"33--3--3",
            b"44-04004",
            b"00-00000",
            b"02340001",
            b"11-11111",
            b"12341011",
        ];
        let is_script = matches!(style.size, StyleSize::Script | StyleSize::ScriptScript);
        match SPACES[self as usize][next as usize] {
            b'2' => Some(GlueParam::ThinMuSkip),
            _ if is_script => None,
            b'1' => Some(GlueParam::ThinMuSkip),
            b'3' => Some(GlueParam::MedMuSkip),
            b'4' => Some(GlueParam::ThickMuSkip),
            _ => None,
        }
    }
}

/// The nodes that the conversion did not read yet. The branch of a
/// `\mathchoice` comes before the rest of the list around it. The last node of
/// the last list is the next one.
struct Input {
    lists: Vec<Nodes>,
}

impl Input {
    fn open(&mut self, list: List, meter: &Meter) -> Run<()> {
        let mut nodes = list.thaw(meter)?;
        nodes.reverse();
        self.lists.push(nodes);
        Ok(())
    }

    fn peek(&mut self) -> Option<&Node> {
        while self.lists.last()?.is_empty() {
            self.lists.pop();
        }
        self.lists.last()?.last()
    }

    fn next(&mut self) -> Option<Node> {
        self.peek()?;
        self.lists.last_mut()?.pop()
    }

    fn put_back(&mut self, node: Node, meter: &Meter) -> Run<()> {
        if self.lists.is_empty() {
            self.lists.push(Nodes::new(meter));
        }
        match self.lists.last_mut() {
            Some(nodes) => nodes.push(node),
            None => Ok(()),
        }
    }
}

/// An element of a formula after the first pass.
enum Part {
    /// An atom that gives this number of nodes to [`Pass::nodes`].
    Atom(Class, usize),
    Fence(Delimiter, Class),
    Style(Style),
    Node(Node),
}

/// The first pass over a formula.
struct Pass {
    input: Input,
    style: Style,
    nodes: Nodes,
    parts: MeteredVec<Part>,
    last: Class,
    /// The index of the last atom, when it is a binary operator.
    binary: Option<usize>,
    height: Scaled,
    depth: Scaled,
}

impl Pass {
    fn new(style: Style, meter: &Meter) -> Self {
        Pass {
            input: Input { lists: Vec::new() },
            style,
            nodes: Nodes::new(meter),
            parts: MeteredVec::new(meter),
            last: Class::Op,
            binary: None,
            height: Scaled::ZERO,
            depth: Scaled::ZERO,
        }
    }

    fn grow(&mut self, height: Scaled, depth: Scaled) {
        self.height = self.height.max(height);
        self.depth = self.depth.max(depth);
    }

    /// A binary operator with no right operand is an ordinary atom.
    fn end_binary(&mut self) {
        if let Some(index) = self.binary.take()
            && let Some(Part::Atom(class, _)) = self.parts.get_mut(index)
        {
            *class = Class::Ord;
        }
    }

    fn add_atom(&mut self, class: Class, count: usize) -> Result<(), Halt> {
        self.binary = (class == Class::Bin).then_some(self.parts.len());
        self.last = class;
        self.parts.push(Part::Atom(class, count))
    }
}

/// `size` in units of `mu`, which is the size of `1mu`.
fn in_mu(size: Scaled, mu: Scaled) -> Scaled {
    let (whole, part) = (i64::from(mu.0) / UNITY, i64::from(mu.0) % UNITY);
    let (whole, part) = match part {
        ..0 => (whole - 1, part + UNITY),
        _ => (whole, part),
    };
    let size = i64::from(size.0);
    Scaled(within(whole * size + size * part / UNITY, MAX_DIMEN).unwrap_or(0))
}

fn glue_in_mu(glue: Glue, mu: Scaled) -> Glue {
    let change = |size, order| match order {
        Order::Normal => in_mu(size, mu),
        _ => size,
    };
    Glue {
        width: in_mu(glue.width, mu),
        stretch: change(glue.stretch, glue.stretch_order),
        shrink: change(glue.shrink, glue.shrink_order),
        is_new: true,
        ..glue
    }
}

impl Engine<'_> {
    /// Converts a formula to the nodes of a horizontal list. With `penalties`,
    /// a line can end after a binary operator and after a relation.
    pub(crate) fn convert_formula(
        &mut self,
        list: List,
        style: Style,
        penalties: bool,
    ) -> Run<Nodes> {
        self.charge(1 + list.nodes().len())?;
        let mut pass = Pass::new(style, &self.meter);
        pass.input.open(list, &self.meter)?;
        while let Some(node) = pass.input.next() {
            self.charge(1)?;
            match node {
                Node::Noad(noad) => self.convert_noad(&mut pass, noad.take(), style)?,
                Node::Style(style) => {
                    pass.style = style;
                    pass.parts.push(Part::Style(style))?;
                }
                Node::Choice(choice) => {
                    pass.parts.push(Part::Style(pass.style))?;
                    let [display, text, script, script_script] = choice.take();
                    let branch = match pass.style.size {
                        StyleSize::Display => display,
                        StyleSize::Text => text,
                        StyleSize::Script => script,
                        StyleSize::ScriptScript => script_script,
                    };
                    self.charge(branch.nodes().len())?;
                    pass.input.open(branch, &self.meter)?;
                }
                node => self.convert_node(&mut pass, node)?,
            }
        }
        pass.end_binary();
        self.space_formula(pass, style, penalties)
    }

    /// Converts a node that is not an atom. Its math units become points.
    fn convert_node(&mut self, pass: &mut Pass, node: Node) -> Run<()> {
        let is_script = matches!(pass.style.size, StyleSize::Script | StyleSize::ScriptScript);
        let node = match node {
            Node::Glue(glue, GlueKind::Mu) => {
                let glue = glue_in_mu(glue, self.math_unit(pass.style));
                Node::Glue(glue, GlueKind::Normal)
            }
            Node::Glue(_, GlueKind::NonScript) if is_script => {
                if matches!(
                    pass.input.peek(),
                    Some(Node::Glue(..) | Node::Leaders(_) | Node::Kern(..))
                ) {
                    pass.input.next();
                }
                node
            }
            Node::Kern(size, KernKind::Mu) => {
                let size = in_mu(size, self.math_unit(pass.style));
                Node::Kern(size, KernKind::Explicit)
            }
            Node::Rule(rule) => {
                pass.grow(rule.height, rule.depth);
                node
            }
            node => node,
        };
        pass.parts.push(Part::Node(node))
    }

    fn convert_noad(&mut self, pass: &mut Pass, mut noad: Noad, outer: Style) -> Run<()> {
        let mut class = Class::of(&noad.atom);
        if class == Class::Bin && pass.last.stops_binary() {
            class = Class::Ord;
            noad.atom = Atom::Ord;
        }
        if matches!(class, Class::Rel | Class::Close | Class::Punct) {
            pass.end_binary();
        }
        let style = pass.style;
        let start = pass.nodes.len();
        let mut correction = Scaled::ZERO;
        match noad.atom {
            Atom::Left(delimiter) | Atom::Middle(delimiter) | Atom::Right(delimiter) => {
                if class == Class::Close {
                    pass.style = outer;
                }
                pass.last = Class::Open;
                pass.binary = None;
                return pass.parts.push(Part::Fence(delimiter, class));
            }
            Atom::Ord => self.join_characters(pass, &mut noad)?,
            Atom::Bin | Atom::Rel | Atom::Open | Atom::Close | Atom::Punct | Atom::Inner => {}
            Atom::Op(limits) => {
                let boxed;
                let has_limits =
                    limits == OpLimits::Always || limits == OpLimits::Display && style.is_display();
                (boxed, correction) = self.convert_operator(&mut noad, has_limits, style)?;
                if has_limits {
                    let boxed = self.add_limits(boxed, noad.sup, noad.sub, correction, style)?;
                    return self.finish_atom(pass, class, start, boxed);
                }
                noad.nucleus = Field::Box(self.boxed(boxed)?);
            }
            Atom::Fraction(fraction) => {
                let boxed = self.convert_fraction(fraction, style)?;
                return self.finish_atom(pass, class, start, boxed);
            }
            Atom::Under => {
                let boxed = self.clean_box(noad.nucleus, style)?;
                noad.nucleus = self.underlined(boxed, style)?;
            }
            Atom::Over => {
                let boxed = self.clean_box(noad.nucleus, style.cramped())?;
                let thickness = self.extension(style, Extension::RuleThickness);
                let boxed = self.with_rule_above(boxed, thickness.times(3), thickness)?;
                noad.nucleus = Field::Box(self.boxed(boxed)?);
            }
            Atom::VCenter => {
                if let Field::Box(boxed) = noad.nucleus {
                    let mut boxed = boxed.take();
                    let size = boxed.height + boxed.depth;
                    boxed.height = self.symbol(style, Symbol::Axis) + size.half();
                    boxed.depth = size - boxed.height;
                    noad.nucleus = Field::Box(self.boxed(boxed)?);
                }
            }
            Atom::Radical(delimiter) => {
                let boxed = self.convert_radical(delimiter, noad.nucleus, style)?;
                noad.nucleus = Field::Box(self.boxed(boxed)?);
            }
            Atom::Accent(accent) => self.convert_accent(accent, &mut noad, style)?,
        }
        match noad.nucleus {
            Field::Char(_) | Field::Text(_) => {
                correction = self.add_nucleus_character(pass, &mut noad, style)?;
            }
            Field::Empty => {}
            Field::Box(boxed) => pass.nodes.push(Node::Box(boxed))?,
            Field::List(list) => {
                let nodes = self.convert_formula(list, style, false)?;
                let boxed = self.hpack(nodes, BoxSpec::Natural)?;
                pass.nodes.push(Node::Box(self.boxed(boxed)?))?;
            }
        }
        if !noad.sub.is_empty() || !noad.sup.is_empty() {
            let shifts = self.script_shifts(&pass.nodes[start..], style);
            let boxed = self.convert_scripts(noad.sup, noad.sub, shifts, correction, style)?;
            return self.finish_atom(pass, class, start, boxed);
        }
        self.measure_atom(pass, class, start)
    }

    /// Adds the character of a nucleus. The value is the italic correction that
    /// the scripts have to add.
    fn add_nucleus_character(
        &mut self,
        pass: &mut Pass,
        noad: &mut Noad,
        style: Style,
    ) -> Run<Scaled> {
        let is_text = matches!(noad.nucleus, Field::Text(_));
        let Some(Found { font, code, info }) = self.find_char(&mut noad.nucleus, style)? else {
            return Ok(Scaled::ZERO);
        };
        pass.nodes.push(Node::Char(Glyph { font, code }))?;
        let space = self.font(font).text_dimen(FontDimen::Space);
        if is_text && space != Scaled::ZERO {
            return Ok(Scaled::ZERO);
        }
        if noad.sub.is_empty() && info.italic != Scaled::ZERO {
            pass.nodes.push(kern(info.italic))?;
            return Ok(Scaled::ZERO);
        }
        Ok(info.italic)
    }

    /// The least shifts up and down of the scripts of a nucleus.
    fn script_shifts(&self, nucleus: &[Node], style: Style) -> (Scaled, Scaled) {
        if let [Node::Char(_), ..] = nucleus {
            return (Scaled::ZERO, Scaled::ZERO);
        }
        let (height, depth) = self.height_and_depth(nucleus);
        let script = Style::new(match style.size {
            StyleSize::Display | StyleSize::Text => StyleSize::Script,
            _ => StyleSize::ScriptScript,
        });
        (
            height - self.symbol(script, Symbol::SupDrop),
            depth + self.symbol(script, Symbol::SubDrop),
        )
    }

    fn finish_atom(
        &mut self,
        pass: &mut Pass,
        class: Class,
        start: usize,
        boxed: BoxNode,
    ) -> Run<()> {
        pass.nodes.push(Node::Box(self.boxed(boxed)?))?;
        self.measure_atom(pass, class, start)
    }

    fn measure_atom(&mut self, pass: &mut Pass, class: Class, start: usize) -> Run<()> {
        let (height, depth) = self.height_and_depth(&pass.nodes[start..]);
        self.last_badness = 0;
        pass.grow(height, depth);
        let count = pass.nodes.len() - start;
        pass.add_atom(class, count)
    }

    /// Joins an ordinary character with the characters after it, as the
    /// program of their font tells (rule 14).
    fn join_characters(&mut self, pass: &mut Pass, noad: &mut Noad) -> Run<()> {
        while let Field::Char(left) = noad.nucleus
            && noad.sub.is_empty()
            && noad.sup.is_empty()
        {
            let right = match pass.input.peek() {
                Some(Node::Noad(next)) => match (&next.atom, &next.nucleus) {
                    (
                        Atom::Ord
                        | Atom::Op(_)
                        | Atom::Bin
                        | Atom::Rel
                        | Atom::Open
                        | Atom::Close
                        | Atom::Punct,
                        Field::Char(right),
                    ) if right.family == left.family => right.code,
                    _ => return Ok(()),
                },
                _ => return Ok(()),
            };
            noad.nucleus = Field::Text(left);
            let Some(found) = self.find_char(&mut noad.nucleus, pass.style)? else {
                return Ok(());
            };
            let (pair, read) = self.font(found.font).metrics.pair(Some(left.code), right);
            self.charge(1 + read)?;
            let op = match pair {
                None => return Ok(()),
                Some(Pair::Kern(size)) => return pass.input.put_back(kern(size), &self.meter),
                Some(Pair::Ligature(op)) => op,
            };
            let Some(Node::Noad(next)) = pass.input.next() else {
                return Ok(());
            };
            let mut next = next.take();
            let made = MathChar {
                code: op.code,
                ..left
            };
            match (op.keeps_left, op.keeps_right) {
                (false, false) => {
                    noad.nucleus = Field::Text(made);
                    noad.sub = next.sub;
                    noad.sup = next.sup;
                }
                (false, true) => {
                    noad.nucleus = Field::Text(made);
                    pass.input
                        .put_back(Node::Noad(self.hold(next)?), &self.meter)?;
                }
                (true, false) => {
                    next.nucleus = Field::Char(made);
                    pass.input
                        .put_back(Node::Noad(self.hold(next)?), &self.meter)?;
                }
                (true, true) => {
                    pass.input
                        .put_back(Node::Noad(self.hold(next)?), &self.meter)?;
                    let mut middle = Noad::new(Atom::Ord);
                    middle.nucleus = match op.moves {
                        2 => Field::Text(made),
                        _ => Field::Char(made),
                    };
                    pass.input
                        .put_back(Node::Noad(self.hold(middle)?), &self.meter)?;
                }
            }
            if op.moves > 0 {
                return Ok(());
            }
            if let Field::Text(ch) = noad.nucleus {
                noad.nucleus = Field::Char(ch);
            }
        }
        Ok(())
    }

    /// The second pass: the delimiters of `\left` and `\right`, the space
    /// between the atoms and the penalties (rules 19 to 21).
    fn space_formula(&mut self, mut pass: Pass, outer: Style, penalties: bool) -> Run<Nodes> {
        let mut out = self.nodes();
        let mut style = outer;
        let mut last: Option<Class> = None;
        let (height, depth) = (pass.height, pass.depth);
        let mut nodes = pass.nodes.drain(..);
        let mut parts = pass.parts.drain(..).peekable();
        while let Some(part) = parts.next() {
            self.charge(1)?;
            let (class, count) = match part {
                Part::Node(node) => {
                    out.push(node)?;
                    continue;
                }
                Part::Style(changed) => {
                    style = changed;
                    continue;
                }
                Part::Fence(_, class) => {
                    style = outer;
                    (class, 0)
                }
                Part::Atom(class, count) => (class, count),
            };
            if let Some(param) = last.and_then(|last| last.space_before(class, style)) {
                let glue = glue_in_mu(self.vars.glue(param), self.math_unit(style));
                out.push(Node::param(glue, param))?;
            }
            last = Some(class);
            if let Part::Fence(delimiter, _) = part {
                let boxed = self.fence(delimiter, outer, height, depth)?;
                out.push(Node::Box(self.boxed(boxed)?))?;
                last = Some(Class::Open);
            }
            out.extend(nodes.by_ref().take(count))?;
            let penalty = match class {
                Class::Bin => self.vars.int(IntParam::BinOpPenalty),
                Class::Rel => self.vars.int(IntParam::RelPenalty),
                _ => continue,
            };
            let can_break = match parts.peek() {
                None | Some(Part::Atom(Class::Rel, _) | Part::Node(Node::Penalty(_))) => false,
                Some(_) => true,
            };
            if penalties && can_break && penalty < NO_BREAK {
                out.push(Node::Penalty(penalty))?;
            }
        }
        Ok(out)
    }

    fn fence(
        &mut self,
        delimiter: Delimiter,
        style: Style,
        height: Scaled,
        depth: Scaled,
    ) -> Run<BoxNode> {
        let below = depth + self.symbol(style, Symbol::Axis);
        let half = below.max(height + depth - below);
        let factor = self.vars.int(IntParam::DelimiterFactor);
        let shortfall = self.vars.size(DimenParam::DelimiterShortfall);
        let size = Scaled(half.0 / 500)
            .times(factor)
            .max(half.times(2) - shortfall);
        self.delimiter_box(delimiter, style, size)
    }
}

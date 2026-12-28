//! The lines of a paragraph after the search for its breaks.

use crate::engine::{Engine, Run};
use crate::node::{BoxNode, GlueKind, KernKind, List, Node, Nodes};
use crate::pack::BoxSpec;
use crate::paragraph::{Broken, LineShape};
use crate::primitives::{DimenParam, GlueParam, IntParam, Shape};
use crate::scaled::Scaled;
use crate::token::Shared;

struct LinePenalties {
    each: i32,
    each_list: Shared<i32>,
    club: i32,
    club_list: Shared<i32>,
    widow: i32,
    widow_list: Shared<i32>,
    broken: i32,
}

impl LinePenalties {
    fn after(&self, number: i32, first: i32, count: i32, breaks_at_hyphen: bool) -> i32 {
        // The last number of a list applies to each line after it.
        let listed = |list: &Shared<i32>, position: i32| {
            let index = usize::try_from(position - 1).unwrap_or(0);
            let items = list.items();
            items.get(index).or(items.last()).copied()
        };
        let mut penalty = listed(&self.each_list, number).unwrap_or(self.each);
        let club = listed(&self.club_list, number - first + 1);
        penalty = penalty.wrapping_add(match club {
            Some(club) => club,
            None if number == first => self.club,
            None => 0,
        });
        let widow = listed(&self.widow_list, count - number - 1);
        penalty = penalty.wrapping_add(match widow {
            Some(widow) => widow,
            None if number + 2 == count => self.widow,
            None => 0,
        });
        if breaks_at_hyphen {
            penalty = penalty.wrapping_add(self.broken);
        }
        penalty
    }
}

fn ends_with_fill(line: &Nodes) -> bool {
    let fill = GlueKind::Param(GlueParam::ParFillSkip);
    matches!(line.last(), Some(Node::Glue(_, kind)) if *kind == fill)
}

impl Engine<'_> {
    pub(crate) fn build_lines(
        &mut self,
        nodes: Nodes,
        shape: &LineShape,
        broken: Broken,
        first_line: u32,
        before_display: bool,
    ) -> Run<()> {
        let mut nodes = nodes;
        if let Some(change) = broken.fill
            && let Some(Node::Glue(glue, _)) = nodes.last_mut()
        {
            glue.width += change;
            glue.stretch = Scaled::ZERO;
        }
        self.charge(nodes.len())?;
        self.pack_start_line = Some(first_line);
        let penalties = self.line_penalties(before_display);
        let first = self.first_line_number();
        let count = broken.last_line;
        let left = self.vars.glue(GlueParam::LeftSkip);
        let right = Node::param(self.vars.glue(GlueParam::RightSkip), GlueParam::RightSkip);
        let mut source = nodes.drain(..).enumerate().peekable();
        let mut carried: List = List::default();
        let protrudes = self.vars.int(IntParam::ProtrudeChars) > 0;
        for (number, end) in broken.breaks.iter().enumerate() {
            let number = first + number as i32;
            let mut line = self.nodes();
            if !left.is_zero() {
                line.push(Node::param(left, GlueParam::LeftSkip))?;
            }
            let after_hyphen = !carried.is_empty();
            line.extend(carried.nodes().iter().cloned())?;
            carried = List::default();
            if number > first && !after_hyphen {
                // The nodes at the start of a line that are discardable go away.
                let goes = |(index, node): &(usize, Node)| {
                    Some(*index) != *end
                        && match node {
                            Node::Kern(_, kind) => *kind == KernKind::Explicit,
                            node => !node.is_solid(),
                        }
                };
                while source.next_if(goes).is_some() {}
            }
            while let Some((_, node)) = source.next_if(|(index, _)| Some(*index) != *end) {
                line.push(node)?;
            }
            let mut breaks_at_hyphen = false;
            let mut text_end = line.len();
            let mut pre = List::default();
            match source.next().map(|(_, node)| node) {
                None => text_end -= usize::from(ends_with_fill(&line)),
                Some(Node::Glue(..) | Node::Leaders(_)) => {}
                Some(Node::Kern(_, kind)) => line.push(Node::Kern(Scaled::ZERO, kind))?,
                Some(Node::Math(edge, _)) => line.push(Node::Math(edge, Scaled::ZERO))?,
                Some(Node::Discretionary(parts)) => {
                    let mut parts = parts.take();
                    (0..parts.replace).for_each(|_| {
                        source.next();
                    });
                    breaks_at_hyphen = true;
                    carried = std::mem::take(&mut parts.post);
                    pre = std::mem::take(&mut parts.pre);
                    parts.replace = 0;
                    line.push(Node::Discretionary(self.hold(parts)?))?;
                    if !pre.is_empty() {
                        line.extend(pre.nodes().iter().cloned())?;
                        text_end = line.len();
                    }
                }
                Some(node) => line.push(node)?,
            }
            if protrudes {
                let start = usize::from(!left.is_zero());
                self.add_margin_kerns(&mut line, start, text_end, pre.nodes().last())?;
            }
            line.push(right.clone())?;
            let (width, indent) = shape.line(number);
            let mut moved = self.nodes();
            let mut boxed = self.hpack_start_line(line, BoxSpec::To(width), &mut moved)?;
            boxed.shift = indent;
            self.set_line_size(&mut boxed, number == first, number + 1 == count);
            let boxed = self.boxed(boxed)?;
            self.last_line = Some(boxed.clone());
            self.append_line(boxed)?;
            self.list.nodes.extend(moved.drain(..))?;
            let penalty = penalties.after(number, first, count, breaks_at_hyphen);
            if number + 1 < count && penalty != 0 {
                self.list.nodes.push(Node::Penalty(penalty))?;
            }
        }
        self.list.prev_graf = count - 1;
        self.pack_start_line = None;
        Ok(())
    }

    /// Gives a line the height and the depth that the program asks for. The
    /// parameters of the first and of the last line are stronger.
    fn set_line_size(&self, line: &mut BoxNode, is_first: bool, is_last: bool) {
        let ignored = self.vars.size(DimenParam::PdfIgnoredDimen);
        let asked = |param, applies: bool| {
            let size = self.vars.size(param);
            (applies && size != ignored).then_some(size)
        };
        let height = asked(DimenParam::PdfFirstLineHeight, is_first)
            .or_else(|| asked(DimenParam::PdfEachLineHeight, true));
        let depth = asked(DimenParam::PdfLastLineDepth, is_last)
            .or_else(|| asked(DimenParam::PdfEachLineDepth, true));
        line.height = height.unwrap_or(line.height);
        line.depth = depth.unwrap_or(line.depth);
    }

    fn line_penalties(&self, before_display: bool) -> LinePenalties {
        let (widow, widows) = if before_display {
            (IntParam::DisplayWidowPenalty, Shape::DisplayWidowPenalties)
        } else {
            (IntParam::WidowPenalty, Shape::WidowPenalties)
        };
        LinePenalties {
            each: self.vars.int(IntParam::InterLinePenalty),
            each_list: self.shape(Shape::InterLinePenalties),
            club: self.vars.int(IntParam::ClubPenalty),
            club_list: self.shape(Shape::ClubPenalties),
            widow: self.vars.int(widow),
            widow_list: self.shape(widows),
            broken: self.vars.int(IntParam::BrokenPenalty),
        }
    }
}

//! Paragraphs and their line breaks, as the TeXbook describes them in
//! chapter 14.

use crate::budget::MeteredVec;
use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::list::Mode;
use crate::node::{KernKind, List, MathEdge, Node, Nodes};
use crate::pack::BoxSpec;
use crate::primitives::{DimenParam, GlueParam, IntParam, Shape, ToksParam};
use crate::scaled::{
    Glue, INFINITELY_BAD, MAX_DIMEN, Order, Scaled, badness, rounded_quotient, within,
};
use crate::token::{Shared, Token};

/// The penalty that never permits a break.
pub(crate) const NO_BREAK: i32 = 10_000;
/// The penalty that makes a break.
pub(crate) const FORCED_BREAK: i32 = -10_000;

/// Demerits that no break of a paragraph has.
pub(crate) const AWFUL: i32 = (1 << 30) - 1;

/// The sums of the sizes of nodes. The array has the stretch of each order.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    width: Scaled,
    stretch: [Scaled; 4],
    shrink: Scaled,
}

impl Sums {
    fn add_glue(&mut self, glue: Glue) {
        self.width += glue.width;
        self.stretch[glue.stretch_order as usize] += glue.stretch;
        self.shrink += glue.shrink;
    }

    fn since(self, start: Sums) -> Sums {
        let mut stretch = self.stretch;
        for (size, before) in stretch.iter_mut().zip(start.stretch) {
            *size -= before;
        }
        Sums {
            width: self.width - start.width,
            stretch,
            shrink: self.shrink - start.shrink,
        }
    }

    fn is_finite(&self) -> bool {
        self.stretch[1..] == [Scaled::ZERO; 3]
    }
}

/// How much the glue of a line stretches or shrinks. The demerits of two lines
/// one after the other depend on the difference of their classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    VeryLoose,
    Loose,
    Decent,
    Tight,
}

const FITS: [Fit; 4] = [Fit::VeryLoose, Fit::Loose, Fit::Decent, Fit::Tight];

/// A break at which a line of the paragraph can start.
#[derive(Debug, Clone, Copy)]
struct Active {
    fit: Fit,
    hyphenated: bool,
    line: i32,
    demerits: i32,
    /// The index of the break in [`Breaker::breaks`]. The start of the
    /// paragraph has none.
    at: Option<u32>,
    /// The sums of all nodes before the line, less the glue at the two sides.
    start: Sums,
    short: Scaled,
    glue: Scaled,
}

#[derive(Debug, Clone, Copy)]
struct Break {
    /// `None` is the end of the paragraph.
    node: Option<usize>,
    previous: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    demerits: i32,
    at: Option<u32>,
    line: i32,
    short: Scaled,
    glue: Scaled,
}

const NO_CANDIDATE: Candidate = Candidate {
    demerits: AWFUL,
    at: None,
    line: 0,
    short: Scaled::ZERO,
    glue: Scaled::ZERO,
};

/// The widths and the indents of the lines, from `\parshape` or from
/// `\hangindent`.
#[derive(Debug, Clone)]
pub(crate) struct LineShape {
    first: (Scaled, Scaled),
    rest: (Scaled, Scaled),
    /// The lines after this one have the shape `rest`.
    last_special: i32,
    lines: Shared<i32>,
}

impl LineShape {
    /// Returns the width and the indent of a line.
    pub(crate) fn line(&self, number: i32) -> (Scaled, Scaled) {
        if number > self.last_special {
            return self.rest;
        }
        let index = usize::try_from(number - 1).unwrap_or(0);
        match self.lines.items().get(2 * index..2 * index + 2) {
            Some([indent, width]) => (Scaled(*width), Scaled(*indent)),
            _ => self.first,
        }
    }
}

struct Breaker {
    shape: LineShape,
    /// The lines after this one all have the same width, so the search does
    /// not separate them.
    easy_line: i32,
    threshold: i32,
    is_final: bool,
    background: Sums,
    line_penalty: i32,
    double_hyphen: i32,
    final_hyphen: i32,
    adjacent: i32,
    /// The value of `\lastlinefit`, or 0.
    last_line_fit: i32,
    fill: [Scaled; 4],
    active: MeteredVec<Active>,
    next_active: MeteredVec<Active>,
    breaks: MeteredVec<Break>,
}

/// A legal breakpoint. The sums are before the node, and the text before a
/// hyphen counts for `sums`.
#[derive(Clone, Copy)]
struct Place {
    node: Option<usize>,
    penalty: i32,
    hyphenated: bool,
    sums: Sums,
    pre_width: Scaled,
}

/// The parts of the paragraph that the choice of its breaks gives.
struct Broken {
    breaks: Vec<Option<usize>>,
    last_line: i32,
    /// The change of `\parfillskip` for `\lastlinefit`.
    fill: Option<Scaled>,
}

impl Engine<'_> {
    pub(crate) fn start_paragraph(&mut self, token: Option<Token>, indent: bool) -> Run<()> {
        self.list.prev_graf = 0;
        if self.list.mode == Mode::Vertical || !self.list.nodes.is_empty() {
            let glue = self.vars.glue(GlueParam::ParSkip);
            self.list
                .nodes
                .push(Node::param(glue, GlueParam::ParSkip))?;
        }
        self.push_level(Mode::Horizontal)?;
        self.set_first_language();
        if indent {
            self.append_indent()?;
        }
        self.back_some(token)?;
        self.push_list(self.vars.toks(ToksParam::EveryPar))?;
        if self.nest.len() == 1 {
            self.build_page()?;
        }
        Ok(())
    }

    pub(crate) fn set_first_language(&mut self) {
        let language = self.language_with(self.vars.int(IntParam::Language));
        self.list.first_language = language;
        self.list.language = language;
    }

    pub(crate) fn end_paragraph(&mut self) -> Run<()> {
        if self.list.mode == Mode::Horizontal {
            if self.list.nodes.is_empty() {
                self.pop_level();
            } else {
                self.break_paragraph(false)?;
            }
            self.reset_paragraph()?;
        }
        Ok(())
    }

    pub(crate) fn line_shape(&self) -> LineShape {
        let size = self.vars.size(DimenParam::HSize);
        let hang = self.vars.size(DimenParam::HangIndent);
        let after = self.vars.int(IntParam::HangAfter);
        let lines = self.shape(Shape::ParShape);
        let full = (size, Scaled::ZERO);
        let hanging = (
            size - Scaled(hang.0.saturating_abs()),
            hang.max(Scaled::ZERO),
        );
        let (first, rest, last_special) = match lines.items() {
            [.., indent, width] => {
                let count = lines.items().len() / 2;
                (full, (Scaled(*width), Scaled(*indent)), count as i32 - 1)
            }
            _ if hang == Scaled::ZERO => (full, full, 0),
            _ if after < 0 => (hanging, full, after.saturating_abs()),
            _ => (full, hanging, after),
        };
        LineShape {
            first,
            rest,
            last_special,
            lines,
        }
    }

    /// Changes infinite shrink to finite shrink, because a paragraph with
    /// infinite shrink would fit in one line.
    fn with_finite_shrink(&mut self, glue: &mut Glue, reported: &mut bool) -> Run<bool> {
        if glue.shrink_order == Order::Normal || glue.shrink == Scaled::ZERO {
            return Ok(false);
        }
        glue.shrink_order = Order::Normal;
        if !std::mem::replace(reported, true) {
            self.report(Problem::InfiniteShrink, "paragraph")?;
        }
        Ok(true)
    }

    /// Breaks the paragraph of the current level into lines, and adds them to
    /// the vertical list around it.
    pub(crate) fn break_paragraph(&mut self, before_display: bool) -> Run<()> {
        let first_line = self.list.line;
        let mut language = self.list.first_language;
        let mut nodes = self.pop_level();
        self.charge(nodes.len())?;
        if matches!(nodes.last(), Some(Node::Glue(..) | Node::Leaders(_))) {
            nodes.pop();
        }
        nodes.push(Node::Penalty(NO_BREAK))?;
        let mut fill = self.vars.glue(GlueParam::ParFillSkip);
        let mut reported = false;
        let mut sides =
            [GlueParam::LeftSkip, GlueParam::RightSkip].map(|side| (side, self.vars.glue(side)));
        for (side, glue) in &mut sides {
            if self.with_finite_shrink(glue, &mut reported)? {
                self.vars.replace_glue(*side, *glue)?;
            }
        }
        for index in 0..nodes.len() {
            let Some(mut glue) = nodes[index].glue() else {
                continue;
            };
            if self.with_finite_shrink(&mut glue, &mut reported)?
                && let Some(node) = nodes.node_mut(index)
            {
                *node = self.with_glue(node, glue)?;
            }
        }
        self.with_finite_shrink(&mut fill, &mut reported)?;
        nodes.push(Node::param(fill, GlueParam::ParFillSkip))?;

        let mut breaker = self.breaker(sides.map(|(_, glue)| glue), fill);
        let pre_tolerance = self.vars.int(IntParam::PreTolerance);
        let tolerance = self.vars.int(IntParam::Tolerance);
        let emergency = self.vars.size(DimenParam::EmergencyStretch);
        let first_pass = pre_tolerance >= 0;
        if first_pass {
            breaker.threshold = pre_tolerance.min(INFINITELY_BAD);
            breaker.is_final = false;
            if let Some(broken) = self.find_breaks(&nodes, &mut breaker)? {
                return self.build_lines(nodes, &breaker.shape, broken, first_line, before_display);
            }
        }
        breaker.threshold = tolerance.min(INFINITELY_BAD);
        breaker.is_final = emergency <= Scaled::ZERO;
        nodes = self.hyphenate_paragraph(nodes, &mut language)?;
        let mut broken = self.find_breaks(&nodes, &mut breaker)?;
        if broken.is_none() {
            breaker.background.stretch[0] += emergency;
            breaker.is_final = true;
            broken = self.find_breaks(&nodes, &mut breaker)?;
        }
        let broken = broken.unwrap_or(Broken {
            breaks: vec![None],
            last_line: self.first_line_number(),
            fill: None,
        });
        self.build_lines(nodes, &breaker.shape, broken, first_line, before_display)
    }

    pub(crate) fn with_glue(&self, node: &Node, glue: Glue) -> Run<Node> {
        Ok(match node {
            Node::Glue(_, kind) => Node::Glue(glue, *kind),
            Node::Leaders(leaders) => {
                let mut leaders = leaders.clone().take();
                leaders.glue = glue;
                Node::Leaders(self.hold(leaders)?)
            }
            node => node.clone(),
        })
    }

    fn breaker(&self, sides: [Glue; 2], fill: Glue) -> Breaker {
        let mut background = Sums::default();
        for glue in sides {
            background.add_glue(glue);
        }
        let shape = self.line_shape();
        let last_line_fit = self.vars.int(IntParam::LastLineFit);
        let fits_last_line = last_line_fit > 0
            && fill.stretch > Scaled::ZERO
            && fill.stretch_order != Order::Normal
            && background.is_finite();
        let mut fill_sums = [Scaled::ZERO; 4];
        fill_sums[fill.stretch_order as usize] = fill.stretch;
        Breaker {
            easy_line: match self.vars.int(IntParam::Looseness) {
                0 => shape.last_special,
                _ => i32::MAX,
            },
            shape,
            threshold: 0,
            is_final: false,
            background,
            line_penalty: self.vars.int(IntParam::LinePenalty),
            double_hyphen: self.vars.int(IntParam::DoubleHyphenDemerits),
            final_hyphen: self.vars.int(IntParam::FinalHyphenDemerits),
            adjacent: self.vars.int(IntParam::AdjDemerits),
            last_line_fit: if fits_last_line { last_line_fit } else { 0 },
            fill: fill_sums,
            active: MeteredVec::new(&self.meter),
            next_active: MeteredVec::new(&self.meter),
            breaks: MeteredVec::new(&self.meter),
        }
    }

    /// The number of the first line of the paragraph. The numbers of its other
    /// lines stay in the range of an integer.
    fn first_line_number(&self) -> i32 {
        self.list.prev_graf.min(i32::MAX / 2) + 1
    }

    /// The width of a node that can be a part of a discretionary.
    pub(crate) fn width_of(&self, node: &Node) -> Scaled {
        match node {
            Node::Char(glyph) => self.char_info(*glyph).width,
            Node::Ligature(ligature) => self.char_info(ligature.glyph).width,
            Node::Kern(width, _) | Node::Math(_, width) => *width,
            Node::Box(boxed) => boxed.width,
            Node::Rule(rule) => rule.width,
            _ => Scaled::ZERO,
        }
    }

    fn width_of_all(&self, nodes: &[Node]) -> Scaled {
        nodes
            .iter()
            .fold(Scaled::ZERO, |sum, node| sum + self.width_of(node))
    }

    /// Looks for the best breaks of a paragraph. Returns `None` when no choice
    /// obeys the threshold.
    fn find_breaks(&mut self, nodes: &[Node], breaker: &mut Breaker) -> Run<Option<Broken>> {
        let hyphen_penalty = self.vars.int(IntParam::HyphenPenalty);
        let ex_hyphen_penalty = self.vars.int(IntParam::ExHyphenPenalty);
        let mut sums = Sums::default();
        breaker.breaks.truncate(0);
        breaker.active.truncate(0);
        breaker.active.push(Active {
            fit: Fit::Decent,
            hyphenated: false,
            line: self.first_line_number(),
            demerits: 0,
            at: None,
            start: sums.since(breaker.background),
            short: Scaled::ZERO,
            glue: Scaled::ZERO,
        })?;
        let place = |node, penalty, sums| Place {
            node: Some(node),
            penalty,
            hyphenated: false,
            sums,
            pre_width: Scaled::ZERO,
        };
        // A formula in the text permits breaks at its penalties only.
        let mut breaks_at_glue = true;
        let mut previous = 0;
        let mut index = 0;
        while let Some(node) = nodes.get(index)
            && !breaker.active.is_empty()
        {
            self.charge(1)?;
            let next_is_glue = matches!(
                nodes.get(index + 1),
                Some(Node::Glue(..) | Node::Leaders(_))
            );
            match node {
                Node::Glue(..) | Node::Leaders(_) => {
                    let follows = match &nodes[previous] {
                        Node::Kern(_, kind) => *kind != KernKind::Explicit,
                        node => node.is_solid(),
                    };
                    if breaks_at_glue && follows {
                        self.try_break(nodes, breaker, place(index, 0, sums))?;
                    }
                    sums.add_glue(node.glue().unwrap_or_default());
                }
                Node::Kern(width, KernKind::Explicit) => {
                    if breaks_at_glue && next_is_glue {
                        self.try_break(nodes, breaker, place(index, 0, sums))?;
                    }
                    sums.width += *width;
                }
                Node::Math(edge, width) => {
                    breaks_at_glue = *edge == MathEdge::Off;
                    if breaks_at_glue && next_is_glue {
                        self.try_break(nodes, breaker, place(index, 0, sums))?;
                    }
                    sums.width += *width;
                }
                Node::Penalty(penalty) => {
                    self.try_break(nodes, breaker, place(index, *penalty, sums))?;
                }
                Node::Discretionary(parts) => {
                    let pre_width = self.width_of_all(parts.pre.nodes());
                    let mut with_hyphen = sums;
                    with_hyphen.width += pre_width;
                    let place = Place {
                        node: Some(index),
                        penalty: match parts.pre.is_empty() {
                            true => ex_hyphen_penalty,
                            false => hyphen_penalty,
                        },
                        hyphenated: true,
                        sums: with_hyphen,
                        pre_width,
                    };
                    self.try_break(nodes, breaker, place)?;
                    let end = (index + 1 + parts.replace).min(nodes.len());
                    sums.width += self.width_of_all(&nodes[index + 1..end]);
                    self.charge(end - index)?;
                    previous = index;
                    index = end;
                    continue;
                }
                node => sums.width += self.width_of(node),
            }
            previous = index;
            index += 1;
        }
        if breaker.active.is_empty() {
            return Ok(None);
        }
        let end = Place {
            node: None,
            penalty: FORCED_BREAK,
            hyphenated: true,
            sums,
            pre_width: Scaled::ZERO,
        };
        self.try_break(nodes, breaker, end)?;
        Ok(self.choose_end(breaker))
    }

    /// Selects one of the breaks at the end of the paragraph. `\looseness`
    /// changes the number of lines.
    fn choose_end(&self, breaker: &Breaker) -> Option<Broken> {
        let looseness = self.vars.int(IntParam::Looseness);
        let mut best = breaker.active.first()?;
        let mut fewest = AWFUL;
        for active in breaker.active.iter() {
            if active.demerits < fewest {
                fewest = active.demerits;
                best = active;
            }
        }
        if looseness != 0 {
            let best_line = best.line;
            let mut found = 0;
            for active in breaker.active.iter() {
                let more = active.line - best_line;
                let is_nearer =
                    more < found && looseness <= more || more > found && looseness >= more;
                if is_nearer || more == found && active.demerits < fewest {
                    best = active;
                    found = more;
                    fewest = active.demerits;
                }
            }
            if found != looseness && !breaker.is_final {
                return None;
            }
        }
        let mut breaks = Vec::new();
        let mut at = best.at;
        while let Some(index) = at {
            let place = breaker.breaks[index as usize];
            breaks.push(place.node);
            at = place.previous;
        }
        breaks.reverse();
        Some(Broken {
            breaks,
            last_line: best.line,
            fill: (breaker.last_line_fit > 0 && best.short != Scaled::ZERO)
                .then_some(best.short - best.glue),
        })
    }

    /// Compares the lines from each active break to a legal breakpoint.
    fn try_break(&mut self, nodes: &[Node], breaker: &mut Breaker, place: Place) -> Run<()> {
        if place.penalty >= NO_BREAK {
            return Ok(());
        }
        self.charge(breaker.active.len())?;
        let penalty = place.penalty.max(FORCED_BREAK);
        breaker.next_active.truncate(0);
        let mut best = [NO_CANDIDATE; 4];
        let mut fewest = AWFUL;
        let mut old_line = 0;
        let mut width = Scaled::ZERO;
        let mut start = None;
        for index in 0..=breaker.active.len() {
            let active = breaker.active.get(index).copied();
            let is_new_class = active.is_none_or(|active| active.line > old_line);
            if is_new_class {
                let ends = active.is_none() || old_line != breaker.easy_line;
                if fewest < AWFUL && ends {
                    let start = match start {
                        Some(start) => start,
                        None => *start.insert(self.line_start(nodes, breaker, place)?),
                    };
                    let adjacent = breaker.adjacent.wrapping_abs();
                    let limit = if adjacent >= AWFUL.wrapping_sub(fewest) {
                        AWFUL - 1
                    } else {
                        fewest.wrapping_add(adjacent)
                    };
                    for (fit, candidate) in FITS.into_iter().zip(&mut best) {
                        let candidate = std::mem::replace(candidate, NO_CANDIDATE);
                        if candidate.demerits <= limit {
                            breaker.breaks.push(Break {
                                node: place.node,
                                previous: candidate.at,
                            })?;
                            breaker.next_active.push(Active {
                                fit,
                                hyphenated: place.hyphenated,
                                line: candidate.line + 1,
                                demerits: candidate.demerits,
                                at: Some(breaker.breaks.len() as u32 - 1),
                                start,
                                short: candidate.short,
                                glue: candidate.glue,
                            })?;
                        }
                    }
                    fewest = AWFUL;
                }
                let Some(active) = active else { break };
                width = breaker.shape.line(active.line).0;
                old_line = if active.line > breaker.easy_line {
                    i32::MAX - 1
                } else {
                    active.line
                };
            }
            let Some(active) = active else { break };
            let line = place.sums.since(active.start);
            let (badness, fit, short, glue) = breaker.judge(&line, width, active, place.node);
            let mut stays = true;
            let mut artificial = false;
            if badness > INFINITELY_BAD || penalty == FORCED_BREAK {
                let is_last_hope = breaker.is_final
                    && fewest == AWFUL
                    && index + 1 == breaker.active.len()
                    && breaker.next_active.is_empty();
                if is_last_hope {
                    artificial = true;
                } else if badness > breaker.threshold {
                    continue;
                }
                stays = false;
            } else if badness > breaker.threshold {
                breaker.next_active.push(active)?;
                continue;
            }
            let mut demerits = 0;
            if !artificial {
                let sum = breaker.line_penalty.wrapping_add(badness);
                demerits = if sum.unsigned_abs() >= 10_000 {
                    100_000_000
                } else {
                    sum * sum
                };
                if penalty > 0 {
                    demerits += penalty * penalty;
                } else if penalty > FORCED_BREAK {
                    demerits -= penalty * penalty;
                }
                if place.hyphenated && active.hyphenated {
                    demerits = demerits.wrapping_add(match place.node {
                        Some(_) => breaker.double_hyphen,
                        None => breaker.final_hyphen,
                    });
                }
                if (fit as i32 - active.fit as i32).abs() > 1 {
                    demerits = demerits.wrapping_add(breaker.adjacent);
                }
            }
            let demerits = demerits.wrapping_add(active.demerits);
            let candidate = &mut best[fit as usize];
            if demerits <= candidate.demerits {
                *candidate = Candidate {
                    demerits,
                    at: active.at,
                    line: active.line,
                    short,
                    glue,
                };
                fewest = fewest.min(demerits);
            }
            if stays {
                breaker.next_active.push(active)?;
            }
        }
        std::mem::swap(&mut breaker.active, &mut breaker.next_active);
        Ok(())
    }

    /// The sums before a line that starts after a break at `place`. The line
    /// has no discardable nodes at its start.
    fn line_start(&mut self, nodes: &[Node], breaker: &Breaker, place: Place) -> Run<Sums> {
        let mut start = place.sums;
        start.width -= place.pre_width;
        let mut index = place.node.unwrap_or(nodes.len());
        if let Some(Node::Discretionary(parts)) = nodes.get(index) {
            let end = (index + 1 + parts.replace).min(nodes.len());
            start.width += self.width_of_all(&nodes[index + 1..end]);
            start.width -= self.width_of_all(parts.post.nodes());
            index = if parts.post.is_empty() {
                end
            } else {
                nodes.len()
            };
        }
        while let Some(node) = nodes.get(index) {
            self.charge(1)?;
            match node {
                Node::Glue(..) | Node::Leaders(_) => {
                    start.add_glue(node.glue().unwrap_or_default());
                }
                Node::Penalty(_) => {}
                Node::Math(_, width) | Node::Kern(width, KernKind::Explicit) => {
                    start.width += *width;
                }
                _ => break,
            }
            index += 1;
        }
        Ok(start.since(breaker.background))
    }

    /// Builds the lines of a paragraph.
    fn build_lines(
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
        self.pack_line = Some(first_line);
        let penalties = self.line_penalties(before_display);
        let first = self.first_line_number();
        let count = broken.last_line;
        let left = self.vars.glue(GlueParam::LeftSkip);
        let right = Node::param(self.vars.glue(GlueParam::RightSkip), GlueParam::RightSkip);
        let mut source = nodes.drain(..).enumerate().peekable();
        let mut carried: List = List::default();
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
            match source.next().map(|(_, node)| node) {
                None | Some(Node::Glue(..) | Node::Leaders(_)) => {}
                Some(Node::Kern(_, kind)) => line.push(Node::Kern(Scaled::ZERO, kind))?,
                Some(Node::Math(edge, _)) => line.push(Node::Math(edge, Scaled::ZERO))?,
                Some(Node::Discretionary(parts)) => {
                    let mut parts = parts.take();
                    (0..parts.replace).for_each(|_| {
                        source.next();
                    });
                    breaks_at_hyphen = true;
                    carried = std::mem::take(&mut parts.post);
                    let pre = std::mem::take(&mut parts.pre);
                    parts.replace = 0;
                    line.push(Node::Discretionary(self.hold(parts)?))?;
                    line.extend(pre.nodes().iter().cloned())?;
                }
                Some(node) => line.push(node)?,
            }
            line.push(right.clone())?;
            let (width, indent) = shape.line(number);
            let mut moved = self.nodes();
            let mut boxed = self.hpack_line(line, BoxSpec::To(width), &mut moved)?;
            boxed.shift = indent;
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
        self.pack_line = None;
        Ok(())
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
    /// The penalty after the line `number` of a paragraph. The last line has
    /// the number `count - 1`.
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

impl Breaker {
    /// Returns the badness of a line, its class, and the two values that
    /// `\lastlinefit` needs.
    fn judge(
        &self,
        line: &Sums,
        width: Scaled,
        active: Active,
        node: Option<usize>,
    ) -> (i32, Fit, Scaled, Scaled) {
        let mut shortfall = width - line.width;
        let (badness, fit) = if shortfall > Scaled::ZERO {
            if !line.is_finite() {
                if self.last_line_fit > 0
                    && node.is_none()
                    && let Some(result) = self.judge_last_line(line, shortfall, active)
                {
                    return result;
                }
                shortfall = Scaled::ZERO;
                (0, Fit::Decent)
            } else {
                stretched(shortfall, line.stretch[0])
            }
        } else {
            shrunk(-shortfall, line.shrink)
        };
        if self.last_line_fit <= 0 {
            return (badness, fit, Scaled::ZERO, Scaled::ZERO);
        }
        if node.is_none() {
            shortfall = Scaled::ZERO;
        }
        let glue = match shortfall.cmp(&Scaled::ZERO) {
            std::cmp::Ordering::Greater => line.stretch[0],
            std::cmp::Ordering::Less => line.shrink,
            std::cmp::Ordering::Equal => Scaled::ZERO,
        };
        (badness, fit, shortfall, glue)
    }

    /// Gives the glue of the last line the ratio of the line before it, as the
    /// e-TeX manual tells for `\lastlinefit`.
    fn judge_last_line(
        &self,
        line: &Sums,
        shortfall: Scaled,
        active: Active,
    ) -> Option<(i32, Fit, Scaled, Scaled)> {
        if active.short == Scaled::ZERO
            || active.glue <= Scaled::ZERO
            || line.stretch[1..] != self.fill[1..]
        {
            return None;
        }
        let grows = active.short > Scaled::ZERO;
        let available = if grows { line.stretch[0] } else { line.shrink };
        if available <= Scaled::ZERO {
            return None;
        }
        let times = |size: i32, numerator: i32, denominator: i32| {
            let product = i64::from(size) * i64::from(numerator);
            within(
                rounded_quotient(product, i64::from(denominator))?,
                MAX_DIMEN,
            )
        };
        let change = times(available.0, active.short.0, active.glue.0)
            .and_then(|size| match self.last_line_fit {
                fit @ ..1000 => times(size, fit, 1000),
                _ => Some(size),
            })
            .unwrap_or(if grows { MAX_DIMEN } else { -MAX_DIMEN });
        if change > 0 {
            let glue = Scaled(change).min(shortfall);
            let (badness, fit) = stretched(glue, line.stretch[0]);
            return Some((badness, fit, shortfall, glue));
        }
        if change < 0 {
            let glue = Scaled(change).max(-line.shrink);
            let (badness, fit) = shrunk(-glue, line.shrink);
            return Some((badness, fit, shortfall, glue));
        }
        None
    }
}

fn stretched(shortfall: Scaled, stretch: Scaled) -> (i32, Fit) {
    let badness = badness(shortfall, stretch);
    let fit = match badness {
        100.. => Fit::VeryLoose,
        13.. => Fit::Loose,
        _ => Fit::Decent,
    };
    (badness, fit)
}

fn shrunk(excess: Scaled, shrink: Scaled) -> (i32, Fit) {
    if excess > shrink {
        return (INFINITELY_BAD + 1, Fit::Tight);
    }
    let badness = badness(excess, shrink);
    let fit = if badness > 12 {
        Fit::Tight
    } else {
        Fit::Decent
    };
    (badness, fit)
}

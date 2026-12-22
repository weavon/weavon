//! The page builder, as the TeXbook describes it in chapters 15 and 23.

use std::collections::BTreeMap;

use crate::budget::Meter;
use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::list::{GroupData, GroupKind, Mode};
use crate::node::{BoxKind, BoxNode, BoxRef, GlueKind, Insert, List, Node, Nodes};
use crate::pack::BoxSpec;
use crate::paragraph::{AWFUL, FORCED_BREAK, NO_BREAK};
use crate::primitives::{DimenParam, Expand, GlueParam, IntParam, PageDimen, PageInt, ToksParam};
use crate::scaled::{Glue, INFINITELY_BAD, MAX_DIMEN, Order, Scaled, badness};
use crate::store::{Glues, Scalars, Value, Var};
use crate::token::{Token, TokenList};

/// The box register of a complete page.
pub(crate) const PAGE_BOX: u32 = 255;

/// The cost of a page that needs too much stretch.
const DEPLORABLE: i32 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Contents {
    #[default]
    Empty,
    InsertsOnly,
    Boxes,
}

/// The five marks of a class. An empty mark is different from no mark.
#[derive(Debug, Clone, Default)]
pub(crate) struct Marks {
    top: Option<TokenList>,
    first: Option<TokenList>,
    last: Option<TokenList>,
    split_first: Option<TokenList>,
    split_last: Option<TokenList>,
}

/// The inserts of one class on the current page.
#[derive(Debug)]
struct PageInsert {
    class: u8,
    size: Scaled,
    /// The number of inserts of the class that the page has, and the number
    /// before the best break. A later insert waits for the next page.
    count: usize,
    best: usize,
    split: Option<Split>,
}

/// The insert that the page cannot have in full.
#[derive(Debug, Clone, Copy)]
struct Split {
    number: usize,
    /// The index of the node at the break, or `None` for the end.
    at: Option<usize>,
}

/// The last node that went to the page, for `\lastskip` and its family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LastNode {
    #[default]
    None,
    Penalty(i32),
    Kern(Scaled),
    Glue(Glue),
    Other(i32),
}

impl LastNode {
    pub(crate) fn of(node: &Node) -> LastNode {
        match node {
            Node::Penalty(penalty) => LastNode::Penalty(*penalty),
            Node::Kern(size, _) => LastNode::Kern(*size),
            _ => match node.glue() {
                Some(glue) => LastNode::Glue(glue),
                None => LastNode::Other(node.type_number()),
            },
        }
    }
}

impl LastNode {
    /// The value of `\lastnodetype`.
    pub(crate) fn type_number(self) -> i32 {
        match self {
            LastNode::None => -1,
            LastNode::Penalty(_) => 13,
            LastNode::Kern(_) => 12,
            LastNode::Glue(_) => 11,
            LastNode::Other(number) => number,
        }
    }
}

#[derive(Debug)]
pub(crate) struct PageBuilder {
    nodes: Nodes,
    contents: Contents,
    /// The values of `\pagetotal` and its family, by [`PageDimen`].
    sizes: [Scaled; 9],
    max_depth: Scaled,
    least_cost: i32,
    /// The number of nodes before the best break.
    best_break: usize,
    best_size: Scaled,
    inserts: Vec<PageInsert>,
    pub(crate) last: LastNode,
    pub(crate) discards: Nodes,
    pub(crate) split_discards: Nodes,
    pub(crate) marks: BTreeMap<u32, Marks>,
    /// The number of open input frames below the text of `\output`, while it
    /// runs.
    output: Option<usize>,
}

/// The heights and the glue of the nodes before a break.
#[derive(Debug, Clone, Copy, Default)]
struct Heights {
    height: Scaled,
    depth: Scaled,
    stretch: [Scaled; 4],
    shrink: Scaled,
}

impl Heights {
    fn add(&mut self, height: Scaled, depth: Scaled) {
        self.height += self.depth + height;
        self.depth = depth;
    }

    fn limit_depth(&mut self, max: Scaled) {
        if self.depth > max {
            self.height += self.depth - max;
            self.depth = max;
        }
    }

    fn badness(&self, goal: Scaled) -> i32 {
        if self.height < goal {
            if self.stretch[1..] != [Scaled::ZERO; 3] {
                return 0;
            }
            return badness(goal - self.height, self.stretch[0]);
        }
        let excess = self.height - goal;
        if excess > self.shrink {
            return AWFUL;
        }
        badness(excess, self.shrink)
    }
}

fn cost_of(badness: i32, penalty: i32, inserts: i32) -> i32 {
    match badness {
        AWFUL => AWFUL,
        _ if penalty <= FORCED_BREAK => penalty,
        _ if badness < INFINITELY_BAD => badness.wrapping_add(penalty).wrapping_add(inserts),
        _ => DEPLORABLE,
    }
}

fn box_height(node: &Node) -> Option<(Scaled, Scaled)> {
    match node {
        Node::Box(boxed) => Some((boxed.height, boxed.depth)),
        Node::Rule(rule) => Some((rule.height, rule.depth)),
        _ => None,
    }
}

impl PageBuilder {
    pub(crate) fn new(meter: &Meter) -> Self {
        PageBuilder {
            nodes: Nodes::new(meter),
            contents: Contents::Empty,
            sizes: [Scaled::ZERO; 9],
            max_depth: Scaled::ZERO,
            least_cost: AWFUL,
            best_break: 0,
            best_size: Scaled::ZERO,
            inserts: Vec::new(),
            last: LastNode::None,
            discards: Nodes::new(meter),
            split_discards: Nodes::new(meter),
            marks: BTreeMap::new(),
            output: None,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub(crate) fn size(&self, name: PageDimen) -> Scaled {
        if self.contents == Contents::Empty && self.output.is_none() {
            return match name {
                PageDimen::Goal => Scaled::MAX,
                _ => Scaled::ZERO,
            };
        }
        self.sizes[name as usize]
    }

    pub(crate) fn set_size(&mut self, name: PageDimen, size: Scaled) {
        self.sizes[name as usize] = size;
    }

    fn size_mut(&mut self, name: PageDimen) -> &mut Scaled {
        &mut self.sizes[name as usize]
    }

    fn heights(&self) -> Heights {
        let size = |name| self.sizes[name as usize];
        Heights {
            height: size(PageDimen::Total),
            depth: size(PageDimen::Depth),
            stretch: [
                size(PageDimen::Stretch),
                size(PageDimen::FilStretch),
                size(PageDimen::FillStretch),
                size(PageDimen::FilllStretch),
            ],
            shrink: size(PageDimen::Shrink),
        }
    }

    fn set_heights(&mut self, heights: Heights) {
        for (name, size) in [
            (PageDimen::Total, heights.height),
            (PageDimen::Depth, heights.depth),
            (PageDimen::Stretch, heights.stretch[0]),
            (PageDimen::FilStretch, heights.stretch[1]),
            (PageDimen::FillStretch, heights.stretch[2]),
            (PageDimen::FilllStretch, heights.stretch[3]),
            (PageDimen::Shrink, heights.shrink),
        ] {
            self.set_size(name, size);
        }
    }
}

impl Engine<'_> {
    /// The main vertical list, which has the nodes that wait for the page.
    fn contributions(&mut self) -> &mut Nodes {
        match self.nest.first_mut() {
            Some(level) => &mut level.nodes,
            None => &mut self.list.nodes,
        }
    }

    /// Moves the nodes of the main vertical list to the current page. When the
    /// page is full, it starts the output routine.
    pub(crate) fn build_page(&mut self) -> Run<()> {
        if self.page.output.is_some() || self.contributions().is_empty() {
            return Ok(());
        }
        let new = self.nodes();
        let mut nodes = std::mem::replace(self.contributions(), new);
        self.charge(nodes.len())?;
        // The last node is the next one.
        let mut waiting = self.nodes();
        waiting.extend(nodes.drain(..).rev())?;
        while !waiting.is_empty() {
            self.charge(1)?;
            if !self.move_to_page(&mut waiting)? {
                break;
            }
        }
        if !waiting.is_empty() {
            self.charge(waiting.len())?;
            nodes.extend(waiting.drain(..).rev())?;
            *self.contributions() = nodes;
        }
        Ok(())
    }

    /// Handles the next node. Returns `false` when the page builder has to
    /// wait.
    fn move_to_page(&mut self, waiting: &mut Nodes) -> Run<bool> {
        let Some(node) = waiting.last_mut() else {
            return Ok(false);
        };
        self.page.last = LastNode::of(node);
        let has_boxes = self.page.contents == Contents::Boxes;
        let penalty = match node {
            Node::Box(_) | Node::Rule(_) => {
                let (height, depth) = box_height(node).unwrap_or_default();
                if !has_boxes {
                    if self.page.contents == Contents::Empty {
                        self.start_page();
                    }
                    self.page.contents = Contents::Boxes;
                    waiting.push(self.top_glue(GlueParam::TopSkip, height))?;
                    return Ok(true);
                }
                let mut heights = self.page.heights();
                heights.add(height, depth);
                self.page.set_heights(heights);
                None
            }
            Node::Glue(..) | Node::Leaders(_) | Node::Kern(..) | Node::Penalty(_) if !has_boxes => {
                if let Some(node) = waiting.pop()
                    && self.vars.int(IntParam::SavingVDiscards) > 0
                {
                    self.page.discards.push(node)?;
                }
                return Ok(true);
            }
            Node::Glue(..) | Node::Leaders(_) => self
                .page
                .nodes
                .last()
                .is_some_and(Node::is_solid)
                .then_some(0),
            Node::Kern(..) => match waiting.len().checked_sub(2).map(|next| &waiting[next]) {
                None => return Ok(false),
                Some(next) => next.glue().map(|_| 0),
            },
            Node::Penalty(penalty) => Some(*penalty),
            Node::Insert(insert) => {
                let insert = insert.clone();
                self.add_insert(&insert)?;
                None
            }
            _ => None,
        };
        if let Some(penalty) = penalty
            && penalty < NO_BREAK
            && self.is_page_complete(penalty)
        {
            self.fire_up(waiting)?;
            return Ok(self.page.output.is_none());
        }
        let Some(mut node) = waiting.pop() else {
            return Ok(false);
        };
        let mut heights = self.page.heights();
        match &node {
            Node::Glue(..) | Node::Leaders(_) => {
                if let Some(finite) = self.with_finite_page_shrink(&node, "page")? {
                    node = finite;
                }
                let glue = node.glue().unwrap_or_default();
                heights.stretch[glue.stretch_order as usize] += glue.stretch;
                heights.shrink += glue.shrink;
                heights.add(glue.width, Scaled::ZERO);
            }
            Node::Kern(size, _) => heights.add(*size, Scaled::ZERO),
            _ => {}
        }
        heights.limit_depth(self.page.max_depth);
        self.page.set_heights(heights);
        self.page.nodes.push(node)?;
        Ok(true)
    }

    /// Returns a node with finite shrink in place of a node with infinite
    /// shrink.
    fn with_finite_page_shrink(&mut self, node: &Node, place: &str) -> Run<Option<Node>> {
        match node.glue() {
            Some(mut glue) if glue.shrink_order != Order::Normal && glue.shrink.0 != 0 => {
                self.report(Problem::InfiniteShrink, place)?;
                glue.shrink_order = Order::Normal;
                self.with_glue(node, glue).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// Fixes the size of a page at its first box or insert.
    fn start_page(&mut self) {
        self.page.sizes = [Scaled::ZERO; 9];
        let goal = self.vars.size(DimenParam::VSize);
        self.page.set_size(PageDimen::Goal, goal);
        self.page.max_depth = self.vars.size(DimenParam::MaxDepth);
        self.page.least_cost = AWFUL;
    }

    /// The glue before the first box of a page. The box and the glue have the
    /// height of the parameter together.
    fn top_glue(&self, param: GlueParam, height: Scaled) -> Node {
        let mut glue = self.vars.glue(param);
        glue.width = (glue.width - height).max(Scaled::ZERO);
        Node::param(glue, param)
    }

    /// Compares a break before the next node with the best break. Returns
    /// `true` when the page has to end.
    fn is_page_complete(&mut self, penalty: i32) -> bool {
        let inserts = self.page_ints[PageInt::InsertPenalties as usize];
        let goal = self.page.sizes[PageDimen::Goal as usize];
        let badness = self.page.heights().badness(goal);
        let cost = match inserts {
            10_000.. => AWFUL,
            _ => cost_of(badness, penalty, inserts),
        };
        if cost <= self.page.least_cost {
            self.page.best_break = self.page.nodes.len();
            self.page.best_size = goal;
            self.page.least_cost = cost;
            for insert in &mut self.page.inserts {
                insert.best = insert.count;
            }
        }
        cost == AWFUL || penalty <= FORCED_BREAK
    }

    /// The part of the page height that `size` of an insert takes.
    fn insert_room(&self, class: u8, size: Scaled) -> Scaled {
        match self.vars.scalar(Scalars::Count, u32::from(class)) {
            1000 => size,
            factor => Scaled(size.0 / 1000).times(factor),
        }
    }

    fn delete_box(&mut self, register: u32, problem: Problem) -> Run<()> {
        self.report(problem, register.to_string())?;
        self.vars.replace_box(register, None).map(drop)
    }

    fn ensure_vbox(&mut self, class: u8) -> Run<()> {
        let register = u32::from(class);
        let boxed = self.vars.boxed(register);
        if boxed.is_some_and(|boxed| boxed.kind == BoxKind::Horizontal) {
            self.delete_box(register, Problem::InsertNeedsVBox)?;
        }
        Ok(())
    }

    fn insert_skip(&self, class: u8) -> Glue {
        match self.vars.get(Var::Glue(Glues::Skip, u32::from(class))) {
            Value::Glue(glue) => glue,
            _ => Glue::default(),
        }
    }

    fn add_insert(&mut self, insert: &Insert) -> Run<()> {
        if self.page.contents == Contents::Empty {
            self.start_page();
            self.page.contents = Contents::InsertsOnly;
        }
        let class = insert.class;
        let register = u32::from(class);
        let found = self
            .page
            .inserts
            .binary_search_by_key(&class, |entry| entry.class);
        let at = match found {
            Ok(at) => at,
            Err(at) => {
                self.ensure_vbox(class)?;
                let size = match self.vars.boxed(register) {
                    Some(boxed) => boxed.height + boxed.depth,
                    None => Scaled::ZERO,
                };
                let skip = self.insert_skip(class);
                let room = self.insert_room(class, size) + skip.width;
                *self.page.size_mut(PageDimen::Goal) -= room;
                let mut heights = self.page.heights();
                heights.stretch[skip.stretch_order as usize] += skip.stretch;
                heights.shrink += skip.shrink;
                self.page.set_heights(heights);
                if skip.shrink_order != Order::Normal && skip.shrink.0 != 0 {
                    self.report(Problem::InfiniteShrink, format!("skip{class}"))?;
                }
                self.page.inserts.insert(
                    at,
                    PageInsert {
                        class,
                        size,
                        count: 0,
                        best: 0,
                        split: None,
                    },
                );
                at
            }
        };
        let penalties = PageInt::InsertPenalties as usize;
        if self.page.inserts[at].split.is_some() {
            self.page_ints[penalties] = self.page_ints[penalties].wrapping_add(insert.cost);
            return Ok(());
        }
        self.page.inserts[at].count += 1;
        let used = self.page.inserts[at].size;
        let goal = self.page.sizes[PageDimen::Goal as usize];
        let heights = self.page.heights();
        let left = goal - heights.height - heights.depth;
        let limit = Scaled(self.vars.scalar(Scalars::Dimen, register));
        let room = self.insert_room(class, insert.size);
        let fits = room.0 <= 0 || room <= left + heights.shrink;
        if fits && insert.size + used <= limit {
            *self.page.size_mut(PageDimen::Goal) -= room;
            self.page.inserts[at].size += insert.size;
            return Ok(());
        }
        let factor = self.vars.scalar(Scalars::Count, register);
        let height = match factor {
            ..=0 => Scaled::MAX,
            1000 => left,
            _ => Scaled(left.0 / factor).times(1000),
        };
        let height = height.min(limit - used);
        let (place, size) =
            self.find_vertical_break(insert.list.nodes(), height, insert.max_depth)?;
        let entry = &mut self.page.inserts[at];
        entry.size += size;
        entry.split = Some(Split {
            number: entry.count,
            at: place,
        });
        let room = self.insert_room(class, size);
        *self.page.size_mut(PageDimen::Goal) -= room;
        let penalty = match place.map(|place| &insert.list.nodes()[place]) {
            None => FORCED_BREAK,
            Some(Node::Penalty(penalty)) => *penalty,
            Some(_) => 0,
        };
        self.page_ints[penalties] = self.page_ints[penalties].wrapping_add(penalty);
        Ok(())
    }

    /// Finds the best place for a break of a vertical list whose height is
    /// `goal`. Returns the index of the node at the break, or `None` for the
    /// end, and the size of the nodes before it.
    fn find_vertical_break(
        &mut self,
        nodes: &[Node],
        goal: Scaled,
        max_depth: Scaled,
    ) -> Run<(Option<usize>, Scaled)> {
        let mut heights = Heights::default();
        let mut least = AWFUL;
        let mut best = None;
        let mut best_size = Scaled::ZERO;
        for index in 0..=nodes.len() {
            self.charge(1)?;
            let node = nodes.get(index);
            // Glue at the start is not a legal breakpoint.
            let previous = &nodes[index.saturating_sub(1).min(nodes.len())..];
            let penalty = match node {
                None => Some(FORCED_BREAK),
                Some(Node::Glue(..) | Node::Leaders(_)) => {
                    previous.first().is_some_and(Node::is_solid).then_some(0)
                }
                Some(Node::Kern(..)) => nodes.get(index + 1).and_then(Node::glue).map(|_| 0),
                Some(Node::Penalty(penalty)) => Some(*penalty),
                Some(node) => {
                    if let Some((height, depth)) = box_height(node) {
                        heights.add(height, depth);
                    }
                    None
                }
            };
            if let Some(penalty) = penalty
                && penalty < NO_BREAK
            {
                let cost = cost_of(heights.badness(goal), penalty, 0);
                if cost <= least {
                    best = node.map(|_| index);
                    least = cost;
                    best_size = heights.height + heights.depth;
                }
                if cost == AWFUL || penalty <= FORCED_BREAK {
                    break;
                }
            }
            match node {
                Some(node @ (Node::Glue(..) | Node::Leaders(_))) => {
                    let glue = node.glue().unwrap_or_default();
                    if glue.shrink_order != Order::Normal && glue.shrink.0 != 0 {
                        self.report(Problem::InfiniteShrink, "vsplit")?;
                    }
                    heights.stretch[glue.stretch_order as usize] += glue.stretch;
                    heights.shrink += glue.shrink;
                    heights.add(glue.width, Scaled::ZERO);
                }
                Some(Node::Kern(size, _)) => heights.add(*size, Scaled::ZERO),
                _ => {}
            }
            heights.limit_depth(max_depth);
        }
        Ok((best, best_size))
    }

    /// Removes the discardable nodes at the start of the rest of a split list
    /// and adds the glue of `\splittopskip`.
    fn prune_top(&mut self, nodes: &mut Nodes, top: Glue, keeps_discards: bool) -> Run<Nodes> {
        self.charge(nodes.len())?;
        let mut out = self.nodes();
        let mut is_top = true;
        for node in nodes.drain(..) {
            if !is_top {
                out.push(node)?;
                continue;
            }
            if let Some((height, _)) = box_height(&node) {
                is_top = false;
                let width = (top.width - height).max(Scaled::ZERO);
                out.push(Node::param(Glue { width, ..top }, GlueParam::SplitTopSkip))?;
                out.push(node)?;
            } else if node.is_solid() {
                out.push(node)?;
            } else if keeps_discards {
                self.page.split_discards.push(node)?;
            }
        }
        Ok(out)
    }

    /// Runs `\vsplit`.
    pub(crate) fn split_box(&mut self, register: u32, height: Scaled) -> Run<Option<BoxRef>> {
        self.page.split_discards = self.nodes();
        for marks in self.page.marks.values_mut() {
            marks.split_first = None;
            marks.split_last = None;
        }
        self.charge(self.page.marks.len())?;
        let Some(boxed) = self.vars.boxed(register).cloned() else {
            return Ok(None);
        };
        if boxed.kind == BoxKind::Horizontal {
            self.report(Problem::SplitNeedsVBox, "")?;
            return Ok(None);
        }
        let max_depth = self.vars.size(DimenParam::SplitMaxDepth);
        let (place, _) = self.find_vertical_break(boxed.list.nodes(), height, max_depth)?;
        let mut before = self.nodes();
        let mut after = self.nodes();
        let end = place.unwrap_or(boxed.list.nodes().len());
        self.charge(boxed.list.nodes().len())?;
        for (index, node) in boxed.list.nodes().iter().enumerate() {
            let node = match node.glue() {
                // The search reported the glue that it made finite.
                Some(mut glue) if index < end && glue.shrink_order != Order::Normal => {
                    glue.shrink_order = Order::Normal;
                    self.with_glue(node, glue)?
                }
                _ => node.clone(),
            };
            if index >= end {
                after.push(node)?;
                continue;
            }
            if let Node::Mark(mark) = &node {
                let marks = self.marks_of(mark.class)?;
                marks.split_first.get_or_insert_with(|| mark.text.clone());
                marks.split_last = Some(mark.text.clone());
            }
            before.push(node)?;
        }
        let keeps = self.vars.int(IntParam::SavingVDiscards) > 0;
        let top = self.vars.glue(GlueParam::SplitTopSkip);
        let rest = self.prune_top(&mut after, top, keeps)?;
        let rest = match rest.is_empty() {
            true => None,
            false => {
                let boxed = self.vpack(rest, BoxSpec::Natural, Scaled::MAX)?;
                Some(self.boxed(boxed)?)
            }
        };
        self.vars.replace_box(register, rest)?;
        let boxed = self.vpack(before, BoxSpec::To(height), max_depth)?;
        self.boxed(boxed).map(Some)
    }

    fn marks_of(&mut self, class: u32) -> Run<&mut Marks> {
        match self.page.marks.entry(class) {
            std::collections::btree_map::Entry::Occupied(entry) => Ok(entry.into_mut()),
            std::collections::btree_map::Entry::Vacant(entry) => {
                self.meter.keep(size_of::<Marks>() * 2)?;
                Ok(entry.insert(Marks::default()))
            }
        }
    }

    /// The text of `\topmark` or of a similar command.
    pub(crate) fn mark_text(&self, command: Expand, class: u32) -> TokenList {
        let Some(marks) = self.page.marks.get(&class) else {
            return TokenList::default();
        };
        let text = match command {
            Expand::TopMark | Expand::TopMarks => &marks.top,
            Expand::FirstMark | Expand::FirstMarks => &marks.first,
            Expand::BotMark | Expand::BotMarks => &marks.last,
            Expand::SplitFirstMark | Expand::SplitFirstMarks => &marks.split_first,
            _ => &marks.split_last,
        };
        text.clone().unwrap_or_default()
    }

    /// Puts the page up to its best break into box 255 and starts the output
    /// routine. The nodes after the break go back to `waiting`.
    fn fire_up(&mut self, waiting: &mut Nodes) -> Run<()> {
        let best = self.page.best_break;
        self.charge(self.page.nodes.len() + self.page.marks.len())?;
        // The break before the next node leaves the full page before it.
        let at_break = match best < self.page.nodes.len() {
            true => self.page.nodes.node_mut(best),
            false => waiting.last_mut(),
        };
        let mut output_penalty = NO_BREAK;
        if let Some(Node::Penalty(penalty)) = at_break {
            output_penalty = std::mem::replace(penalty, NO_BREAK);
        }
        let param = IntParam::OutputPenalty.into();
        self.vars.set(param, Value::Int(output_penalty), true)?;
        for marks in self.page.marks.values_mut() {
            if marks.last.is_some() {
                marks.top.clone_from(&marks.last);
                marks.first = None;
            }
        }
        if self.vars.boxed(PAGE_BOX).is_some() {
            self.delete_box(PAGE_BOX, Problem::PageBoxNotVoid)?;
        }
        self.page_ints[PageInt::InsertPenalties as usize] = 0;
        let new = self.nodes();
        let mut nodes = std::mem::replace(&mut self.page.nodes, new);
        waiting.extend(nodes.drain(best..).rev())?;
        let (page, held) = self.take_inserts(nodes)?;
        for marks in self.page.marks.values_mut() {
            if marks.first.is_none() {
                marks.first.clone_from(&marks.top);
            }
        }
        let size = BoxSpec::To(self.page.best_size);
        let boxed = self.vpack_quietly(page, size, self.page.max_depth)?;
        let boxed = self.boxed(boxed)?;
        self.vars.replace_box(PAGE_BOX, Some(boxed))?;
        self.page.contents = Contents::Empty;
        self.page.last = LastNode::None;
        self.page.set_size(PageDimen::Depth, Scaled::ZERO);
        self.page.max_depth = Scaled::ZERO;
        self.page.inserts.clear();
        self.page.nodes = held;
        self.start_output(waiting)
    }

    /// Packs the page with no report. Its glue does not have to be good.
    fn vpack_quietly(&mut self, nodes: Nodes, spec: BoxSpec, max_depth: Scaled) -> Run<BoxNode> {
        let count = self.bad_boxes.len();
        let boxed = self.vpack(nodes, spec, max_depth)?;
        self.bad_boxes.truncate(count);
        Ok(boxed)
    }

    /// Moves the inserts of a page to their boxes. Returns the page without
    /// them, and the inserts that wait for the next page.
    fn take_inserts(&mut self, mut nodes: Nodes) -> Run<(Nodes, Nodes)> {
        let holds = self.vars.int(IntParam::HoldingInserts) > 0;
        let mut page = self.nodes();
        let mut held = self.nodes();
        let inserts = std::mem::take(&mut self.page.inserts);
        let mut seen = vec![0; inserts.len()];
        let mut lists: Vec<Option<Nodes>> = Vec::new();
        for insert in &inserts {
            let mut list = None;
            if insert.best > 0 && !holds {
                self.ensure_vbox(insert.class)?;
                let boxed = self.vars.replace_box(u32::from(insert.class), None)?;
                let old = boxed.map(|boxed| boxed.take().list).unwrap_or_default();
                self.charge(old.nodes().len())?;
                list = Some(old.thaw(&self.meter)?);
            }
            lists.push(list);
        }
        for node in nodes.drain(..) {
            self.charge(1)?;
            match node {
                Node::Insert(insert) if !holds => {
                    let class = insert.class;
                    let Some(at) = inserts.iter().position(|entry| entry.class == class) else {
                        continue;
                    };
                    seen[at] += 1;
                    let number = seen[at];
                    let entry = &inserts[at];
                    let list = lists[at].as_mut().filter(|_| number <= entry.best);
                    let Some(list) = list else {
                        held.push(Node::Insert(insert))?;
                        self.page_ints[PageInt::InsertPenalties as usize] += 1;
                        continue;
                    };
                    let split = entry.split.filter(|split| {
                        split.number == number && number == entry.best && split.at.is_some()
                    });
                    let mut insert = insert.take();
                    let count = insert.list.nodes().len();
                    self.charge(count)?;
                    let end = split.and_then(|split| split.at).unwrap_or(count);
                    list.extend(insert.list.nodes()[..end].iter().cloned())?;
                    if split.is_none() {
                        continue;
                    }
                    let mut rest = self.nodes();
                    rest.extend(insert.list.nodes()[end..].iter().cloned())?;
                    let rest = self.prune_top(&mut rest, insert.split_top, false)?;
                    if rest.is_empty() {
                        continue;
                    }
                    let boxed = self.vpack(rest, BoxSpec::Natural, Scaled::MAX)?;
                    insert.size = boxed.height + boxed.depth;
                    insert.list = boxed.list;
                    held.push(Node::Insert(self.hold(insert)?))?;
                    self.page_ints[PageInt::InsertPenalties as usize] += 1;
                }
                node => {
                    if let Node::Mark(mark) = &node {
                        let marks = self.marks_of(mark.class)?;
                        marks.first.get_or_insert_with(|| mark.text.clone());
                        marks.last = Some(mark.text.clone());
                    }
                    page.push(node)?;
                }
            }
        }
        for (insert, list) in inserts.iter().zip(lists) {
            if let Some(list) = list {
                let boxed = self.vpack(list, BoxSpec::Natural, Scaled::MAX)?;
                let boxed = self.boxed(boxed)?;
                self.vars
                    .replace_box(u32::from(insert.class), Some(boxed))?;
            }
        }
        Ok((page, held))
    }

    fn start_output(&mut self, waiting: &mut Nodes) -> Run<()> {
        let output = self.vars.toks(ToksParam::Output);
        if !output.tokens().is_empty() {
            let cycles = self.page_ints[PageInt::DeadCycles as usize];
            if cycles < self.vars.int(IntParam::MaxDeadCycles) {
                self.page_ints[PageInt::DeadCycles as usize] += 1;
                self.push_level(Mode::InternalVertical)?;
                self.page.output = Some(self.open_frames());
                self.push_list(output)?;
                self.enter_group(GroupKind::Output, GroupData::None)?;
                self.reset_paragraph()?;
                return self.scan_left_brace();
            }
            self.report(Problem::OutputLoop, cycles.to_string())?;
        }
        let new = self.nodes();
        let mut held = std::mem::replace(&mut self.page.nodes, new);
        waiting.extend(held.drain(..).rev())?;
        self.page.discards = self.nodes();
        if let Some(boxed) = self.vars.replace_box(PAGE_BOX, None)? {
            self.ship_out(&boxed)?;
        }
        Ok(())
    }

    /// Runs the page builder again after the end of the output routine.
    pub(crate) fn finish_output_group(&mut self) -> Run<()> {
        self.end_paragraph()?;
        let below = self.page.output.take().unwrap_or(0);
        if self.open_frames() != below {
            self.report(Problem::UnbalancedOutput, "")?;
            while self.open_frames() > below && self.fetch()?.is_some() {}
        }
        self.leave_group()?;
        self.page_ints[PageInt::InsertPenalties as usize] = 0;
        if self.vars.boxed(PAGE_BOX).is_some() {
            self.delete_box(PAGE_BOX, Problem::PageBoxNotUsed)?;
        }
        let new = self.nodes();
        let mut nodes = std::mem::replace(&mut self.page.nodes, new);
        let mut own = self.pop_level();
        let new = self.nodes();
        let mut later = std::mem::replace(self.contributions(), new);
        self.charge(own.len() + later.len())?;
        nodes.extend(own.drain(..))?;
        nodes.extend(later.drain(..))?;
        *self.contributions() = nodes;
        self.page.discards = self.nodes();
        self.build_page()
    }

    /// Runs `\end` in the main vertical list. Adds material that makes the
    /// page builder ship the rest of the text, until nothing is left.
    pub(crate) fn run_end(&mut self, token: Option<Token>) -> Run<()> {
        let is_done = self.page.is_empty()
            && self.list.nodes.is_empty()
            && self.page_ints[PageInt::DeadCycles as usize] == 0;
        if is_done {
            self.ended = true;
            return Ok(());
        }
        const LAST_PENALTY: i32 = -(1 << 30);
        self.back_some(token)?;
        let mut line = BoxNode::empty(BoxKind::Horizontal);
        line.width = self.vars.size(DimenParam::HSize);
        let line = Node::Box(self.boxed(line)?);
        let fill = Glue {
            stretch: Scaled(1 << 16),
            stretch_order: Order::Fill,
            ..Glue::default()
        };
        self.list.nodes.extend([
            line,
            Node::Glue(fill, GlueKind::Normal),
            Node::Penalty(LAST_PENALTY),
        ])?;
        self.build_page()
    }

    /// Takes the nodes that `\pagediscards` or `\splitdiscards` gives.
    pub(crate) fn take_discards(&mut self, of_page: bool) -> Run<List> {
        let new = self.nodes();
        let nodes = match of_page {
            true => std::mem::replace(&mut self.page.discards, new),
            false => std::mem::replace(&mut self.page.split_discards, new),
        };
        self.freeze(nodes)
    }
}

const _: () = assert!(MAX_DIMEN == AWFUL, "TeX uses one number for both");

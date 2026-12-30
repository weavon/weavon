//! Builds the tree of a document from its lines.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use crate::address::{Address, Step};
use crate::doc_tree::{Doubt, KnownLevels, Node, Tail};
use crate::hidden::{Hidden, hidden_part};
use crate::label::PartKind;
use crate::levels::{self, Entry};
use crate::scan::{Lead, Line, Mark, Segment};

pub(crate) fn nodes(
    text: &str,
    (lines, segments): &(Vec<Line>, Vec<Segment>),
    known: &KnownLevels,
) -> (Vec<Node>, Vec<Hidden>) {
    let mut builder = Builder {
        known,
        nodes: vec![Node {
            address: Address::document(),
            title: None,
            index: 0,
            parent: 0,
            subtree_end: 0,
            span: 0..text.len(),
            own_end: 0,
            label_span: 0..0,
            heading: None,
            place: None,
            address_doubt: None,
            uncertain_end: None,
            tail: None,
            inline_label: None,
        }],
        copies: HashMap::new(),
        open: vec![0],
        last_section: None,
        segment_end: text.len(),
    };
    builder.read(lines, segments, text);
    builder.finish(text)
}

enum Event {
    Mark(Mark),
    Text {
        start: usize,
        heading_like: bool,
        note: bool,
    },
    Unclear {
        start: usize,
        numbered: bool,
    },
}

struct Container {
    head: usize,
    heading_only: bool,
    signed: bool,
    events: Vec<Event>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Boundary {
    Numbered,
    Heading,
    Closing,
    Segment,
}

struct Head {
    step: Step,
    span: Range<usize>,
    id: Range<usize>,
    title: Option<String>,
    boundary: Boundary,
}

struct Builder<'a> {
    known: &'a KnownLevels,
    nodes: Vec<Node>,
    copies: HashMap<(usize, Step), u32>,
    open: Vec<usize>,
    last_section: Option<usize>,
    segment_end: usize,
}

impl Builder<'_> {
    fn read(&mut self, lines: &[Line], segments: &[Segment], text: &str) {
        let mut container = Container {
            head: 0,
            heading_only: false,
            signed: false,
            events: Vec::new(),
        };
        for segment in segments {
            for i in segment.lines.clone() {
                let line = &lines[i];
                let start = line.span.start;
                let Some((head, heading_only)) = head(line, text) else {
                    container.events.extend(match &line.lead {
                        Lead::Paragraphs(marks) => marks.iter().cloned().map(Event::Mark).collect(),
                        Lead::Unclear { numbered } => vec![Event::Unclear {
                            start,
                            numbered: *numbered,
                        }],
                        Lead::Text { heading_like, note } => vec![Event::Text {
                            start,
                            heading_like: *heading_like,
                            note: *note,
                        }],
                        _ => Vec::new(),
                    });
                    continue;
                };
                let keep = self
                    .open
                    .iter()
                    .position(|open| !self.stays_open(*open, &head.step))
                    .unwrap_or(self.open.len());
                let closed = self.open.split_off(keep);
                self.close(container, head.boundary, &closed, start);
                if i == segment.lines.start {
                    self.segment_end = lines
                        .get(segment.lines.end)
                        .map_or(text.len(), |line| line.span.start);
                }
                container = Container {
                    head: self.open_head(head, heading_only),
                    heading_only,
                    signed: segment.signed,
                    events: match &line.lead {
                        Lead::Section { marks, .. } => {
                            marks.iter().cloned().map(Event::Mark).collect()
                        }
                        _ => Vec::new(),
                    },
                };
            }
        }
        let closed = self.open.split_off(1);
        self.close(container, Boundary::Segment, &closed, text.len());
    }

    fn stays_open(&self, open: usize, next: &Step) -> bool {
        let rank = |kind: PartKind| match kind {
            PartKind::Chapter => 1,
            PartKind::Part => 2,
            PartKind::Subpart => 3,
            PartKind::Article => 4,
            _ => 0,
        };
        match (self.nodes[open].address.steps().last(), next) {
            (None, _) => true,
            (Some(Step::Part(outer)), Step::Part(inner)) => rank(outer.kind()) < rank(inner.kind()),
            (Some(Step::Part(outer)), Step::Closing | Step::Heading(_)) => {
                outer.kind().is_attachment()
            }
            (Some(Step::Part(_)), Step::Section(_)) => true,
            (Some(Step::Section(outer)), Step::Section(inner)) => inner.is_inside(outer),
            _ => false,
        }
    }

    fn is_attachment(&self, index: usize) -> bool {
        matches!(
            self.nodes[index].address.steps().last(),
            Some(Step::Part(label)) if label.kind().is_attachment()
        )
    }

    fn open_head(&mut self, head: Head, heading_only: bool) -> usize {
        let base = self
            .open
            .iter()
            .copied()
            .find(|open| self.is_attachment(*open))
            .unwrap_or(0);
        let parent = self.open.last().copied().unwrap_or(0);
        let heading = heading_only.then(|| head.span.clone());
        let index = self.push(base, parent, head.step, head.span, head.id);
        self.nodes[index].heading = heading;
        self.nodes[index].title = head.title;
        let number = match self.nodes[index].address.steps().last() {
            Some(Step::Section(number)) => number.clone(),
            _ => {
                self.last_section = None;
                self.open.push(index);
                return index;
            }
        };
        if let Some(last) = self.last_section.replace(index)
            && let Some(Step::Section(before)) = self.nodes[last].address.steps().last()
            && *before >= number
        {
            self.nodes[last].address_doubt = Some(Doubt::Order);
            self.nodes[index].address_doubt = Some(Doubt::Order);
        }
        self.open.push(index);
        index
    }

    fn push(
        &mut self,
        base: usize,
        parent: usize,
        step: Step,
        span: Range<usize>,
        label_span: Range<usize>,
    ) -> usize {
        let index = self.nodes.len();
        let copy = self.copies.entry((base, step.clone())).or_insert(0);
        *copy += 1;
        let address = self.nodes[base].address.child(step, *copy);
        self.nodes.push(Node {
            address,
            title: None,
            index,
            parent,
            subtree_end: index + 1,
            own_end: span.end,
            span,
            label_span,
            heading: None,
            place: None,
            address_doubt: None,
            uncertain_end: None,
            tail: None,
            inline_label: None,
        });
        index
    }

    fn close(&mut self, container: Container, next: Boundary, closed: &[usize], end: usize) {
        let (paragraphs, loose) = self.add_paragraphs(&container, next, end);
        let texts: Vec<(usize, bool)> = container
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Text {
                    start,
                    heading_like,
                    ..
                } => Some((*start, *heading_like)),
                _ => None,
            })
            .collect();
        let body_line = usize::from(container.heading_only && !paragraphs);
        let open_from = match next {
            Boundary::Segment if container.signed => None,
            Boundary::Segment if paragraphs => loose,
            Boundary::Segment => texts.get(body_line).map(|(start, _)| *start),
            Boundary::Numbered => texts
                .last()
                .filter(|(_, heading_like)| *heading_like && texts.len() > body_line)
                .map(|(start, _)| *start)
                .filter(|start| !paragraphs || loose.is_some_and(|loose| loose <= *start)),
            Boundary::Heading | Boundary::Closing => None,
        };
        let Some(start) = open_from else {
            return;
        };
        for index in closed {
            if !self.is_attachment(*index) {
                self.nodes[*index].uncertain_end.get_or_insert(start..end);
            }
        }
    }

    fn add_paragraphs(
        &mut self,
        container: &Container,
        next: Boundary,
        end: usize,
    ) -> (bool, Option<usize>) {
        let marks: Vec<&Mark> = container
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Mark(mark) => Some(mark),
                _ => None,
            })
            .collect();
        let used: Vec<&Mark> = marks
            .iter()
            .enumerate()
            .filter(|(i, mark)| self.is_known(mark) || !mark.inline || list_goes_on(&marks[*i..]))
            .map(|(_, mark)| *mark)
            .collect();
        let entries: Vec<Entry<'_>> = used
            .iter()
            .map(|mark| Entry {
                label: &mark.label,
                until: mark.until.as_ref(),
                optional: mark.inline,
                known: self.known.get(&mark.span.start).copied(),
            })
            .collect();
        let reading = levels::read(&entries);
        let mut by_offset = BTreeMap::new();
        let mut path: Vec<usize> = Vec::new();
        for ((mark, place), certain) in used.iter().zip(reading.places).zip(reading.certain) {
            let Some(place) = place else { continue };
            path.truncate(place.level);
            let parent = path.last().copied().unwrap_or(container.head);
            let step = Step::Paragraph(mark.label.clone());
            let index = self.push(parent, parent, step, mark.span.clone(), mark.span.clone());
            let node = &mut self.nodes[index];
            node.place = Some(place);
            if place.until != place.position {
                node.address_doubt = Some(Doubt::ReservedRange);
            }
            if !certain {
                node.address_doubt = Some(Doubt::Level);
            }
            path.push(index);
            by_offset.insert(mark.span.start, index);
        }
        for mark in marks {
            let start = mark.span.start;
            if !by_offset.contains_key(&start) {
                let owner = by_offset.range(..start).next_back();
                let owner = owner.map_or(container.head, |(_, index)| *index);
                self.nodes[owner].inline_label = Some(mark.label.clone());
            }
        }
        let loose = self.mark_loose_text(container, &by_offset, end);
        if next == Boundary::Heading
            && let Some(last) = by_offset.values().max()
        {
            let rest = end..self.segment_end;
            self.leave_open(*last, container.head, &rest);
        }
        (!by_offset.is_empty(), loose)
    }

    fn is_known(&self, mark: &Mark) -> bool {
        self.known.contains_key(&mark.span.start)
    }

    fn mark_loose_text(
        &mut self,
        container: &Container,
        by_offset: &BTreeMap<usize, usize>,
        end: usize,
    ) -> Option<usize> {
        let mut last = None;
        let mut loose: Option<Tail> = None;
        for event in &container.events {
            match event {
                Event::Text { start, note, .. } => {
                    if last.is_some() && loose.is_none() {
                        loose = Some(Tail {
                            range: *start..end,
                            is_note: *note,
                        });
                    }
                }
                Event::Unclear { start, numbered } => {
                    let rest = *start..self.segment_end;
                    let mut index = container.head;
                    while index != 0 {
                        if !(*numbered && self.is_attachment(index)) {
                            self.nodes[index].uncertain_end.get_or_insert(rest.clone());
                        }
                        index = self.nodes[index].parent;
                    }
                    if let Some(last) = last {
                        self.leave_open(last, container.head, &rest);
                    }
                }
                Event::Mark(mark) => {
                    let Some(index) = by_offset.get(&mark.span.start).copied() else {
                        continue;
                    };
                    if let (Some(last), Some(mut text)) = (last, loose.take()) {
                        text.range.end = mark.span.start;
                        self.settle_loose_text(last, index, &text);
                    }
                    last = Some(index);
                }
            }
        }
        let start = loose.as_ref().map(|text| text.range.start);
        if let (Some(last), Some(text)) = (last, loose) {
            self.set_tail(last, container.head, &text);
            if !text.is_note {
                self.leave_open(last, container.head, &text.range);
            }
        }
        start
    }

    fn settle_loose_text(&mut self, last: usize, next: usize, text: &Tail) {
        let parent = self.nodes[next].parent;
        if last == parent {
            return;
        }
        self.set_tail(last, parent, text);
        let mut sibling = last;
        while self.nodes[sibling].parent != parent {
            if !text.is_note {
                self.nodes[sibling]
                    .uncertain_end
                    .get_or_insert(text.range.clone());
            }
            sibling = self.nodes[sibling].parent;
        }
        let position = |index: usize| self.nodes[index].place.map_or(0, |place| place.position);
        if position(next) <= position(sibling) && !text.is_note {
            self.nodes[sibling]
                .uncertain_end
                .get_or_insert(text.range.clone());
        }
    }

    fn set_tail(&mut self, last: usize, head: usize, text: &Tail) {
        let mut index = last;
        while index != head {
            self.nodes[index].tail = Some(text.clone());
            index = self.nodes[index].parent;
        }
    }

    fn leave_open(&mut self, last: usize, head: usize, text: &Range<usize>) {
        let mut index = last;
        while index != head {
            self.nodes[index].uncertain_end.get_or_insert(text.clone());
            index = self.nodes[index].parent;
        }
    }

    fn finish(mut self, text: &str) -> (Vec<Node>, Vec<Hidden>) {
        for index in (1..self.nodes.len()).rev() {
            let (parent, next) = (self.nodes[index].parent, self.nodes[index].subtree_end);
            self.nodes[parent].subtree_end = self.nodes[parent].subtree_end.max(next);
        }
        self.nodes[0].subtree_end = self.nodes.len();
        let starts: Vec<usize> = self.nodes.iter().map(|node| node.span.start).collect();
        let end_before = |index: usize, start: usize| {
            let end = starts.get(index).copied().unwrap_or(text.len());
            start + text[start..end].trim_end().len()
        };
        for index in 0..self.nodes.len() {
            let inherited = self.nodes[self.nodes[index].parent].address_doubt;
            let node = &mut self.nodes[index];
            node.span.end = end_before(node.subtree_end, node.span.start);
            node.own_end = end_before(index + 1, node.span.start);
            if inherited == Some(Doubt::Order) {
                node.address_doubt = inherited;
            }
        }
        let hidden = (1..self.nodes.len())
            .filter_map(|index| self.mark_hidden_part(index, text))
            .collect();
        (self.nodes, hidden)
    }

    fn mark_hidden_part(&mut self, index: usize, text: &str) -> Option<Hidden> {
        let node = &self.nodes[index];
        let own = node.label_span.end..node.own_end.max(node.label_span.end);
        let before = |step: &Step| self.part_before(index, step, text);
        let mut hidden = hidden_part(&text[own.clone()], before)?;
        hidden.at += own.start;
        let mut inner = index;
        loop {
            let open = self.nodes[inner]
                .uncertain_end
                .get_or_insert(hidden.at..own.end);
            open.start = open.start.min(hidden.at);
            if inner == hidden.after {
                return Some(hidden);
            }
            inner = self.nodes[inner].parent;
        }
    }

    fn part_before(&self, index: usize, next: &Step, text: &str) -> Option<usize> {
        let mut outer = index;
        while outer != 0 {
            let node = &self.nodes[outer];
            let is_before = match (node.address.steps().last(), next) {
                (Some(Step::Paragraph(_)), Step::Paragraph(label)) => {
                    node.place.is_some_and(|place| {
                        label.position_in(place.numbering) == Some(place.until + 1)
                    })
                }
                (Some(Step::Section(number)), Step::Section(next)) => {
                    !text[node.span.start..].starts_with('\u{a7}') && next.comes_after(number)
                }
                _ => false,
            };
            if is_before {
                return Some(outer);
            }
            outer = node.parent;
        }
        None
    }
}

fn head(line: &Line, text: &str) -> Option<(Head, bool)> {
    let titled = |title: &String| (!title.is_empty()).then(|| title.clone());
    let (step, id, title, boundary, heading_only) = match &line.lead {
        Lead::Part { label, id, title } => {
            let boundary = if label.kind().is_attachment() {
                Boundary::Segment
            } else {
                Boundary::Numbered
            };
            let step = Step::Part(label.clone());
            (step, id.clone(), titled(title), boundary, true)
        }
        Lead::Section {
            number,
            id,
            title,
            heading_only,
            ..
        } => {
            let step = Step::Section(number.clone());
            let title = titled(title);
            (step, id.clone(), title, Boundary::Numbered, *heading_only)
        }
        Lead::Heading => {
            let title = text[line.span.clone()].to_owned();
            let step = Step::Heading(title.clone());
            (
                step,
                line.span.clone(),
                Some(title),
                Boundary::Heading,
                true,
            )
        }
        Lead::Closing => {
            let start = line.span.start;
            (Step::Closing, start..start, None, Boundary::Closing, true)
        }
        Lead::Paragraphs(_) | Lead::Unclear { .. } | Lead::Text { .. } => return None,
    };
    let head = Head {
        step,
        span: line.span.clone(),
        id,
        title,
        boundary,
    };
    Some((head, heading_only))
}

fn list_goes_on(marks: &[&Mark]) -> bool {
    let Some((first, rest)) = marks.split_first() else {
        return false;
    };
    let starts = |mark: &Mark, position: u32| {
        first
            .label
            .readings()
            .filter(|(_, first)| *first == 1)
            .any(|(numbering, _)| mark.label.position_in(numbering) == Some(position))
    };
    rest.iter()
        .filter(|mark| !mark.inline)
        .take_while(|mark| !starts(mark, 1))
        .any(|mark| starts(mark, 2))
}

use std::ops::Range;

use super::{
    Draft, GUTTER_SLACK_EM, LABEL_WORDS, Section, Slot, add, merge, reach, split_at_gutters,
    touched,
};
use crate::geometry::{GridLine, Interval};
use crate::grid::Column;
use crate::words::Chunk;

const HEADING_RULE_EM: f32 = 1.2;
const CENTER_EM: f32 = 0.75;
const TITLE_OFFSET_EM: f32 = 2.0;
const FIRST_VALUE_COLUMN: usize = 1;

impl Section {
    pub(super) fn header_rows(&self, end: usize, columns: &[Column]) -> Vec<Draft<'_>> {
        let boxes = self.heading_boxes(end, columns);
        let mut rows: Vec<Draft<'_>> = Vec::new();
        for index in 0..end {
            let slots = self.place_headings(index, columns, &boxes);
            match rows.last_mut() {
                Some(row) if !is_below_span(&row.slots, &slots) && !self.is_cut(index, columns) => {
                    row.lines.end = index + 1;
                    for slot in slots {
                        merge(&mut row.slots, slot);
                    }
                    weavon_base::sort::sort_by_key(&mut row.slots, |slot| slot.first);
                }
                _ => rows.push(Draft {
                    lines: index..index + 1,
                    slots,
                }),
            }
        }
        if self.walls.is_empty() {
            let titles = rows
                .iter()
                .take_while(|row| !self.is_over_columns(row, columns, &boxes));
            let titles = titles.count();
            rows.drain(..titles);
        }
        rows
    }

    fn heading_boxes(&self, end: usize, columns: &[Column]) -> Vec<Interval> {
        let mut boxes: Vec<Interval> = columns
            .iter()
            .map(|column| column.ink.unwrap_or(column.frame))
            .collect();
        if end > 0 && self.walls.is_empty() {
            for chunk in self.chunks(end - 1) {
                for name in split_headings(chunk, columns, self.lines[end - 1].heading_gap()) {
                    let (first, last) = touched(name.x, &(0..columns.len()), columns);
                    if first == last {
                        boxes[first] = name.x;
                    }
                }
            }
        }
        boxes
    }

    fn place_headings(
        &self,
        index: usize,
        columns: &[Column],
        boxes: &[Interval],
    ) -> Vec<Slot<'_>> {
        let line = &self.lines[index];
        let walls = self.walls_at(line.y.center());
        let mut found: Vec<(Range<usize>, Chunk<'_>)> = Vec::new();
        for chunk in line.chunks(&walls) {
            let reach = reach(chunk.x, &walls, columns);
            if walls.is_empty() && self.rule_below(index, &chunk).is_none() {
                let parts = split_headings(chunk, columns, line.heading_gap()).into_iter();
                found.extend(parts.map(|part| (reach.clone(), part)));
            } else {
                found.push((reach, chunk));
            }
        }
        let mut slots: Vec<Slot<'_>> = Vec::new();
        for (at, (reach, chunk)) in found.iter().enumerate() {
            let mut others = found[..at].iter().chain(&found[at + 1..]);
            if !self.walls.is_empty()
                && !chunk.is_value()
                && !others.clone().any(|(other, _)| other == reach)
            {
                add(&mut slots, (reach.start, reach.end - 1), index, *chunk);
                continue;
            }
            if let Some(rule) = self.rule_below(index, chunk) {
                let extent = rule.extent();
                if !others.any(|(_, other)| extent.contains(other.x.center()))
                    && let Some((first, last)) = covered(extent, &columns[reach.clone()])
                {
                    let span = (reach.start + first, reach.start + last);
                    add(&mut slots, span, index, *chunk);
                    continue;
                }
            }
            let middle = |neighbour: Option<&(Range<usize>, Chunk<'_>)>| {
                neighbour.map(|(_, other)| other.x.center().midpoint(chunk.x.center()))
            };
            let own = Interval {
                lo: middle(found[..at].last()).unwrap_or(f32::NEG_INFINITY),
                hi: middle(found.get(at + 1)).unwrap_or(f32::INFINITY),
            };
            for part in split_at_gutters(*chunk, &columns[reach.clone()]) {
                let mut span = touched(part.x, reach, columns);
                if walls.is_empty() && !part.is_note_mark() {
                    span = centered(part.x, span, boxes, own, line.em);
                }
                add(&mut slots, span, index, part);
            }
        }
        weavon_base::sort::sort_by_key(&mut slots, |slot| slot.first);
        slots
    }

    fn is_over_columns(&self, row: &Draft<'_>, columns: &[Column], boxes: &[Interval]) -> bool {
        let is_ruled = |(line, chunk): &(usize, Chunk<'_>)| {
            self.rule_below(*line, chunk)
                .is_some_and(|rule| covered(rule.extent(), columns).is_some())
        };
        let (mut names, mut spans) = (0, 0);
        for slot in &row.slots {
            let words: usize = slot.chunks.iter().map(|(_, chunk)| chunk.words.len()).sum();
            let is_name = slot.first == slot.last || slot.first > 0;
            names += usize::from(is_name && words < LABEL_WORDS);
            spans += usize::from(slot.chunks.iter().any(is_ruled));
        }
        names >= 2 || spans > 0 || self.is_group_name(row, boxes)
    }

    fn is_group_name(&self, row: &Draft<'_>, boxes: &[Interval]) -> bool {
        let [slot] = row.slots.as_slice() else {
            return false;
        };
        let [(line, chunk)] = slot.chunks.as_slice() else {
            return false;
        };
        let em = self.lines[*line].em;
        let offset = |first: usize, last: usize| {
            (boxes[first].union(boxes[last]).center() - chunk.x.center()).abs()
        };
        slot.first > 0
            && slot.first < slot.last
            && offset(slot.first, slot.last) <= CENTER_EM * em
            && offset(0, boxes.len() - 1) > TITLE_OFFSET_EM * em
    }

    fn is_cut(&self, index: usize, columns: &[Column]) -> bool {
        let between = Interval::new(
            self.lines[index - 1].y.center(),
            self.lines[index].y.center(),
        );
        self.separators.iter().any(|&at| between.contains(at))
            || self
                .across
                .iter()
                .any(|line| between.contains(line.at) && covered(line.extent(), columns).is_some())
    }

    fn rule_below(&self, line: usize, chunk: &Chunk<'_>) -> Option<&GridLine> {
        let line = &self.lines[line];
        let near = Interval::new(line.y.center(), line.y.hi + HEADING_RULE_EM * line.em);
        self.across.iter().find(|rule| {
            near.contains(rule.at)
                && rule.extent().contains(chunk.x.center())
                && rule.extent().width() >= chunk.x.width()
        })
    }
}

fn is_below_span(upper: &[Slot<'_>], lower: &[Slot<'_>]) -> bool {
    let meet = |a: &Slot<'_>, b: &Slot<'_>| a.first <= b.last && b.first <= a.last;
    upper.iter().any(|a| {
        let below: Vec<_> = lower.iter().filter(|b| meet(a, b)).collect();
        below.iter().any(|b| {
            let is_same = (a.first, a.last) == (b.first, b.last);
            let is_one_heading = a.first == a.last
                && below.len() == 1
                && upper.iter().filter(|other| meet(other, b)).count() == 1;
            !is_same && !is_one_heading
        })
    })
}

fn covered(extent: Interval, columns: &[Column]) -> Option<(usize, usize)> {
    let is_covered = |column: &Column| extent.contains(column.ink.unwrap_or(column.frame).center());
    let first = columns.iter().position(is_covered)?;
    let last = columns.iter().rposition(is_covered)?;
    (last > first).then_some((first, last))
}

fn centered(
    text: Interval,
    touched: (usize, usize),
    boxes: &[Interval],
    own: Interval,
    em: f32,
) -> (usize, usize) {
    let is_centered = |first: usize, last: usize| {
        (boxes[first].union(boxes[last]).center() - text.center()).abs() <= CENTER_EM * em
    };
    if is_centered(touched.0, touched.1) {
        return touched;
    }
    let is_own = |index: &usize| own.contains(boxes[*index].center());
    let start = (FIRST_VALUE_COLUMN..touched.0)
        .rev()
        .take_while(is_own)
        .last();
    let end = (touched.1 + 1..boxes.len()).take_while(is_own).last();
    let (start, end) = (start.unwrap_or(touched.0), end.unwrap_or(touched.1));
    let groups =
        (start..=touched.0).flat_map(|first| (touched.1..=end).map(move |last| (first, last)));
    groups
        .filter(|&(first, last)| is_centered(first, last))
        .max_by_key(|&(first, last)| last - first)
        .unwrap_or(touched)
}

fn split_headings<'l>(chunk: Chunk<'l>, columns: &[Column], gap: f32) -> Vec<Chunk<'l>> {
    let inks = || columns.iter().filter_map(|column| column.ink);
    chunk.split_where(|left, right| {
        let slack = GUTTER_SLACK_EM * left.em.max(right.em);
        right.x.lo - left.x.hi >= gap
            && inks().zip(inks().skip(1)).any(|(before, after)| {
                left.x.hi <= after.lo + slack && right.x.lo >= before.hi - slack
            })
    })
}

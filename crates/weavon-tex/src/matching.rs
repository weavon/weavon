//! The commands `\pdfmatch` and `\pdflastmatch`, as the manual of pdfTeX
//! describes them. A pattern is an extended regular expression of POSIX.

use crate::budget::MeteredVec;
use crate::engine::{Engine, Run};
use crate::error::Problem;

/// The largest count of a repetition, `RE_DUP_MAX` of POSIX.
const MAX_COUNT: usize = 255;
const DEFAULT_SUBCOUNT: usize = 10;

/// An operation of a pattern. Each jump is relative to its own place, so a
/// part of a pattern is correct at each place.
#[derive(Debug, Clone, Copy)]
enum Op {
    /// One character of the ranges `from..to`, or one that is not in them.
    Set {
        from: usize,
        to: usize,
        negated: bool,
    },
    Start,
    End,
    /// Keeps the current place as the start or as the end of a group.
    Keep(usize),
    /// Removes the places from this number to that number.
    Forget(usize, usize),
    Jump(isize),
    /// Continues after this operation and at the jump.
    Split(isize),
    Match,
}

struct Pattern {
    text: MeteredVec<char>,
    at: usize,
    ops: MeteredVec<Op>,
    ranges: MeteredVec<(char, char)>,
    groups: usize,
    ignores_case: bool,
}

impl Pattern {
    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let next = self.peek();
        self.at += usize::from(next.is_some());
        next
    }

    fn take(&mut self, ch: char) -> bool {
        let found = self.peek() == Some(ch);
        self.at += usize::from(found);
        found
    }

    fn number(&mut self) -> Option<usize> {
        let mut number = None;
        while let Some(digit) = self.peek().and_then(|ch| ch.to_digit(10)) {
            number = Some((number.unwrap_or(0) * 10 + digit as usize).min(MAX_COUNT + 1));
            self.at += 1;
        }
        number
    }

    /// Reads the least and the largest count of a repetition. The outer
    /// `None` is a count that is not correct.
    fn counts(&mut self) -> Option<Option<(usize, Option<usize>)>> {
        let counts = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') if self.has_digit_next() => {
                self.at += 1;
                let least = self.number()?;
                let most = if self.take(',') {
                    self.number()
                } else {
                    Some(least)
                };
                let is_correct = least.max(most.unwrap_or(0)) <= MAX_COUNT
                    && most.is_none_or(|most| least <= most)
                    && self.peek() == Some('}');
                if !is_correct {
                    return None;
                }
                (least, most)
            }
            _ => return Some(None),
        };
        self.at += 1;
        Some(Some(counts))
    }

    fn has_digit_next(&self) -> bool {
        let next = self.text.get(self.at + 1);
        next.is_some_and(char::is_ascii_digit)
    }

    fn has(&self, set: Op, ch: char) -> bool {
        let Op::Set { from, to, negated } = set else {
            return false;
        };
        let ranges = &self.ranges[from..to];
        let is_in = |ch: char| {
            ranges
                .iter()
                .any(|(low, high)| (*low..=*high).contains(&ch))
        };
        let found = match self.ignores_case {
            true => is_in(ch.to_ascii_lowercase()) || is_in(ch.to_ascii_uppercase()),
            false => is_in(ch),
        };
        found != negated
    }
}

fn class(name: &str) -> Option<&'static [(char, char)]> {
    Some(match name {
        "alnum" => &[('0', '9'), ('A', 'Z'), ('a', 'z')],
        "alpha" => &[('A', 'Z'), ('a', 'z')],
        "blank" => &[('\t', '\t'), (' ', ' ')],
        "cntrl" => &[('\0', '\x1f'), ('\x7f', '\x7f')],
        "digit" => &[('0', '9')],
        "graph" => &[('!', '~')],
        "lower" => &[('a', 'z')],
        "print" => &[(' ', '~')],
        "punct" => &[('!', '/'), (':', '@'), ('[', '`'), ('{', '~')],
        "space" => &[('\t', '\r'), (' ', ' ')],
        "upper" => &[('A', 'Z')],
        "xdigit" => &[('0', '9'), ('A', 'F'), ('a', 'f')],
        _ => return None,
    })
}

/// The place of a group with no match.
const NOWHERE: usize = usize::MAX;

/// The operations that a match has reached, with the places of the groups for
/// each one.
struct Reached {
    ops: MeteredVec<usize>,
    /// The start of group 0 is `NOWHERE` for an operation that no match has
    /// reached.
    places: MeteredVec<usize>,
    size: usize,
}

impl Reached {
    fn new(engine: &Engine<'_>, pattern: &Pattern) -> Run<Reached> {
        let size = 2 * pattern.groups;
        let mut places = MeteredVec::new(&engine.meter);
        places.grow_to(size.saturating_mul(pattern.ops.len()), || NOWHERE)?;
        Ok(Reached {
            ops: MeteredVec::new(&engine.meter),
            places,
            size,
        })
    }

    fn row(&mut self, op: usize) -> &mut [usize] {
        &mut self.places[op * self.size..(op + 1) * self.size]
    }

    fn clear(&mut self) {
        while let Some(op) = self.ops.pop() {
            self.row(op)[0] = NOWHERE;
        }
    }
}

/// Tells if a group of `places` starts before the same group of `old`, or
/// starts there and ends after it.
fn is_better(places: &[usize], old: &[usize]) -> bool {
    let [new, old] = [places, old].map(|places| places.as_chunks::<2>().0);
    for (new, old) in new.iter().zip(old) {
        // An end that is `NOWHERE` is the smallest one.
        let [new, old] = [new, old].map(|[start, end]| (*start, !end.wrapping_add(1)));
        if new != old {
            return new < old;
        }
    }
    false
}

/// The last match of `\pdfmatch`.
pub(crate) struct LastMatch {
    text: MeteredVec<char>,
    places: MeteredVec<usize>,
}

impl LastMatch {
    pub(crate) fn none(meter: &crate::budget::Meter) -> LastMatch {
        LastMatch {
            text: MeteredVec::new(meter),
            places: MeteredVec::new(meter),
        }
    }
}

impl Engine<'_> {
    fn characters(&mut self, text: &str) -> Run<MeteredVec<char>> {
        self.charge(text.len())?;
        let mut characters = MeteredVec::new(&self.meter);
        text.chars().try_for_each(|ch| characters.push(ch))?;
        Ok(characters)
    }

    /// Runs `\pdfmatch`. An argument can have the same command, so the frame of
    /// this function is small.
    pub(crate) fn run_match(&mut self) -> Run<()> {
        let ignores_case = self.keyword("icase")?;
        let count = match self.keyword("subcount")? {
            true => usize::try_from(self.scan_int()?).unwrap_or(DEFAULT_SUBCOUNT),
            false => DEFAULT_SUBCOUNT,
        };
        let pattern = self.scan_string()?;
        let text = self.scan_string()?;
        self.match_text(&pattern, &text, count, ignores_case)
    }

    /// A pattern that is not correct keeps the last match.
    fn match_text(
        &mut self,
        pattern: &str,
        text: &str,
        count: usize,
        ignores_case: bool,
    ) -> Run<()> {
        let mut parsed = Pattern {
            text: self.characters(pattern)?,
            at: 0,
            ops: MeteredVec::new(&self.meter),
            ranges: MeteredVec::new(&self.meter),
            groups: 0,
            ignores_case,
        };
        let text = self.characters(text)?;
        if !self.read_group(&mut parsed)? {
            self.report(Problem::BadMatchPattern, pattern)?;
            return self.push_string("-1");
        }
        parsed.ops.push(Op::Match)?;
        let found = self.find(&parsed, &text)?;
        let mut last = LastMatch::none(&self.meter);
        let is_found = found.is_some();
        if let Some(places) = found {
            last.places = places;
            last.places.truncate(count.saturating_mul(2));
            last.text = text;
        }
        self.last_match = last;
        self.push_string(if is_found { "1" } else { "0" })
    }

    /// Runs `\pdflastmatch`.
    pub(crate) fn write_last_match(&mut self, number: i32) -> Run<()> {
        let number = match usize::try_from(number) {
            Ok(number) => number,
            Err(_) => {
                self.report(Problem::BadCode, number.to_string())?;
                0
            }
        };
        let start = number.saturating_mul(2);
        let places = self.last_match.places.get(start..start.saturating_add(2));
        let text = match places {
            Some(&[start, end]) if end != NOWHERE => {
                let text: String = self.last_match.text[start..end].iter().collect();
                format!("{start}->{text}")
            }
            _ => "-1->".to_owned(),
        };
        self.push_string(&text)
    }

    /// Reads the choices of a group. Returns `false` for a pattern that is not
    /// correct.
    fn read_group(&mut self, pattern: &mut Pattern) -> Run<bool> {
        let group = pattern.groups;
        pattern.groups += 1;
        pattern.ops.push(Op::Keep(2 * group))?;
        let mut jumps = MeteredVec::new(&self.meter);
        loop {
            let start = pattern.ops.len();
            while !matches!(pattern.peek(), None | Some('|')) {
                if pattern.peek() == Some(')') && group > 0 {
                    break;
                }
                if !self.read_piece(pattern)? {
                    return Ok(false);
                }
            }
            if !pattern.take('|') {
                break;
            }
            let choice = self.take_ops(pattern, start)?;
            pattern.ops.push(Op::Split(choice.len() as isize + 2))?;
            pattern.ops.extend_from_slice(&choice)?;
            jumps.push(pattern.ops.len())?;
            pattern.ops.push(Op::Jump(0))?;
        }
        let end = pattern.ops.len();
        self.charge(jumps.len())?;
        for jump in jumps.iter() {
            pattern.ops[*jump] = Op::Jump((end - jump) as isize);
        }
        pattern.ops.push(Op::Keep(2 * group + 1))?;
        Ok(true)
    }

    fn take_ops(&mut self, pattern: &mut Pattern, start: usize) -> Run<MeteredVec<Op>> {
        self.charge(pattern.ops.len() - start)?;
        let mut ops = MeteredVec::new(&self.meter);
        ops.extend_from_slice(&pattern.ops[start..])?;
        pattern.ops.truncate(start);
        Ok(ops)
    }

    /// Reads a character, a set or a group, with its repetition.
    fn read_piece(&mut self, pattern: &mut Pattern) -> Run<bool> {
        self.charge(1)?;
        let start = pattern.ops.len();
        let group = pattern.groups;
        let ranges = pattern.ranges.len();
        let mut negated = false;
        match pattern.next() {
            Some('(') => {
                let is_correct = self.nested(|engine| engine.read_group(pattern))?;
                if !is_correct || !pattern.take(')') {
                    return Ok(false);
                }
            }
            Some('[') => {
                negated = pattern.take('^');
                if !self.read_set(pattern)? {
                    return Ok(false);
                }
            }
            Some('.') => negated = true,
            Some('^') => pattern.ops.push(Op::Start)?,
            Some('$') => pattern.ops.push(Op::End)?,
            Some('*' | '+' | '?') => return Ok(false),
            Some('\\') => {
                let Some(ch) = pattern.next() else {
                    return Ok(false);
                };
                pattern.ranges.push((ch, ch))?;
            }
            Some(ch) => pattern.ranges.push((ch, ch))?,
            None => return Ok(false),
        }
        if pattern.ops.len() == start {
            pattern.ops.push(Op::Set {
                from: ranges,
                to: pattern.ranges.len(),
                negated,
            })?;
        }
        loop {
            match pattern.counts() {
                None => return Ok(false),
                Some(None) => return Ok(true),
                Some(Some((least, most))) => self.repeat(pattern, start, group, least, most)?,
            }
        }
    }

    /// Repeats the operations from `start`. Each turn removes the matches of
    /// its groups, which have the numbers from `group`.
    fn repeat(
        &mut self,
        pattern: &mut Pattern,
        start: usize,
        group: usize,
        least: usize,
        most: Option<usize>,
    ) -> Run<()> {
        if pattern.groups > group {
            let forget = Op::Forget(2 * group, 2 * pattern.groups);
            pattern.ops.push(forget)?;
            pattern.ops[start..].rotate_right(1);
        }
        let part = self.take_ops(pattern, start)?;
        let len = part.len() as isize;
        for turn in 0..most.unwrap_or(least + 1) {
            self.charge(part.len())?;
            if turn >= least {
                let after = len + if most.is_none() { 2 } else { 1 };
                pattern.ops.push(Op::Split(after))?;
            }
            pattern.ops.extend_from_slice(&part)?;
        }
        if most.is_none() {
            pattern.ops.push(Op::Jump(-len - 1))?;
        }
        Ok(())
    }

    /// Reads a set after its `[`.
    fn read_set(&mut self, pattern: &mut Pattern) -> Run<bool> {
        let start = pattern.at;
        loop {
            self.charge(1)?;
            let low = match pattern.next() {
                None => return Ok(false),
                Some(']') if pattern.at > start + 1 => return Ok(true),
                Some('[') if matches!(pattern.peek(), Some(':' | '.' | '=')) => {
                    let kind = pattern.next();
                    let mut name = String::new();
                    while pattern.peek() != kind {
                        self.charge(1)?;
                        let Some(ch) = pattern.next() else {
                            return Ok(false);
                        };
                        name.push(ch);
                    }
                    pattern.at += 1;
                    if !pattern.take(']') {
                        return Ok(false);
                    }
                    let mut characters = name.chars();
                    match (kind, characters.next(), characters.next()) {
                        (Some(':'), ..) => {
                            let Some(ranges) = class(&name) else {
                                return Ok(false);
                            };
                            pattern.ranges.extend_from_slice(ranges)?;
                            continue;
                        }
                        (_, Some(ch), None) => ch,
                        _ => return Ok(false),
                    }
                }
                Some(ch) => ch,
            };
            let is_range = pattern.peek() == Some('-')
                && pattern
                    .text
                    .get(pattern.at + 1)
                    .is_some_and(|ch| *ch != ']');
            let high = match is_range {
                true => pattern.text[pattern.at + 1],
                false => low,
            };
            pattern.at += if is_range { 2 } else { 0 };
            if low > high {
                return Ok(false);
            }
            pattern.ranges.push((low, high))?;
        }
    }

    /// Finds the first match of a pattern, and the longest one that starts
    /// there. Returns the two places of each group.
    fn find(&mut self, pattern: &Pattern, text: &[char]) -> Run<Option<MeteredVec<usize>>> {
        self.charge(pattern.ops.len())?;
        let mut now = Reached::new(self, pattern)?;
        let mut next = Reached::new(self, pattern)?;
        let mut places = MeteredVec::new(&self.meter);
        places.grow_to(now.size, || NOWHERE)?;
        let mut best: Option<MeteredVec<usize>> = None;
        for at in 0..=text.len() {
            self.charge(1)?;
            if best.is_none() {
                places.fill(NOWHERE);
                places[0] = at;
                self.reach(pattern, &mut now, &mut places, 1, (at, text.len()))?;
            }
            for index in 0..now.ops.len() {
                let op = now.ops[index];
                self.charge(now.size)?;
                places.copy_from_slice(now.row(op));
                if best.as_ref().is_some_and(|best| best[0] < places[0]) {
                    continue;
                }
                match pattern.ops[op] {
                    Op::Match => {
                        let mut found = MeteredVec::new(&self.meter);
                        found.extend_from_slice(&places)?;
                        best = Some(found);
                    }
                    set @ Op::Set { from, to, .. } => {
                        self.charge(to - from)?;
                        if text.get(at).is_some_and(|ch| pattern.has(set, *ch)) {
                            let place = (at + 1, text.len());
                            self.reach(pattern, &mut next, &mut places, op + 1, place)?;
                        }
                    }
                    _ => {}
                }
            }
            now.clear();
            std::mem::swap(&mut now, &mut next);
            if best.is_some() && now.ops.is_empty() {
                break;
            }
        }
        Ok(best)
    }

    /// Adds an operation and all operations that follow with no character.
    fn reach(
        &mut self,
        pattern: &Pattern,
        reached: &mut Reached,
        places: &mut [usize],
        op: usize,
        (at, end): (usize, usize),
    ) -> Run<()> {
        let mut op = op;
        let mut waiting = MeteredVec::new(&self.meter);
        loop {
            self.charge(1 + reached.size)?;
            let row = reached.row(op);
            let is_new = row[0] == NOWHERE;
            if is_new || is_better(places, row) {
                row.copy_from_slice(places);
                if is_new {
                    reached.ops.push(op)?;
                }
                let jump = |length: isize| (op, op.wrapping_add_signed(length));
                match pattern.ops[op] {
                    Op::Set { .. } | Op::Match => {}
                    Op::Start if at > 0 => {}
                    Op::End if at < end => {}
                    Op::Start | Op::End | Op::Keep(_) | Op::Forget(..) => {
                        waiting.push(jump(1))?;
                    }
                    Op::Jump(length) => waiting.push(jump(length))?,
                    Op::Split(length) => {
                        waiting.push(jump(length))?;
                        waiting.push(jump(1))?;
                    }
                }
            }
            let Some((from, next)) = waiting.pop() else {
                return Ok(());
            };
            places.copy_from_slice(reached.row(from));
            match pattern.ops[from] {
                Op::Keep(place) => places[place] = at,
                Op::Forget(from, to) => places[from..to].fill(NOWHERE),
                _ => {}
            }
            op = next;
        }
    }
}

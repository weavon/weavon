//! The paragraphs and the tables of the text units.
//!
//! A unit below 0x20 is a control. The unit 0x1C starts a record. A line of
//! a ruled area starts with a record that has the lines of its drawing, and
//! has one record before the text of each cell.

use std::ops::Range;

use weavon_ast::Block;
use weavon_plugin_kit::doc::DocumentWriter;
use weavon_plugin_kit::work::{add, check_fuel, push};
use weavon_plugin_sdk::{Failure, fueled};

use super::store::Text;
use crate::bytes::{push_utf16, utf16};
use crate::flow::cell_content;
use crate::grid::{self, Placed, Size};
use crate::inline::{Line, Style};
use crate::rules::{Ruled, Rules, Segment};
use crate::{Budget, Kept, check_text, spend};

const TAB: u16 = 0x09;
const PARAGRAPH_END: u16 = 0x0A;
const PAGE_BREAK: u16 = 0x0C;
const ROW_END: u16 = 0x0E;
const RECORD: u16 = 0x1C;
const INLINE_TEXT: u16 = 0x1D;
const INLINE_END: u16 = 0x1E;
const RECORD_END: u16 = 0x1F;

const INLINE: u16 = 0x01;
const LINE_HEADER: u16 = 0x10;
const CELL: u16 = 0x30;

/// The number of UTF-16 units between two questions to the host. A unit that is not a
/// control takes nothing from the budget.
const UNASKED_LEN: usize = 1 << 10;
/// The measured fuel of a control character that ends a paragraph, and of a
/// different one.
const UNITS_PER_PARAGRAPH: u64 = 650;
const UNITS_PER_CONTROL: u64 = 330;
const UNITS_PER_RECORD: u64 = 900;
const UNITS_PER_RULED_LINE: u64 = 4_000;
const UNITS_PER_RULE_UNIT: u64 = 16;
const UNITS_PER_INLINE_UNIT: u64 = 100;
/// The measured fuel to find the end of a run of text, and to read a unit with no text.
const UNITS_PER_SCANNED_UNIT: u64 = 55;

/// The height of a line of a ruled area. A rule can be below the line or in
/// its middle.
const LINE_HEIGHT: f32 = 2.0;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Unit(u16),
    Record { class: u16, payload: Range<usize> },
    Inline { kind: Kind, text: Range<usize> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Shown,
    Reading,
    /// An instruction of a template, which Ichitaro does not print.
    Hidden,
}

struct Tokens<'a> {
    units: &'a [u16],
    at: usize,
    ask_at: usize,
}

impl<'a> Tokens<'a> {
    fn new(units: &'a [u16], at: usize) -> Self {
        Tokens {
            units,
            at,
            ask_at: at,
        }
    }

    fn next(&mut self) -> Result<Option<Token>, Failure> {
        if self.at >= self.ask_at {
            check_fuel(0)?;
            self.ask_at = self.at + UNASKED_LEN;
        }
        let Some(&unit) = self.units.get(self.at) else {
            return Ok(None);
        };
        if unit != RECORD {
            self.at += 1;
            return Ok(Some(Token::Unit(unit)));
        }
        let (token, end) = self.record().ok_or(Failure::Malformed)?;
        self.at = end;
        Ok(Some(token))
    }

    fn record(&self) -> Option<(Token, usize)> {
        let unit = |at: usize| self.units.get(self.at + at).copied();
        let class = unit(1)?;
        let len = usize::from(unit(2)?);
        if class == INLINE {
            const HEADER: usize = 7;
            const FOOTER: usize = 5;
            let kind = match (unit(4)?, unit(5)?, unit(6)?) {
                (0, _, INLINE_TEXT) => Kind::Shown,
                (1, 0x82, INLINE_TEXT) => Kind::Reading,
                (_, _, INLINE_TEXT) => Kind::Hidden,
                _ => return None,
            };
            let start = self.at + HEADER;
            let rest = self.units.get(start..)?;
            let end = start + position(rest, |unit| unit == INLINE_END)?;
            self.units.get(end..end + FOOTER)?;
            let text = start..end;
            return Some((Token::Inline { kind, text }, end + FOOTER));
        }
        let footer = [len.checked_sub(4)?, len - 2, len - 1].map(unit);
        if len < 7 || footer != [Some(len as u16), Some(class), Some(RECORD_END)] {
            return None;
        }
        let payload = self.at + 3..self.at + len - 4;
        Some((Token::Record { class, payload }, self.at + len))
    }
}

/// The position of the first unit that `is_end` permits, while the run has fuel.
fn position(units: &[u16], is_end: fn(u16) -> bool) -> Option<usize> {
    let parts = fueled(units.chunks(UNASKED_LEN));
    let ends = parts.map(|part| part.iter().position(|&unit| is_end(unit)));
    let mut ends = ends.enumerate();
    ends.find_map(|(at, end)| Some(at * UNASKED_LEN + end?))
}

#[derive(Debug)]
struct Cell {
    middle: f32,
    text: Range<usize>,
}

#[derive(Debug)]
struct RuledLine {
    rules: Range<usize>,
    cells: Vec<Cell>,
}

pub(crate) fn write(
    text: &Text,
    budget: &mut Budget,
    doc: &mut DocumentWriter<'_>,
) -> Result<(), Failure> {
    let mut reader = Reader {
        text,
        budget,
        ruled: Kept::default(),
    };
    reader.read(doc)
}

struct Reader<'t, 'b> {
    text: &'t Text,
    budget: &'b mut Budget,
    ruled: Kept<Vec<RuledLine>>,
}

impl Reader<'_, '_> {
    fn read(&mut self, doc: &mut DocumentWriter<'_>) -> Result<(), Failure> {
        let units = &self.text.units;
        let mut tokens = Tokens::new(units, 0);
        let mut start = 0;
        let mut has_text = false;
        let mut next_rules = None;
        while let Some(token) = tokens.next()? {
            self.spend(&token)?;
            match token {
                Token::Record {
                    class: LINE_HEADER,
                    payload,
                } => {
                    let rules = rules_item(units, payload);
                    if has_text {
                        next_rules = rules;
                    } else if let Some(rules) = rules {
                        self.ruled_line(rules, &mut tokens)?;
                        start = tokens.at;
                    }
                }
                Token::Unit(PARAGRAPH_END | PAGE_BREAK | ROW_END) => {
                    self.paragraph(start..tokens.at, doc)?;
                    start = tokens.at;
                    has_text = false;
                    if let Some(rules) = next_rules.take() {
                        self.ruled_line(rules, &mut tokens)?;
                        start = tokens.at;
                    }
                }
                Token::Unit(0x20..) | Token::Inline { .. } => has_text = true,
                _ => {}
            }
        }
        self.paragraph(start..units.len(), doc)?;
        self.ruled_area(doc)
    }

    fn spend(&self, token: &Token) -> Result<(), Failure> {
        let work = &self.budget.work;
        match token {
            Token::Unit(0x20..) => Ok(()),
            Token::Unit(PARAGRAPH_END | PAGE_BREAK | ROW_END) => work.spend(1, UNITS_PER_PARAGRAPH),
            Token::Unit(_) => work.spend(1, UNITS_PER_CONTROL),
            Token::Record { .. } => work.spend(1, UNITS_PER_RECORD),
            Token::Inline { text, .. } => {
                work.spend(1, UNITS_PER_RECORD)?;
                work.spend(text.len(), UNITS_PER_INLINE_UNIT)
            }
        }
    }

    fn ruled_line(&mut self, rules: Range<usize>, tokens: &mut Tokens<'_>) -> Result<(), Failure> {
        self.budget.work.spend(1, UNITS_PER_RULED_LINE)?;
        self.budget.work.spend(rules.len(), UNITS_PER_RULE_UNIT)?;
        let mut line = RuledLine {
            rules,
            cells: Vec::new(),
        };
        let start = tokens.at;
        loop {
            let before = tokens.at;
            let token = tokens.next()?;
            if let Some(token) = &token {
                self.spend(token)?;
            }
            if let Some(cell) = line.cells.last_mut() {
                cell.text.end = before;
            }
            match token {
                None | Some(Token::Unit(ROW_END)) if !line.cells.is_empty() => break,
                None | Some(Token::Unit(ROW_END | PARAGRAPH_END)) if line.cells.is_empty() => {
                    let cell = Cell {
                        middle: f32::NEG_INFINITY,
                        text: start..before,
                    };
                    push(&mut line.cells, cell)?;
                    break;
                }
                Some(Token::Record {
                    class: LINE_HEADER, ..
                }) if !line.cells.is_empty() => {
                    tokens.at = before;
                    break;
                }
                Some(Token::Record {
                    class: CELL,
                    payload,
                }) => {
                    let side = |at: usize| {
                        let side = tokens.units.get(payload.start + at);
                        side.map(|&side| f32::from(side)).ok_or(Failure::Malformed)
                    };
                    let cell = Cell {
                        middle: (side(1)? + side(2)?) / 2.0,
                        text: tokens.at..tokens.at,
                    };
                    push(&mut line.cells, cell)?;
                }
                _ => {}
            }
        }
        push(&mut self.ruled, line)
    }

    fn paragraph(
        &mut self,
        range: Range<usize>,
        doc: &mut DocumentWriter<'_>,
    ) -> Result<(), Failure> {
        let mut blocks = Kept::new(Vec::new());
        self.blocks(&[range], &mut blocks)?;
        if !blocks.is_empty() {
            self.ruled_area(doc)?;
        }
        doc.blocks(Kept::into_inner(blocks))
    }

    fn blocks(&mut self, parts: &[Range<usize>], blocks: &mut Vec<Block>) -> Result<(), Failure> {
        let mut line = Kept::new(Line::default());
        for part in parts {
            spend(&mut self.budget.chars, part.len())?;
            check_fuel(part.len() as u64 * UNITS_PER_SCANNED_UNIT)?;
            let units = self.text.units.get(..part.end).unwrap_or_default();
            let mut tokens = Tokens::new(units, part.start);
            loop {
                let at = tokens.at;
                let Some(token) = tokens.next()? else { break };
                match token {
                    Token::Unit(TAB) => {
                        check_text(1)?;
                        line.push(" ", self.style(at))?;
                    }
                    Token::Unit(PARAGRAPH_END | PAGE_BREAK | ROW_END) => {
                        push_paragraph(std::mem::take(&mut *line), blocks)?;
                    }
                    Token::Unit(0..0x20) | Token::Record { .. } => {}
                    Token::Unit(_) => {
                        let end = self.run_end(at, part.end);
                        let run = units.get(at..end).unwrap_or_default();
                        check_text(run.len())?;
                        self.budget.spend_repeated_spaces(run)?;
                        push_utf16(line.text(self.style(at))?, run.iter().copied());
                        tokens.at = end;
                    }
                    Token::Inline { kind, text } => {
                        check_text(text.len())?;
                        let style = self.style(text.start);
                        let text = units.get(text).unwrap_or_default().iter().copied();
                        let text = utf16(text.filter(|&unit| unit >= 0x20));
                        match kind {
                            Kind::Shown => line.push(&text, style)?,
                            Kind::Reading => line.push_ruby(&text, style)?,
                            Kind::Hidden => {}
                        }
                    }
                }
            }
        }
        push_paragraph(Kept::into_inner(line), blocks)
    }

    fn run_end(&self, at: usize, end: usize) -> usize {
        let next = self.text.styles.partition_point(|&(start, _)| start <= at);
        let end = match self.text.styles.get(next) {
            Some(&(start, _)) => end.min(start),
            None => end,
        };
        let run = self.text.units.get(at..end).unwrap_or_default();
        at + position(run, |unit| unit < 0x20)
            .unwrap_or(run.len())
            .max(1)
    }

    fn style(&self, at: usize) -> Style {
        let next = self.text.styles.partition_point(|&(start, _)| start <= at);
        let last = next.checked_sub(1);
        last.and_then(|last| self.text.styles.get(last))
            .map(|&(_, style)| style)
            .unwrap_or_default()
    }

    fn ruled_area(&mut self, doc: &mut DocumentWriter<'_>) -> Result<(), Failure> {
        const TOLERANCE: f32 = 0.5;
        const UNITS_PER_WORD: u64 = 60;
        const UNITS_PER_CELL: u64 = 400;
        const UNITS_PER_TABLE: u64 = 150;
        let lines = std::mem::take(&mut self.ruled);
        let mut rules = Rules::default();
        for (line, top) in lines.iter().zip(tops()) {
            let words = self.text.units.get(line.rules.clone()).unwrap_or_default();
            check_fuel(words.len() as u64 * UNITS_PER_WORD)?;
            push_rules(words, top, &mut rules);
        }
        let tables = rules.tables(TOLERANCE, &self.budget.work)?.into_iter();
        let tables = tables.map(|ruled| Table {
            parts: vec![Vec::new(); ruled.places.len()],
            ruled,
            is_placed: false,
        });
        let mut tables: Kept<Vec<Table>> = Kept::new(tables.collect());
        let mut order: Vec<Part> = Vec::new();
        for (line, top) in lines.iter().zip(tops()) {
            for cell in &line.cells {
                let work = &self.budget.work;
                work.spend(1, UNITS_PER_CELL)?;
                work.spend(tables.len(), UNITS_PER_TABLE)?;
                let place = tables.iter().enumerate().find_map(|(index, table)| {
                    let place = table.ruled.locate(cell.middle, top + LINE_HEIGHT / 2.0)?;
                    Some((index, place))
                });
                let table = place.and_then(|(index, place)| {
                    let table = tables.get_mut(index)?;
                    Some((index, table.parts.get_mut(place)?, &mut table.is_placed))
                });
                let Some((index, parts, is_placed)) = table else {
                    push(&mut order, Part::Text(cell.text.clone()))?;
                    continue;
                };
                if !*is_placed {
                    push(&mut order, Part::Table(index))?;
                    *is_placed = true;
                }
                push(parts, cell.text.clone())?;
            }
        }
        for part in order {
            match part {
                Part::Text(range) => {
                    let mut blocks = Kept::new(Vec::new());
                    self.blocks(&[range], &mut blocks)?;
                    doc.blocks(Kept::into_inner(blocks))?;
                }
                Part::Table(index) => {
                    let Some(table) = tables.get(index) else {
                        continue;
                    };
                    let mut cells = Kept::new(Vec::with_capacity(table.parts.len()));
                    for (parts, place) in table.parts.iter().zip(&table.ruled.places) {
                        let mut content = Kept::new(Vec::new());
                        self.blocks(parts, &mut content)?;
                        let content = cell_content(Kept::into_inner(content));
                        push(&mut cells, Placed::new(*place, content))?;
                    }
                    if cells.iter().any(|cell| !cell.content.is_empty()) {
                        let size = Size::of(&table.ruled);
                        let cells = Kept::into_inner(cells);
                        doc.block(grid::table(size, 0, Vec::new(), cells, self.budget)?)?;
                    }
                }
            }
        }
        Ok(())
    }
}

struct Table {
    ruled: Ruled,
    parts: Vec<Vec<Range<usize>>>,
    /// The table has its place in the order of the parts.
    is_placed: bool,
}

#[derive(Debug)]
enum Part {
    Table(usize),
    Text(Range<usize>),
}

fn tops() -> impl Iterator<Item = f32> {
    (0_u32..).map(|line| line as f32 * LINE_HEIGHT)
}

fn push_paragraph(line: Line, blocks: &mut Vec<Block>) -> Result<(), Failure> {
    let inlines = line.finish()?;
    if !inlines.is_empty() {
        push(blocks, Block::Para(inlines))?;
    }
    Ok(())
}

/// The values of the rules in the record of a line. A record is a list of
/// items with a tag, the number of values, and the values.
fn rules_item(units: &[u16], payload: Range<usize>) -> Option<Range<usize>> {
    const RULES: u16 = 0x8F;
    const LAST: u16 = 0xFFFF;
    let mut at = payload.start + 1;
    while at < payload.end {
        let (tag, count) = (*units.get(at)?, usize::from(*units.get(at + 1)?));
        let values = at + 2..at + 2 + count;
        if tag == LAST || values.end > payload.end {
            return None;
        }
        if tag == RULES {
            return Some(values);
        }
        at = values.end;
    }
    None
}

/// Adds the rules of one line. An item has the kind of the rule at its
/// position, the length of its own horizontal rule, the kind of the
/// horizontal rule up to the next item, and the distance to that item.
fn push_rules(words: &[u16], top: f32, rules: &mut Rules) {
    const UPPER_HALF: u16 = 0x01;
    const LOWER_HALF: u16 = 0x02;
    const MIDDLE: u16 = 0x04;
    const BELOW: u16 = 0x08;
    const VERTICAL: u16 = 0x30;
    let Some((&[_, _, first], items)) = words.split_first_chunk() else {
        return;
    };
    let middle = top + LINE_HEIGHT / 2.0;
    let bottom = top + LINE_HEIGHT;
    let mut post = |kind: u16, at: f32| {
        let (from, to) = match (kind & UPPER_HALF != 0, kind & LOWER_HALF != 0) {
            (true, true) => (top, bottom),
            (true, false) => (top, middle),
            (false, true) => (middle, bottom),
            (false, false) => return,
        };
        if kind & VERTICAL != 0 {
            add(&mut rules.vertical, Segment { at, from, to });
        }
    };
    let mut line = |kind: u16, from: f32, to: f32| {
        for (bit, at) in [(MIDDLE, middle), (BELOW, bottom)] {
            if kind & bit != 0 && from < to {
                add(&mut rules.horizontal, Segment { at, from, to });
            }
        }
    };
    let mut at = f32::from(first) + 1.0;
    let (items, rest) = items.as_chunks::<4>();
    for &[kind, own, next, distance] in items {
        let own_end = if own == 0 {
            at
        } else {
            at + f32::from(own) + 1.0
        };
        let next_at = at + f32::from(own) + f32::from(distance) + 2.0;
        post(kind, at);
        line(kind, at, own_end);
        post(next, own_end);
        line(next, own_end, next_at);
        at = next_at;
    }
    if let Some(&kind) = rest.first() {
        post(kind, at);
    }
}

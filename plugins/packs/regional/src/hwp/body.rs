//! The text of a section, as a tree of data records.
//!
//! A record is below the last record with a lower level. A paragraph has its
//! text and its controls below it, and a control has its paragraph lists
//! below it.

use weavon_ast::{Block, Inline, MathType};
use weavon_plugin_kit::doc::{DocumentWriter, words};
use weavon_plugin_sdk::Failure;

use super::equation;
use super::record::{
    CTRL_HEADER, EQEDIT, LIST_HEADER, PARA_CHAR_SHAPE, PARA_HEADER, PARA_TEXT, Record, TABLE,
    split_tree,
};
use super::styles::Styles;
use crate::bytes::{counted_text, push_utf16, u16_at, u32_at, units};
use crate::flow::{Flow, cell_content};
use crate::grid::{self, Placed, Size};
use crate::inline::{Line, Style, push_ruby};
use crate::{Budget, MAX_NESTING};

/// The number of UTF-16 units of a control in the text of a paragraph.
const CONTROL_UNITS: usize = 8;

/// The measured fuel of a paragraph with one space.
const UNITS_PER_PARAGRAPH: u64 = 1_300;
const UNITS_PER_CONTROL: u64 = 200;
/// The measured fuel to find the end of a record in a list.
const UNITS_PER_NESTED_RECORD: u64 = 100;

const fn id(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

const TABLE_CONTROL: u32 = id(b"tbl ");
const EQUATION: u32 = id(b"eqed");
const SHAPE: u32 = id(b"gso ");
const FOOTNOTE: u32 = id(b"fn  ");
const ENDNOTE: u32 = id(b"en  ");
const AUTO_NUMBER: u32 = id(b"atno");
const RUBY: u32 = id(b"tdut");
const OVERLAP: u32 = id(b"tcps");
const HYPERLINK: u32 = id(b"%hlk");

struct List<'r, 'a> {
    header: &'a [u8],
    records: &'r [Record<'a>],
    comes_after_table: bool,
}

pub(crate) struct Reader<'b> {
    styles: Styles,
    budget: &'b mut Budget,
    flow: Flow,
    nesting: usize,
}

impl<'b> Reader<'b> {
    pub(crate) fn new(styles: Styles, budget: &'b mut Budget) -> Self {
        Reader {
            styles,
            budget,
            flow: Flow::default(),
            nesting: 0,
        }
    }

    pub(crate) fn section(
        &mut self,
        mut records: &[Record<'_>],
        doc: &mut DocumentWriter<'_>,
    ) -> Result<(), Failure> {
        let mut flow = std::mem::take(&mut self.flow);
        while let Some((record, below, after)) = split_tree(records) {
            if record.tag == PARA_HEADER {
                self.paragraph(record.data, below, &mut flow)?;
                for block in flow.take_complete() {
                    doc.block(&block)?;
                }
            }
            records = after;
        }
        self.flow = flow;
        Ok(())
    }

    pub(crate) fn finish(self, doc: &mut DocumentWriter<'_>) -> Result<(), Failure> {
        for block in self.flow.finish() {
            doc.block(&block)?;
        }
        Ok(())
    }

    fn blocks(&mut self, mut records: &[Record<'_>]) -> Result<Vec<Block>, Failure> {
        if self.nesting == MAX_NESTING {
            return Err(Failure::Limit);
        }
        self.nesting += 1;
        let work = &self.budget.work;
        work.spend(records.len(), UNITS_PER_NESTED_RECORD)?;
        let mut flow = Flow::default();
        while let Some((record, below, after)) = split_tree(records) {
            if record.tag == PARA_HEADER {
                self.paragraph(record.data, below, &mut flow)?;
            }
            records = after;
        }
        self.nesting -= 1;
        Ok(flow.finish())
    }

    fn paragraph(
        &mut self,
        header: &[u8],
        below: &[Record<'_>],
        flow: &mut Flow,
    ) -> Result<(), Failure> {
        let data = |tag| below.iter().find(|record| record.tag == tag);
        let Some(text) = data(PARA_TEXT) else {
            return Ok(());
        };
        let text: Vec<u16> = units(text.data).collect();
        self.budget.spend_text(text.len())?;
        self.budget.work.spend(1, UNITS_PER_PARAGRAPH)?;
        let shapes = data(PARA_CHAR_SHAPE).map_or(&[][..], |record| record.data);
        let mut line = Line::default();
        let mut objects = Vec::new();
        self.text(&text, shapes, controls(below), &mut line, &mut objects)?;
        let mut inlines = line.finish();
        if let [Inline::Math(kind, _)] = inlines.as_mut_slice() {
            *kind = MathType::DisplayMath;
        }
        if !inlines.is_empty() {
            let shape = u16_at(header, 8).unwrap_or_default();
            let style = header.get(10).copied().unwrap_or_default();
            let role = self.styles.role(shape, style);
            flow.paragraph(role, inlines);
        }
        for block in objects {
            flow.block(block);
        }
        Ok(())
    }

    fn text<'r, 'a: 'r>(
        &mut self,
        text: &[u16],
        shapes: &[u8],
        mut controls: impl Iterator<Item = (Record<'a>, &'r [Record<'a>])>,
        line: &mut Line,
        objects: &mut Vec<Block>,
    ) -> Result<(), Failure> {
        let mut shapes = shapes.as_chunks::<8>().0.iter().peekable();
        let mut style = Style::default();
        let mut at = 0;
        while let Some(&unit) = text.get(at) {
            while let Some(shape) =
                shapes.next_if(|shape| u32_at(*shape, 0).is_some_and(|start| start as usize <= at))
            {
                style = self.styles.character(u32_at(shape, 4).unwrap_or_default());
            }
            if unit >= 0x20 {
                let next_shape = shapes
                    .peek()
                    .and_then(|shape| u32_at(*shape, 0))
                    .map_or(text.len(), |start| start as usize);
                let run = text.get(at..next_shape.min(text.len())).unwrap_or_default();
                let len = run
                    .iter()
                    .position(|&unit| unit < 0x20)
                    .unwrap_or(run.len());
                let run = run.get(..len).unwrap_or_default();
                self.budget.spend_repeated_spaces(run)?;
                push_utf16(line.text(style), run.iter().copied());
                at += len.max(1);
                continue;
            }
            self.budget.work.spend(1, UNITS_PER_CONTROL)?;
            match unit {
                10 => line.inline(Inline::LineBreak),
                24 => line.text(style).push('-'),
                30 => line.text(style).push('\u{A0}'),
                9 | 31 => line.text(style).push(' '),
                4 => line.close_field(),
                1..=3 | 11 | 12 | 14..=18 | 21..=23 => {
                    if let Some((control, below)) = controls.next() {
                        self.control(control.data, below, style, line, objects)?;
                    } else if unit == 3 {
                        line.open_field(None);
                    }
                }
                _ => {}
            }
            at += match unit {
                0 | 10 | 13 | 24..=31 => 1,
                _ => CONTROL_UNITS,
            };
        }
        Ok(())
    }

    fn control(
        &mut self,
        data: &[u8],
        below: &[Record<'_>],
        style: Style,
        line: &mut Line,
        objects: &mut Vec<Block>,
    ) -> Result<(), Failure> {
        let id = u32_at(data, 0).unwrap_or_default();
        let is_field = id >> 24 == u32::from(b'%');
        match id {
            HYPERLINK => line.open_field(link(data)),
            _ if is_field => line.open_field(None),
            TABLE_CONTROL => {
                if let Some(table) = self.table(below)? {
                    objects.push(table);
                }
            }
            SHAPE => {
                for list in lists(below) {
                    objects.extend(self.blocks(list.records)?);
                }
            }
            FOOTNOTE | ENDNOTE => {
                let mut note = Vec::new();
                for list in lists(below) {
                    note.extend(self.blocks(list.records)?);
                }
                if !note.is_empty() {
                    line.inline(Inline::Note(note));
                }
            }
            EQUATION => self.equation(below, line)?,
            AUTO_NUMBER => {
                if let Some(number) = auto_number(data) {
                    line.text(style).push_str(&number);
                }
            }
            RUBY => {
                if let Some((base, end)) = counted_text(data, 4) {
                    let reading = counted_text(data, end).map(|(reading, _)| reading);
                    let text = line.text(style);
                    text.push_str(&base);
                    push_ruby(text, &reading.unwrap_or_default());
                }
            }
            OVERLAP => {
                if let Some((text, _)) = counted_text(data, 4) {
                    line.text(style).push_str(&text);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn equation(&mut self, below: &[Record<'_>], line: &mut Line) -> Result<(), Failure> {
        let equation = below.iter().find(|record| record.tag == EQEDIT);
        let Some((script, _)) = equation.and_then(|record| counted_text(record.data, 4)) else {
            return Ok(());
        };
        self.budget.spend_text(script.len())?;
        match equation::latex(&script, self.budget)? {
            Some(latex) if latex.is_empty() => {}
            Some(latex) => line.inline(Inline::Math(MathType::InlineMath, latex.into())),
            None => {
                for word in words(&script) {
                    line.inline(word);
                }
            }
        }
        Ok(())
    }

    fn table(&mut self, below: &[Record<'_>]) -> Result<Option<Block>, Failure> {
        const REPEATS_HEADER: u32 = 1 << 2;
        let Some(table) = below.iter().find(|record| record.tag == TABLE) else {
            return Ok(None);
        };
        let count = |at| u16_at(table.data, at).map(usize::from);
        let (Some(rows), Some(columns)) = (count(4), count(6)) else {
            return Err(Failure::Malformed);
        };
        let size = Size { rows, columns };
        let attributes = u32_at(table.data, 0).unwrap_or_default();
        let header_rows = usize::from(attributes & REPEATS_HEADER != 0 && rows > 1);
        let mut caption = Vec::new();
        let mut cells = Vec::new();
        for list in lists(below) {
            let blocks = self.blocks(list.records)?;
            if list.comes_after_table {
                let mut cell = cell(list.header).ok_or(Failure::Malformed)?;
                cell.content = cell_content(blocks);
                cells.push(cell);
            } else {
                caption.extend(blocks);
            }
        }
        if size.places() == 0 {
            return Ok(None);
        }
        grid::table(size, header_rows, caption, cells, self.budget).map(Some)
    }
}

/// The controls of a paragraph, in the order of their characters in its text.
fn controls<'r, 'a>(
    mut records: &'r [Record<'a>],
) -> impl Iterator<Item = (Record<'a>, &'r [Record<'a>])> {
    std::iter::from_fn(move || {
        while let Some((record, below, after)) = split_tree(records) {
            records = after;
            if record.tag == CTRL_HEADER {
                return Some((record, below));
            }
        }
        None
    })
}

/// The paragraph lists of a control. The paragraphs of a list have the level
/// of its header, or a higher one.
fn lists<'r, 'a>(mut records: &'r [Record<'a>]) -> impl Iterator<Item = List<'r, 'a>> {
    let mut comes_after_table = false;
    std::iter::from_fn(move || {
        while let Some((record, rest)) = records.split_first() {
            records = rest;
            comes_after_table |= record.tag == TABLE;
            if record.tag != LIST_HEADER {
                continue;
            }
            let end = rest
                .iter()
                .position(|next| {
                    next.level < record.level
                        || (next.level == record.level && next.tag != PARA_HEADER)
                })
                .unwrap_or(rest.len());
            let (list, after) = rest.split_at_checked(end)?;
            records = after;
            return Some(List {
                header: record.data,
                records: list,
                comes_after_table,
            });
        }
        None
    })
}

fn cell(header: &[u8]) -> Option<Placed> {
    const CELL: usize = 8;
    let count = |at: usize| u16_at(header, CELL + at).map(usize::from);
    Some(Placed {
        column: count(0)?,
        row: count(2)?,
        col_span: count(4)?,
        row_span: count(6)?,
        content: Vec::new(),
    })
}

/// The address of a hyperlink field. The command has the address and the
/// options with semicolons between them, and a backslash before each colon
/// and semicolon of the address.
fn link(data: &[u8]) -> Option<String> {
    const COMMAND: usize = 9;
    let (command, _) = counted_text(data, COMMAND)?;
    let mut url = String::new();
    let mut chars = command.chars();
    while let Some(ch) = chars.next() {
        match ch {
            ';' => break,
            '\\' => url.extend(chars.next()),
            _ => url.push(ch),
        }
    }
    (!url.is_empty() && !url.starts_with(['?', '#'])).then_some(url)
}

/// The text of the number of a figure, a table, or an equation. A page number
/// has no meaning here, and a note has its own number.
fn auto_number(data: &[u8]) -> Option<String> {
    const FIGURE: u32 = 3;
    const EQUATION: u32 = 5;
    let attributes = u32_at(data, 4)?;
    (FIGURE..=EQUATION)
        .contains(&(attributes & 0xF))
        .then(|| u16_at(data, 8).map(|number| number.to_string()))?
}

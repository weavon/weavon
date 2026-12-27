use weavon_ast::{Attr, Block, Inline, Meta};
use weavon_plugin_kit::doc::{self, DocumentWriter, code, words};
use weavon_plugin_kit::work::{Kept, abandon, append, check_fuel, collect, for_each, push};
use weavon_plugin_sdk::{Failure, Output, proceed};

use crate::MAX_ROWS;

pub(crate) type Cell = Vec<Block>;

pub(crate) fn cell(inlines: Vec<Inline>) -> Cell {
    if inlines.is_empty() {
        Vec::new()
    } else {
        vec![Block::Plain(inlines)]
    }
}

pub(crate) fn code_cell(text: &str) -> Cell {
    if text.is_empty() {
        Vec::new()
    } else {
        cell(vec![code(text)])
    }
}

pub(crate) fn join_lines(lines: impl IntoIterator<Item = Vec<Inline>>) -> Vec<Inline> {
    let mut joined = Vec::new();
    let lines = lines.into_iter().filter(|line| !line.is_empty());
    // A failure stops the run, so its caller does not have to know it.
    let _ = for_each(lines, |line| {
        if !proceed(0) {
            abandon(line);
            return Err(Failure::Limit);
        }
        if !joined.is_empty() {
            push(&mut joined, Inline::LineBreak)?;
        }
        append(&mut joined, line)
    });
    joined
}

pub(crate) struct Page<'a> {
    doc: DocumentWriter<'a>,
    rows_left: usize,
}

impl<'a> Page<'a> {
    pub(crate) fn start(output: &'a mut Output, meta: Kept<Meta>) -> Result<Self, Failure> {
        Ok(Page {
            doc: DocumentWriter::start(output, meta)?,
            rows_left: MAX_ROWS,
        })
    }

    pub(crate) fn finish(self) -> Result<(), Failure> {
        self.doc.finish()
    }

    pub(crate) fn heading(&mut self, text: Vec<Inline>) -> Result<(), Failure> {
        self.doc.block(Block::header(1, Attr::default(), text))
    }

    pub(crate) fn para(&mut self, inlines: Vec<Inline>) -> Result<(), Failure> {
        if inlines.is_empty() {
            return Ok(());
        }
        self.doc.block(Block::Para(inlines))
    }

    pub(crate) fn facts<'n>(
        &mut self,
        facts: impl IntoIterator<Item = (&'n str, Vec<Inline>)>,
    ) -> Result<(), Failure> {
        let facts = facts.into_iter().filter(|(_, value)| !value.is_empty());
        let entries = facts.map(|(name, value)| (words(name), vec![vec![Block::Plain(value)]]));
        let entries = collect(entries.map(Ok))?;
        if entries.is_empty() {
            return Ok(());
        }
        self.doc.block(Block::DefinitionList(entries))
    }

    pub(crate) fn table(
        &mut self,
        head: &[&str],
        rows: impl IntoIterator<Item = Vec<Cell>>,
    ) -> Result<(), Failure> {
        const UNITS_PER_ROW: u64 = 1_000;
        let rows = Kept::new(collect(rows.into_iter().map(Ok))?);
        if rows.is_empty() {
            return Ok(());
        }
        self.rows_left = self
            .rows_left
            .checked_sub(rows.len())
            .ok_or(Failure::Limit)?;
        check_fuel(rows.len() as u64 * UNITS_PER_ROW)?;
        let is_used: Vec<bool> = (0..head.len())
            .map(|column| {
                rows.iter()
                    .any(|row| row.get(column).is_some_and(|cell| !cell.is_empty()))
            })
            .collect();
        let keep = |cells: Vec<Cell>| -> Vec<Cell> {
            let cells = cells.into_iter().zip(&is_used);
            cells
                .filter_map(|(cell, used)| used.then_some(cell))
                .collect()
        };
        let head = keep(head.iter().map(|name| cell(words(name))).collect());
        let rows = Kept::into_inner(rows).into_iter().map(keep);
        self.doc.block(doc::table(head, rows.collect()))
    }
}

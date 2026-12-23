use weavon_ast::{Attr, Block, Inline, Meta};
use weavon_plugin_kit::doc::{self, DocumentWriter, meta_text, text_cell, words};
use weavon_plugin_sdk::{Failure, Output};

use crate::MAX_ROWS;
use crate::finding::{Findings, Level};

pub(crate) type Cell = Vec<Block>;

pub(crate) fn code(text: &str) -> Vec<Inline> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![Inline::code(Attr::default(), text.into())]
    }
}

pub(crate) fn code_cell(text: &str) -> Cell {
    let inlines = code(text);
    if inlines.is_empty() {
        Vec::new()
    } else {
        vec![Block::Plain(inlines)]
    }
}

/// The measured fuel to check a path or a value and to write it.
pub(crate) fn text_units(text: &str) -> u64 {
    // Some characters divide the text or have an escape in the output.
    let units = text.bytes().map(|byte| match byte {
        0..=b' ' | b'"' | b'\\' => 1_000,
        b'%' | b'/' => 750,
        _ => UNITS_PER_BYTE,
    });
    units.sum()
}

/// The measured fuel to write a byte that is not a special character.
pub(crate) const UNITS_PER_BYTE: u64 = 150;

pub(crate) fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

pub(crate) struct Page<'a> {
    doc: DocumentWriter<'a>,
    rows_left: usize,
}

impl<'a> Page<'a> {
    pub(crate) fn start(output: &'a mut Output, title: &str) -> Result<Self, Failure> {
        let mut meta = Meta::default();
        if let Some(title) = meta_text(title) {
            meta.0.insert("title".into(), title);
        }
        Ok(Page {
            doc: DocumentWriter::start(output, &meta)?,
            rows_left: MAX_ROWS,
        })
    }

    pub(crate) fn finish(self) -> Result<(), Failure> {
        self.doc.finish()
    }

    pub(crate) fn block(&mut self, block: &Block) -> Result<(), Failure> {
        self.doc.block(block)
    }

    pub(crate) fn heading(&mut self, level: i64, text: &str) -> Result<(), Failure> {
        self.doc
            .block(&Block::header(level, Attr::default(), words(text)))
    }

    pub(crate) fn para(&mut self, text: &str) -> Result<(), Failure> {
        self.doc.block(&Block::Para(words(text)))
    }

    pub(crate) fn facts<'n>(
        &mut self,
        facts: impl IntoIterator<Item = (&'n str, Vec<Inline>)>,
    ) -> Result<(), Failure> {
        let entries: Vec<_> = facts
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| (words(name), vec![vec![Block::Plain(value)]]))
            .collect();
        if entries.is_empty() {
            return Ok(());
        }
        self.doc.block(&Block::DefinitionList(entries))
    }

    fn take_rows(&mut self, rows: usize) -> Result<(), Failure> {
        self.rows_left = self.rows_left.checked_sub(rows).ok_or(Failure::Limit)?;
        Ok(())
    }

    /// Writes a table without the columns that have no text in any row.
    pub(crate) fn table(&mut self, head: &[&str], rows: Vec<Vec<Cell>>) -> Result<(), Failure> {
        if rows.is_empty() {
            return Ok(());
        }
        self.take_rows(rows.len())?;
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
        let head = keep(head.iter().map(|name| text_cell(name)).collect());
        self.doc
            .block(&doc::table(head, rows.into_iter().map(keep).collect()))
    }

    /// Writes the counts and then the findings, the most serious first.
    pub(crate) fn findings(&mut self, findings: &Findings) -> Result<(), Failure> {
        let Some(worst) = findings.worst() else {
            return Ok(());
        };
        self.heading(1, "Findings")?;
        let mut parts = Vec::new();
        for (level, one, many) in [
            (Level::Error, "error", "errors"),
            (Level::Warning, "warning", "warnings"),
            (Level::NotChecked, "check not done", "checks not done"),
            (Level::Passed, "check passed", "checks passed"),
        ] {
            let number = findings.count(level);
            if number > 0 {
                parts.push(count(number, one, many));
            }
        }
        self.para(&format!("{}.", parts.join(", ")))?;
        if worst == Level::Passed {
            return Ok(());
        }
        let mut shown: Vec<_> = findings.list().iter().collect();
        shown.sort_by_key(|finding| std::cmp::Reverse(finding.level));
        let rows = shown.into_iter().map(|finding| {
            vec![
                text_cell(finding.level.name()),
                text_cell(&finding.item),
                text_cell(&finding.text),
            ]
        });
        self.table(&["Result", "Item", "Text"], rows.collect())?;
        if findings.dropped() > 0 {
            self.para(&format!(
                "The table does not show {}.",
                count(findings.dropped(), "more finding", "more findings")
            ))?;
        }
        Ok(())
    }
}

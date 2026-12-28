use std::borrow::Cow;

use weavon_ast::{Block, Inline};
use weavon_plugin_kit::doc::{self, Cell, DocumentWriter, Item};
use weavon_plugin_kit::work::{Kept, check_fuel, collect, sort_by};
use weavon_plugin_sdk::{Failure, Output, fueled, proceed};

use crate::MAX_ROWS;
use crate::finding::{Findings, Level};

pub(crate) fn code(text: &str) -> Vec<Inline> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![doc::code(text)]
    }
}

/// The measured fuel to check a path or a value and to write it.
pub(crate) fn text_units(text: &str) -> u64 {
    /// The measured fuel to count one byte.
    const UNITS_PER_COUNTED_BYTE: u64 = 24;
    const LONG_TEXT: usize = 1 << 10;
    if text.len() > LONG_TEXT && !proceed(text.len() as u64 * UNITS_PER_COUNTED_BYTE) {
        return 0;
    }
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

/// The value of a cell of [`Page::table_of`].
pub(crate) enum Value<'v> {
    Text(Cow<'v, str>),
    Code(Cow<'v, str>),
}

impl<'v> Value<'v> {
    pub(crate) fn text(text: impl Into<Cow<'v, str>>) -> Self {
        Value::Text(text.into())
    }

    pub(crate) fn code(text: impl Into<Cow<'v, str>>) -> Self {
        Value::Code(text.into())
    }

    fn as_str(&self) -> &str {
        match self {
            Value::Text(text) | Value::Code(text) => text,
        }
    }

    /// Tells whether the cell of the value has no inline.
    fn is_empty(&self) -> bool {
        match self {
            Value::Text(text) => text.trim_ascii_start().is_empty(),
            Value::Code(text) => text.is_empty(),
        }
    }

    fn cell(&self) -> Cell {
        match self {
            Value::Text(text) => Cell::text(text),
            Value::Code(text) => Cell::code(text),
        }
    }
}

pub(crate) fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

pub(crate) struct Page<'a> {
    doc: DocumentWriter<'a>,
    rows_left: usize,
}

impl<'a> Page<'a> {
    pub(crate) fn start(output: &'a mut Output, title: &str) -> Result<Self, Failure> {
        Ok(Page {
            doc: DocumentWriter::start_with_title(output, title)?,
            rows_left: MAX_ROWS,
        })
    }

    pub(crate) fn finish(self) -> Result<(), Failure> {
        self.doc.finish()
    }

    pub(crate) fn block(&mut self, block: Block) -> Result<(), Failure> {
        self.doc.block(block)
    }

    pub(crate) fn nested_list<T: Item>(&mut self, items: &[T]) -> Result<(), Failure> {
        self.doc.nested_list(items)
    }

    pub(crate) fn heading(&mut self, level: i64, text: &str) -> Result<(), Failure> {
        self.doc.heading(level, text)
    }

    pub(crate) fn para(&mut self, text: &str) -> Result<(), Failure> {
        self.doc.para(text)
    }

    pub(crate) fn facts<'n>(
        &mut self,
        facts: impl IntoIterator<Item = (&'n str, Cell)>,
    ) -> Result<(), Failure> {
        let mut facts = fueled(facts)
            .filter(|(_, value)| !value.is_empty())
            .peekable();
        if facts.peek().is_none() {
            return Ok(());
        }
        self.doc.definitions(facts)
    }

    fn take_rows(&mut self, rows: usize) -> Result<(), Failure> {
        self.rows_left = self.rows_left.checked_sub(rows).ok_or(Failure::Limit)?;
        Ok(())
    }

    /// Writes a table without the columns that have no text in any row.
    pub(crate) fn table(
        &mut self,
        head: &[&str],
        rows: impl IntoIterator<Item = Vec<Cell>>,
    ) -> Result<(), Failure> {
        /// The measured fuel to find the empty columns.
        const UNITS_PER_ROW: u64 = 300;
        // After a failure the run ends, so it uses no fuel to release the rows.
        let rows = Kept::new(collect(rows.into_iter().map(Ok))?);
        if rows.is_empty() {
            return Ok(());
        }
        self.take_rows(rows.len())?;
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
        let head = keep(head.iter().map(|name| Cell::text(name)).collect());
        let rows = Kept::into_inner(rows).into_iter();
        self.doc.table(&head, rows.map(keep))
    }

    /// Writes a table with one row for each of `items`, without the columns that have no
    /// text in any row. It makes each row only when it writes the row, so the rows of a
    /// long table do not use the memory of the host.
    pub(crate) fn table_of<T, const COLUMNS: usize>(
        &mut self,
        head: [&str; COLUMNS],
        items: &[T],
        values: impl Fn(&T) -> [Value<'_>; COLUMNS],
    ) -> Result<(), Failure> {
        /// The measured fuel to find a text after white space.
        const UNITS_PER_BYTE: u64 = 12;
        if items.is_empty() {
            return Ok(());
        }
        self.take_rows(items.len())?;
        let mut is_used = [false; COLUMNS];
        for item in items {
            if is_used == [true; COLUMNS] {
                break;
            }
            let values = values(item);
            let bytes: usize = values.iter().map(|value| value.as_str().len()).sum();
            check_fuel(bytes as u64 * UNITS_PER_BYTE)?;
            for (is_used, value) in is_used.iter_mut().zip(&values) {
                *is_used = *is_used || !value.is_empty();
            }
        }
        let keep = |values: [Value<'_>; COLUMNS]| -> Vec<Cell> {
            let values = values.iter().zip(is_used);
            let used = values.filter(|(_, is_used)| *is_used);
            used.map(|(value, _)| value.cell()).collect()
        };
        let head = keep(head.map(Value::text));
        self.doc
            .table(&head, items.iter().map(|item| keep(values(item))))
    }

    /// Writes a table with `count` rows and all its columns. It makes each row only
    /// when it writes the row.
    pub(crate) fn long_table(
        &mut self,
        head: &[&str],
        count: usize,
        rows: impl Iterator<Item = Vec<Cell>>,
    ) -> Result<(), Failure> {
        self.take_rows(count)?;
        let head: Vec<Cell> = head.iter().map(|name| Cell::text(name)).collect();
        self.doc.table(&head, rows)
    }

    /// Writes the counts and then the findings, the most serious first.
    pub(crate) fn findings(&mut self, findings: &Findings) -> Result<(), Failure> {
        const UNITS_PER_COMPARISON: u64 = 15;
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
        sort_by(&mut shown, UNITS_PER_COMPARISON, |a, b| {
            b.level.cmp(&a.level)
        });
        let rows = shown.into_iter().map(|finding| {
            vec![
                Cell::text(finding.level.name()),
                Cell::text(&finding.item),
                Cell::text(&finding.text),
            ]
        });
        self.table(&["Result", "Item", "Text"], rows)?;
        if findings.dropped() > 0 {
            self.para(&format!(
                "The table does not show {}.",
                count(findings.dropped(), "more finding", "more findings")
            ))?;
        }
        Ok(())
    }
}

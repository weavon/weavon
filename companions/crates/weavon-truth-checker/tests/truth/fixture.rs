//! Reads the fixture format of `tests/data`.
//!
//! Each line has tab-separated fields. The first field is the kind:
//!
//! - `source`, the file name, the SHA-256 digest
//! - `table`, the page, the block
//! - `title` and one line of the caption
//! - `head` and the header cells. `<` joins a cell with the cell to its left.
//! - `head?` and the header cells of a source that does not give spans
//! - `row`, the label, the cells. Leading spaces of the label are its indent.
//! - `note`, the mark, the text
//! - `prose`, the page, the block, the text

use std::error::Error;

use weavon_truth_checker::{Document, HeaderCell, Note, Passage, Place, Revision, Row, Table};

/// Parses a fixture.
pub(crate) fn parse(text: &str) -> Result<Document, Box<dyn Error>> {
    let mut revision = None;
    let mut tables: Vec<Table> = Vec::new();
    let mut passages = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["source", name, digest] => revision = Some(Revision::new(name, digest, "fixture-1")?),
            ["table", page, block] => tables.push(Table {
                place: Place::block(page.parse()?, block.parse()?)?,
                title: String::new(),
                header: Vec::new(),
                rows: Vec::new(),
                notes: Vec::new(),
            }),
            ["prose", page, block, text] => passages.push(Passage {
                place: Place::block(page.parse()?, block.parse()?)?,
                text: (*text).to_owned(),
            }),
            [kind, rest @ ..] => {
                let table = tables
                    .last_mut()
                    .ok_or("a table line before the first table")?;
                read_table_line(table, kind, rest)?;
            }
            [] => {}
        }
    }
    Ok(Document {
        revision: revision.ok_or("no source line")?,
        tables,
        passages,
    })
}

fn read_table_line(table: &mut Table, kind: &str, fields: &[&str]) -> Result<(), Box<dyn Error>> {
    match (kind, fields) {
        ("title", [line]) => {
            if !table.title.is_empty() {
                table.title.push('\n');
            }
            table.title.push_str(line);
        }
        ("head", cells) => table.header.push(header(cells, true)),
        ("head?", cells) => table.header.push(header(cells, false)),
        ("row", cells) => {
            let label = cells.first().copied().unwrap_or_default();
            table.rows.push(Row {
                label: label.trim().to_owned(),
                indent: label.len() - label.trim_start().len(),
                rule_above: false,
                cells: cells.iter().skip(1).map(ToString::to_string).collect(),
            });
        }
        ("note", [mark, text]) => table.notes.push(Note {
            mark: (!mark.is_empty()).then(|| (*mark).to_owned()),
            text: (*text).to_owned(),
        }),
        _ => return Err(format!("unknown line: {kind}").into()),
    }
    Ok(())
}

fn header(cells: &[&str], has_spans: bool) -> Vec<HeaderCell> {
    let mut found: Vec<HeaderCell> = Vec::new();
    for (column, text) in cells.iter().enumerate() {
        match (*text, found.last_mut()) {
            ("", _) => {}
            ("<", Some(cell)) => cell.span = cell.span.map(|span| span + 1),
            (text, _) => found.push(HeaderCell {
                text: text.to_owned(),
                first_column: column,
                span: has_spans.then_some(1),
            }),
        }
    }
    found
}

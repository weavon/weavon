//! Reads a Notion database that a Notion export holds as CSV.

use weavon_ast::{
    Attr, Block, Cell, ColSpec, Inline, Meta, Pandoc, Row, Table, TableBody, TableHead,
};
use weavon_core::shared::{
    IntoText,
    delimited::{Dialect, Records},
};
use weavon_core::{Context, Error, Result};

use crate::importers::{meta_inlines, slugify, words_to_inlines};

pub(super) fn parse_notion_csv(text: &str, title: &str, context: &Context) -> Result<Pandoc> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let max_cells = context.limits.max_table_cells;
    let mut records = Records::new(text, b',', Some(b'"'), true, Dialect::Loose)?;
    let mut width = 0;
    let mut rows = Vec::new();
    while let Some(fields) = records.next_row((max_cells / (rows.len() + 1)).saturating_add(1))? {
        width = width.max(fields.len());
        if width > max_cells / (rows.len() + 1) {
            return Err(notion_cell_limit(max_cells));
        }
        rows.push(Row {
            cells: fields
                .iter()
                .map(|field| Cell {
                    content: csv_cell_blocks(field),
                    ..Cell::default()
                })
                .collect(),
            ..Row::default()
        });
    }
    let mut meta = Meta::default();
    let mut blocks = Vec::new();
    if !title.is_empty() {
        meta.insert("title", meta_inlines(title));
        blocks.push(Block::header(
            1,
            Attr::new(slugify(title), Vec::new(), Vec::new()),
            words_to_inlines(title),
        ));
    }

    for row in &mut rows {
        row.cells.resize_with(width, Cell::default);
    }
    let mut rows = rows.into_iter();
    if let Some(first) = rows.next() {
        blocks.push(Block::Table(Box::new(Table {
            attr: Attr::new(
                "",
                vec![weavon_core::shared::text_from("notion-database")],
                Vec::new(),
            ),
            col_specs: vec![ColSpec::default(); width].into(),
            head: TableHead {
                rows: vec![first],
                ..TableHead::default()
            },
            bodies: vec![TableBody {
                body: rows.collect(),
                ..TableBody::default()
            }],
            ..Table::default()
        })));
    }
    Ok(Pandoc { meta, blocks })
}

fn notion_cell_limit(limit: usize) -> Error {
    Error::Parse(
        weavon_ast::join_text!("Notion CSV table exceeds maximum cell limit (", limit, ")")
            .into_text(),
    )
}

fn csv_cell_blocks(value: &str) -> Vec<Block> {
    if value.trim().is_empty() {
        return Vec::new();
    }
    let mut inlines = Vec::new();
    for (idx, line) in value.split('\n').enumerate() {
        let line_inlines = words_to_inlines(line);
        if idx > 0 && !inlines.is_empty() && !line_inlines.is_empty() {
            inlines.push(Inline::LineBreak);
        }
        inlines.extend(line_inlines);
    }
    if inlines.is_empty() {
        Vec::new()
    } else {
        vec![Block::Plain(inlines)]
    }
}

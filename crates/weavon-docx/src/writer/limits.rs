use weavon_ast::{Pandoc, Table};
use weavon_core::Result;
use weavon_core::shared::chunks::inspect_tree;

/// Bounds the document before rendering or extracting plain text.
pub(super) fn validate_depth(doc: &Pandoc, limit: usize) -> Result<()> {
    inspect_tree(&doc.blocks, doc.meta.0.values(), limit, |_| {})
        .map_err(|_| crate::writer::parse_err("DOCX content is nested too deeply."))
}

pub(super) fn row_count(table: &Table) -> usize {
    let mut total = table.head.rows.len() + table.foot.rows.len();
    for body in &table.bodies {
        total += body.head.len() + body.body.len();
    }
    total
}

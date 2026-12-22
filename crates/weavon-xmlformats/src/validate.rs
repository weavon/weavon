use weavon_ast::{source::NodeRef, *};

use crate::{CrateResult as Result, limit_error, table::check_grid};

pub(crate) fn validate(
    doc: &Pandoc,
    max_depth: usize,
    max_input: usize,
    max_cells: usize,
) -> Result<()> {
    let mut nodes: Vec<_> = doc
        .blocks
        .iter()
        .map(|block| (1, NodeRef::Block(block)))
        .collect();
    let mut values: Vec<_> = doc.meta.0.values().map(|value| (1, value)).collect();
    let mut bytes = 0usize;
    let mut table_cells_left = max_cells;
    loop {
        let (depth, size) = if let Some((depth, node)) = nodes.pop() {
            let child = depth + usize::from(matches!(node, NodeRef::Block(_) | NodeRef::Inline(_)));
            nodes.extend(node.children().into_iter().map(|node| (child, node)));
            let size = match node {
                NodeRef::Block(Block::Table(table)) => {
                    table_cells_left = table_cells_left
                        .checked_sub(table_cells(table, max_cells)?)
                        .ok_or_else(|| limit_error("Document table cell count", max_cells))?;
                    table_bytes(table)
                }
                NodeRef::Inline(Inline::Cite(cite)) => {
                    let parts = cite.0.iter().flat_map(|cite| [&cite.prefix, &cite.suffix]);
                    nodes.extend(parts.flatten().map(|node| (child, NodeRef::Inline(node))));
                    cite.0.iter().map(|cite| cite.id.len()).sum()
                }
                NodeRef::Caption(caption) => {
                    let short = caption.short.iter().flatten();
                    nodes.extend(short.map(|node| (child, NodeRef::Inline(node))));
                    0
                }
                node => node_bytes(node),
            };
            (depth, size)
        } else if let Some((depth, value)) = values.pop() {
            let child = depth + 1;
            let size = match value {
                MetaValue::MetaMap(map) => {
                    values.extend(map.values().map(|value| (child, value)));
                    map.keys().map(|key| key.len()).sum()
                }
                MetaValue::MetaList(items) => {
                    values.extend(items.iter().map(|value| (child, value)));
                    0
                }
                MetaValue::MetaBool(_) => 0,
                MetaValue::MetaString(text) => text.len(),
                MetaValue::MetaBlocks(blocks) => {
                    nodes.extend(blocks.iter().map(|node| (child, NodeRef::Block(node))));
                    0
                }
                MetaValue::MetaInlines(inlines) => {
                    nodes.extend(inlines.iter().map(|node| (child, NodeRef::Inline(node))));
                    0
                }
            };
            (depth, size)
        } else {
            return Ok(());
        };
        if depth > max_depth {
            return Err(limit_error("XML writer nesting depth", max_depth).into());
        }
        bytes = bytes.saturating_add(size).saturating_add(1);
        if bytes > max_input {
            return Err(limit_error("XML writer input size", max_input).into());
        }
    }
}

fn node_bytes(node: NodeRef<'_>) -> usize {
    let (attr, texts) = match node {
        NodeRef::Block(Block::Header(b)) => (Some(&b.1), ["", ""]),
        NodeRef::Block(Block::Div(b)) => (Some(&b.0), ["", ""]),
        NodeRef::Block(Block::Figure(b)) => (Some(&b.0), ["", ""]),
        NodeRef::Inline(Inline::Span(b)) => (Some(&b.0), ["", ""]),
        NodeRef::Block(Block::CodeBlock(b)) | NodeRef::Inline(Inline::Code(b)) => {
            (Some(&b.0), [&*b.1, ""])
        }
        NodeRef::Block(Block::RawBlock(b)) | NodeRef::Inline(Inline::RawInline(b)) => {
            (None, [&*b.1, ""])
        }
        NodeRef::Inline(Inline::Str(text) | Inline::Math(_, text)) => (None, [&**text, ""]),
        NodeRef::Inline(Inline::Link(b) | Inline::Image(b)) => {
            (Some(&b.0), [&*b.2.url, &*b.2.title])
        }
        _ => (None, ["", ""]),
    };
    texts.iter().map(|text| text.len()).sum::<usize>() + attr.map_or(0, attr_bytes)
}

fn rows(table: &Table) -> impl Iterator<Item = &Row> {
    let bodies = table.bodies.iter();
    let body = bodies.flat_map(|body| body.head.iter().chain(&body.body));
    table.head.rows.iter().chain(body).chain(&table.foot.rows)
}

fn table_cells(table: &Table, max_cells: usize) -> Result<usize> {
    let mut count = 0usize;
    let mut cols = table.col_specs.len();
    for row in rows(table) {
        count += 1;
        let mut span = 0usize;
        for cell in &row.cells {
            let row_span = usize::try_from(cell.row_span.max(1)).unwrap_or(usize::MAX);
            let col_span = usize::try_from(cell.col_span.max(1)).unwrap_or(usize::MAX);
            check_grid(row_span, col_span, max_cells)?;
            span = span.saturating_add(col_span);
        }
        cols = cols.max(span);
        check_grid(count, cols, max_cells)?;
    }
    check_grid(count, cols, max_cells)
}

fn table_bytes(table: &Table) -> usize {
    let parts = [&table.attr, &table.head.attr, &table.foot.attr];
    let parts = parts
        .into_iter()
        .chain(table.bodies.iter().map(|body| &body.attr));
    let cells = |row: &Row| {
        row.cells
            .iter()
            .map(|cell| attr_bytes(&cell.attr))
            .sum::<usize>()
    };
    parts.map(attr_bytes).sum::<usize>()
        + rows(table)
            .map(|row| attr_bytes(&row.attr) + cells(row))
            .sum::<usize>()
}

fn attr_bytes(attr: &Attr) -> usize {
    let classes = attr.classes.iter().map(|class| class.len());
    let pairs = attr.attributes.iter();
    attr.id.len()
        + classes
            .chain(pairs.map(|(key, value)| key.len() + value.len()))
            .sum::<usize>()
}

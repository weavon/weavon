use weavon_ast::walk::{Visitor, query};
use weavon_ast::*;
use weavon_core::shared::chunks::inspect_tree;

use crate::{CrateResult as Result, limit_error, table::check_grid};

/// Checks the limits of the document. Returns its number of headings and of
/// blocks in the format `mark`.
pub(crate) fn validate(
    doc: &Pandoc,
    max_depth: usize,
    max_input: usize,
    max_cells: usize,
    mark: &str,
) -> Result<usize> {
    if inspect_tree(&doc.blocks, doc.meta.0.values(), max_depth, |_| {}).is_err() {
        return Err(limit_error("XML writer nesting depth", max_depth));
    }
    let mut size = Size {
        bytes: 0,
        max_cells,
        cells_left: max_cells,
        mark,
        headings: 0,
        tables: Ok(()),
    };
    for value in doc.meta.0.values() {
        size.value(value);
    }
    query(doc, &mut size);
    if size.bytes > max_input {
        return Err(limit_error("XML writer input size", max_input));
    }
    size.tables.map(|()| size.headings)
}

struct Size<'a> {
    bytes: usize,
    max_cells: usize,
    cells_left: usize,
    mark: &'a str,
    headings: usize,
    tables: Result<()>,
}

impl Visitor for Size<'_> {
    fn inline(&mut self, inline: &Inline) {
        self.bytes += 1;
        match inline {
            Inline::Str(text) | Inline::Math(_, text) => self.bytes += text.len(),
            Inline::RawInline(b) => self.bytes += b.1.len(),
            Inline::Code(b) => self.text(&b.0, &b.1),
            Inline::Link(b) | Inline::Image(b) => {
                self.bytes += b.2.title.len();
                self.text(&b.0, &b.2.url);
            }
            Inline::Span(b) => self.text(&b.0, ""),
            Inline::Cite(b) => {
                for citation in &b.0 {
                    self.bytes += citation.id.len();
                }
            }
            _ => {}
        }
    }

    fn block(&mut self, block: &Block) {
        self.bytes += 1;
        match block {
            Block::RawBlock(b) => {
                self.headings += usize::from(b.0.0 == self.mark);
                self.bytes += b.1.len();
            }
            Block::CodeBlock(b) => self.text(&b.0, &b.1),
            Block::Header(b) => {
                self.headings += 1;
                self.text(&b.1, "");
            }
            Block::Div(b) => self.text(&b.0, ""),
            Block::Figure(b) => self.text(&b.0, ""),
            Block::Table(table) if self.tables.is_ok() => self.tables = self.table(table),
            _ => {}
        }
    }
}

impl Size<'_> {
    fn value(&mut self, value: &MetaValue) {
        self.bytes += 1;
        match value {
            MetaValue::MetaMap(map) => {
                for (key, value) in map {
                    self.bytes += key.len();
                    self.value(value);
                }
            }
            MetaValue::MetaList(list) => {
                for value in list {
                    self.value(value);
                }
            }
            MetaValue::MetaString(text) => self.bytes += text.len(),
            _ => {}
        }
    }

    fn text(&mut self, attr: &Attr, text: &str) {
        self.bytes += text.len() + attr.id.len();
        for class in &attr.classes {
            self.bytes += class.len();
        }
        for (key, value) in &attr.attributes {
            self.bytes += key.len() + value.len();
        }
    }

    fn table(&mut self, table: &Table) -> Result<()> {
        let mut groups = vec![&table.head.rows, &table.foot.rows];
        for attr in [&table.attr, &table.head.attr, &table.foot.attr] {
            self.text(attr, "");
        }
        for body in &table.bodies {
            groups.push(&body.head);
            groups.push(&body.body);
            self.text(&body.attr, "");
        }
        let mut cols = table.col_specs.len();
        let mut count = 0;
        for rows in groups {
            count += rows.len();
            for row in rows {
                self.text(&row.attr, "");
                let mut span = 0usize;
                for cell in &row.cells {
                    self.text(&cell.attr, "");
                    let [rows, cols] = [cell.row_span, cell.col_span]
                        .map(|span| usize::try_from(span.max(1)).unwrap_or(usize::MAX));
                    check_grid(rows, cols, self.max_cells)?;
                    span = span.saturating_add(cols);
                }
                cols = cols.max(span);
            }
        }
        let grid = check_grid(count, cols, self.max_cells)?;
        self.cells_left = (self.cells_left.checked_sub(grid))
            .ok_or_else(|| limit_error("Document table cell count", self.max_cells))?;
        Ok(())
    }
}

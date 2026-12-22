//! The memory that a copy of inlines or blocks needs.

use weavon_ast::walk::{Visitor, Walkable};
use weavon_ast::{Attr, Block, Inline};

pub(super) fn inline_cost(inlines: &[Inline]) -> u64 {
    clone_cost(inlines)
}

pub(in crate::reader) fn block_cost(blocks: &[Block]) -> u64 {
    clone_cost(blocks)
}

struct CloneCost(u64);

impl CloneCost {
    fn add(&mut self, bytes: usize) {
        self.0 = self.0.saturating_add(bytes as u64);
    }

    fn attr(&mut self, attr: &Attr) {
        self.add(attr.id.len());
        for class in &attr.classes {
            self.add(std::mem::size_of::<String>() + class.len());
        }
        for (key, value) in &attr.attributes {
            self.add(std::mem::size_of::<(String, String)>() + key.len() + value.len());
        }
    }

    fn rows(&mut self, rows: &[weavon_ast::Row]) {
        self.add(std::mem::size_of_val(rows));
        for row in rows {
            self.attr(&row.attr);
            self.add(row.cells.len() * std::mem::size_of::<weavon_ast::Cell>());
            for cell in &row.cells {
                self.attr(&cell.attr);
            }
        }
    }
}

impl Visitor for CloneCost {
    fn inline(&mut self, inline: &Inline) {
        use std::mem::size_of;
        self.add(size_of::<Inline>());
        match inline {
            Inline::Str(text) | Inline::Math(_, text) => self.add(text.len()),
            Inline::RawInline(b) => {
                let (format, text) = &**b;
                self.add(format.0.len() + text.len())
            }
            Inline::Code(b) => {
                let (attr, text) = &**b;
                self.attr(attr);
                self.add(text.len());
            }
            Inline::Span(b) => {
                let (attr, _) = &**b;
                self.attr(attr)
            }
            Inline::Link(b) | Inline::Image(b) => {
                let (attr, _, target) = &**b;
                self.attr(attr);
                self.add(target.url.len() + target.title.len());
            }
            _ => {}
        }
    }

    fn block(&mut self, block: &Block) {
        use std::mem::size_of;
        use weavon_ast::{ColSpec, Table, TableBody};
        self.add(size_of::<Block>());
        match block {
            Block::CodeBlock(b) => {
                let (attr, text) = &**b;
                self.attr(attr);
                self.add(text.len());
            }
            Block::RawBlock(b) => {
                let (format, text) = &**b;
                self.add(format.0.len() + text.len())
            }
            Block::Header(b) => {
                let (_, attr, _) = &**b;
                self.attr(attr);
            }
            Block::Figure(b) => {
                let (attr, ..) = &**b;
                self.attr(attr);
            }
            Block::Div(b) => {
                let (attr, _) = &**b;
                self.attr(attr);
            }
            Block::Table(table) => {
                self.add(size_of::<Table>());
                self.attr(&table.attr);
                self.add(table.col_specs.len() * size_of::<ColSpec>());
                self.attr(&table.head.attr);
                self.rows(&table.head.rows);
                self.add(table.bodies.len() * size_of::<TableBody>());
                for body in &table.bodies {
                    self.attr(&body.attr);
                    self.rows(&body.head);
                    self.rows(&body.body);
                }
                self.attr(&table.foot.attr);
                self.rows(&table.foot.rows);
            }
            _ => {}
        }
    }
}

fn clone_cost(nodes: &[impl Walkable]) -> u64 {
    let mut cost = CloneCost(128);
    for node in nodes {
        node.query(&mut cost);
    }
    cost.0
}

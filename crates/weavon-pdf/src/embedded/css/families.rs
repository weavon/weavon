use std::collections::HashSet;

use weavon_ast::walk::{Visitor, query};
use weavon_ast::{Attr, Block, Inline, Pandoc, Row, Table};

use super::super::inline_html;
use super::{Sheet, inline_style};

/// The most distinct `font-family` names that one document may collect
/// before resolution.
const MAX_CSS_FAMILY_NAMES: usize = 64;

/// The CSS `font-family` names of the style sheet and of the inline `style`
/// attributes in the document, in first-seen order. A generic family and a
/// CSS-wide keyword stay out.
pub(in super::super) fn family_names(doc: &Pandoc, sheet: &Sheet) -> Vec<String> {
    struct Collector {
        names: Vec<String>,
        seen: HashSet<String>,
    }

    impl Collector {
        fn attr(&mut self, attr: &Attr) {
            let Some(value) = attr.get("style") else {
                return;
            };
            let Some(family) = inline_style(value).family else {
                return;
            };
            for name in family.literals() {
                if self.seen.insert(name.to_ascii_lowercase()) {
                    self.names.push(name.to_owned());
                }
            }
        }

        fn rows(&mut self, rows: &[Row]) {
            for row in rows {
                self.attr(&row.attr);
                for cell in &row.cells {
                    self.attr(&cell.attr);
                }
            }
        }

        fn table(&mut self, table: &Table) {
            self.attr(&table.attr);
            self.attr(&table.head.attr);
            self.rows(&table.head.rows);
            for body in &table.bodies {
                self.attr(&body.attr);
                self.rows(&body.head);
                self.rows(&body.body);
            }
            self.attr(&table.foot.attr);
            self.rows(&table.foot.rows);
        }
    }

    impl Visitor for Collector {
        fn inline(&mut self, inline: &Inline) {
            match inline {
                Inline::Code(content) => self.attr(&content.0),
                Inline::Link(content) => self.attr(&content.0),
                Inline::Image(content) => self.attr(&content.0),
                Inline::Span(content) => self.attr(&content.0),
                Inline::RawInline(content) if inline_html::is_html(&content.0.0) => {
                    for event in inline_html::events(&content.1) {
                        if let inline_html::Event::Open(_, inline_html::Tag::Span(attr)) = event {
                            self.attr(&attr);
                        }
                    }
                }
                _ => {}
            }
        }

        fn block(&mut self, block: &Block) {
            match block {
                Block::CodeBlock(content) => self.attr(&content.0),
                Block::Header(content) => self.attr(&content.1),
                Block::Figure(content) => self.attr(&content.0),
                Block::Div(content) => self.attr(&content.0),
                Block::Table(table) => self.table(table),
                _ => {}
            }
        }
    }

    let names = sheet.font_family_names();
    let mut collector = Collector {
        seen: names
            .iter()
            .map(|name| name.trim().to_ascii_lowercase())
            .collect(),
        names,
    };
    query(doc, &mut collector);
    collector.names.truncate(MAX_CSS_FAMILY_NAMES);
    collector.names
}

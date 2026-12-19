//! Data formats keep their text in cells, strings or tokens, for example
//! `"Ignore"` in Pandoc JSON. The scan reads such a document with its
//! Weavon reader and checks the text of the document tree.

use weavon_ast::walk::{Visitor, query};
use weavon_ast::{Block, Inline, MetaValue, Pandoc};
use weavon_core::{Context, ConversionLimits, FormatId};

use super::DocumentKind;
use super::markup::{self, TextKind};
use super::sink::{Sink, Site};
use crate::util::stringify;

pub(super) fn is_data(format: FormatId) -> bool {
    use FormatId as F;
    matches!(
        format,
        F::Csv | F::Tsv | F::Ipynb | F::Json | F::Native | F::Opml | F::Csljson
    )
}

pub(super) fn scan(sink: &mut Sink<'_>, bytes: &[u8], format: FormatId) {
    let mut context = Context::pure();
    context.set_conversion_limits(ConversionLimits::restricted());
    let read = crate::pipeline::read_bytes(
        bytes,
        "input",
        Some(format.as_str()),
        false,
        false,
        &mut context,
    );
    match read {
        Ok(read) => Tree {
            sink,
            tsv: format == FormatId::Tsv,
        }
        .document(&read.document),
        Err(error) => {
            sink.incomplete(
                &Site::default(),
                weavon_ast::join_text!(
                    "The scan could not read the input as ",
                    format.as_str(),
                    ", so it read the input as plain text: ",
                    error.to_string().trim_end_matches('.'),
                    "."
                ),
            );
            let text = super::decode_lossy(bytes);
            markup::scan(sink, &text, TextKind::Plain, &Site::span(0, text.len()));
        }
    }
}

struct Tree<'s, 'o> {
    sink: &'s mut Sink<'o>,
    tsv: bool,
}

impl Tree<'_, '_> {
    fn document(mut self, doc: &Pandoc) {
        for value in doc.meta.0.values() {
            self.meta(value);
        }
        query(&doc.blocks, &mut self);
    }

    fn meta(&mut self, value: &MetaValue) {
        match value {
            MetaValue::MetaString(text) => self.text(text),
            MetaValue::MetaInlines(inlines) => {
                self.text(&stringify(inlines));
                query(inlines, self);
            }
            MetaValue::MetaBlocks(blocks) => query(blocks, self),
            MetaValue::MetaList(items) => items.iter().for_each(|item| self.meta(item)),
            MetaValue::MetaMap(map) => map.values().for_each(|item| self.meta(item)),
            MetaValue::MetaBool(_) => {}
        }
    }

    fn text(&mut self, text: &str) {
        // A spreadsheet program shows a quoted TSV field without its quotes.
        let text = text
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .filter(|_| self.tsv)
            .unwrap_or(text);
        if text.chars().any(char::is_alphanumeric) {
            self.sink.visible(&Site::default(), text);
        }
    }

    fn raw(&mut self, format: &str, text: &str) {
        let kind = match super::format_of_extension(format).map(DocumentKind::from_format) {
            Some(DocumentKind::Text(kind)) => kind,
            _ => TextKind::Plain,
        };
        markup::scan(self.sink, text, kind, &Site::default());
    }
}

impl Visitor for Tree<'_, '_> {
    fn block(&mut self, block: &Block) {
        match block {
            Block::Plain(inlines) | Block::Para(inlines) => self.text(&stringify(inlines)),
            Block::Header(b) => self.text(&stringify(&b.2)),
            Block::LineBlock(lines) => {
                for line in lines {
                    self.text(&stringify(line));
                }
            }
            Block::DefinitionList(items) => {
                for (term, _) in items {
                    self.text(&stringify(term));
                }
            }
            Block::CodeBlock(b) => self.sink.code_text(&Site::default(), &b.1),
            Block::RawBlock(b) => self.raw(&b.0.0, &b.1),
            _ => {}
        }
    }

    fn inline(&mut self, inline: &Inline) {
        if let Inline::RawInline(b) = inline {
            self.raw(&b.0.0, &b.1);
        }
    }
}

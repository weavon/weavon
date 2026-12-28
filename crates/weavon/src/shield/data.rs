//! Data formats keep their text in cells, strings or tokens, for example
//! `"Ignore"` in Pandoc JSON. The scan reads such a document with its
//! Weavon reader and checks the text of the document tree.

use weavon_ast::walk::{Visitor, query};
use weavon_ast::{Block, Inline, MetaValue, Pandoc, json};
use weavon_core::{Context, ConversionLimits, FormatId};

use super::markup::{self, TextKind};
use super::sink::{Sink, Site};
use super::tables::Message;
use super::{DocumentKind, ShieldInput, decode_lossy, extension_of, format_of_extension};
use crate::util::{meta_text, stringify, stringify_blocks};

/// The depth of `{"default": {VARIABLE: {VALUE: ABBREVIATION}}}`.
const MAX_ABBREVIATION_DEPTH: usize = 3;

pub(super) fn is_data(format: FormatId) -> bool {
    use FormatId as F;
    matches!(
        format,
        F::Csv | F::Tsv | F::Ipynb | F::Json | F::Native | F::Opml | F::Csljson
    )
}

/// Returns `false` when the reader refuses the input.
pub(super) fn scan(sink: &mut Sink<'_>, bytes: &[u8], format: FormatId) -> bool {
    let document = read(bytes, format);
    if let Some(document) = &document {
        let tsv = format == FormatId::Tsv;
        Tree { sink, tsv }.document(document);
    } else if format != FormatId::Json || read_citation_json(bytes).is_none() {
        sink.note(&Site::default(), Message::UnreadData);
    }
    document.is_some()
}

fn read(bytes: &[u8], format: FormatId) -> Option<Pandoc> {
    let mut context = Context::pure();
    context.set_conversion_limits(ConversionLimits::restricted());
    let name = Some(format.as_str());
    crate::pipeline::read_bytes(bytes, "input", name, false, false, &mut context)
        .ok()
        .map(|read| read.document)
}

fn read_citation_json(bytes: &[u8]) -> Option<Pandoc> {
    read(bytes, FormatId::Csljson).or_else(|| {
        let text = decode_lossy(bytes);
        let tape = json::parse_value(&text, MAX_ABBREVIATION_DEPTH).ok()?;
        tape.root().lookup("default")?;
        read_yaml(&text)
    })
}

fn read_yaml(text: &str) -> Option<Pandoc> {
    let mut block = "---\n".to_owned();
    for line in text.lines() {
        if !matches!(line.trim_end(), "" | "---" | "...") {
            block.push_str(line);
            block.push('\n');
        }
    }
    block.push_str("---\n");
    read(block.as_bytes(), FormatId::Markdown).filter(|document| !document.meta.0.is_empty())
}

/// The scan of a file as text sees a value in quotes as a mention and not as an
/// instruction.
pub(super) fn scan_values(sink: &mut Sink<'_>, input: &ShieldInput<'_>) {
    let extension = extension_of(input).unwrap_or_default();
    let document = match &*extension {
        "yaml" | "yml" => read_yaml(&decode_lossy(input.bytes)),
        "bib" => read(input.bytes, FormatId::Biblatex),
        other => match input.format.or_else(|| format_of_extension(other)) {
            Some(FormatId::Json) => read_citation_json(input.bytes),
            Some(format @ (FormatId::Biblatex | FormatId::Bibtex | FormatId::Ris)) => {
                read(input.bytes, format)
            }
            _ => None,
        },
    };
    if let Some(document) = document {
        sink.in_value = true;
        Tree { sink, tsv: false }.document(&document);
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
            MetaValue::MetaList(items) => items.iter().for_each(|item| self.meta(item)),
            MetaValue::MetaMap(map) => {
                let text = |key| map.get(key).and_then(meta_text).unwrap_or_default();
                let short = text("title-short");
                // The title holds this text, so the scan already reads it.
                let repeated = !short.is_empty() && text("title").starts_with(&*short);
                for (key, item) in map {
                    if key != "title-short" || !repeated {
                        self.meta(item);
                    }
                }
            }
            MetaValue::MetaBlocks(_) => query(value, self),
            _ => {
                self.text(&meta_text(value).unwrap_or_default());
                query(value, self);
            }
        }
    }

    fn text(&mut self, text: &str) {
        // A spreadsheet program shows a quoted TSV field without its quotes.
        let text = text
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .filter(|_| self.tsv)
            .unwrap_or(text);
        self.sink.visible(&Site::default(), text);
    }

    fn raw(&mut self, format: &str, text: &str) {
        let kind = match format_of_extension(format) {
            Some(format) => match DocumentKind::from_format(format) {
                DocumentKind::Text(kind) => kind,
                _ => TextKind::Plain,
            },
            None => TextKind::Plain,
        };
        markup::scan(self.sink, text, kind, &Site::default());
    }
}

impl Visitor for Tree<'_, '_> {
    fn block(&mut self, block: &Block) {
        match block {
            Block::Plain(_) | Block::Para(_) | Block::Header(_) | Block::LineBlock(_) => {
                self.text(&stringify_blocks(std::slice::from_ref(block)));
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

use weavon_ast::walk::walk_inlines_mut;
use weavon_ast::{Block, Format, Inline, Meta, MetaValue, OrderedMap};
use weavon_core::{Context, WriterOptions};
use weavon_html::{EpubVersion, write_epub_chapter};
use weavon_templates::{Context as TemplateContext, Val};

use crate::CrateResult as Result;
use crate::path;
use weavon_archive::gather::{Gather as _, Put as _, one};

pub(super) struct Values<'a> {
    options: &'a WriterOptions,
    version: EpubVersion,
    notes: Vec<Vec<Block>>,
}

impl<'a> Values<'a> {
    pub(super) fn new(options: &'a WriterOptions, version: EpubVersion) -> Self {
        Self {
            options,
            version,
            notes: Vec::new(),
        }
    }

    /// Returns the fields of the title page. Pandoc numbers the notes in the
    /// order of the field names, and a native book in the order of the page.
    pub(super) fn title_page(
        &mut self,
        meta: &Meta,
        context: &mut Context,
    ) -> Result<TemplateContext> {
        let keys = if context.compat_mode().is_native() {
            "title subtitle author creator publisher date rights abstract"
        } else {
            "abstract author creator date publisher rights subtitle title"
        };
        let mut fields = TemplateContext::new();
        for key in keys.split(' ') {
            if let Some(value) = self.options.variables.get(key) {
                fields.insert(key, value.clone());
            } else if let Some(value) = meta.get(key) {
                fields.insert(key, self.render(value, context)?);
            }
        }
        Ok(fields)
    }

    pub(super) fn render(&mut self, value: &MetaValue, context: &mut Context) -> Result<Val> {
        Ok(match value {
            MetaValue::MetaString(value) => Val::text(path::escape(value)),
            MetaValue::MetaBool(value) => Val::Bool(*value),
            MetaValue::MetaList(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.render(item, context)?);
                }
                Val::List(out)
            }
            MetaValue::MetaMap(items) => {
                let mut map = OrderedMap::default();
                for (key, item) in items {
                    map.insert(key.to_string(), self.render(item, context)?);
                }
                Val::Map(TemplateContext(map))
            }
            MetaValue::MetaInlines(inlines) => {
                self.blocks(one(Block::Plain(inlines.clone())), context)?
            }
            MetaValue::MetaBlocks(blocks) => self.blocks(blocks.clone(), context)?,
        })
    }

    fn blocks(&mut self, mut blocks: Vec<Block>, context: &mut Context) -> Result<Val> {
        walk_inlines_mut(&mut blocks, |inline| {
            if let Inline::Note(note) = inline {
                self.notes.put(std::mem::take(note));
                *inline = note_marker(self.notes.len(), self.options, self.version);
            }
        });
        let html = write_epub_chapter(&blocks, self.options, context, self.version)?;
        Ok(Val::text(html.body))
    }

    pub(super) fn notes_section(self, context: &mut Context) -> Result<String> {
        if self.notes.is_empty() {
            return Ok(String::new());
        }
        let markers = Block::Para(self.notes.into_iter().map(Inline::Note).gather());
        let html = write_epub_chapter(&[markers], self.options, context, self.version)?.body;
        let (_, notes) = html.split_once("</p>").unwrap_or_default();
        Ok(notes.trim_start().to_owned())
    }
}

fn note_marker(number: usize, options: &WriterOptions, version: EpubVersion) -> Inline {
    let prefix = path::escape(&options.identifier_prefix);
    let number = weavon_data::usize_str(number);
    let semantics = match version {
        EpubVersion::Epub2 => "",
        EpubVersion::Epub3 => " epub:type=\"noteref\" role=\"doc-noteref\"",
    };
    let mut html = String::new();
    super::fill(
        &mut html,
        "<a href=\"#{}fn{}\" class=\"footnote-ref\" id=\"{}fnref{}\"{}>{}</a>",
        &[&prefix, &number, &prefix, &number, semantics, &number],
    );
    Inline::raw_inline(Format::new("html"), html.into())
}

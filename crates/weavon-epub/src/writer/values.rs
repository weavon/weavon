//! Metadata values in the text of the title page and the navigation page.

use weavon_ast::walk::walk_inlines_mut;
use weavon_ast::{Block, Format, Inline, Meta, MetaValue};
use weavon_core::{Context, WriterOptions};
use weavon_html::{EpubVersion, write_epub_chapter};
use weavon_templates::{Context as TemplateContext, Val};

use crate::CrateResult as Result;
use crate::path;

/// Renders metadata values for the pages of the book. A note in a value
/// becomes a marker, and `notes` keeps the content of the note.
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
        let mut keys = [
            "title",
            "subtitle",
            "author",
            "creator",
            "publisher",
            "date",
            "rights",
            "abstract",
        ];
        if !context.compat_mode().is_native() {
            keys.sort_unstable();
        }
        let mut fields = TemplateContext::new();
        for key in keys {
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
                let mut map = std::collections::BTreeMap::new();
                for (key, item) in items {
                    map.insert(key.to_string(), self.render(item, context)?);
                }
                Val::Map(TemplateContext(map))
            }
            MetaValue::MetaInlines(inlines) => {
                self.blocks(vec![Block::Plain(inlines.clone())], context)?
            }
            MetaValue::MetaBlocks(blocks) => self.blocks(blocks.clone(), context)?,
        })
    }

    fn blocks(&mut self, mut blocks: Vec<Block>, context: &mut Context) -> Result<Val> {
        walk_inlines_mut(&mut blocks, |inline| {
            if let Inline::Note(note) = inline {
                self.notes.push(std::mem::take(note));
                *inline = note_marker(self.notes.len(), self.options, self.version);
            }
        });
        let html = write_epub_chapter(&blocks, self.options, context, self.version)?;
        Ok(Val::text(html.body))
    }

    /// Returns the section with the content of the notes.
    pub(super) fn notes_section(self, context: &mut Context) -> Result<String> {
        if self.notes.is_empty() {
            return Ok(String::new());
        }
        let markers = Block::Para(self.notes.into_iter().map(Inline::Note).collect());
        let html = write_epub_chapter(&[markers], self.options, context, self.version)?.body;
        Ok(html
            .split_once("</p>")
            .map_or_else(String::new, |(_, notes)| notes.trim_start().to_owned()))
    }
}

fn note_marker(number: usize, options: &WriterOptions, version: EpubVersion) -> Inline {
    let prefix = path::escape(&options.identifier_prefix);
    let number = weavon_data::usize_str(number);
    let semantics = match version {
        EpubVersion::Epub2 => "",
        EpubVersion::Epub3 => " epub:type=\"noteref\" role=\"doc-noteref\"",
    };
    let html = weavon_data::concat_slices(&[
        "<a href=\"#",
        &prefix,
        "fn",
        &number,
        "\" class=\"footnote-ref\" id=\"",
        &prefix,
        "fnref",
        &number,
        "\"",
        semantics,
        ">",
        &number,
        "</a>",
    ]);
    Inline::raw_inline(Format::new("html"), html.into())
}

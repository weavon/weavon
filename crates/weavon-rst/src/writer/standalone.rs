use crate::gather::one;
use std::borrow::Cow;
use std::cell::RefCell;
use weavon_ast::slicing::CellExt as _;

use crate::CrateResult as Result;
use weavon_ast::{Block, Inline, MetaValue, Pandoc};
use weavon_core::shared::meta_context::{check_variable_depth, meta_to_context};
use weavon_layout::{Doc, chomp, literal, split_edges};
use weavon_templates::Val;

use super::Writer;
use super::nesting::meta_nests_within;
use super::page::Page;

impl Writer<'_> {
    pub(super) fn titleblock(&mut self, doc: &Pandoc) -> Result<Doc> {
        let title = title_text(doc.meta.get("title"));
        if title.is_empty() {
            return Ok(Doc::default());
        }
        let subtitle = title_text(doc.meta.get("subtitle"));
        Ok(self.title(&title, "=")?.above(self.title(&subtitle, "-")?))
    }

    pub(super) fn standalone(&mut self, doc: &Pandoc, titleblock: Doc) -> Result<String> {
        let options = self.options;
        let max_depth = self.max_depth();
        check_variable_depth(&options.variables, max_depth)?;
        let mut meta = doc.meta.0.values();
        if !meta.all(|value| meta_nests_within(value, max_depth)) {
            return Err(super::too_deep());
        }
        let shared = RefCell::new(&mut *self);
        let mut fields = meta_to_context(
            &doc.meta,
            &options.variables,
            max_depth,
            &mut |blocks| {
                let mut out = Page::recorder();
                shared.write_ref().blocks(&mut out, blocks, 1)?;
                Ok(out.into_doc())
            },
            &mut |inlines| {
                let mut out = Page::recorder();
                shared.write_ref().inlines(&mut out, inlines, 0)?;
                Ok(chomp(out.into_doc()))
            },
        )?;
        if !titleblock.is_empty() {
            fields.insert("titleblock", Val::from(titleblock));
        }
        if options.table_of_contents {
            fields.insert("toc", Val::Bool(true));
        }
        if options.number_sections {
            fields.insert("number-sections", Val::Bool(true));
        }
        fields.insert("toc-depth", Val::text(crate::i64_str(options.toc_depth)));
        let Some(template) = &options.template else {
            return Ok(String::new());
        };
        fields.0.remove("body");
        let mut body = Page::body(super::output_limit(self.context));
        self.document(&mut body, &doc.blocks, true)?;
        let body = body.into_tape().ok_or_else(super::too_long)?;
        if self.raw_tex {
            fields.insert("rawtex", Val::Bool(true));
        }
        (self.context)
            .render_template_body(template, fields, body, self.width())
            .map_err(Into::into)
    }

    fn title(&mut self, text: &[Inline], mark: &str) -> Result<Doc> {
        let mut out = Page::recorder();
        self.inlines(&mut out, text, 0)?;
        let text = out.into_doc();
        let width = text.offset();
        if width == 0 {
            return Ok(Doc::default());
        }
        let rule = literal(mark.repeat(width));
        let (start, text, end) = split_edges(text);
        let text = start + literal(text.render(None)) + end;
        Ok(rule.clone().above(text).above(rule))
    }
}

fn title_text(value: Option<&MetaValue>) -> Cow<'_, [Inline]> {
    match value {
        Some(MetaValue::MetaString(text)) => Cow::Owned(one(Inline::Str(text.clone()))),
        Some(MetaValue::MetaInlines(text)) => Cow::Borrowed(text),
        Some(MetaValue::MetaBlocks(blocks)) => match blocks.as_slice() {
            [Block::Plain(text) | Block::Para(text)] => Cow::Borrowed(text),
            _ => Cow::default(),
        },
        _ => Cow::default(),
    }
}

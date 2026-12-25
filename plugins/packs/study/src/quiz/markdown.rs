use std::sync::Arc;

use weavon_ast::{Block, Inline};
use weavon_core::{
    Context, Extension, Extensions, PureHost, Reader, ReaderOptions, Sources, TextReader,
};
use weavon_plugin_kit::doc::words;
use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_sdk::Failure;

use super::fuel::units_to_read;

const MAX_NESTING: usize = 12;

const MARKS: [char; 15] = [
    '*', '_', '`', '[', '<', '&', '\\', '~', '$', '^', '|', '!', '#', '>', '\n',
];

pub(super) struct Markdown {
    reader: Arc<dyn TextReader>,
    options: ReaderOptions,
    context: Context,
}

impl Markdown {
    pub(super) fn new() -> Result<Markdown, Failure> {
        let Some(Reader::Text(reader)) = weavon_commonmark::reader("commonmark_x") else {
            return Err(Failure::UnknownFormat);
        };
        let mut options = ReaderOptions::default();
        options.extensions = Extensions::from_list(&[
            Extension::PipeTables,
            Extension::Strikeout,
            Extension::Subscript,
            Extension::Superscript,
            Extension::TexMathDollars,
        ]);
        let mut context = Context::new(Box::new(PureHost::sandboxed()));
        context.limits.max_nesting_depth = MAX_NESTING;
        Ok(Markdown {
            reader,
            options,
            context,
        })
    }

    pub(super) fn blocks(&mut self, text: &str) -> Result<Vec<Block>, Failure> {
        if is_plain(text) {
            return Ok(vec![Block::Para(words(text))]);
        }
        check_fuel(units_to_read(text))?;
        let sources = Sources::from_text(text);
        let document = self.reader.read(&sources, &self.options, &mut self.context);
        document
            .map(|document| document.blocks)
            .map_err(|_| Failure::Limit)
    }

    /// Reads a text that is one line. A choice such as `4.` is not a list.
    pub(super) fn line(&mut self, text: &str) -> Result<Vec<Inline>, Failure> {
        if text.is_empty() || is_plain(text) {
            return Ok(words(text));
        }
        let mut blocks = self.blocks(text)?;
        Ok(match blocks.as_mut_slice() {
            [Block::Para(inlines)] => std::mem::take(inlines),
            _ => words(text),
        })
    }
}

/// Finds a paragraph of words. The Markdown reader uses much more fuel for
/// such a text.
pub(super) fn is_plain(text: &str) -> bool {
    let after_number = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let starts_list = text.starts_with(['-', '+'])
        || after_number.len() < text.len() && after_number.starts_with(['.', ')']);
    !starts_list && !text.contains(MARKS)
}

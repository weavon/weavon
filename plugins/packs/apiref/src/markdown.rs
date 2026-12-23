use std::sync::Arc;

use weavon_ast::{Block, Inline};
use weavon_core::{
    Context, Extension, Extensions, PureHost, Reader, ReaderOptions, Sources, TextReader,
};
use weavon_plugin_kit::doc::{push_words, trim_end};
use weavon_plugin_sdk::Failure;

use crate::page::code;

const MAX_NESTING: usize = 12;

struct Parser {
    reader: Arc<dyn TextReader>,
    options: ReaderOptions,
    context: Context,
}

impl Parser {
    fn new() -> Option<Parser> {
        let Some(Reader::Text(reader)) = weavon_commonmark::reader("gfm") else {
            return None;
        };
        let mut options = ReaderOptions::default();
        options.extensions = Extensions::from_list(&[
            Extension::AutolinkBareUris,
            Extension::PipeTables,
            Extension::RawHtml,
            Extension::Strikeout,
        ]);
        let mut context = Context::new(Box::new(PureHost::sandboxed()));
        context.limits.max_nesting_depth = MAX_NESTING;
        Some(Parser {
            reader,
            options,
            context,
        })
    }
}

#[derive(Default)]
pub(crate) struct Markdown(Option<Parser>);

impl Markdown {
    pub(crate) fn blocks(&mut self, text: &str) -> Result<Vec<Block>, Failure> {
        if let Some(blocks) = simple_paragraphs(text) {
            return Ok(blocks);
        }
        self.read(text)
    }

    pub(crate) fn read(&mut self, text: &str) -> Result<Vec<Block>, Failure> {
        if self.0.is_none() {
            self.0 = Parser::new();
        }
        let parser = self.0.as_mut().ok_or(Failure::UnknownFormat)?;
        let sources = Sources::from_text(text);
        let read = parser
            .reader
            .read(&sources, &parser.options, &mut parser.context);
        read.map(|document| document.blocks)
            .map_err(|_| Failure::Limit)
    }
}

fn starts_block(line: &str) -> bool {
    line.starts_with(['-', '+', '=', '#', '>'])
        || line
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .starts_with(['.', ')'])
}

/// Tells that `text`, which is outside a code span, can have Markdown syntax.
/// An entity such as `&amp;` and an address such as `https://weavon.org` count
/// as syntax. The mark in `snake_case` does not.
fn has_inline_syntax(text: &str) -> bool {
    let bytes = text.as_bytes();
    let is_letter = |at: Option<usize>| {
        at.and_then(|at| bytes.get(at))
            .is_some_and(u8::is_ascii_alphanumeric)
    };
    bytes.iter().enumerate().any(|(at, byte)| match byte {
        b'*' | b'[' | b'<' | b'|' | b'\\' | b'~' | b'@' | b'&' => true,
        b'_' => !is_letter(at.checked_sub(1)) || !is_letter(at.checked_add(1)),
        _ => false,
    }) || text.contains("://")
        || text.contains("www.")
}

/// Most descriptions are only paragraphs and code spans. The `CommonMark` reader
/// uses much more fuel for them, so it reads only the text that gives `None` here.
pub(crate) fn simple_paragraphs(text: &str) -> Option<Vec<Block>> {
    let is_simple = text.lines().all(|line| {
        let content = line.trim_start();
        let indent = line.len() - content.len();
        indent <= 3
            && !line.bytes().take(indent).any(|byte| byte == b'\t')
            && !starts_block(content)
            && !line.ends_with("  ")
            && (!content.is_empty() || line.is_empty())
    });
    if !is_simple || text.contains("``") {
        return None;
    }
    let mut blocks = Vec::new();
    for paragraph in text.split("\n\n") {
        let mut inlines = Vec::new();
        let mut parts = paragraph.split('`');
        while let Some(plain) = parts.next() {
            if has_inline_syntax(plain) {
                return None;
            }
            push_words(&mut inlines, plain);
            let Some(content) = parts.next() else {
                break;
            };
            let is_edge = |c: char| c.is_whitespace();
            if content.is_empty()
                || content.contains(['\n', '\t'])
                || content.trim_matches(is_edge) != content
            {
                return None;
            }
            inlines.push(code(content));
            // A span needs its second mark.
            parts.clone().next()?;
        }
        trim_end(&mut inlines);
        if !inlines.is_empty() {
            blocks.push(Block::Para(inlines));
        }
    }
    Some(blocks)
}

pub(crate) fn append_sentences(blocks: &mut Vec<Block>, mut inlines: Vec<Inline>) {
    if inlines.is_empty() {
        return;
    }
    match blocks.last_mut() {
        Some(Block::Para(last) | Block::Plain(last)) => {
            if let Some(Inline::Str(word)) = last.last()
                && !word.ends_with(['.', ',', ';', ':', '?', '!'])
            {
                last.push(Inline::Str(".".into()));
            }
            last.push(Inline::Space);
            last.append(&mut inlines);
        }
        _ => blocks.push(Block::Para(inlines)),
    }
}

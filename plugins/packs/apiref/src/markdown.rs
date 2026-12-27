use std::sync::Arc;

use weavon_ast::{Block, Inline};
use weavon_core::{
    Context, Extension, Extensions, PureHost, Reader, ReaderOptions, Sources, TextReader,
};
use weavon_plugin_kit::doc::{push_words, trim_end, words};
use weavon_plugin_kit::markdown;
use weavon_plugin_kit::text::{find, lines, split};
use weavon_plugin_kit::work::push;
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::page::{code, extend_facts};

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
        markdown::check(text)?;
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
    let starts = |at, mark| bytes.get(at..).is_some_and(|rest| rest.starts_with(mark));
    bytes.iter().enumerate().any(|(at, byte)| match byte {
        b'*' | b'[' | b'<' | b'|' | b'\\' | b'~' | b'@' | b'&' => true,
        b'_' => !is_letter(at.checked_sub(1)) || !is_letter(at.checked_add(1)),
        b':' => starts(at, b"://"),
        b'w' => starts(at, b"www."),
        _ => false,
    })
}

/// Tells whether `paragraph` has only plain text and code spans.
fn has_only_spans(paragraph: &str) -> bool {
    /// The measured fuel to look for a span in one byte.
    const UNITS_PER_BYTE: u64 = 75;
    /// The measured fuel to look at the text before or after a mark.
    const UNITS_PER_MARK: u64 = 600;
    if !proceed(paragraph.len() as u64 * UNITS_PER_BYTE) {
        return false;
    }
    let marks = paragraph.bytes().filter(|&byte| byte == b'`').count();
    // A span needs its second mark.
    if marks % 2 == 1 || !proceed(marks as u64 * UNITS_PER_MARK) {
        return false;
    }
    let is_plain = |(at, part): (usize, &str)| {
        let is_span = at % 2 == 1;
        if !is_span {
            return !has_inline_syntax(part);
        }
        let is_edge = |c: char| c.is_whitespace();
        !part.is_empty() && !part.contains(['\n', '\t']) && part.trim_matches(is_edge) == part
    };
    paragraph.split('`').enumerate().all(is_plain)
}

/// Tells whether `text` is one short line of letters, digits, spaces, and commas, with a
/// full stop at its end or without it. Most descriptions are such a line.
fn is_short_line(text: &str) -> bool {
    const SHORT_BYTES: usize = 256;
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b',');
    text.len() <= SHORT_BYTES
        && text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text.strip_suffix('.').unwrap_or(text).bytes().all(is_plain)
}

/// Most descriptions are only paragraphs and code spans. The `CommonMark` reader
/// uses much more fuel for them, so it reads only the text that gives `None` here.
pub(crate) fn simple_paragraphs(text: &str) -> Option<Vec<Block>> {
    /// The measured fuel to look for syntax in one byte.
    const UNITS_PER_BYTE: u64 = 60;
    if is_short_line(text) {
        return Some(vec![Block::Para(words(text))]);
    }
    if !proceed(text.len() as u64 * UNITS_PER_BYTE) {
        return None;
    }
    let is_simple = lines(text).all(|line| {
        let content = line.trim_start();
        let indent = line.len() - content.len();
        indent <= 3
            && !line.bytes().take(indent).any(|byte| byte == b'\t')
            && !starts_block(content)
            && !line.ends_with("  ")
            && (!content.is_empty() || line.is_empty())
    });
    let mut paragraphs = split(text, "\n\n");
    if !is_simple || find(text, "``").is_some() || !paragraphs.all(has_only_spans) {
        return None;
    }
    let mut blocks = Vec::new();
    for paragraph in split(text, "\n\n") {
        let mut inlines = Vec::new();
        for (at, part) in fueled(paragraph.split('`')).enumerate() {
            if at % 2 == 0 {
                push_words(&mut inlines, part);
            } else if push(&mut inlines, code(part)).is_err() {
                break;
            }
        }
        trim_end(&mut inlines);
        if !inlines.is_empty() {
            blocks.push(Block::Para(inlines));
        }
    }
    Some(blocks)
}

pub(crate) fn append_sentences(blocks: &mut Vec<Block>, inlines: Vec<Inline>) {
    if inlines.is_empty() {
        return;
    }
    match blocks.last_mut() {
        Some(Block::Para(last) | Block::Plain(last)) => {
            if let Some(Inline::Str(word)) = last.last()
                && !word.ends_with(['.', ',', ';', ':', '?', '!'])
            {
                // A failure stops the run, so no caller has to know it.
                let _ = push(last, Inline::Str(".".into()));
            }
            extend_facts(last, inlines);
        }
        _ => blocks.push(Block::Para(inlines)),
    }
}

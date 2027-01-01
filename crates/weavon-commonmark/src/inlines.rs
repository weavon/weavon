//! The inline parser: code spans, links, emphasis and the inline extensions.
//!
//! The parser makes a tape of small events with a list of the delimiter runs and a
//! bracket stack. An event names a range of the text, a run of delimiters or a finished
//! element, which takes the place of its events. The other inlines are made at the end.

mod emit;
mod emphasis;
mod links;
mod scanning;
mod tape;

pub(crate) use links::is_word_char;
pub(crate) use scanning::Class;
pub(crate) use tape::Tape;

use std::cell::RefCell;
use std::collections::HashMap;

use weavon_ast::slicing::CellExt as _;
use weavon_ast::{Attr, Block, Inline, Text};

use crate::scan::HtmlMemo;
use crate::sourcepos::{InlinePos, InlineSource};
use crate::{Config, FastHashMap};
use links::Runs;

/// A link reference definition.
#[derive(Debug, Clone)]
pub(crate) struct LinkDef {
    pub(crate) url: Text,
    pub(crate) title: Text,
    pub(crate) attr: Attr,
}

/// What the inline parser needs from the document.
pub(crate) struct Env<'a> {
    pub(crate) config: &'a Config,
    pub(crate) refs: &'a HashMap<Text, LinkDef>,
    /// Implicit heading references added after first-pass heading ID assignment.
    pub(crate) implicit_refs: &'a HashMap<Text, LinkDef>,
    /// The footnotes: label to converted blocks.
    pub(crate) notes: &'a HashMap<Text, usize>,
    pub(crate) note_bodies: &'a [Vec<Block>],
    /// The label of the footnote body that is parsed. In a body, a reference
    /// to this label stays text, and a reference to another note becomes an empty `Str`.
    pub(crate) current_note: Option<&'a str>,
    /// The levels of nesting that the inlines can still use.
    pub(crate) depth_budget: usize,
    /// For `rebase_relative_paths`: the folder of the file that holds the text.
    pub(crate) dir: Option<&'a str>,
    pub(crate) tape: &'a RefCell<Tape>,
    /// Collects the kind and the range of each inline element, for the
    /// source spans of `Context::track_source_spans`.
    pub(crate) spans: Option<&'a crate::spans::InlineSink>,
}

type DomainChain = (FastHashMap<usize, usize>, Vec<(usize, usize)>);

struct Parser<'a, 'e> {
    positions: Option<InlinePos<'a>>,
    s: &'a [u8],
    text: &'a str,
    pos: usize,
    token_start: usize,
    text_start: usize,
    only_words: bool,
    env: &'e Env<'e>,
    tape: &'e mut Tape,
    memo: HtmlMemo,
    /// The run tables for bare autolinks, made at the first use.
    runs: Option<Runs>,
    /// The last search for `]`: where it started and what it found.
    close_memo: Option<(usize, Option<usize>)>,
    /// The brackets below this index are no link openers any more, because a link was made.
    link_floor: usize,
    /// For a position after a domain part: the end of the domain and the number of parts after it.
    domain_chain: Option<DomainChain>,
    /// The nesting limit stopped an element. Later brackets and delimiters stay text.
    exhausted: bool,
    /// The position after the last bracket pair or link suffix that `processBs` in
    /// `Commonmark/Inlines.hs` handles as a pair. A single quote there cannot open
    /// (`fixSingleQuote`). Link attributes are a separate chunk upstream, so they end no suffix.
    bracket_end: Option<usize>,
    /// The absolute bottom of `processBs`: the position of the first bracket opener, and
    /// after a pair that makes nothing and has no chunk between this position and its
    /// opener, the position after its closer. Openers before it never pair.
    bracket_bottom: Option<usize>,
    /// The backtick runs as (length, start), sorted, made at the first use.
    backtick_runs: Option<Vec<(usize, usize)>>,
    may_have_links: bool,
    may_have_emails: bool,
}

#[inline]
fn trim_ascii_ws(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && matches!(bytes[start], b' ' | b'\t' | b'\n' | b'\r') {
        start += 1;
    }
    while end > start && matches!(bytes[end - 1], b' ' | b'\t' | b'\n' | b'\r') {
        end -= 1;
    }
    &text[start..end]
}

/// Parses inline content. Leading and trailing white space is removed first.
pub(crate) fn parse_inlines(
    text: &str,
    env: &Env<'_>,
    source: Option<InlineSource<'_>>,
) -> Vec<Inline> {
    let trimmed = trim_ascii_ws(text);
    if trimmed.is_empty() {
        return Vec::new();
    }
    if u32::try_from(trimmed.len()).is_err() {
        return crate::builder::text(trimmed);
    }
    let positions = source.map(|source| {
        let leading = text.len() - text.trim_start_matches([' ', '\t', '\n', '\r']).len();
        InlinePos::new(text, source, leading)
    });
    let only_words = positions.is_none();
    let may_have_links = env.config.autolink && weavon_core::shared::has_byte(trimmed, b'.');
    let mut tape = env.tape.write_ref();
    tape.clear();
    let mut parser = Parser {
        positions,
        s: trimmed.as_bytes(),
        text: trimmed,
        pos: 0,
        token_start: 0,
        text_start: 0,
        only_words,
        env,
        tape: &mut tape,
        memo: HtmlMemo::default(),
        runs: None,
        close_memo: None,
        link_floor: 0,
        domain_chain: None,
        exhausted: false,
        bracket_end: None,
        bracket_bottom: None,
        backtick_runs: None,
        may_have_links,
        may_have_emails: may_have_links
            && weavon_core::shared::has_byte(trimmed, b'@')
            && scanning::may_have_email(trimmed.as_bytes()),
    };
    parser.scan();
    if parser.only_words {
        return parser.tape.words(trimmed);
    }
    if !parser.tape.delims.is_empty() {
        parser.process_emphasis(0);
    }
    let last = parser.tape.events.len();
    let (count, _) = parser.tape.measure(0, last);
    let inlines = parser.emit(0, last, count);
    parser.tape.exhausted = parser.exhausted;
    inlines
}

impl<'a> Parser<'a, '_> {
    fn config(&self) -> &Config {
        self.env.config
    }

    fn peek(&self) -> u8 {
        self.byte(self.pos)
    }

    fn byte(&self, pos: usize) -> u8 {
        self.s.get(pos).copied().unwrap_or(0)
    }

    fn slice(&self, from: usize, to: usize) -> &'a str {
        self.text.get(from..to).unwrap_or("")
    }

    fn char_before(&self, pos: usize) -> Option<char> {
        self.text.get(..pos).and_then(|t| t.chars().next_back())
    }

    fn char_at(&self, pos: usize) -> Option<char> {
        self.text.get(pos..).and_then(|t| t.chars().next())
    }
}

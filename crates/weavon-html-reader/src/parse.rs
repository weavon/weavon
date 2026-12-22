//! The tree rules above the tokens. Each rule was found with <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> as
//! a black box.
//!
//! The parser is a recursive descent over the token list. An element whose
//! content does not fit (for example a `b` element with a `</div>` inside)
//! fails, and the caller reads its tag as unknown markup and its content
//! again, as Pandoc does. Three things keep that linear: a failure is
//! remembered for its token, a failed inline element is not tried a second
//! way, and a step budget stops input that needs more work than that.

use std::collections::hash_map::Entry;
use std::time::Instant;
use weavon_archive::xml::{DomCharge, XmlBudget, XmlLimits};
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;

use weavon_ast::{
    Attr, Block, Caption, Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle,
    MathType, MetaValue, QuoteType, Target, Text,
};
use weavon_core::shared::stringify;
use weavon_core::{
    CancelToken, Context, ConversionLimits, Extension, Extensions, LogMessage, SourcePos,
};

mod blocks;
mod containers;
mod inlines;
#[cfg(test)]
mod limit_tests;
mod uri;

pub(crate) use containers::fix_plains;
#[cfg(test)]
pub(crate) use inlines::CODIFY_VISITS;
#[cfg(test)]
pub(crate) use uri::URI_CHARS;
use uri::{BaseUri, resolve_against, uri_parts};

use crate::iframe::Outcome;
use crate::table::CellBudget;
use crate::text::{
    CleanAttrs, Inlines, TextMode, attribute, clean_attributes_iter, clean_compact_attributes,
    escape_uri, is_blank, plain_words_trimmed_edges, quoted_text_inlines, read_integer,
    style_property, text_inlines, to_attr, to_attr_excluding, to_heading_attr,
};
use weavon_tagsoup::{
    AttrRange, CompactKind, CompactTokenView, CompactTokens, escape_into, render_close,
    render_comment, render_open_compact,
};

/// Why a rule stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The rule does not match here. The caller can try another rule.
    Fail,
    /// The input is nested deeper than the limit.
    TooDeep,
    /// The input needs more backtracking than the step budget permits.
    Budget,
    /// The tables need more generated cells than `Limits::max_table_cells`.
    TooLarge,
    /// The MathML needs more memory than `ConversionLimits::max_xml_memory`.
    MathMemory,
    /// The deadline of the conversion passed.
    Timeout,
    /// The conversion was cancelled.
    Cancelled,
    /// Pandoc stops with an error at the token with this index.
    Fatal(usize),
}

pub(crate) type Parse<T> = Result<T, Stop>;

/// One item of a definition list: the term and the definitions.
type DefinitionItem = (Vec<Inline>, Vec<Vec<Block>>);

/// The open `script` or `style` element after a token. Its text has no
/// escapes.
fn raw_text_element<'a>(open: Option<&'a str>, token: CompactTokenView<'a>) -> Option<&'a str> {
    match token {
        CompactTokenView::Open(name @ ("script" | "style"), _) => open.or(Some(name)),
        CompactTokenView::Close(name) if open == Some(name) => None,
        _ => open,
    }
}

pub(crate) struct Note {
    pub(crate) id: Text,
    pub(crate) content: Vec<Block>,
    pub(crate) has_refs: bool,
}

pub(crate) struct NoteRefUses {
    /// Not less than the references of the document. A failed rule does not
    /// give back its references.
    pub(crate) count: u32,
    pub(crate) first_token: usize,
}

pub(crate) enum HeadingId {
    Explicit(Text),
    AutomaticBase(Text),
    None,
}

pub(crate) struct MetaField {
    pub(crate) key: Text,
    pub(crate) value: MetaValue,
    /// A second field with the same key makes a list, or replaces the first.
    pub(crate) replaces: bool,
}

pub(crate) struct Heading {
    pub(crate) id: HeadingId,
    pub(crate) end_token: usize,
    pub(crate) leading_div_id: Text,
}

/// The format name of a placeholder for a note reference. Input cannot make
/// a raw inline with this format.
pub(crate) const NOTE_REF_FORMAT: &str = "\u{0}weavon-noteref";

/// The steps that the parser can use for each token before it stops.
const STEPS_PER_TOKEN: u64 = 64;

/// The number of steps between two checks of the deadline.
const DEADLINE_STEPS: u64 = 256;

const FAILED_IN_PARA: u8 = 1;
const FAILED_IN_PLAIN: u8 = 2;
const FAILED_BLOCK: u8 = 4;
const FAILED_DEFINITION_PART: u8 = 8;
const FAILED_IN_ENDNOTES_SHIFT: u32 = 2;

/// The extended set includes DocBook and EPUB tags and `title`.
/// Only the HTML set can end a paragraph with a closing tag.
fn is_html_block_tag(name: &str, extended: bool) -> bool {
    weavon_ast::match_name! { name,
        "!DOCTYPE"
            | "?xml"
            | "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "canvas"
            | "caption"
            | "center"
            | "col"
            | "colgroup"
            | "dd"
            | "details"
            | "dir"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "frameset"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "head"
            | "header"
            | "hgroup"
            | "hr"
            | "html"
            | "isindex"
            | "li"
            | "main"
            | "menu"
            | "meta"
            | "nav"
            | "noframes"
            | "ol"
            | "output"
            | "p"
            | "pre"
            | "script"
            | "section"
            | "style"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "textarea"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "ul" => true,
        "bibliolist"
            | "calloutlist"
            | "case"
            | "caution"
            | "classsynopsis"
            | "cmdsynopsis"
            | "default"
            | "epigraph"
            | "equation"
            | "example"
            | "formalpara"
            | "funcsynopsis"
            | "glosslist"
            | "important"
            | "informalequation"
            | "informalexample"
            | "informalfigure"
            | "informaltable"
            | "itemizedlist"
            | "literallayout"
            | "mediaobject"
            | "msgset"
            | "note"
            | "orderedlist"
            | "para"
            | "procedure"
            | "programlisting"
            | "programlistingco"
            | "qandaset"
            | "screen"
            | "screenco"
            | "screenshot"
            | "segmentedlist"
            | "sidebar"
            | "simpara"
            | "simplelist"
            | "switch"
            | "synopsis"
            | "task"
            | "tip"
            | "title"
            | "variablelist"
            | "warning" => extended,
        _ => false,
    }
}

/// The tags that are block-level or inline.
#[inline]
fn is_either_name(name: &str) -> bool {
    name.starts_with(['?', '!'])
        || weavon_ast::is_name!(
            name,
            "applet"
                | "area"
                | "audio"
                | "button"
                | "del"
                | "embed"
                | "iframe"
                | "ins"
                | "map"
                | "noscript"
                | "object"
                | "progress"
                | "source"
                | "svg"
                | "track"
                | "video"
        )
}

/// The open tags that end an open `p` element.
#[inline]
fn closes_p(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "dir"
            | "div"
            | "dl"
            | "fieldset"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "main"
            | "menu"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "table"
            | "ul"
    )
}

/// A rule that reads one block element of the parser `P`.
type BlockRule<P> = fn(&mut P, &mut Vec<Block>) -> Parse<()>;

#[inline]
fn is_block_name(name: &str) -> bool {
    is_html_block_tag(name, true)
}

#[inline]
fn is_heading(name: &str) -> bool {
    matches!(name.as_bytes(), [b'h', b'1'..=b'6'])
}

/// Returns true when the open tag `opening` ends an open element `open`.
#[inline]
fn closes(opening: &str, open: &str) -> bool {
    weavon_ast::match_name! { open,
        "body" | "html" | "div" | "blockquote" | "ol" | "ul" => return false,
        "li" => return opening == "li",
        "p" => return closes_p(opening),
        _ => {}
    }
    match (opening, open) {
        // Fast path for the most common inline tags: they never close
        // normal containers except raw-text/metadata elements.
        (
            "em" | "strong" | "code" | "span" | "i" | "b" | "br" | "img" | "small" | "sub" | "sup"
            | "u" | "s" | "q",
            _,
        ) => weavon_ast::is_name!(
            open,
            "meta" | "option" | "style" | "script" | "textarea" | "title" | "select"
        ),
        ("a", "a") => true,
        ("a", _) => weavon_ast::is_name!(
            open,
            "meta" | "option" | "style" | "script" | "textarea" | "title" | "select"
        ),
        ("body", "head") => true,
        ("th" | "td", "th" | "td") => true,
        ("tr", "th" | "td" | "tr" | "colgroup") => true,
        ("dd" | "dt", "dd" | "dt") => true,
        ("rt", "rb") => true,
        ("optgroup", "optgroup" | "option") | ("option", "option") => true,
        (_, "meta") => true,
        ("form", "form") | ("label", "label") | ("map", "map") | ("object", "object") => true,
        (_, "option" | "style" | "script" | "textarea" | "title") => true,
        (_, "select") if opening != "option" => true,
        ("thead", "colgroup") => true,
        ("tfoot", "tr" | "tbody" | "tfoot" | "thead" | "colgroup") => true,
        ("tbody", "tr" | "tbody" | "tfoot" | "thead" | "colgroup") => true,
        _ if (is_heading(opening)
            || weavon_ast::is_name!(
                opening,
                "dl" | "ol" | "ul" | "table" | "div" | "main" | "p"
            ))
            && is_heading(open) =>
        {
            true
        }
        _ => is_block_name(opening) && !is_block_name(open) && !is_either_name(open),
    }
}

/// Returns, for each token, the index of the next `dt` or `dd` open tag or
/// `dl` close tag at or after it, or the length of the list.
fn next_definition_parts(input: &str, tokens: &CompactTokens) -> Vec<usize> {
    let len = tokens.tokens.len();
    let mut next = vec![len; len];
    let mut part = len;
    for index in (0..len).rev() {
        let tok = tokens.tokens[index];
        let is_part = match tok.kind() {
            CompactKind::Open => matches!(tokens.resolve(input, tok.text), "dt" | "dd"),
            CompactKind::Close => tokens.resolve(input, tok.text) == "dl",
            _ => false,
        };
        if is_part {
            part = index;
        }
        *next.at_mut(index) = part;
    }
    next
}

/// The state that a failed rule restores.
#[derive(Clone, Copy)]
struct Snapshot {
    pos: usize,
    spans: Option<weavon_core::spans::RecorderMark>,
    cell_budget: CellBudget,
    math_memory: DomCharge,
    logs: usize,
    notes: usize,
    headings: usize,
    meta: usize,
    in_endnotes: bool,
    in_note_list: bool,
}

/// An internal block marker. Input cannot make a raw block with this format.
const IFRAME_FORMAT: &str = "\u{0}weavon-iframe";

type ReadIframe<'a> = dyn FnMut(&str, usize) -> Outcome + 'a;

/// The parser of one token list.
pub(crate) struct Parser<'a> {
    input: &'a str,
    line_index: std::cell::OnceCell<weavon_tagsoup::LineIndex>,
    tokens: &'a CompactTokens,
    pos: usize,
    extensions: Extensions,
    source: Text,
    depth: usize,
    max_depth: usize,
    pub(crate) steps: u64,
    max_steps: u64,
    failed: Vec<u8>,
    in_plain: bool,
    mode: TextMode,
    /// The innermost `q` element: a double quotation, or a single one inside it.
    quote_context: Option<QuoteType>,
    in_list_item: bool,
    /// The content of a note section, where a link back to a note reference
    /// shows nothing. The end of an inner note section also ends this state.
    in_endnotes: bool,
    /// The list of the notes in a note section from its first item. Lists and
    /// rules in it are usual blocks, and not other lists of notes.
    in_note_list: bool,
    /// The cells that the tables of the document made without input text
    /// for them. A failed rule gives them back.
    pub(crate) cell_budget: CellBudget,
    /// The memory of the element trees of all `math` elements. A failed rule
    /// gives it back.
    pub(crate) math_memory: DomCharge,
    pub(crate) deadline: Option<Instant>,
    pub(crate) cancel: Option<CancelToken>,
    /// The number of open code elements.
    code_depth: usize,
    /// True when the last element ended at the end of the input.
    ended_at_eof: bool,
    /// The last token at which an inline rule failed.
    furthest_failure: usize,
    close_tables: Vec<(&'static str, Vec<u32>)>,
    /// For each token, the index of the next `dt` or `dd` open tag or `dl`
    /// close tag at or after it. Empty until the first definition list.
    next_definition_part: Vec<usize>,
    pub(crate) headings: Vec<Heading>,
    /// True when any heading was parsed inside a nested container (`depth > 0`).
    pub(crate) has_nested_headings: bool,
    /// True when any parsed `Div` has `role="main"`.
    pub(crate) has_main_div: bool,
    /// The messages, each with the index of the token that it is about.
    pub(crate) logs: Vec<(usize, LogMessage)>,
    pub(crate) notes: Vec<Note>,
    /// The note references that the parse made, with the ones of failed
    /// attempts. With none, no inline of the result is a note reference.
    pub(crate) note_refs: usize,
    pub(crate) note_ref_uses: std::collections::HashMap<Text, NoteRefUses>,
    /// Top-level block indices produced by `document()` that may contain note references.
    pub(crate) note_ref_blocks: Vec<usize>,
    /// The metadata of the `head` element, in source order.
    pub(crate) meta: Vec<MetaField>,
    /// The `href` of the `base` element.
    pub(crate) base: Option<BaseUri>,
    pub(crate) read_iframe: Option<&'a mut ReadIframe<'a>>,
    iframes: std::collections::HashMap<usize, Outcome>,
    /// The source spans, for `Context::track_source_spans`.
    pub(crate) spans: Option<weavon_core::SpanRecorder>,
    /// Whether to preserve native HTML semantics beyond Pandoc compatibility.
    pub(crate) native: bool,
    /// Reusable scratch `Vec<Inline>` buffers shared across blocks and inline elements.
    inline_bufs: Vec<Vec<Inline>>,
}

impl<'a> Parser<'a> {
    /// Returns the input span of the tokens from `start` up to the current
    /// token.
    fn token_span(&self, start: usize) -> Option<weavon_core::SourceSpan> {
        let first = self.tokens.tokens.get(start)?;
        let last = self.tokens.tokens.get(self.pos.checked_sub(1)?)?;
        (self.pos > start).then(|| weavon_core::SourceSpan::new(first.bytes.0, last.bytes.1))
    }

    /// Records the span of the one node that a rule from token `start`
    /// added, when it added one.
    pub(crate) fn record_span(&mut self, kind: Option<weavon_core::NodeKind>, start: usize) {
        if let Some(kind) = kind
            && let Some(span) = self.token_span(start)
            && let Some(recorder) = self.spans.as_mut()
        {
            recorder.record(kind, span);
        }
    }

    pub(crate) fn new(
        input: &'a str,
        tokens: &'a CompactTokens,
        extensions: Extensions,
        source: Text,
        limits: &ConversionLimits,
    ) -> Self {
        let tok_len = tokens.tokens.len();
        let token_count = u64::try_from(tok_len).unwrap_or(u64::MAX);
        Parser {
            input,
            line_index: std::cell::OnceCell::new(),
            tokens,
            pos: 0,
            extensions,
            source,
            depth: 0,
            max_depth: limits.limits.max_nesting_depth,
            steps: 0,
            max_steps: token_count
                .saturating_add(16)
                .saturating_mul(STEPS_PER_TOKEN),
            failed: vec![0; tok_len],
            in_plain: false,
            mode: TextMode::Normal,
            quote_context: None,
            in_list_item: false,
            in_endnotes: false,
            in_note_list: false,
            code_depth: 0,
            cell_budget: CellBudget {
                used: 0,
                max: limits.limits.max_table_cells,
            },
            math_memory: DomCharge::new(&XmlBudget::new(XmlLimits::from_conversion_limits(limits))),
            deadline: None,
            cancel: None,
            ended_at_eof: false,
            furthest_failure: 0,
            close_tables: Vec::new(),
            next_definition_part: Vec::new(),
            headings: Vec::new(),
            has_nested_headings: false,
            has_main_div: false,
            logs: Vec::new(),
            notes: Vec::new(),
            note_refs: 0,
            note_ref_uses: std::collections::HashMap::new(),
            note_ref_blocks: Vec::new(),
            meta: Vec::new(),
            base: None,
            read_iframe: None,
            iframes: std::collections::HashMap::new(),
            spans: None,
            native: false,
            inline_bufs: Vec::new(),
        }
    }

    #[inline]
    pub(crate) fn take_inlines(&mut self) -> Inlines {
        Inlines(
            self.inline_bufs
                .pop()
                .unwrap_or_else(|| Vec::with_capacity(32)),
        )
    }

    #[inline]
    pub(crate) fn recycle_inlines(&mut self, mut inlines: Inlines) {
        inlines.0.clear();
        if inlines.0.capacity() >= 16 && self.inline_bufs.len() < 32 {
            self.inline_bufs.push(inlines.0);
        }
    }

    #[inline]
    pub(crate) fn finish_inlines(&mut self, mut inlines: Inlines) -> Vec<Inline> {
        let exact = inlines.drain_exact();
        self.recycle_inlines(inlines);
        exact
    }

    #[inline]
    pub(crate) fn finish_inlines_trimmed(&mut self, mut inlines: Inlines) -> Vec<Inline> {
        let exact = inlines.drain_trimmed_exact();
        self.recycle_inlines(inlines);
        exact
    }

    #[inline]
    pub(crate) fn push_wrapped(
        &mut self,
        mut content: Inlines,
        out: &mut Inlines,
        wrap: impl FnOnce(Vec<Inline>) -> Inline,
    ) {
        content.push_wrapped_from(out, wrap);
        self.recycle_inlines(content);
    }

    fn has(&self, extension: Extension) -> bool {
        self.extensions.contains(extension)
    }

    #[inline]
    pub(crate) fn peek(&self) -> Option<CompactTokenView<'a>> {
        self.tokens.view(self.input, self.pos)
    }

    #[inline]
    pub(crate) fn view_at(&self, index: usize) -> Option<CompactTokenView<'a>> {
        self.tokens.view(self.input, index)
    }

    #[inline]
    pub(crate) fn clean_attrs(&self, range: AttrRange) -> CleanAttrs<'a> {
        clean_compact_attributes(self.input, self.tokens, self.tokens.raw_attrs(range))
    }

    #[inline]
    pub(crate) fn has_epub_type_raw(&self, range: AttrRange) -> bool {
        if range.is_empty() {
            return false;
        }
        for a in self.tokens.raw_attrs(range) {
            if matches!(
                self.tokens.resolve(self.input, a.key),
                "epub:type" | "data-epub:type"
            ) {
                return true;
            }
        }
        false
    }

    #[inline]
    pub(crate) fn raw_attr(&self, range: AttrRange, name: &str) -> Option<&'a str> {
        for a in self.tokens.raw_attrs(range) {
            if self.tokens.resolve(self.input, a.key) == name {
                return Some(self.tokens.resolve(self.input, a.value));
            }
        }
        None
    }

    #[inline]
    pub(crate) fn raw_attrs_iter(
        &self,
        range: AttrRange,
    ) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
        let input = self.input;
        let tokens = self.tokens;
        tokens
            .raw_attrs(range)
            .iter()
            .map(move |a| (tokens.resolve(input, a.key), tokens.resolve(input, a.value)))
    }

    #[inline]
    fn at_end(&self) -> bool {
        self.pos >= self.tokens.tokens.len()
    }

    pub(crate) fn step(&mut self) -> Parse<()> {
        self.steps += 1;
        if self.steps > self.max_steps {
            return Err(Stop::Budget);
        }
        if self.steps % DEADLINE_STEPS == 1 {
            self.check_deadline()?;
        }
        Ok(())
    }

    /// Checks the deadline in a loop that takes no step for its tokens.
    #[inline]
    fn check_deadline_at(&self, token: usize) -> Parse<()> {
        if (token as u64).is_multiple_of(DEADLINE_STEPS) {
            self.check_deadline()?;
        }
        Ok(())
    }

    #[cold]
    fn check_deadline(&self) -> Parse<()> {
        if self.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(Stop::Cancelled);
        }
        Context::check_deadline_at(self.deadline).map_err(|_| Stop::Timeout)
    }

    pub(crate) fn nested<T>(&mut self, rule: impl FnOnce(&mut Self) -> Parse<T>) -> Parse<T> {
        if self.depth >= self.max_depth {
            return Err(Stop::TooDeep);
        }
        self.depth += 1;
        let result = rule(self);
        self.depth -= 1;
        result
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            pos: self.pos,
            spans: self.spans.as_ref().map(weavon_core::SpanRecorder::mark),
            cell_budget: self.cell_budget,
            math_memory: self.math_memory,
            logs: self.logs.len(),
            notes: self.notes.len(),
            headings: self.headings.len(),
            meta: self.meta.len(),
            in_endnotes: self.in_endnotes,
            in_note_list: self.in_note_list,
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.pos = snapshot.pos;
        if let (Some(recorder), Some(mark)) = (self.spans.as_mut(), snapshot.spans) {
            recorder.truncate(mark);
        }
        self.cell_budget = snapshot.cell_budget;
        self.math_memory = snapshot.math_memory;
        self.logs.truncate(snapshot.logs);
        self.notes.truncate(snapshot.notes);
        self.headings.truncate(snapshot.headings);
        self.meta.truncate(snapshot.meta);
        self.in_endnotes = snapshot.in_endnotes;
        self.in_note_list = snapshot.in_note_list;
    }

    fn block_flag(&self, flag: u8) -> u8 {
        if self.in_endnotes && !self.in_note_list {
            flag << FAILED_IN_ENDNOTES_SHIFT
        } else {
            flag
        }
    }

    fn position(&self, index: usize) -> SourcePos {
        let (line, column) = self.tokens.tokens.get(index).map_or((1, 1), |token| {
            let idx = self
                .line_index
                .get_or_init(|| weavon_tagsoup::LineIndex::new(self.input));
            idx.position(self.input, token.start_byte())
        });
        SourcePos::new(self.source.clone(), line, column)
    }

    /// Renders the token at `index` as HTML text.
    fn render(&self, index: usize, out: &mut String) {
        match self.view_at(index) {
            Some(CompactTokenView::Open(name, attributes)) => {
                render_open_compact(name, self.input, self.tokens, attributes, out);
            }
            Some(CompactTokenView::Close(name)) => render_close(name, out),
            Some(CompactTokenView::Comment(text)) => render_comment(text, out),
            Some(CompactTokenView::Text(text)) => out.push_str(text),
            None => {}
        }
    }

    /// Returns the index of the next close tag `name` after the current token.
    ///
    /// The first call for a name collects the sorted positions of all matching
    /// close tags so repeated lookups use binary search without O(N) dense
    /// tables per tag name.
    fn next_close(&mut self, name: &'static str) -> Option<usize> {
        let tokens = &self.tokens.tokens;
        let scan_start = self.pos.saturating_add(1);
        let scan_end = scan_start.saturating_add(64).min(tokens.len());
        for (offset, tok) in tokens.at(scan_start..scan_end).iter().enumerate() {
            if tok.kind() == CompactKind::Close && self.tokens.resolve(self.input, tok.text) == name
            {
                return Some(scan_start + offset);
            }
        }
        if scan_end == tokens.len() {
            return None;
        }
        let table = match self.close_tables.iter().position(|(key, _)| *key == name) {
            Some(index) => index,
            None => {
                let mut positions = Vec::new();
                for (index, tok) in tokens.iter().enumerate() {
                    if tok.kind() == CompactKind::Close
                        && self.tokens.resolve(self.input, tok.text) == name
                        && let Ok(idx) = u32::try_from(index)
                    {
                        positions.push(idx);
                    }
                }
                self.close_tables.push((name, positions));
                self.close_tables.len() - 1
            }
        };
        let positions = &self.close_tables.get(table)?.1;
        let target = u32::try_from(self.pos).unwrap_or(u32::MAX);
        let idx = positions.partition_point(|&i| i <= target);
        positions.get(idx).map(|&i| i as usize)
    }

    /// Returns the index after the close tag of the element at the current
    /// token, or the index after the open tag when the element has no close tag.
    fn raw_element_end(&mut self, name: &'static str) -> usize {
        self.next_close(name)
            .map_or(self.pos + 1, |close| close + 1)
    }

    /// Returns the index after the close tag of the element at the current
    /// token, or the end of the input.
    fn element_end(&mut self, name: &'static str) -> usize {
        self.next_close(name)
            .map_or(self.tokens.tokens.len(), |close| close + 1)
    }

    /// Consumes the tokens up to `end` as markup that Pandoc does not read.
    /// The result is the raw text with `raw_html`, or nothing and a message.
    fn skip_raw(&mut self, end: usize) -> Option<Text> {
        self.skip_raw_escaped(end, false)
    }

    /// `skip_raw`. With `escape`, the text outside `script` and `style` is
    /// escaped again, as Pandoc renders the content of a `textarea`.
    fn skip_raw_escaped(&mut self, end: usize, escape: bool) -> Option<Text> {
        let start = self.pos;
        let mut raw = String::new();
        let mut raw_text: Option<&str> = None;
        for index in start..end {
            match self.view_at(index) {
                Some(CompactTokenView::Text(text)) if escape && raw_text.is_none() => {
                    escape_into(text, &mut raw);
                    continue;
                }
                Some(view) => raw_text = raw_text_element(raw_text, view),
                None => {}
            }
            self.render(index, &mut raw);
        }
        self.pos = end;
        if self.has(Extension::RawHtml) {
            Some(text_from(&raw))
        } else {
            // Pandoc gives the position of the last token of the skipped part.
            let position = self.position(end.saturating_sub(1).max(start));
            self.logs
                .push((start, LogMessage::SkippedContent(text_from(&raw), position)));
            None
        }
    }

    pub(crate) fn fail_at_end(&mut self) -> Stop {
        self.furthest_failure = self.tokens.tokens.len();
        Stop::Fail
    }

    /// Returns true when the element `tag` ends at the current token. The
    /// close tag of the element is consumed.
    #[inline]
    pub(crate) fn ends(&mut self, tag: &str) -> bool {
        let Some(&tok) = self.tokens.tokens.get(self.pos) else {
            self.ended_at_eof = true;
            return true;
        };
        self.ended_at_eof = false;
        match tok.kind() {
            CompactKind::Text | CompactKind::Comment => false,
            CompactKind::Close => {
                let name = self.tokens.resolve(self.input, tok.text);
                if name == tag || matches!(name, "td" | "th") && matches!(tag, "td" | "th") {
                    self.pos += 1;
                    true
                } else if matches!(name, "td" | "th") && is_block_name(tag) {
                    true
                } else {
                    weavon_ast::match_name! { tag,
                        "li" => matches!(name, "ul" | "ol"),
                        "dd" | "dt" => name == "dl",
                        "td" | "th" => name == "table",
                        "tr" => weavon_ast::is_name!(name, "tbody" | "thead" | "tfoot" | "table"),
                        "thead" | "tbody" | "tfoot" | "colgroup" => name == "table",
                        "p" => is_html_block_tag(name, false),
                        _ => false,
                    }
                }
            }
            CompactKind::Open => {
                let name = self.tokens.resolve(self.input, tok.text);
                closes(name, tag)
            }
        }
    }

    fn try_rule(&mut self, flag: u8, rule: impl FnOnce(&mut Self) -> Parse<()>) -> Parse<()> {
        let start = self.pos;
        if self
            .failed
            .get(start)
            .is_some_and(|flags| flags & flag != 0)
        {
            return Err(Stop::Fail);
        }
        let snapshot = self.snapshot();
        let result = rule(self);
        if result == Err(Stop::Fail) {
            self.restore(snapshot);
            if let Some(flags) = self.failed.get_mut(start) {
                *flags |= flag;
            }
        }
        result
    }
}

/// The parts of the parser that the table rules use.
impl<'a> Parser<'a> {
    pub(crate) fn advance(&mut self) {
        self.pos += 1;
    }

    /// Fast path for simple `<td>`/`<th>` attributes: either empty or a single
    /// `style="text-align: left|right|center;"` / `align="left|right|center"`.
    #[inline]
    pub(crate) fn simple_cell_alignment(&self, range: AttrRange) -> Option<weavon_ast::Alignment> {
        let raw = self.tokens.raw_attrs(range);
        match raw {
            [] => Some(weavon_ast::Alignment::AlignDefault),
            [a] => {
                let key = self.tokens.resolve(self.input, a.key);
                let val = self.tokens.resolve(self.input, a.value);
                match (key, val) {
                    ("style", "text-align: left;") | ("align", "left") => {
                        Some(weavon_ast::Alignment::AlignLeft)
                    }
                    ("style", "text-align: right;") | ("align", "right") => {
                        Some(weavon_ast::Alignment::AlignRight)
                    }
                    ("style", "text-align: center;") | ("align", "center") => {
                        Some(weavon_ast::Alignment::AlignCenter)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Fast path for simple `<td>text</td>` / `<th>text</th>` or empty cells
    /// (`<td></td>`), avoiding `blocks_in`/`plain_or_raw` overhead.
    #[inline]
    pub(crate) fn try_plain_cell_content(&mut self) -> Parse<Option<Vec<Block>>> {
        if self.spans.is_some() || self.depth >= self.max_depth {
            return Ok(None);
        }
        let Some(&t1) = self.tokens.tokens.get(self.pos + 1) else {
            return Ok(None);
        };
        if t1.kind() == CompactKind::Close
            && matches!(self.tokens.resolve(self.input, t1.text), "td" | "th")
        {
            self.ended_at_eof = false;
            self.pos += 2;
            return Ok(Some(Vec::new()));
        }
        if t1.kind() == CompactKind::Text
            && let Some(&t2) = self.tokens.tokens.get(self.pos + 2)
            && t2.kind() == CompactKind::Close
            && matches!(self.tokens.resolve(self.input, t2.text), "td" | "th")
        {
            let text = self.tokens.resolve(self.input, t1.text);
            if let Some((_, items, _)) = plain_words_trimmed_edges(text, self.mode, self.extensions)
            {
                self.step()?;
                self.furthest_failure = self.furthest_failure.max(self.pos + 1);
                self.ended_at_eof = false;
                self.pos += 3;
                return Ok(Some(if items.is_empty() {
                    Vec::new()
                } else {
                    vec![Block::Plain(items)]
                }));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_tag_ends_an_inline_element() {
        assert!(closes("script", "b"));
        assert!(closes("div", "span"));
        assert!(!closes("video", "b"));
        assert!(!closes("div", "del"));
        assert!(closes("p", "p") && closes("ul", "p") && !closes("script", "p"));
        assert!(closes("li", "li") && closes("dd", "dt") && closes("tr", "td"));
        assert!(!closes("div", "body") && !closes("p", "div"));
    }
}

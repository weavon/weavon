//! The tree rules above the tokens. Each rule was found with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> as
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
use crate::tag::Tag;
use crate::text::{
    CleanAttrs, Inlines, TextMode, attribute, clean_attributes_iter, clean_compact_attributes,
    escape_uri, is_blank, is_plain_word, plain_words_trimmed_edges, quoted_text_inlines,
    read_integer, style_property, text_inlines, to_attr, to_attr_excluding, to_heading_attr,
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
    MathMemory,
    Timeout,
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
    pub(crate) style: Option<Box<weavon_html_reader_cold::style_order::NoteStyleData>>,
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

const STEPS_PER_DEADLINE_CHECK: u64 = 256;

const FAILED_IN_PARA: u8 = 1;
const FAILED_IN_PLAIN: u8 = 2;
const FAILED_BLOCK: u8 = 4;
const FAILED_DEFINITION_PART: u8 = 8;
const FAILED_IN_ENDNOTES_SHIFT: u32 = 2;

/// A rule that reads one block element of the parser `P`.
type BlockRule<P> = fn(&mut P, &mut Vec<Block>) -> Parse<()>;

/// Returns true when the open tag `opening` ends an open element `open`.
fn closes(opening: Tag, open: Tag) -> bool {
    match open {
        Tag::Body | Tag::Html | Tag::Div | Tag::Blockquote | Tag::Ol | Tag::Ul => return false,
        Tag::Li => return opening == Tag::Li,
        Tag::P => return opening.ends_paragraph(),
        Tag::Meta | Tag::Option | Tag::Style | Tag::Script | Tag::Textarea | Tag::Title => {
            return true;
        }
        _ => {}
    }
    match opening {
        Tag::A | Tag::Form | Tag::Label | Tag::Map | Tag::Object if open == opening => true,
        Tag::Body if open == Tag::Head => true,
        Tag::Th | Tag::Td if open.is_cell() => true,
        Tag::Tr if matches!(open, Tag::Th | Tag::Td | Tag::Tr | Tag::Colgroup) => true,
        Tag::Dd | Tag::Dt if matches!(open, Tag::Dd | Tag::Dt) => true,
        Tag::Rt if open == Tag::Rb => true,
        Tag::Optgroup if open == Tag::Optgroup => true,
        Tag::Thead if open == Tag::Colgroup => true,
        Tag::Tfoot | Tag::Tbody
            if matches!(
                open,
                Tag::Tr | Tag::Tbody | Tag::Tfoot | Tag::Thead | Tag::Colgroup
            ) =>
        {
            true
        }
        _ if open == Tag::Select => opening != Tag::Option,
        Tag::Dl | Tag::Ol | Tag::Ul | Tag::Table | Tag::Div | Tag::Main | Tag::P
            if open.is_heading() =>
        {
            true
        }
        _ if open.is_heading() && opening.is_heading() => true,
        _ => opening.is_block() && !open.is_block() && !open.is_either(),
    }
}

#[derive(Clone, Copy)]
struct Mark {
    kind: CompactKind,
    tag: Tag,
    failed: u8,
}

fn marks(input: &str, tokens: &CompactTokens) -> Vec<Mark> {
    let mark = |token: &weavon_tagsoup::CompactToken| Mark {
        kind: token.kind(),
        tag: match token.kind() {
            CompactKind::Open | CompactKind::Close => Tag::of(tokens.resolve(input, token.text)),
            CompactKind::Text | CompactKind::Comment => Tag::Other,
        },
        failed: 0,
    };
    tokens.tokens.iter().map(mark).collect()
}

#[derive(Clone, Copy)]
pub(crate) enum Node<'a> {
    Open(Tag, AttrRange),
    Close(Tag),
    Text(&'a str),
    Comment,
}

#[derive(Clone, Copy)]
pub(crate) struct Element {
    pub(crate) tag: Tag,
    open: usize,
}

fn is_definition_part_mark(mark: Mark) -> bool {
    matches!(
        (mark.kind, mark.tag),
        (CompactKind::Open, Tag::Dt | Tag::Dd) | (CompactKind::Close, Tag::Dl)
    )
}

const WIDE_SPAN_LEN: usize = u32::MAX as usize;

#[derive(Clone, Copy)]
pub(crate) struct OrderMark {
    figure_count: usize,
    reordered_figures: usize,
    table_count: usize,
    reordered_tables: usize,
}

/// The state that a failed rule restores.
#[derive(Clone, Copy)]
struct Snapshot {
    pos: usize,
    spans: Option<weavon_core::RecorderMark>,
    cell_budget: CellBudget,
    math_memory: DomCharge,
    logs: usize,
    notes: usize,
    headings: usize,
    meta: usize,
    head_styles: weavon_core::shared::css_media::HtmlStyleSnapshot,
    style_seen_in_top_block: bool,
    order_mark: OrderMark,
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
    marks: Vec<Mark>,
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
    pub(crate) math_memory: DomCharge,
    pub(crate) deadline: Option<Instant>,
    pub(crate) cancel: Option<CancelToken>,
    /// The number of open code elements.
    code_depth: usize,
    /// True when the last element ended at the end of the input.
    ended_at_eof: bool,
    /// The last token at which an inline rule failed.
    furthest_failure: usize,
    close_tables: Vec<(Tag, Vec<u32>)>,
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
    pub(crate) note_ref_uses: std::collections::HashMap<Text, usize>,
    pub(crate) note_ref_use_values: Vec<NoteRefUses>,
    /// Top-level block indices produced by `document()` that may contain note references.
    pub(crate) note_ref_blocks: Vec<usize>,
    /// The metadata of the `head` element, in source order.
    pub(crate) meta: Vec<MetaField>,
    pub(crate) head_styles: weavon_core::shared::css_media::HtmlStyleCollector,
    pub(crate) top_block_len: usize,
    pub(crate) style_seen_in_top_block: bool,
    pub(crate) outer_head_style_slot: Option<usize>,
    pub(crate) figure_count: usize,
    pub(crate) reordered_figures: Vec<(usize, Text)>,
    pub(crate) table_count: usize,
    pub(crate) reordered_tables: Vec<usize>,
    pub(crate) template_ranges: Option<Vec<(usize, usize)>>,
    /// The `href` of the `base` element.
    pub(crate) base: Option<BaseUri>,
    pub(crate) read_iframe: Option<&'a mut ReadIframe<'a>>,
    iframes: std::collections::HashMap<usize, usize>,
    iframe_values: Vec<Outcome>,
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
            marks: marks(input, tokens),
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
            note_ref_use_values: Vec::new(),
            note_ref_blocks: Vec::new(),
            meta: Vec::new(),
            head_styles: weavon_core::shared::css_media::HtmlStyleCollector::default(),
            top_block_len: 0,
            style_seen_in_top_block: false,
            outer_head_style_slot: None,
            figure_count: 0,
            reordered_figures: Vec::new(),
            table_count: 0,
            reordered_tables: Vec::new(),
            template_ranges: None,
            base: None,
            read_iframe: None,
            iframes: std::collections::HashMap::new(),
            iframe_values: Vec::new(),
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

    pub(crate) fn has(&self, extension: Extension) -> bool {
        self.extensions.contains(extension)
    }

    pub(crate) fn order_mark(&self) -> OrderMark {
        OrderMark {
            figure_count: self.figure_count,
            reordered_figures: self.reordered_figures.len(),
            table_count: self.table_count,
            reordered_tables: self.reordered_tables.len(),
        }
    }

    pub(crate) fn restore_order_mark(&mut self, mark: OrderMark) {
        self.figure_count = mark.figure_count;
        self.reordered_figures.truncate(mark.reordered_figures);
        self.table_count = mark.table_count;
        self.reordered_tables.truncate(mark.reordered_tables);
    }

    #[inline]
    pub(crate) fn peek(&self) -> Option<Node<'a>> {
        self.node(self.pos)
    }

    #[inline]
    fn node(&self, index: usize) -> Option<Node<'a>> {
        let &mark = self.marks.get(index)?;
        Some(match mark.kind {
            CompactKind::Open => Node::Open(mark.tag, self.tokens.tokens.get(index)?.attr_range()),
            CompactKind::Close => Node::Close(mark.tag),
            CompactKind::Text => {
                let token = self.tokens.tokens.get(index)?;
                Node::Text(self.tokens.resolve(self.input, token.text))
            }
            CompactKind::Comment => Node::Comment,
        })
    }

    #[inline]
    pub(crate) fn at_close(&self, tag: Tag) -> bool {
        self.is_close(self.pos, tag)
    }

    #[inline]
    pub(crate) fn is_close_at(&self, index: usize, tag: Tag) -> bool {
        self.is_close(index, tag)
    }

    #[inline]
    pub(crate) fn at_open_at(&self, index: usize, tag: Tag) -> bool {
        self.marks
            .get(index)
            .is_some_and(|mark| mark.kind == CompactKind::Open && mark.tag == tag)
    }

    #[inline]
    pub(crate) fn open_attr_range_at(&self, index: usize) -> AttrRange {
        self.tokens
            .tokens
            .get(index)
            .map_or(AttrRange { start: 0, len: 0 }, |token| token.attr_range())
    }

    #[inline]
    fn tag(&self, index: usize) -> Tag {
        self.marks.get(index).map_or(Tag::Other, |mark| mark.tag)
    }

    #[inline]
    fn token_text(&self, index: usize) -> &'a str {
        let token = self.tokens.tokens.get(index);
        token.map_or("", |token| self.tokens.resolve(self.input, token.text))
    }

    #[inline]
    pub(crate) fn element(&self) -> Element {
        Element {
            tag: self.tag(self.pos),
            open: self.pos,
        }
    }

    #[inline]
    fn is_close(&self, index: usize, tag: Tag) -> bool {
        self.marks
            .get(index)
            .is_some_and(|mark| mark.kind == CompactKind::Close && mark.tag == tag)
    }

    #[inline]
    fn is_same_name(&self, tag: Tag, open: usize, close: usize) -> bool {
        tag.is_one_name() || self.token_text(close) == self.token_text(open)
    }

    #[inline]
    pub(crate) fn at_open(&self, tag: Tag) -> bool {
        self.marks
            .get(self.pos)
            .is_some_and(|mark| mark.kind == CompactKind::Open && mark.tag == tag)
    }

    #[inline]
    fn only_text(&self) -> Option<&'a str> {
        let [open, text, close] = self.marks.get(self.pos..self.pos + 3)? else {
            return None;
        };
        let is_match = text.kind == CompactKind::Text
            && close.kind == CompactKind::Close
            && close.tag == open.tag
            && self.is_same_name(open.tag, self.pos, self.pos + 2)
            && self.depth < self.max_depth;
        is_match.then(|| self.token_text(self.pos + 1))
    }

    #[inline]
    fn skip_text_element(&mut self) -> Parse<()> {
        self.step()?;
        self.furthest_failure = self.furthest_failure.max(self.pos + 1);
        self.ended_at_eof = false;
        self.pos += 3;
        Ok(())
    }

    #[inline]
    fn plain_words(&self, text: &str) -> Option<(Option<Inline>, Vec<Inline>, Option<Inline>)> {
        plain_words_trimmed_edges(text, self.mode, self.extensions)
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
            let klen = a.key.len();
            if (klen == 9 || klen == 14 || klen == WIDE_SPAN_LEN)
                && matches!(
                    self.tokens.resolve(self.input, a.key),
                    "epub:type" | "data-epub:type"
                )
            {
                return true;
            }
        }
        false
    }

    #[inline]
    pub(crate) fn raw_attr(&self, range: AttrRange, name: &str) -> Option<&'a str> {
        if range.is_empty() {
            return None;
        }
        let want = name.len();
        for a in self.tokens.raw_attrs(range) {
            let klen = a.key.len();
            if (klen == want || klen == WIDE_SPAN_LEN)
                && self.tokens.resolve(self.input, a.key) == name
            {
                return Some(self.tokens.resolve(self.input, a.value));
            }
        }
        None
    }

    #[inline]
    pub(crate) fn skip_blank_and_comments(&mut self) {
        while let Some(&mark) = self.marks.get(self.pos) {
            match mark.kind {
                CompactKind::Text if is_blank(self.token_text(self.pos)) => self.pos += 1,
                CompactKind::Comment => self.pos += 1,
                _ => break,
            }
        }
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
        if self.steps % STEPS_PER_DEADLINE_CHECK == 1 {
            self.check_deadline()?;
        }
        Ok(())
    }

    #[inline]
    fn check_deadline_at_token(&self, token: usize) -> Parse<()> {
        if (token as u64).is_multiple_of(STEPS_PER_DEADLINE_CHECK) {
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
            head_styles: self.head_styles.snapshot(),
            style_seen_in_top_block: self.style_seen_in_top_block,
            order_mark: self.order_mark(),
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
        self.head_styles.restore(snapshot.head_styles);
        self.style_seen_in_top_block = snapshot.style_seen_in_top_block;
        self.restore_order_mark(snapshot.order_mark);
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

    fn next_close(&mut self, tag: Tag) -> Option<usize> {
        let len = self.marks.len();
        let scan_start = self.pos.saturating_add(1).min(len);
        let scan_end = scan_start.saturating_add(64).min(len);
        if let Some(rel) = self.marks.get(scan_start..scan_end).and_then(|slice| {
            slice
                .iter()
                .position(|mark| mark.kind == CompactKind::Close && mark.tag == tag)
        }) {
            return Some(scan_start + rel);
        }
        if scan_end == len {
            return None;
        }
        let table = match self.close_tables.iter().position(|(key, _)| *key == tag) {
            Some(index) => index,
            None => {
                let positions = self
                    .marks
                    .iter()
                    .enumerate()
                    .filter(|(_, mark)| mark.kind == CompactKind::Close && mark.tag == tag)
                    .map_while(|(index, _)| u32::try_from(index).ok())
                    .collect();
                self.close_tables.push((tag, positions));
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
    fn raw_element_end(&mut self) -> usize {
        self.next_close(self.element().tag)
            .map_or(self.pos + 1, |close| close + 1)
    }

    /// Returns the index after the close tag of the element at the current
    /// token, or the end of the input.
    fn element_end(&mut self) -> usize {
        self.next_close(self.element().tag)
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

    pub(crate) fn ends(&mut self, element: Element) -> bool {
        let mark = self.marks.get(self.pos);
        self.ended_at_eof = mark.is_none();
        let Some(&Mark {
            kind, tag: close, ..
        }) = mark
        else {
            return true;
        };
        match kind {
            CompactKind::Text | CompactKind::Comment => return false,
            CompactKind::Open => return closes(close, element.tag),
            CompactKind::Close => {}
        }
        if close == element.tag && self.is_same_name(close, element.open, self.pos)
            || close.is_cell() && element.tag.is_cell()
        {
            self.pos += 1;
            return true;
        }
        if close.is_cell() && element.tag.is_block() {
            return true;
        }
        match element.tag {
            Tag::Li => matches!(close, Tag::Ul | Tag::Ol),
            Tag::Dd | Tag::Dt => close == Tag::Dl,
            Tag::Td | Tag::Th | Tag::Thead | Tag::Tbody | Tag::Tfoot | Tag::Colgroup => {
                close == Tag::Table
            }
            Tag::Tr => matches!(close, Tag::Tbody | Tag::Thead | Tag::Tfoot | Tag::Table),
            Tag::P => close.is_html_block(),
            _ => false,
        }
    }

    fn try_rule(&mut self, flag: u8, rule: impl FnOnce(&mut Self) -> Parse<()>) -> Parse<()> {
        let start = self.pos;
        if self
            .marks
            .get(start)
            .is_some_and(|mark| mark.failed & flag != 0)
        {
            return Err(Stop::Fail);
        }
        let snapshot = self.snapshot();
        let result = rule(self);
        if result == Err(Stop::Fail) {
            self.restore(snapshot);
            if let Some(mark) = self.marks.get_mut(start) {
                mark.failed |= flag;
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
        let is_end = |mark: &Mark| mark.kind == CompactKind::Close && mark.tag.is_cell();
        let next = self.marks.get(self.pos + 1);
        if next.is_some_and(is_end) {
            self.ended_at_eof = false;
            self.pos += 2;
            return Ok(Some(Vec::new()));
        }
        if next.is_some_and(|mark| mark.kind == CompactKind::Text)
            && self.marks.get(self.pos + 2).is_some_and(is_end)
            && let Some((_, items, _)) = self.plain_words(self.token_text(self.pos + 1))
        {
            self.skip_text_element()?;
            return Ok(Some(plain_block(items)));
        }
        Ok(None)
    }
}

fn plain_block(items: Vec<Inline>) -> Vec<Block> {
    if items.is_empty() {
        Vec::new()
    } else {
        vec![Block::Plain(items)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_tag_ends_an_inline_element() {
        let closes = |opening, open| closes(Tag::of(opening), Tag::of(open));
        assert!(closes("script", "b"));
        assert!(closes("div", "span"));
        assert!(!closes("video", "b"));
        assert!(!closes("div", "del"));
        assert!(closes("p", "p") && closes("ul", "p") && !closes("script", "p"));
        assert!(closes("li", "li") && closes("dd", "dt") && closes("tr", "td"));
        assert!(!closes("div", "body") && !closes("p", "div"));
    }
}

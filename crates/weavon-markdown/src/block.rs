//! Cold block rules and `ColdHooks` wiring for `weavon-markdown-core`.

mod cold_blocks;
mod cold_refs;
mod html;
mod html_containers;
mod raw_ends;
pub(crate) mod spans;

#[cfg(test)]
pub(crate) use html::MOST_FRAMES;
use html::{CloserScan, HtmlCloser, HtmlOpener, markdown_attribute, render_start_tag};
pub(crate) use html::{html_attr, html_tag_len, is_block_tag, is_mid_line_block_tag};
use raw_ends::{Pos, is_verbatim, tag_end_in};
pub(crate) use raw_ends::{RawEnds, TexText, checks_nesting};
pub(crate) use weavon_markdown_core::block::*;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut, Range};
use std::rc::Rc;
use std::sync::Arc;

use weavon_ast::{Attr, Block, Format, Inline, Text};
use weavon_core::{Extension, Extensions, LogMessage, ReaderOptions, Result};

use crate::inline::{AbbreviationEnds, FastHashMap};
use crate::tokens::{TokenIndex, TokenRules, View};

/// Cold-only parser state stored inside `Parser::cold_state`.
pub(crate) struct ColdState {
    pub(crate) yaml_resolve: weavon_yaml::ResolveOptions,
    pub(crate) div_close: FastHashMap<(usize, usize), (Option<usize>, usize)>,
    pub(crate) html_close: FastHashMap<HtmlOpener, (Option<HtmlCloser>, usize, usize)>,
    pub(crate) raw_ends: RawEnds,
    pub(crate) kept_sources: Vec<Arc<str>>,
    pub(crate) no_raw_end: FastHashMap<(usize, usize, bool), (usize, usize)>,
    pub(crate) no_marker_below: FastHashMap<(usize, usize, Text), (usize, usize)>,
    pub(crate) macros: Option<weavon_latex_reader::Macros>,
    pub(crate) macro_limits: weavon_core::Limits,
    pub(crate) spans: Option<spans::SpanState>,
}

impl ColdState {
    fn new(options: &ReaderOptions, macro_limits: weavon_core::Limits) -> Self {
        Self {
            yaml_resolve: weavon_yaml::ResolveOptions {
                preserve_scalar_lexemes: options.preserve_yaml_types,
            },
            div_close: FastHashMap::default(),
            html_close: FastHashMap::default(),
            raw_ends: RawEnds::default(),
            kept_sources: Vec::new(),
            no_raw_end: FastHashMap::default(),
            no_marker_below: FastHashMap::default(),
            macros: None,
            macro_limits,
            spans: None,
        }
    }

    fn reset(&mut self) {
        if !self.div_close.is_empty() {
            self.div_close.clear();
        }
        if !self.html_close.is_empty() {
            self.html_close.clear();
        }
        self.raw_ends.clear();
        if !self.kept_sources.is_empty() {
            self.kept_sources.clear();
        }
        if !self.no_raw_end.is_empty() {
            self.no_raw_end.clear();
        }
        if !self.no_marker_below.is_empty() {
            self.no_marker_below.clear();
        }
        self.macros = None;
        self.spans = None;
    }
}

/// Mutable wrapper around `weavon_markdown_core::block::Parser` for cold
/// methods in `weavon-markdown`.
pub(crate) struct Cold<'p>(pub(crate) &'p mut Parser);

impl Deref for Cold<'_> {
    type Target = Parser;
    #[inline(always)]
    fn deref(&self) -> &Parser {
        self.0
    }
}

impl DerefMut for Cold<'_> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Parser {
        self.0
    }
}

impl Cold<'_> {
    #[inline(always)]
    pub(crate) fn cold_state(&self) -> &ColdState {
        let Some(state) = self.0.cold_state.downcast_ref::<ColdState>() else {
            unreachable!("weavon-markdown ColdState")
        };
        state
    }

    #[inline(always)]
    pub(crate) fn cold_state_mut(&mut self) -> &mut ColdState {
        let Some(state) = self.0.cold_state.downcast_mut::<ColdState>() else {
            unreachable!("weavon-markdown ColdState")
        };
        state
    }
}

/// Shared-reference wrapper around `weavon_markdown_core::block::Parser`.
pub(crate) struct ColdRef<'p>(pub(crate) &'p Parser);

impl Deref for ColdRef<'_> {
    type Target = Parser;
    #[inline(always)]
    fn deref(&self) -> &Parser {
        self.0
    }
}

impl ColdRef<'_> {
    #[inline(always)]
    pub(crate) fn cold_state(&self) -> &ColdState {
        let Some(state) = self.0.cold_state.downcast_ref::<ColdState>() else {
            unreachable!("weavon-markdown ColdState")
        };
        state
    }
}

/// Constructs a `Parser` wired with cold hooks from `weavon-markdown`.
#[cfg(test)]
pub(crate) fn new_parser(
    options: &ReaderOptions,
    abbreviation_ends: Arc<AbbreviationEnds>,
    source: &str,
    max_depth: usize,
) -> Parser {
    Parser::new(
        options,
        abbreviation_ends,
        source,
        max_depth,
        &COLD_HOOKS,
        Box::new(ColdState::new(options, weavon_core::Limits::default())),
    )
}

/// Constructs a `Parser` reusing precomputed byte-class tables and macro limits.
pub(crate) fn new_parser_with_tables(
    options: &ReaderOptions,
    tables: ([u8; 256], [u8; 256]),
    abbreviation_ends: Arc<AbbreviationEnds>,
    source: &str,
    max_depth: usize,
    macro_limits: weavon_core::Limits,
) -> Parser {
    Parser::new_with_tables(
        options,
        tables,
        abbreviation_ends,
        source,
        max_depth,
        &COLD_HOOKS,
        Box::new(ColdState::new(options, macro_limits)),
    )
}

#[cfg(test)]
pub(crate) fn test_parser(options: &ReaderOptions) -> Parser {
    let ends = AbbreviationEnds::new(&options.abbreviations);
    new_parser(options, Arc::new(ends), "", 128)
}

fn hook_yaml_block(p: &mut Parser, lines: &[Ln]) -> Result<Option<usize>> {
    Cold(p).yaml_block(lines)
}

fn hook_html_block(p: &mut Parser, lines: &[Ln], out: &mut Vec<Block>) -> Result<Option<usize>> {
    Cold(p).html_block(lines, out)
}

fn hook_html_block_at(p: &mut Parser, lines: &[Ln], out: &mut Vec<Block>) -> Result<Option<usize>> {
    Cold(p).html_block_at(lines, out)
}

fn hook_paragraph_before_tag(
    p: &mut Parser,
    lines: &[Ln],
    text: &str,
    k: usize,
    out: &mut Vec<Block>,
) -> Result<Option<usize>> {
    Cold(p).paragraph_before_tag(lines, text, k, out)
}

fn hook_fenced_div(p: &mut Parser, lines: &[Ln], out: &mut Vec<Block>) -> Result<Option<usize>> {
    Cold(p).fenced_div(lines, out)
}

fn hook_line_block(p: &mut Parser, lines: &[Ln], out: &mut Vec<Block>) -> Option<usize> {
    Cold(p).line_block(lines, out)
}

fn hook_definition_list(
    p: &mut Parser,
    lines: &[Ln],
    out: &mut Vec<Block>,
) -> Result<Option<usize>> {
    Cold(p).definition_list(lines, out)
}

fn hook_literate_code(p: &mut Parser, lines: &[Ln], out: &mut Vec<Block>) -> Option<usize> {
    Cold(p).literate_code(lines, out)
}

fn hook_raw_tex_block(p: &mut Parser, lines: &[Ln], out: &mut Vec<Block>) -> Result<Option<usize>> {
    Cold(p).raw_tex_block(lines, out)
}

fn hook_open_tex_end(p: &mut Parser, lines: &[Ln], range: Range<usize>) -> Option<usize> {
    Cold(p).open_tex_end(lines, range)
}

fn hook_open_raw_end(
    p: &mut Parser,
    lines: &[Ln],
    range: Range<usize>,
    after: usize,
    fences: &mut FenceMemo,
) -> Option<usize> {
    Cold(p).open_raw_end(lines, range, after, fences)
}

fn hook_inline_block_tag(p: &mut Parser, text: &str, from: usize) -> Option<usize> {
    Cold(p).inline_block_tag(text, from)
}

fn hook_line_cut(p: &mut Parser, text: &str) -> Option<usize> {
    Cold(p).line_cut(text)
}

fn hook_define_macros(p: &mut Parser, text: &str) {
    Cold(p).define_macros(text)
}

fn hook_expand_math(p: &mut Parser, text: &str) -> Text {
    Cold(p).expand_math(text)
}

fn hook_expand_raw_inline(p: &mut Parser, text: &str) -> Text {
    Cold(p).expand_raw_inline(text)
}

fn hook_expand_raw_block(p: &mut Parser, text: &str) -> Text {
    Cold(p).expand_raw_block(text)
}

fn hook_ends_inline_text(p: &Parser, s: &str) -> bool {
    ColdRef(p).ends_inline_text(s)
}

fn hook_tex_text_env_end(
    slot: &mut Option<Box<dyn std::any::Any>>,
    all: &str,
    from: usize,
    env: &str,
) -> Option<usize> {
    let Some(tt) = slot
        .get_or_insert_with(|| Box::new(TexText::new(all)))
        .downcast_mut::<TexText>()
    else {
        unreachable!("TexText")
    };
    tt.env_end(from, env)
}

fn hook_inline_embed(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).embed(out)
}

fn hook_inline_tag(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).tag(out)
}

fn hook_inline_critic(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).critic(out)
}

fn hook_span_init(p: &mut Parser, src: Arc<str>) {
    Cold(p).cold_state_mut().spans = Some(spans::SpanState::new(src));
}

fn hook_span_blocks_done(p: &mut Parser) {
    if let Some(state) = Cold(p).cold_state_mut().spans.as_mut() {
        state.blocks_done = true;
    }
}

fn hook_span_before_block(
    p: &Parser,
    out: &[Block],
    line: &Ln,
) -> Option<(usize, weavon_core::RecorderMark, Option<usize>)> {
    ColdRef(p)
        .cold_state()
        .spans
        .as_ref()
        .filter(|state| !state.blocks_done)
        .map(|state| (out.len(), state.recorder.mark(), state.line_start(line)))
}

fn hook_span_record_block(
    p: &mut Parser,
    lines: &[Ln],
    out: &[Block],
    count: usize,
    mark: weavon_core::RecorderMark,
    start: Option<usize>,
) {
    let mut cold = Cold(p);
    let Some(state) = cold.cold_state_mut().spans.as_mut() else {
        return;
    };
    let end = lines
        .iter()
        .rev()
        .find(|line| !line.is_blank())
        .and_then(|line| state.line_end(line));
    match (out.get(count..), start, end) {
        (Some([block]), Some(start), Some(end)) => {
            if let Some(span) = weavon_core::SourceSpan::from_range(start..end.max(start)) {
                state.recorder.record_block(block, span);
            }
        }
        _ => state.recorder.truncate(mark),
    }
}

fn hook_span_expect_slice(p: &mut Parser, text: &str) {
    if let Some(state) = Cold(p).cold_state_mut().spans.as_mut() {
        state.expect_slice(text);
    }
}

fn hook_span_expect_para(p: &mut Parser, para_lines: &[Ln]) {
    if let Some(state) = Cold(p).cold_state_mut().spans.as_mut() {
        let joined = para_lines.iter().map(Ln::t).collect::<Vec<_>>().join("\n");
        let trimmed = joined.trim_start_matches(SPACE);
        let map = state.offset_map(para_lines, joined.len() - trimmed.len());
        state.expect_text(trimmed, map);
    }
}

fn hook_span_take_text(p: &mut Parser, text: &str) -> Option<Box<dyn std::any::Any>> {
    Cold(p)
        .cold_state_mut()
        .spans
        .as_mut()
        .and_then(|state| state.take_text(text))
        .map(|m| Box::new(m) as Box<dyn std::any::Any>)
}

fn hook_span_add_inlines(p: &mut Parser, map: Box<dyn std::any::Any>, sink: InlineSink) {
    if let Some(state) = Cold(p).cold_state_mut().spans.as_mut()
        && let Ok(map) = map.downcast::<spans::OffsetMap>()
    {
        state.add_inlines(&map, sink);
    }
}

fn hook_take_span_recorder(p: &mut Parser) -> Option<weavon_core::SpanRecorder> {
    Cold(p)
        .cold_state_mut()
        .spans
        .take()
        .map(spans::SpanState::finish)
}

fn hook_reset_cold_state(p: &mut Parser) {
    Cold(p).cold_state_mut().reset();
}

fn hook_inline_caret(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).caret(out)
}
fn hook_inline_tilde(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).tilde(out)
}
fn hook_inline_mark(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).mark(out)
}
fn hook_inline_double_quoted(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).double_quoted(out)
}
fn hook_inline_single_quote(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) {
    crate::inline::ColdInl(inl).single_quote(out)
}
fn hook_inline_dash(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).dash(out)
}
fn hook_inline_at_sign(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).at_sign(out)
}
fn hook_inline_suppress_cite(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).suppress_cite(out)
}
fn hook_inline_bare_uri(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).bare_link(out)
}
fn hook_inline_attrs_at(
    inl: &mut crate::inline::Inl<'_, '_>,
    from: usize,
) -> Option<(Attr, usize)> {
    crate::inline::ColdInl(inl).attrs_at(from)
}
fn hook_inline_raw_tex(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).raw_tex(out)
}
fn hook_inline_backslash_math(
    inl: &mut crate::inline::Inl<'_, '_>,
    slashes: usize,
    out: &mut Vec<Inline>,
) -> bool {
    crate::inline::ColdInl(inl).backslash_math(slashes, out)
}
fn hook_inline_entity(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).entity(out)
}
fn hook_inline_emoji(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).emoji(out)
}
fn hook_parse_attributes(text: &str, esc: &dyn Fn(u8) -> bool) -> Option<(Attr, usize)> {
    crate::inline::parse_attributes(text, esc)
}
fn hook_title_block(p: &mut Parser, lines: &[Ln]) -> usize {
    Cold(p).title_block(lines)
}
fn hook_mmd_title_block(p: &mut Parser, lines: &[Ln]) -> usize {
    Cold(p).mmd_title_block(lines)
}
fn hook_abbreviation(p: &mut Parser, lines: &[Ln]) -> Option<usize> {
    Cold(p).abbreviation(lines)
}

fn hook_finish_cold(p: &mut Parser, doc: &mut weavon_ast::Pandoc) {
    Cold(p).finish_cold(doc);
}
fn hook_reference(p: &mut Parser, lines: &[Ln]) -> Option<usize> {
    Cold(p).reference(lines)
}
fn hook_note_definition(p: &mut Parser, lines: &[Ln]) -> Result<Option<usize>> {
    Cold(p).note_definition(lines)
}
fn hook_sort_log(p: &mut Parser) {
    Cold(p).sort_log();
}
fn hook_split_pipes_slow(
    p: &mut Parser,
    line: &str,
    extensions: Extensions,
    out: &mut crate::tables::SmallBuf<(usize, usize)>,
) -> bool {
    crate::tables::split_pipes_slow(line, extensions, p, out)
}
fn hook_join_pipe_pi<'a>(
    p: &mut Parser,
    line: &str,
    next_line: &mut dyn FnMut(usize) -> Option<&'a str>,
    scanned_pi_end: &mut bool,
) -> crate::tables::PipePiJoin {
    crate::tables::join_pipe_pi(line, next_line, scanned_pi_end, p)
}
#[cfg_attr(weavon_dist, optimize(speed))]
fn hook_inline_angle(inl: &mut crate::inline::Inl<'_, '_>, out: &mut Vec<Inline>) -> bool {
    crate::inline::ColdInl(inl).angle(out)
}
fn hook_inline_bracketed_span(
    inl: &mut crate::inline::Inl<'_, '_>,
    attr: Attr,
    range: Range<usize>,
) -> Inline {
    crate::inline::ColdInl(inl).bracketed_span(attr, range)
}
fn hook_inline_fill_brackets(inl: &mut crate::inline::Inl<'_, '_>) {
    crate::inline::ColdInl(inl).fill_brackets();
}
fn hook_new_token_index() -> Box<dyn std::any::Any> {
    Box::new(TokenIndex::default())
}
fn hook_new_bracket_regions() -> Box<dyn std::any::Any> {
    Box::new(Vec::<crate::tokens::BracketRegion>::new())
}
fn hook_token_frontier(idx: &dyn std::any::Any) -> usize {
    let Some(ti) = idx.downcast_ref::<TokenIndex>() else {
        unreachable!("TokenIndex")
    };
    ti.frontier()
}
fn hook_token_reach(
    idx: &mut dyn std::any::Any,
    view: View<'_>,
    line: usize,
    rules: TokenRules,
) -> usize {
    let Some(ti) = idx.downcast_mut::<TokenIndex>() else {
        unreachable!("TokenIndex")
    };
    ti.reach(view, line, rules)
}
fn hook_token_read_through(idx: &mut dyn std::any::Any, view: View<'_>, line: usize) {
    let Some(ti) = idx.downcast_mut::<TokenIndex>() else {
        unreachable!("TokenIndex")
    };
    ti.read_through(view, line);
}
fn hook_token_skip_to(idx: &mut dyn std::any::Any, view: View<'_>, line: usize) {
    let Some(ti) = idx.downcast_mut::<TokenIndex>() else {
        unreachable!("TokenIndex")
    };
    ti.skip_to(view, line);
}

pub(crate) static COLD_HOOKS: ColdHooks = ColdHooks {
    yaml_block: hook_yaml_block,
    html_block: hook_html_block,
    html_block_at: hook_html_block_at,
    paragraph_before_tag: hook_paragraph_before_tag,
    fenced_div: hook_fenced_div,
    line_block: hook_line_block,
    definition_list: hook_definition_list,
    literate_code: hook_literate_code,
    raw_tex_block: hook_raw_tex_block,
    open_tex_end: hook_open_tex_end,
    open_raw_end: hook_open_raw_end,
    inline_block_tag: hook_inline_block_tag,
    line_cut: hook_line_cut,
    try_cold_table: crate::tables::try_cold_table,
    define_macros: hook_define_macros,
    expand_math: hook_expand_math,
    expand_raw_inline: hook_expand_raw_inline,
    expand_raw_block: hook_expand_raw_block,
    html_attr,
    html_tag_len,
    is_block_tag,
    is_mid_line_block_tag,
    ends_inline_text: hook_ends_inline_text,
    checks_nesting,
    tex_text_env_end: hook_tex_text_env_end,
    finish_cold: hook_finish_cold,
    reference: hook_reference,
    note_definition: hook_note_definition,
    mmd_header_attr: cold_refs::mmd_header_attr,
    implicit_figure: cold_refs::implicit_figure,
    sort_log: hook_sort_log,
    split_pipes_slow: hook_split_pipes_slow,
    join_pipe_pi: hook_join_pipe_pi,
    inline_angle: hook_inline_angle,
    inline_bracketed_span: hook_inline_bracketed_span,
    inline_fill_brackets: hook_inline_fill_brackets,
    new_token_index: hook_new_token_index,
    new_bracket_regions: hook_new_bracket_regions,
    token_frontier: hook_token_frontier,
    token_reach: hook_token_reach,
    token_read_through: hook_token_read_through,
    token_skip_to: hook_token_skip_to,
    bracket_spans_at: crate::tokens::bracket_spans_at,
    callout_header: crate::native::callout_header,
    inline_embed: hook_inline_embed,
    inline_tag: hook_inline_tag,
    inline_critic: hook_inline_critic,
    inline_caret: hook_inline_caret,
    inline_tilde: hook_inline_tilde,
    inline_mark: hook_inline_mark,
    inline_double_quoted: hook_inline_double_quoted,
    inline_single_quote: hook_inline_single_quote,
    inline_dash: hook_inline_dash,
    inline_at_sign: hook_inline_at_sign,
    inline_suppress_cite: hook_inline_suppress_cite,
    inline_bare_uri: hook_inline_bare_uri,
    inline_attrs_at: hook_inline_attrs_at,
    inline_raw_tex: hook_inline_raw_tex,
    inline_backslash_math: hook_inline_backslash_math,
    inline_entity: hook_inline_entity,
    inline_emoji: hook_inline_emoji,
    parse_attributes: hook_parse_attributes,
    strip_comments: crate::inline::strip_comments,
    join_abbreviations: crate::inline::join_abbreviations,
    title_block: hook_title_block,
    mmd_title_block: hook_mmd_title_block,
    abbreviation: hook_abbreviation,
    span_init: hook_span_init,
    span_blocks_done: hook_span_blocks_done,
    span_before_block: hook_span_before_block,
    span_record_block: hook_span_record_block,
    span_expect_slice: hook_span_expect_slice,
    span_expect_para: hook_span_expect_para,
    span_take_text: hook_span_take_text,
    span_add_inlines: hook_span_add_inlines,
    take_span_recorder: hook_take_span_recorder,
    reset_cold_state: hook_reset_cold_state,
};

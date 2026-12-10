//! The block phase and the driver of the reader.

pub mod code;
pub mod containers;
pub mod headings;
pub mod html_tags;
pub mod lines;
pub mod lists;
pub mod references;

pub use code::fence_open;
pub use containers::{closes_fence, container_content, div_fence};
pub use headings::is_setext_underline;
pub use html_tags::{
    BLOCK_TAGS, MATH_ENVIRONMENTS, MID_LINE_INLINE_TAGS, NON_INTERRUPTING_TAGS, VOID_TAGS,
    html_comment_or_pi_len, html_tag_name, is_block_tag_name, is_mid_line_block_tag_name,
    starts_comment_or_pi,
};
pub use lines::{
    FenceMemo, FenceSearch, LN_HAS_BSLASH, LN_HAS_EAGER_BLOCKER, LN_HAS_LT, Ln, Tokens, blank,
    dedent, ends_with_escape, expand_tabs, indent, scan_document_lines, trim_end_unescaped,
};
pub use references::{
    escape_uri, escape_uri_cow, mmd_label, normalize_key_into, rebase_target, source_directory,
};

/// The rest of a line after an HTML element is read in a loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestHandoff {
    Off,
    Armed,
    Html,
    Deferred { line: usize, len: usize },
}

/// Recorded inline spans for one paragraph/heading inline parse.
pub struct InlineSink {
    pub base: usize,
    pub entries: Vec<(weavon_core::NodeKind, usize, usize)>,
}

/// Static function-pointer hooks into cold modules compiled at `opt-level = "z"`.
#[allow(
    clippy::type_complexity,
    reason = "each field is the signature of one cold-module entry point; an alias only renames it"
)]
pub struct ColdHooks {
    pub yaml_block: fn(&mut Parser, &[Ln]) -> Result<Option<usize>>,
    pub html_block: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub html_block_at: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub paragraph_before_tag:
        fn(&mut Parser, &[Ln], &str, usize, &mut Vec<Block>) -> Result<Option<usize>>,
    pub fenced_div: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub line_block: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Option<usize>,
    pub definition_list: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub literate_code: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Option<usize>,
    pub raw_tex_block: fn(&mut Parser, &[Ln], &mut Vec<Block>) -> Result<Option<usize>>,
    pub open_tex_end: fn(&mut Parser, &[Ln], Range<usize>) -> Option<usize>,
    pub open_raw_end: fn(&mut Parser, &[Ln], Range<usize>, usize, &mut FenceMemo) -> Option<usize>,
    pub inline_block_tag: fn(&Parser, &str) -> Option<usize>,
    pub try_cold_table: fn(
        crate::tables::ColdTableForm,
        &[Ln],
        &crate::tables::TableOptions,
        &mut Parser,
    ) -> Option<(crate::tables::Parts, usize)>,
    pub define_macros: fn(&mut Parser, &str),
    pub expand_math: fn(&mut Parser, &str) -> Text,
    pub expand_raw_inline: fn(&mut Parser, &str) -> Text,
    pub expand_raw_block: fn(&mut Parser, &str) -> Text,
    pub html_attr: fn(&str) -> Attr,
    pub html_tag_len: fn(&str) -> Option<usize>,
    pub is_block_tag: fn(&str) -> bool,
    pub is_mid_line_block_tag: fn(&str) -> bool,
    pub ends_inline_text: fn(&Parser, &str) -> bool,
    pub checks_nesting: fn(&str, &str) -> bool,
    pub tex_text_env_end:
        fn(&mut Option<Box<dyn std::any::Any>>, &str, usize, &str) -> Option<usize>,
    pub anchor_block_refs: fn(&mut Pandoc),
    pub callout_header: fn(&str, bool) -> Option<weavon_ast::callout::Callout>,
    pub inline_embed: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_tag: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_critic: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_caret: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_tilde: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_mark: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_double_quoted: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_single_quote: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>),
    pub inline_dash: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_at_sign: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_suppress_cite: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_bare_uri: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_attrs_at: fn(&mut crate::inline::Inl<'_, '_>, usize) -> Option<(Attr, usize)>,
    pub inline_raw_tex: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_backslash_math: fn(&mut crate::inline::Inl<'_, '_>, usize, &mut Vec<Inline>) -> bool,
    pub inline_entity: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub inline_emoji: fn(&mut crate::inline::Inl<'_, '_>, &mut Vec<Inline>) -> bool,
    pub parse_attributes: fn(&str, &dyn Fn(u8) -> bool) -> Option<(Attr, usize)>,
    pub strip_comments: fn(Vec<Inline>) -> Vec<Inline>,
    pub join_abbreviations:
        fn(Vec<Inline>, &Abbreviations, &crate::inline::AbbreviationEnds) -> Vec<Inline>,
    pub title_block: fn(&mut Parser, &[Ln]) -> usize,
    pub mmd_title_block: fn(&mut Parser, &[Ln]) -> usize,
    pub abbreviation: fn(&mut Parser, &[Ln]) -> Option<usize>,
    pub span_init: fn(&mut Parser, Rc<str>),
    pub span_blocks_done: fn(&mut Parser),
    pub span_before_block: fn(
        &Parser,
        &[Block],
        &Ln,
    )
        -> Option<(usize, weavon_core::spans::RecorderMark, Option<usize>)>,
    pub span_record_block:
        fn(&mut Parser, &[Ln], &[Block], usize, weavon_core::spans::RecorderMark, Option<usize>),
    pub span_expect_slice: fn(&mut Parser, &str),
    pub span_expect_para: fn(&mut Parser, &[Ln]),
    pub span_take_text: fn(&mut Parser, &str) -> Option<Box<dyn std::any::Any>>,
    pub span_add_inlines: fn(&mut Parser, Box<dyn std::any::Any>, InlineSink),
    pub take_span_recorder: fn(&mut Parser) -> Option<weavon_core::SpanRecorder>,
}

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use weavon_ast::{
    Attr, Block, Caption, Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Meta,
    MetaValue, Pandoc, Target, Text,
};
use weavon_core::options::Abbreviations;
use weavon_core::{Error, Extension, Extensions, LogMessage, ReaderOptions, Result, SourcePos};

use crate::inline::FastHashMap;
use crate::tokens::{BracketRegion, TokenIndex, TokenRules, View};
use weavon_core::shared::{
    FastIdentifierSet, ascii_auto_identifier_into, auto_identifier, parse_roman_numeral,
};

/// The format name of a placeholder inline that indexes `Parser::pending_inlines`.
pub const PLACEHOLDER: &str = "\u{0}markdown";

/// Encodes a pending inline index as a compact ASCII decimal `Text` (inline in
/// `CompactString`, zero heap allocation).
#[inline]
pub fn encode_placeholder_index(mut idx: usize) -> Text {
    let mut buf = [0u8; 20];
    let mut start = buf.len();
    loop {
        start -= 1;
        buf[start] = b'0' + (idx % 10) as u8;
        idx /= 10;
        if idx == 0 {
            break;
        }
    }
    Text::new(std::str::from_utf8(&buf[start..]).unwrap_or("0"))
}

/// Decodes a phase-1 placeholder inline into its `Parser::pending_inlines` index.
#[inline]
pub fn placeholder_index(format: &Format, text: &Text) -> Option<usize> {
    if format.as_str() != PLACEHOLDER {
        return None;
    }
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut acc = 0usize;
    for &b in bytes {
        let digit = b.checked_sub(b'0')?;
        if digit > 9 {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add(usize::from(digit))?;
    }
    Some(acc)
}

/// Raw source text of a deferred inline run, borrowing the shared document
/// buffer when contiguous lines allow zero-copy slicing.
#[derive(Clone)]
pub enum PendingText {
    Shared(Rc<str>, usize, usize),
    Owned(Text),
}

impl PendingText {
    #[inline]
    pub fn as_str(&self) -> &str {
        match self {
            PendingText::Shared(src, start, end) => src.get(*start..*end).unwrap_or(""),
            PendingText::Owned(s) => s.as_str(),
        }
    }
}

/// Typed phase-1 deferred inline work item stored in `Parser::pending_inlines`.
#[derive(Clone)]
pub struct PendingInline {
    pub text: PendingText,
    pub source_line: u32,
    pub directory: Option<Text>,
    pub skip_plain: bool,
    pub no_trailing_newline: bool,
    pub trailing_space_break: bool,
}

/// Tells whether `s` ends with two or more spaces/tabs, which can form a
/// trailing hard line break when a plain paragraph ends without a blank line.
#[inline]
pub fn ends_with_space_break(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2
        && matches!(bytes[bytes.len() - 1], b' ' | b'\t')
        && matches!(bytes[bytes.len() - 2], b' ' | b'\t')
}

/// Returns the contiguous slice `(src, start, end)` if all `lines` come from
/// the same shared buffer separated by single `'\n'` bytes with no modification.
#[inline]
fn contiguous_lines_span(lines: &[Ln]) -> Option<(&Rc<str>, usize, usize)> {
    let first = lines.first()?;
    let start = first.off.get();
    let mut prev_end = first.end;
    let src_bytes = first.src.as_bytes();
    for line in &lines[1..] {
        if !Rc::ptr_eq(&line.src, &first.src)
            || line.off.get() != prev_end + 1
            || src_bytes.get(prev_end) != Some(&b'\n')
        {
            return None;
        }
        prev_end = line.end;
    }
    Some((&first.src, start, prev_end))
}

/// Fast guard for whether a line starting with `first_byte` at `ind` could
/// possibly begin an ordered list item (digits, `(`, `#`, `@`, or single
/// ASCII letter / Roman numeral followed by `.` or `)`).
#[inline]
pub fn may_start_ordered_list(bytes: &[u8], ind: usize, first_byte: u8) -> bool {
    if first_byte.is_ascii_digit() || matches!(first_byte, b'(' | b'#' | b'@') {
        return true;
    }
    if !first_byte.is_ascii_alphabetic() {
        return false;
    }
    let Some(&second) = bytes.get(ind + 1) else {
        return false;
    };
    if matches!(second, b'.' | b')') {
        return true;
    }
    const fn is_roman_byte(b: u8) -> bool {
        matches!(b | 0x20, b'i' | b'v' | b'x' | b'l' | b'c' | b'd' | b'm')
    }
    is_roman_byte(first_byte) && is_roman_byte(second)
}

/// Raw source text of a pending heading, borrowing the shared line buffer when
/// possible to avoid heap allocation.
pub enum HeaderRaw {
    Shared(Rc<str>, usize, usize),
    Owned(Text),
}

impl HeaderRaw {
    pub fn as_str(&self) -> &str {
        match self {
            HeaderRaw::Shared(src, start, end) => src.get(*start..*end).unwrap_or(""),
            HeaderRaw::Owned(s) => s.as_str(),
        }
    }
}

/// Stored body of a footnote definition. Simple single-line plain paragraphs
/// borrow the shared document buffer directly (zero heap allocations, zero
/// deep-clone on use).
pub enum NoteBody {
    Blocks(Vec<Block>),
    PlainLine(Rc<str>, usize, usize),
}

/// Phase-1 metadata for a heading, kept in `Parser::pending_headers` instead
/// of allocating temporary `Attr::attributes` entries on every heading.
pub struct PendingHeader {
    pub level: i64,
    pub line: u32,
    pub raw_text: HeaderRaw,
    pub label: Option<Text>,
    pub has_lbracket: bool,
}

/// The parser state of both phases.
pub struct Parser {
    pub cold: &'static ColdHooks,
    pub cold_state: Box<dyn std::any::Any>,
    pub has_spans: bool,
    pub inline_sink: Option<InlineSink>,
    pub exts: Extensions,
    /// Precomputed byte-class table for `try_parse_plain_inlines`, specialized
    /// for `exts`.
    pub plain_table: [u8; 256],
    /// Precomputed byte-class table for `seq_into_tracked`, specialized for
    /// `exts`.
    pub seq_table: [u8; 256],
    pub abbreviations: Abbreviations,
    /// The last characters of `abbreviations`.
    pub abbreviation_ends: crate::inline::AbbreviationEnds,
    pub columns: usize,
    pub tab_stop: usize,
    pub indented_code_classes: Vec<Text>,
    /// The resolution of YAML metadata scalars (`--preserve-yaml-types`).
    pub source: Text,
    pub source_lines: Vec<(u32, Text)>,
    pub source_line: u32,
    pub inline_directory: Text,
    pub max_depth: usize,
    pub depth: usize,
    pub log: Vec<LogMessage>,
    pub refs: FastHashMap<Text, (Target, Attr)>,
    pub header_refs: FastHashMap<Text, Target>,
    /// Deferred implicit header reference entries `(pending_header_idx, id)`
    /// materialized lazily into `header_refs` only on a reference lookup miss.
    pub pending_header_refs: Vec<(usize, Text)>,
    /// ASCII first-byte bitmask of lowercased pending header reference keys.
    pub header_first_bytes: u128,
    /// True if any pending header reference starts with a non-ASCII character.
    pub header_has_non_ascii: bool,
    /// True once `pending_header_refs` has been flushed into `header_refs`.
    pub header_refs_ready: bool,
    /// The largest number of characters of a key of `refs` or `header_refs`.
    pub longest_key: usize,
    pub notes: FastHashMap<Rc<str>, (NoteBody, u64)>,
    pub expansion_left: u64,
    pub deadline: Option<std::time::Instant>,
    /// The cancel token of the context. `can_read` checks it with the deadline.
    pub cancel: Option<weavon_core::CancelToken>,
    /// The largest number of cells of one grid table (`max_table_cells`).
    pub max_table_cells: usize,
    pub read_error: Option<Error>,
    pub deadline_steps: usize,
    pub note_pos: Vec<(Rc<str>, SourcePos)>,
    /// The keys of the note references in the order of use. A parse that
    /// Pandoc discards truncates it.
    pub used_notes: Vec<Rc<str>>,
    pub end_blank: bool,
    /// For the opening fence of a div (`Ln::src_id` and `Ln::text_start`),
    /// the number of lines to its closing fence, or `None` when it has no
    /// closer.
    /// The second number is the number of lines from the opening fence to
    /// the end of the slice that the scan read.
    /// For an HTML element (`Ln::src_id` and the position of its opening
    /// tag in that text, tag name): the line distance to its closing tag,
    /// the `Ln::src_id` of that line and the byte position of the tag in
    /// its shared text, or `None` when it has no closer.
    /// The second number is the number of lines from the opening tag to the
    /// end of the slice that the scan read.
    /// The ends of the raw HTML elements that a search found.
    /// The texts that the keys of `html_close` and `no_raw_end` name.
    /// The token indexes of the slices that `blocks` parses now, innermost
    /// last.
    pub token_scopes: Vec<Tokens>,
    /// For a line (`Ln::src_id`, `Ln::text_start`) and a comment (`true`) or
    /// a processing instruction: the last line of a slice (the same names)
    /// such that no line from this one to it ends the token.
    /// For a line (`Ln::src_id`, `Ln::text_start`) and an end marker such
    /// as `\end{code}`: the last line of a slice (the same names) such that
    /// no line from this one to it holds the marker.
    pub rest: RestHandoff,
    pub idset: FastIdentifierSet,
    pub examples: FastHashMap<Text, (i64, u32)>,
    pub example_count: i64,
    pub note_number: i64,
    pub in_note: bool,
    /// The bytes that splits of paragraphs at block tags can still read again.
    pub split_budget: usize,
    /// The characters that the note count of the labels of failed images
    /// can still read again.
    pub label_budget: usize,
    /// The inline parse runs only for a note count or a syntax check: it
    /// defines no macro and copies no note.
    pub counting: bool,
    /// The resolve step is in the cells of a table that is not a grid table.
    pub inline_cells: bool,
    /// The reader option `strip_comments`: the resolve step removes each raw
    /// HTML element that is one comment.
    pub strip_comments: bool,
    /// Some raw element has the format `KEPT_HTML`.
    pub kept_html: bool,
    /// An escaped period emitted `ESCAPED_PERIOD` under `Smart`, so the final
    /// cleanup walk is needed.
    pub has_escaped_period: bool,
    /// The macro definitions of the raw TeX read so far (`latex_macros`).
    /// The blocks being read are in an HTML element with Markdown content
    /// that `markdown_attribute` gave: an element without the attribute
    /// has Markdown content too.
    pub markdown_inside: bool,
    pub in_fenced_div: bool,
    /// The number of emphasis openers that found no closer.
    pub emphasis_failures: usize,
    /// The number of bracket texts that ended at a block tag.
    pub block_tag_cuts: usize,
    /// The number of brackets and quotes in the contents of a native span
    /// whose closer follows the contents: such a closer takes the closing tag.
    pub crossing_closers: usize,
    pub in_list: bool,
    /// The number of spaces that each block of the next block loop can start
    /// with: the indentation of the content of a raw HTML element.
    pub gobble: usize,
    /// The line (`Ln::src_id`, `Ln::text_start`, `Ln::n`) of the block that
    /// starts now and the number of spaces that `gobble` took from it.
    pub gobbled: (usize, usize, u32, usize),
    pub end_line: u32,
    /// The number of the closing tag line that ends the lines of the
    /// element content that `blocks` reads now.
    pub cut_line: Option<u32>,
    pub meta: Meta,
    /// Empty inline lists with capacity, one for each nested inline parse.
    /// A parse fills one, and the result is a copy of the exact length, so
    /// the growth of a list happens once, not at each paragraph.
    pub inline_buffers: Vec<Vec<Inline>>,
    /// Reusable inline failure memo maps, avoiding per-paragraph SipHash and
    /// heap allocations.
    pub memo_buffers: Vec<crate::inline::MemoMap>,
    /// Reusable emphasis scratch buffers for `Inl::buf`.
    pub emphasis_buffers: Vec<Vec<Inline>>,
    /// Reusable temporary string buffer for key normalization and lookups.
    pub scratch: Text,
    /// Reusable buffer for ASCII heading auto-identifier generation.
    pub id_buf: String,
    /// Reusable word-span buffer for `try_parse_plain_inlines`.
    pub plain_spans: Vec<(u32, u32)>,
    /// The lookup tables of the last inline parse, for the next one.
    pub spare_tables: Option<Rc<crate::inline::TablesCell>>,
    /// `true` when the top-level block loop reads a YAML metadata string that
    /// has no trailing newline, so the last line cannot end a block that
    /// requires a line ending and a trailing backslash stays literal text.
    pub no_final_newline: bool,
    /// `true` while creating or resolving a paragraph placeholder whose last
    /// line has no trailing newline.
    pub no_trailing_newline: bool,
    /// `true` while creating or resolving a plain paragraph whose trailing two
    /// or more spaces precede a line break (e.g. a tight list item before the
    /// next item or a plain paragraph interrupted by a block HTML tag).
    pub trailing_space_break: bool,
    /// Deferred heading metadata indexed by negative `Block::Header` levels.
    pub pending_headers: Vec<PendingHeader>,
    /// Deferred inline payloads indexed by `PLACEHOLDER` raw inlines.
    pub pending_inlines: Vec<PendingInline>,
    /// Counter bumped whenever phase-1 creates a `RawBlock("tex")` or grid
    /// table that requires phase-2 processing even without `pending_inlines`.
    pub phase2_extra: usize,
    /// Top-level document block indices that contain a `PendingHeader`.
    pub top_header_blocks: Vec<usize>,
    /// Top-level document block indices that require phase-2 resolution.
    pub top_resolve_blocks: Vec<usize>,
    /// True while parsing the top-level document block list in `parse_document`.
    pub tracking_top: bool,
    /// Reusable `Vec<Ln>` buffers for lists, quotes, definitions, and notes.
    pub ln_buffers: Vec<Vec<Ln>>,
    /// The source spans, for `Context::track_source_spans`.
    /// Record source spans in the next `parse_document`.
    pub track_spans: bool,
}

/// Lookup table for eager-blocker bytes (`[@\$<^{`).
const EAGER_BLOCKER: [bool; 256] = {
    let mut t = [false; 256];
    let bytes = b"[@\\$<^{";
    let mut i = 0;
    while i < bytes.len() {
        t[bytes[i] as usize] = true;
        i += 1;
    }
    t
};

#[inline]
fn has_eager_blocker(bytes: &[u8]) -> bool {
    bytes.iter().any(|&b| EAGER_BLOCKER[usize::from(b)])
}

/// The characters that Pandoc trims as white space in Markdown. Other
/// Unicode spaces, such as U+00A0, are text.
pub const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParagraphBoundary {
    Continue,
    Plain,
    Paragraph,
}
pub fn is_hrule(s: &str) -> bool {
    let t = s.trim_matches(SPACE);
    crate::step(1);
    let Some(first) = t.chars().next() else {
        return false;
    };
    if !matches!(first, '*' | '-' | '_') || !t.ends_with(first) {
        return false;
    }
    let mut count = 0;
    for c in t.chars() {
        if c == first {
            count += 1;
        } else if c != ' ' {
            return false;
        }
    }
    count >= 3
}

impl Parser {
    pub fn new(
        options: &ReaderOptions,
        source: &str,
        max_depth: usize,
        cold: &'static ColdHooks,
        cold_state: Box<dyn std::any::Any>,
    ) -> Self {
        let abbreviations = options.abbreviations.clone();
        Parser {
            cold,
            cold_state,
            has_spans: false,
            inline_sink: None,
            exts: options.extensions,
            plain_table: crate::inline::build_plain_table(options.extensions),
            seq_table: crate::inline::build_seq_table(options.extensions),
            abbreviation_ends: crate::inline::AbbreviationEnds::new(&abbreviations),
            abbreviations,
            columns: usize::try_from(options.columns).unwrap_or(72),
            tab_stop: usize::try_from(options.tab_stop).unwrap_or(4).clamp(1, 256),
            indented_code_classes: options.indented_code_classes.clone(),
            source: Text::new(source),
            source_lines: Vec::new(),
            source_line: 1,
            inline_directory: Text::default(),
            max_depth,
            depth: 0,
            log: Vec::new(),
            refs: FastHashMap::default(),
            header_refs: FastHashMap::default(),
            pending_header_refs: Vec::new(),
            header_first_bytes: 0,
            header_has_non_ascii: false,
            header_refs_ready: false,
            longest_key: 0,
            notes: FastHashMap::default(),
            expansion_left: u64::MAX,
            deadline: None,
            cancel: None,
            max_table_cells: usize::MAX,
            read_error: None,
            deadline_steps: 0,
            note_pos: Vec::new(),
            used_notes: Vec::new(),
            end_blank: false,
            token_scopes: Vec::new(),
            rest: RestHandoff::Off,
            idset: FastIdentifierSet::default(),
            examples: FastHashMap::default(),
            example_count: 0,
            note_number: 0,
            in_note: false,
            inline_cells: false,
            strip_comments: options.strip_comments,
            kept_html: false,
            has_escaped_period: false,
            markdown_inside: false,
            in_fenced_div: false,
            split_budget: 0,
            label_budget: 0,
            counting: false,
            emphasis_failures: 0,
            crossing_closers: 0,
            block_tag_cuts: 0,
            in_list: false,
            gobble: 0,
            gobbled: (0, 0, 0, 0),
            end_line: 1,
            cut_line: None,
            meta: Meta::default(),
            inline_buffers: Vec::new(),
            memo_buffers: Vec::new(),
            emphasis_buffers: Vec::new(),
            scratch: Text::default(),
            id_buf: String::with_capacity(64),
            plain_spans: Vec::with_capacity(32),
            spare_tables: None,
            no_final_newline: false,
            no_trailing_newline: false,
            trailing_space_break: false,
            pending_headers: Vec::new(),
            pending_inlines: Vec::new(),
            phase2_extra: 0,
            top_header_blocks: Vec::new(),
            top_resolve_blocks: Vec::new(),
            tracking_top: false,
            ln_buffers: Vec::new(),
            track_spans: false,
        }
    }

    /// Returns the recorder of the source spans of the last parse.
    pub fn take_span_recorder(&mut self) -> Option<weavon_core::SpanRecorder> {
        (self.cold.take_span_recorder)(self)
    }

    /// Records the first line and directory of each named input.
    pub fn set_sources(&mut self, sources: &weavon_core::Sources) {
        let mut line = 1u32;
        for source in &sources.0 {
            self.source_lines
                .push((line, source_directory(&source.name).into()));
            let newlines = u32::try_from(source.text.bytes().filter(|byte| *byte == b'\n').count())
                .unwrap_or(u32::MAX);
            let implicit_newline =
                u32::from(!source.text.is_empty() && !source.text.ends_with('\n'));
            line = line
                .saturating_add(newlines)
                .saturating_add(1 + implicit_newline);
        }
    }

    pub fn source_directory(&self) -> &str {
        let index = self
            .source_lines
            .partition_point(|(line, _)| *line <= self.source_line);
        index
            .checked_sub(1)
            .and_then(|index| self.source_lines.get(index))
            .map_or_else(
                || source_directory(&self.source),
                |(_, directory)| directory,
            )
    }

    fn push_pending(&mut self, text: PendingText, skip_plain: bool) -> Inline {
        let directory = if self.ext(Extension::RebaseRelativePaths) {
            let dir = self.source_directory();
            (!dir.is_empty()).then(|| Text::new(dir))
        } else {
            None
        };
        let idx = self.pending_inlines.len();
        self.pending_inlines.push(PendingInline {
            text,
            source_line: self.source_line,
            directory,
            skip_plain,
            no_trailing_newline: self.no_trailing_newline,
            trailing_space_break: self.trailing_space_break,
        });
        Inline::raw_inline(Format::new(PLACEHOLDER), encode_placeholder_index(idx))
    }

    /// Makes a placeholder inline for raw Markdown text.
    pub fn placeholder(&mut self, text: &str) -> Inline {
        self.push_pending(PendingText::Owned(Text::new(text)), false)
    }

    /// Makes a placeholder inline from an already-owned `Text`, avoiding a copy.
    pub fn placeholder_owned(&mut self, text: Text) -> Inline {
        self.push_pending(PendingText::Owned(text), false)
    }

    /// Makes a zero-copy placeholder inline borrowing `src[start..end]`.
    pub fn placeholder_shared(
        &mut self,
        src: Rc<str>,
        start: usize,
        end: usize,
        skip_plain: bool,
    ) -> Inline {
        self.push_pending(PendingText::Shared(src, start, end), skip_plain)
    }

    /// Tells whether `text` has no constructs that depend on forward references,
    /// document-order note/citation numbering, macros, raw HTML, task boxes, or
    /// path rebasing, so its inlines can be parsed immediately in phase 1.
    pub fn can_parse_eagerly(&self, text: &str) -> bool {
        if self.depth + 8 >= self.max_depth || self.ext(Extension::RebaseRelativePaths) {
            return false;
        }
        !text
            .as_bytes()
            .iter()
            .any(|&b| matches!(b, b'[' | b'@' | b'\\' | b'$' | b'<' | b'^' | b'{'))
    }

    /// Fast byte-level trim of Markdown `SPACE` (`' '`, `'\t'`, `'\n'`, `'\r'`).
    #[inline]
    pub fn trim_start_space(s: &str) -> &str {
        let bytes = s.as_bytes();
        let mut i = 0;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        s.get(i..).unwrap_or("")
    }

    /// Fast byte-level trim of leading and trailing Markdown `SPACE`.
    #[inline]
    pub fn trim_space(s: &str) -> &str {
        let bytes = s.as_bytes();
        let mut start = 0;
        while start < bytes.len() && matches!(bytes[start], b' ' | b'\t' | b'\n' | b'\r') {
            start += 1;
        }
        let mut end = bytes.len();
        while end > start && matches!(bytes[end - 1], b' ' | b'\t' | b'\n' | b'\r') {
            end -= 1;
        }
        s.get(start..end).unwrap_or("")
    }

    /// Parses `text` eagerly when safe, otherwise returns a single-element
    /// placeholder list for phase 2.
    pub fn inline_or_placeholder(&mut self, text: &str) -> Vec<Inline> {
        self.resolve_or_defer_text(text, None, true)
    }

    /// Unified eager/deferred inline decision for both paragraphs and cells.
    /// When `shared` is `Some((src, start, end))` covering `text`, deferral
    /// borrows `src` directly with zero copy.
    fn resolve_or_defer_text(
        &mut self,
        text: &str,
        shared: Option<(&Rc<str>, usize, usize)>,
        may_block_eager: bool,
    ) -> Vec<Inline> {
        if self.depth + 8 < self.max_depth && !self.ext(Extension::RebaseRelativePaths) {
            // When the line-scanner already flagged a potential eager blocker
            // (`[@\$<^{`) on a contiguous paragraph slice, check for it first
            // to skip a doomed `try_parse_plain_inlines` scan.
            if may_block_eager && let Some((src, start, end)) = shared {
                if has_eager_blocker(text.as_bytes()) {
                    return vec![self.placeholder_shared(Rc::clone(src), start, end, true)];
                }
                if let Some(fast) = self.try_parse_plain_inlines(text) {
                    return fast;
                }
                return self.parse_inlines_skip_plain(text);
            }
            if let Some(fast) = self.try_parse_plain_inlines(text) {
                return fast;
            }
            if !may_block_eager || !has_eager_blocker(text.as_bytes()) {
                return self.parse_inlines_skip_plain(text);
            }
            return vec![match shared {
                Some((src, start, end)) => {
                    self.placeholder_shared(Rc::clone(src), start, end, true)
                }
                None => self.placeholder_non_plain(text),
            }];
        }
        vec![match shared {
            Some((src, start, end)) => self.placeholder_shared(Rc::clone(src), start, end, false),
            None => self.placeholder(text),
        }]
    }

    /// Like [`Parser::placeholder`], marking the text as already known not to
    /// be plain ASCII so phase 2 skips `try_parse_plain_inlines`.
    pub fn placeholder_non_plain(&mut self, text: &str) -> Inline {
        self.push_pending(PendingText::Owned(Text::new(text)), true)
    }

    pub fn rebase_inline_target(&self, target: Text) -> Text {
        rebase_target(target, &self.inline_directory)
    }

    #[inline(always)]
    pub fn ext(&self, extension: Extension) -> bool {
        self.exts.contains(extension)
    }

    pub fn warn(&mut self, message: LogMessage) {
        self.log.push(message);
    }

    pub fn take_log(&mut self) -> Vec<LogMessage> {
        std::mem::take(&mut self.log)
    }

    pub fn pos(&self, line: u32) -> SourcePos {
        SourcePos::new(self.source.clone(), line, 1)
    }

    pub fn charge_expansion(&mut self, bytes: u64) -> bool {
        if let Some(left) = self.expansion_left.checked_sub(bytes) {
            self.expansion_left = left;
            return true;
        }
        self.read_error = Some(Error::App(
            "Markdown references exceed the expansion limit.".into(),
        ));
        false
    }

    #[inline(always)]
    pub fn can_read(&mut self) -> bool {
        if (self.deadline.is_some() || self.cancel.is_some()) && self.read_error.is_none() {
            self.check_deadline_slow();
        }
        self.read_error.is_none()
    }

    #[cold]
    #[inline(never)]
    fn check_deadline_slow(&mut self) {
        if self.deadline_steps.is_multiple_of(256) {
            if self
                .cancel
                .as_ref()
                .is_some_and(weavon_core::CancelToken::is_cancelled)
            {
                self.read_error = Some(Error::Cancelled);
            } else {
                self.read_error = weavon_core::Context::check_deadline_at(self.deadline).err();
            }
        }
        self.deadline_steps = self.deadline_steps.wrapping_add(1);
    }

    /// Stops the read with an error. `can_read` then returns `false`.
    pub fn fail(&mut self, error: Error) {
        if self.read_error.is_none() {
            self.read_error = Some(error);
        }
    }

    /// Parses a whole document.
    pub fn parse_document(&mut self, text: &str) -> Result<Pandoc> {
        self.split_budget = text.len().saturating_mul(4).saturating_add(4096);
        self.label_budget = text.len().saturating_add(4096);
        let tab_stop = self.tab_stop;
        let body = text.strip_suffix('\n').unwrap_or(text);
        let mut lines: Vec<Ln> = Vec::with_capacity(body.len() / 24 + 8);
        if !text.is_empty() {
            let doc_src: Rc<str> = Rc::from(body);
            if self.track_spans {
                self.has_spans = true;
                (self.cold.span_init)(self, Rc::clone(&doc_src));
            }
            if !scan_document_lines(&doc_src, tab_stop, &mut lines, || self.can_read())
                && let Some(error) = self.read_error.take()
            {
                return Err(error);
            }
        }
        let count = u32::try_from(lines.len()).unwrap_or(u32::MAX);
        // Pandoc reports the end of the input 3 lines after the last
        // non-empty line, or 2 lines after the last line when that is later
        // (oracle probes with an unclosed div and blank lines at the end: a
        // line of spaces counts as non-empty).
        let content = lines
            .iter()
            .rposition(|l| !l.t().is_empty())
            .map_or(0, |k| k + 1);
        self.end_line = u32::try_from(content)
            .unwrap_or(u32::MAX)
            .saturating_add(3)
            .max(count.saturating_add(2));
        let empty1 = lines.last().map_or_else(
            || Ln::new("", count.saturating_add(1)),
            |l| l.as_empty_with_n(count.saturating_add(1)),
        );
        let empty2 = empty1.as_empty_with_n(count.saturating_add(2));
        lines.push(empty1);
        lines.push(empty2);
        let mut start = 0;
        if self.ext(Extension::PandocTitleBlock) {
            start = (self.cold.title_block)(self, &lines);
        }
        if start == 0 && self.ext(Extension::MmdTitleBlock) {
            start = (self.cold.mmd_title_block)(self, &lines);
        }
        let rest = lines.get(start..).unwrap_or(&[]);
        self.top_header_blocks.clear();
        self.top_resolve_blocks.clear();
        self.tracking_top = true;
        let blocks = self.blocks(rest);
        self.tracking_top = false;
        let mut blocks = blocks?;
        if self.has_spans {
            (self.cold.span_blocks_done)(self);
        }
        if let Some(error) = self.read_error.take() {
            return Err(error);
        }
        // The metadata text is read after all references are known, but
        // before the text of the body: its headings, notes and citations
        // count first.
        let mut meta = std::mem::take(&mut self.meta);
        for value in meta.0.values_mut() {
            self.assign_meta_header_ids(value);
        }
        let top_headers = std::mem::take(&mut self.top_header_blocks);
        self.assign_top_header_ids(&mut blocks, &top_headers);
        for (key, value) in std::mem::take(&mut meta.0) {
            let value = self.resolve_meta(value);
            meta.insert(key, value);
        }
        let top_resolve = std::mem::take(&mut self.top_resolve_blocks);
        self.resolve_document(&mut blocks, &top_resolve);
        if let Some(error) = self.read_error.take() {
            return Err(error);
        }
        let mut doc = Pandoc { meta, blocks };
        if self.kept_html {
            let html = || Format::new("html");
            weavon_ast::walk::walk_inlines_mut(&mut doc, |x| {
                if let Inline::RawInline(b) = x
                    && b.0.as_str() == crate::inline::KEPT_HTML
                {
                    b.0 = html();
                }
            });
            weavon_ast::walk::walk_blocks_mut(&mut doc, |x| {
                if let Block::RawBlock(b) = x
                    && b.0.as_str() == crate::inline::KEPT_HTML
                {
                    b.0 = html();
                }
            });
        }
        if self.ext(Extension::XBlockRefs) {
            (self.cold.anchor_block_refs)(&mut doc);
        }
        if self.has_escaped_period && self.ext(Extension::Smart) {
            let mark = format!("{}.", crate::inline::ESCAPED_PERIOD);
            weavon_ast::walk::walk_inlines_mut(&mut doc, |x| {
                // The character test is fast and rejects almost each string.
                if let Inline::Str(s) = x
                    && s.contains(crate::inline::ESCAPED_PERIOD)
                    && s.contains(&mark)
                {
                    *s = Text::new(s.replace(&mark, "."));
                }
            });
        }
        Ok(doc)
    }

    pub fn take_ln_buf(&mut self) -> Vec<Ln> {
        self.ln_buffers.pop().unwrap_or_default()
    }

    pub fn put_ln_buf(&mut self, mut buf: Vec<Ln>) {
        buf.clear();
        self.ln_buffers.push(buf);
    }

    /// Parses lines into blocks.
    pub fn blocks(&mut self, lines: &[Ln]) -> Result<Vec<Block>> {
        self.blocks_open(lines, false)
    }

    /// Parses lines into blocks. With `end_blank`, the end of the lines
    /// counts as a blank line, so a last paragraph is a `Para`.
    pub fn blocks_open(&mut self, lines: &[Ln], end_blank: bool) -> Result<Vec<Block>> {
        let saved = std::mem::replace(&mut self.end_blank, end_blank);
        let result = self.blocks_limited(lines);
        self.end_blank = saved;
        result
    }

    /// Parses lines into blocks for a YAML metadata string. When
    /// `no_final_newline` is `true`, the last line has no trailing line break.
    pub fn blocks_sub(&mut self, lines: &[Ln], no_final_newline: bool) -> Result<Vec<Block>> {
        let saved_end = std::mem::replace(&mut self.end_blank, false);
        let saved_no_nl = std::mem::replace(&mut self.no_final_newline, no_final_newline);
        let result = self.blocks_limited_inner(lines);
        self.no_final_newline = saved_no_nl;
        self.end_blank = saved_end;
        result
    }

    pub fn blocks_limited(&mut self, lines: &[Ln]) -> Result<Vec<Block>> {
        // A nested container (block quote, list item, fenced div) parses its
        // own lines with a normal trailing line break.
        let saved_no_nl = std::mem::replace(&mut self.no_final_newline, false);
        let result = self.blocks_limited_inner(lines);
        self.no_final_newline = saved_no_nl;
        result
    }

    pub fn blocks_limited_inner(&mut self, lines: &[Ln]) -> Result<Vec<Block>> {
        // Only this loop gobbles: a container inside it starts at zero again.
        let gobble = std::mem::take(&mut self.gobble);
        if self.depth >= self.max_depth {
            let text: Vec<&str> = lines.iter().map(|l| l.t()).collect();
            let text = text.join("\n");
            if blank(&text) {
                return Ok(Vec::new());
            }
            return Ok(vec![Block::Para(vec![Inline::Str(Text::new(
                text.trim_matches(SPACE),
            ))])]);
        }
        self.depth += 1;
        let result = self.blocks_inner(lines, gobble);
        self.depth -= 1;
        result
    }

    /// Parses lines into blocks. Each block can start after up to `gobble` spaces.
    pub fn blocks_inner(&mut self, lines: &[Ln], gobble: usize) -> Result<Vec<Block>> {
        let mut fences = self.fence_memo(lines);
        self.token_scopes.push(fences.tokens.clone());
        let line = self.source_line;
        let result = self.blocks_in_scope(lines, gobble, &mut fences);
        self.source_line = line;
        self.token_scopes.pop();
        result
    }

    pub fn blocks_in_scope(
        &mut self,
        lines: &[Ln],
        gobble: usize,
        fences: &mut FenceMemo,
    ) -> Result<Vec<Block>> {
        // Most nested containers (list items, quotes, definitions, notes) hold
        // a single block; starting at capacity 1 avoids allocating 4 * 144 = 576
        // bytes for every 1-block container.
        let mut out = if self.depth == 1 && self.tracking_top {
            Vec::with_capacity((lines.len() / 5).max(16))
        } else if lines.len() <= 4 {
            Vec::with_capacity(1)
        } else {
            Vec::new()
        };
        let mut i = 0;
        while i < lines.len() && self.can_read() {
            crate::step(1);
            let Some(line) = lines.get(i) else { break };
            if line.is_blank() {
                i += 1;
                continue;
            }
            // The content of a list item or a block quote on a line that
            // lost spaces keeps that count (oracle: `<section>`, `  - <div>`
            // reports column 3).
            let shift = match self.gobbled {
                (src, _, n, shift) if gobble == 0 && src == line.src_id() && n == line.n => shift,
                _ => line.indent().min(gobble),
            };
            self.gobbled = (line.src_id(), line.text_start(), line.n, shift);
            line.gobble(gobble);
            let prev_blank = i == 0 || lines.get(i - 1).is_some_and(|l| l.is_blank());
            fences.tokens.skip_to(lines, i);
            let before = if self.has_spans {
                (self.cold.span_before_block)(self, &out, line)
            } else {
                None
            };
            let track_this = self.depth == 1 && self.tracking_top;
            let mark_out = out.len();
            let mark_pending_inlines = self.pending_inlines.len();
            let mark_pending_headers = self.pending_headers.len();
            let mark_phase2_extra = self.phase2_extra;
            let used = self.block_at(lines, i, prev_blank, fences, &mut out)?;
            if track_this && out.len() > mark_out {
                let headers_grew = self.pending_headers.len() > mark_pending_headers;
                if headers_grew {
                    self.top_header_blocks.extend(mark_out..out.len());
                }
                if headers_grew
                    || self.pending_inlines.len() > mark_pending_inlines
                    || self.phase2_extra > mark_phase2_extra
                {
                    self.top_resolve_blocks.extend(mark_out..out.len());
                }
            }
            if let Some((count, mark, start)) = before {
                (self.cold.span_record_block)(
                    self,
                    lines.get(i..i + used.max(1)).unwrap_or(&[]),
                    &out,
                    count,
                    mark,
                    start,
                );
            }
            i += used.max(1);
        }
        Ok(out)
    }

    pub fn block_at(
        &mut self,
        lines: &[Ln],
        i: usize,
        prev_blank: bool,
        fences: &mut FenceMemo,
        out: &mut Vec<Block>,
    ) -> Result<usize> {
        let armed = std::mem::replace(&mut self.rest, RestHandoff::Off) == RestHandoff::Armed;
        let rest = lines.get(i..).unwrap_or(&[]);
        let Some(line) = rest.first() else {
            return Ok(1);
        };
        if line.n != 0 {
            self.source_line = line.n;
        }
        let s = line.t();
        let ind = line.indent();
        let first_byte = s.as_bytes().get(ind).copied().unwrap_or(0);
        let b1 = rest
            .get(1)
            .and_then(|l| l.t().as_bytes().get(l.indent()).copied())
            .unwrap_or(0);
        if self.no_final_newline && i + 1 == lines.len() && self.needs_line_end(s) {
            return self.paragraph(lines, i, fences, out);
        }
        if matches!(first_byte, b'`' | b'~')
            && let Some(n) = self.fenced_code(rest, i, fences, out)
        {
            return Ok(n);
        }
        if prev_blank
            && first_byte == b'-'
            && self.ext(Extension::YamlMetadataBlock)
            && let Some(n) = (self.cold.yaml_block)(self, rest)?
        {
            return Ok(n);
        }
        if self.ext(Extension::LiterateHaskell)
            && let Some(n) = (self.cold.literate_code)(self, rest, out)
        {
            return Ok(n);
        }
        if matches!(first_byte, b'*' | b'+' | b'-')
            && let Some(n) = self.list(rest, true, out)?
        {
            return Ok(n);
        }
        if armed {
            self.rest = RestHandoff::Html;
        }
        if first_byte == b'<' || armed {
            let html = (self.cold.html_block)(self, rest, out);
            if self.rest == RestHandoff::Html {
                self.rest = RestHandoff::Off;
            }
            if let Some(n) = html? {
                return Ok(n);
            }
        }
        if first_byte == b':'
            && let Some(n) = (self.cold.fenced_div)(self, rest, out)?
        {
            return Ok(n);
        }
        if first_byte == b'#'
            && let Some((_, content)) = self.atx(s)
            && self.ext(Extension::RawHtml)
            && self.ext(Extension::MarkdownInHtmlBlocks)
            && (self.cold.is_block_tag)(content)
            && let Some(offset) = s.find('<')
            && let Some(n) = (self.cold.paragraph_before_tag)(self, rest, s, offset, out)?
        {
            return Ok(n);
        }
        if (first_byte == b'#' || matches!(b1, b'=' | b'-'))
            && let Some(n) = self.header(lines, i, fences, out)
        {
            return Ok(n);
        }
        if (matches!(first_byte, b'+' | b'-' | b':' | b'T' | b't')
            || matches!(b1, b'-' | b'|' | b':' | b'+'))
            && let Some(n) = self.table(rest, out)
        {
            return Ok(n);
        }
        if first_byte == b'|'
            && let Some(n) = (self.cold.line_block)(self, rest, out)
        {
            return Ok(n);
        }
        if ind >= 4 {
            return Ok(self.indented_code(rest, out));
        }
        if first_byte == b'\\'
            && let Some(n) = (self.cold.raw_tex_block)(self, rest, out)?
        {
            return Ok(n);
        }
        if first_byte == b'>'
            && let Some(n) = self.block_quote(rest, out)?
        {
            return Ok(n);
        }
        if matches!(first_byte, b'*' | b'-' | b'_') && is_hrule(s) {
            out.push(Block::HorizontalRule);
            return Ok(1);
        }
        if may_start_ordered_list(s.as_bytes(), ind, first_byte)
            && let Some(n) = self.list(rest, false, out)?
        {
            return Ok(n);
        }
        if self.ext(Extension::DefinitionLists)
            && (matches!(b1, b':' | b'~')
                || (b1 == 0
                    && rest.get(1).is_some_and(Ln::is_blank)
                    && rest.get(2).is_some_and(|l| {
                        matches!(l.t().as_bytes().get(l.indent()), Some(b':' | b'~'))
                    })))
            && let Some(n) = (self.cold.definition_list)(self, rest, out)?
        {
            return Ok(n);
        }
        if first_byte == b'[' {
            if let Some(n) = self.note_definition(rest)? {
                return Ok(n);
            }
            if let Some(n) = self.reference(rest) {
                return Ok(n);
            }
        }
        if first_byte == b'*'
            && let Some(n) = (self.cold.abbreviation)(self, rest)
        {
            return Ok(n);
        }
        self.paragraph(lines, i, fences, out)
    }

    pub fn interrupts(&self, s: &str) -> ParagraphBoundary {
        let bytes = s.as_bytes();
        let mut idx = 0;
        while idx < bytes.len() && matches!(bytes[idx], b' ' | b'\t' | b'\n' | b'\r') {
            idx += 1;
        }
        let first = bytes.get(idx).copied().unwrap_or(0);
        if !self.in_list
            && !self.ext(Extension::ListsWithoutPrecedingBlankline)
            && !matches!(first, b'>' | b':' | b'#' | b'<')
        {
            return ParagraphBoundary::Continue;
        }
        if first == b'>' && !self.ext(Extension::BlankBeforeBlockquote) {
            return ParagraphBoundary::Paragraph;
        }
        if first == b':'
            && self.in_fenced_div
            && div_fence(s)
                .is_some_and(|(_, rest)| rest.trim_end_matches(':').trim_matches(SPACE).is_empty())
        {
            return ParagraphBoundary::Paragraph;
        }
        if first == b'#' {
            if !self.in_list
                && !self.ext(Extension::BlankBeforeHeader)
                && s.starts_with("#.")
                && self.marker(s, None).is_some()
            {
                return ParagraphBoundary::Plain;
            }
            if !self.ext(Extension::BlankBeforeHeader) && self.atx(s).is_some() {
                return ParagraphBoundary::Paragraph;
            }
        }
        if first == b'<' && self.html_interrupts(s) {
            return ParagraphBoundary::Plain;
        }
        // A list marker ends a paragraph of an item. The list makes it a
        // `Para` when the list is loose.
        if self.in_list && self.list_marker_line(s, false) {
            return ParagraphBoundary::Plain;
        }
        // In a list item, a definition marker ends the paragraph, also with
        // `definition_lists` off. With no term before it, the marker line is
        // then a paragraph of its own.
        if self.in_list && matches!(first, b':' | b'~') && self.def_marker(s).is_some() {
            return ParagraphBoundary::Plain;
        }
        // The marker forms of `fancy_lists` end the paragraph also when
        // that extension is off.
        if self.ext(Extension::ListsWithoutPrecedingBlankline) && self.list_marker_line(s, true) {
            return ParagraphBoundary::Paragraph;
        }
        ParagraphBoundary::Continue
    }

    /// Tells whether the line `s` starts a block that needs a line break at
    /// the end of the line: a list item, an ATX heading, a line block or a
    /// horizontal rule.
    pub fn needs_line_end(&self, s: &str) -> bool {
        let item = self.list_marker_line(s, false);
        let line_block = self.ext(Extension::LineBlocks) && (s == "|" || s.starts_with("| "));
        item || self.atx(s).is_some() || line_block || is_hrule(s)
    }

    /// Tells whether a line without a quote marker ends a block quote. A
    /// heading, a list marker or a definition marker that can end a
    /// paragraph does; a block tag does not.
    fn ends_lazy_quote(&self, s: &str) -> bool {
        (!self.ext(Extension::BlankBeforeHeader) && self.atx(s).is_some())
            || (self.ext(Extension::ListsWithoutPrecedingBlankline)
                && self.list_marker_line(s, true))
    }

    fn list_marker_line(&self, s: &str, definitions: bool) -> bool {
        indent(s) <= 3
            && !is_hrule(s)
            && (self.marker(s, None).is_some()
                || self.foreign_marker(s)
                || (definitions && self.def_marker(s).is_some()))
    }

    /// Tells whether a block tag ends a paragraph. Its indentation does not
    /// matter. With neither `markdown_in_html_blocks` nor
    /// `markdown_attribute`, a tag is text of the paragraph.
    fn html_interrupts(&self, s: &str) -> bool {
        self.ext(Extension::RawHtml)
            && (self.ext(Extension::MarkdownInHtmlBlocks) || self.ext(Extension::MarkdownAttribute))
            && (self.cold.is_mid_line_block_tag)(s.trim_start_matches(SPACE))
    }

    /// Tells whether a bracket opened on some line in `at..at + m` closes at
    /// or after `at + m` before the paragraph ends, skipping literal inline
    /// tokens via `TokenIndex`. Results are cached per non-blank region on the
    /// shared `Tokens` handle (so nested unclosed containers never rescan), and
    /// both `is_tainted` and `cursor` advance monotonically in amortized O(1)
    /// time without binary searches.
    fn bracket_spans_at(
        &mut self,
        all: &[Ln],
        at: usize,
        m: usize,
        rules: TokenRules,
        fences: &mut FenceMemo,
        cursor: &mut Option<(usize, usize)>,
    ) -> bool {
        let offset = fences.tokens.offset;
        let view_at = offset + at;
        let view_end = offset + all.len();
        let target = view_at + m;

        let check_region = |region: &BracketRegion, cursor: &mut Option<(usize, usize)>| -> bool {
            if region.max_close.is_empty() {
                return false;
            }
            let (next_line, max_close) = cursor.get_or_insert((view_at, 0));
            while *next_line < target {
                if let Some(&c) = region.max_close.get(*next_line - region.start) {
                    *max_close = (*max_close).max(c);
                }
                *next_line += 1;
                crate::step(1);
            }
            *max_close >= target
        };

        // First try the local closed-container fallback if already populated.
        if let Some(local) = fences.local_brackets.as_mut()
            && local.covers(view_at, view_end) == Some(true)
        {
            return check_region(local, cursor);
        }

        // Next try the shared `Tokens` bracket cache (keeps up to 16 active
        // regions so alternating multi-line token parities never ping-pong).
        let shared = Rc::clone(fences.tokens.ensure_brackets());
        let mut preserve_outer = false;
        {
            let mut regions = shared.borrow_mut();
            for region in regions.iter_mut() {
                match region.covers(view_at, view_end) {
                    Some(true) => return check_region(region, cursor),
                    Some(false) => {}
                    None => {
                        if region.end > view_end && view_at >= region.start && view_at < region.end
                        {
                            preserve_outer = true;
                        }
                    }
                }
            }
        }

        let region = fences.tokens.bracket_region(all, at, rules);
        *cursor = None;
        let result = check_region(&region, cursor);
        if preserve_outer {
            fences.local_brackets = Some(region);
        } else {
            let mut regions = shared.borrow_mut();
            regions.retain(|r| r.end > view_at);
            if regions.len() >= 16 {
                regions.remove(0);
            }
            regions.push(region);
        }
        result
    }

    /// Parses a paragraph at line `at` of `all`, the slice of `fences`.
    pub fn paragraph(
        &mut self,
        all: &[Ln],
        at: usize,
        fences: &mut FenceMemo,
        out: &mut Vec<Block>,
    ) -> Result<usize> {
        let lines = all.get(at..).unwrap_or(&[]);
        let mut j = 1;
        let mut boundary = ParagraphBoundary::Continue;
        // The paragraph text ends at the first line with a block tag after
        // text, so that the text after the tag is not read again.
        let find_tag = |p: &Self, line: &Ln| -> Option<usize> {
            if line.has_lt() || line.has_bslash() {
                (p.cold.inline_block_tag)(p, line.t())
            } else {
                None
            }
        };
        let first_tag = lines.first().and_then(|l| find_tag(self, l));
        let mut tagged = first_tag.is_some();
        // The first line of the text that has no open comment yet.
        let mut scan_from = 0;
        let rules = self.token_rules(false);
        let mut covered = if lines.first().is_some_and(Ln::has_token_start) {
            fences.tokens.reach(all, at, rules) - at
        } else {
            0
        };
        // Tracks whether any line so far contains `[`, and a monotonic cursor
        // over the cached matched bracket pairs of this paragraph region.
        let mut saw_bracket = lines.first().is_some_and(Ln::has_lbracket);
        let mut para_flags = lines.first().map_or(0, Ln::flags);
        let mut bracket_cursor: Option<(usize, usize)> = None;
        let mut any_line_tagged = tagged;
        let mut ever_inside = false;
        // A tag in a bracket that closes on a later line does not end the
        // text: the tag search of the whole text skips the bracket.
        tagged = tagged
            && !(saw_bracket
                && self.bracket_spans_at(all, at, 1, rules, fences, &mut bracket_cursor));
        while let Some(line) = lines.get(j).filter(|_| !tagged) {
            crate::step(1);
            let inside = j <= covered;
            ever_inside |= inside;
            if line.is_blank() && !inside {
                // A comment or a processing instruction that is open at the
                // blank line continues the paragraph to the line of its end.
                if (para_flags & LN_HAS_LT) != 0
                    && let Some(m) = (self.cold.open_raw_end)(self, lines, scan_from..j, at, fences)
                {
                    scan_from = m;
                    para_flags |= LN_HAS_LT | LN_HAS_BSLASH | LN_HAS_EAGER_BLOCKER;
                    tagged = lines.get(m).is_some_and(|l| find_tag(self, l).is_some());
                    any_line_tagged |= tagged;
                    j = m + 1;
                    continue;
                }
                // So does a TeX environment that is open there.
                if (para_flags & LN_HAS_BSLASH) != 0
                    && let Some(m) = (self.cold.open_tex_end)(self, lines, scan_from..j)
                {
                    scan_from = m;
                    para_flags |= LN_HAS_LT | LN_HAS_BSLASH | LN_HAS_EAGER_BLOCKER;
                    j = m + 1;
                    continue;
                }
                boundary = ParagraphBoundary::Paragraph;
                break;
            }
            // Only a backtick fence with no space before it ends a paragraph.
            // A tilde fence or an indented fence is text of the paragraph,
            // and so is a fence line that closes a code span of the text.
            if !inside
                && line.t().starts_with('`')
                && self
                    .fenced_code(
                        lines.get(j..).unwrap_or(&[]),
                        at + j,
                        fences,
                        &mut Vec::new(),
                    )
                    .is_some()
            {
                boundary = ParagraphBoundary::Paragraph;
                break;
            }
            if !inside
                && !(self.no_final_newline
                    && at + j + 1 == all.len()
                    && self.needs_line_end(line.t()))
            {
                boundary = self.interrupts(line.t());
                // The inline parse reads a bracket with a closer on a later
                // line as one span, so a block tag in it is text (oracle:
                // `a [`, `<section>`, `]` gives one paragraph).
                if boundary == ParagraphBoundary::Plain
                    && self.html_interrupts(line.t())
                    && saw_bracket
                    && self.bracket_spans_at(all, at, j, rules, fences, &mut bracket_cursor)
                {
                    boundary = ParagraphBoundary::Continue;
                }
                if boundary != ParagraphBoundary::Continue {
                    break;
                }
            }
            para_flags |= line.flags();
            saw_bracket |= line.has_lbracket();
            let line_has_tag = !inside && find_tag(self, line).is_some();
            any_line_tagged |= line_has_tag;
            tagged = line_has_tag
                && !(saw_bracket
                    && self.bracket_spans_at(all, at, j + 1, rules, fences, &mut bracket_cursor));
            if !inside && line.has_token_start() {
                covered = fences.tokens.reach(all, at + j, rules) - at;
            }
            j += 1;
        }
        let para_lines = lines.get(..j).unwrap_or(&[]);
        let is_last_no_nl = self.no_final_newline && at + j == all.len();
        let trailing_space_break = (self.in_list
            && boundary == ParagraphBoundary::Continue
            && at + j == all.len()
            && !is_last_no_nl)
            || (boundary == ParagraphBoundary::Plain
                && lines.get(j).is_some_and(|l| self.html_interrupts(l.t())));
        // The inline parse of the text, now or after all blocks, maps the
        // spans of its inlines with this map.
        if self.has_spans {
            (self.cold.span_expect_para)(self, para_lines);
        }
        let may_have_tag = (para_flags & (LN_HAS_LT | LN_HAS_BSLASH)) != 0;
        let may_block_eager = (para_flags & LN_HAS_EAGER_BLOCKER) != 0;
        // Skip redundant whole-paragraph `inline_block_tag` call when single-line
        // already checked `first_tag`, or multi-line has no `\`, was never inside
        // a multiline token, had no line tag, no continuation line starting with `<`,
        // and no line with an unclosed `<`.
        let skip_whole_tag = !may_have_tag
            || (para_lines.len() == 1 && first_tag.is_none())
            || (!any_line_tagged
                && !ever_inside
                && (para_flags & LN_HAS_BSLASH) == 0
                && !para_lines[1..]
                    .iter()
                    .any(|l| l.t().as_bytes().get(l.indent()) == Some(&b'<'))
                && para_lines.iter().all(|l| {
                    if !l.has_lt() {
                        return true;
                    }
                    let b = l.t().as_bytes();
                    match b.iter().rposition(|&c| c == b'<') {
                        Some(lt) => b[lt + 1..].contains(&b'>'),
                        None => true,
                    }
                }));
        let inlines = if let Some((src, raw_start, raw_end)) = contiguous_lines_span(para_lines) {
            let text = src.get(raw_start..raw_end).unwrap_or("");
            let tag_pos = if skip_whole_tag {
                None
            } else if para_lines.len() == 1 {
                first_tag
            } else {
                (self.cold.inline_block_tag)(self, text)
            };
            if let Some(k) = tag_pos
                && let Some(n) = (self.cold.paragraph_before_tag)(self, lines, text, k, out)?
            {
                return Ok(n);
            }
            let prev_no_nl = std::mem::replace(&mut self.no_trailing_newline, is_last_no_nl);
            let prev_sp_brk =
                std::mem::replace(&mut self.trailing_space_break, trailing_space_break);
            let trimmed = Self::trim_start_space(text);
            let trim_delta = text.len() - trimmed.len();
            let res = self.resolve_or_defer_text(
                trimmed,
                Some((src, raw_start + trim_delta, raw_end)),
                may_block_eager,
            );
            self.trailing_space_break = prev_sp_brk;
            self.no_trailing_newline = prev_no_nl;
            res
        } else {
            // Join into a reusable scratch buffer first so eager multi-line
            // paragraphs (e.g. blockquotes) do not allocate a temporary String.
            let mut scratch = std::mem::take(&mut self.scratch);
            scratch.clear();
            for (idx, line) in para_lines.iter().enumerate() {
                if idx > 0 {
                    scratch.push('\n');
                }
                scratch.push_str(line.t());
            }
            if !skip_whole_tag && let Some(k) = (self.cold.inline_block_tag)(self, &scratch) {
                let owned = scratch.clone();
                self.scratch = scratch;
                if let Some(n) = (self.cold.paragraph_before_tag)(self, lines, &owned, k, out)? {
                    return Ok(n);
                }
                let prev_no_nl = std::mem::replace(&mut self.no_trailing_newline, is_last_no_nl);
                let prev_sp_brk =
                    std::mem::replace(&mut self.trailing_space_break, trailing_space_break);
                let res = self.inline_or_placeholder(Self::trim_start_space(&owned));
                self.trailing_space_break = prev_sp_brk;
                self.no_trailing_newline = prev_no_nl;
                res
            } else {
                let prev_no_nl = std::mem::replace(&mut self.no_trailing_newline, is_last_no_nl);
                let prev_sp_brk =
                    std::mem::replace(&mut self.trailing_space_break, trailing_space_break);
                let trimmed = Self::trim_start_space(&scratch);
                let inlines = self.resolve_or_defer_text(trimmed, None, may_block_eager);
                self.trailing_space_break = prev_sp_brk;
                self.no_trailing_newline = prev_no_nl;
                self.scratch = scratch;
                inlines
            }
        };
        if boundary == ParagraphBoundary::Paragraph
            || (boundary == ParagraphBoundary::Continue && self.end_blank)
        {
            out.push(Block::Para(inlines));
        } else {
            out.push(Block::Plain(inlines));
        }
        // The block tag that ended the paragraph starts an HTML block, also
        // when it is indented by 4 spaces or more.
        if let Some(rest) = lines.get(j..)
            && rest.first().is_some_and(|l| self.html_interrupts(l.t()))
            && let Some(n) = (self.cold.html_block_at)(self, rest, out)?
        {
            return Ok(j + n);
        }
        Ok(j)
    }

    /// Parses `{#id .class key=value}` attributes. The text must be the whole attribute block.
    pub fn parse_attr(&self, text: &str) -> Option<Attr> {
        let (attr, used) = self.attr_prefix(text)?;
        (used == text.len()).then_some(attr)
    }

    /// Parses an attribute block at the start of `text`. Returns it and its
    /// byte length.
    fn attr_prefix(&self, text: &str) -> Option<(Attr, usize)> {
        let all = self.ext(Extension::AllSymbolsEscapable);
        let angles = self.ext(Extension::AngleBracketsEscapable);
        let esc = |b: u8| {
            if all {
                b.is_ascii_punctuation()
            } else {
                b"\\`*_{}[]()>#+-.!".contains(&b) || (angles && b == b'<')
            }
        };
        (self.cold.parse_attributes)(text, &esc)
    }

    /// Parses the text of a heading as Pandoc does in its first pass, which
    /// makes the identifier: no reference link and no note is known yet, so
    /// `[text][ref]` and `[^n]` stay text. The parse changes no state.
    fn first_pass_inlines(&mut self, text: &str) -> Vec<Inline> {
        let refs = std::mem::take(&mut self.refs);
        let header_refs = std::mem::take(&mut self.header_refs);
        let pending_header_refs = std::mem::take(&mut self.pending_header_refs);
        let header_first_bytes = std::mem::replace(&mut self.header_first_bytes, 0);
        let header_has_non_ascii = std::mem::replace(&mut self.header_has_non_ascii, false);
        let header_refs_ready = std::mem::replace(&mut self.header_refs_ready, false);
        let notes = std::mem::take(&mut self.notes);
        let inlines = self.without_effects(|p| p.parse_inlines(text));
        self.refs = refs;
        self.header_refs = header_refs;
        self.pending_header_refs = pending_header_refs;
        self.header_first_bytes = header_first_bytes;
        self.header_has_non_ascii = header_has_non_ascii;
        self.header_refs_ready = header_refs_ready;
        self.notes = notes;
        inlines
    }

    /// Runs `f` and then restores the note number, the used notes, the
    /// messages and the failure counts, so that a parse made only for an
    /// identifier leaves no trace.
    pub fn without_effects<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let note_number = self.note_number;
        let used_notes = self.used_notes.len();
        let log = self.log.len();
        let counts = (
            self.emphasis_failures,
            self.block_tag_cuts,
            self.crossing_closers,
        );
        let out = f(self);
        self.note_number = note_number;
        self.used_notes.truncate(used_notes);
        self.log.truncate(log);
        (
            self.emphasis_failures,
            self.block_tag_cuts,
            self.crossing_closers,
        ) = counts;
        out
    }

    /// Returns the format of an explicit raw element (`{=html}`): a raw HTML
    /// comment that `--strip-comments` keeps takes `KEPT_HTML`.
    pub fn raw_format(&mut self, format: &str, text: &str) -> Format {
        if self.strip_comments && format == "html" && crate::inline::is_one_comment(text) {
            self.kept_html = true;
            Format::new(crate::inline::KEPT_HTML)
        } else {
            Format::new(format)
        }
    }

    /// Runs `f` as `without_effects` does, with `counting` set.
    pub fn count_only<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = std::mem::replace(&mut self.counting, true);
        let out = self.without_effects(f);
        self.counting = saved;
        out
    }
}

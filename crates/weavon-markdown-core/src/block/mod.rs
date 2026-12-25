//! The block phase and the driver of the reader.

use weavon_core::shared::{IntoText, text_from};
mod clock;
pub mod code;
pub mod containers;
mod definitions;
pub mod headings;
mod hooks;
pub mod html_tags;
pub mod lines;
pub mod lists;
mod paragraph;
mod pending;
pub mod references;
pub mod sections;
mod starts;

pub use clock::Clock;
pub use code::fence_open;
pub use containers::{closes_fence, container_content, div_fence};
use definitions::Definition;
pub use definitions::{Definitions, Pending};
pub use headings::is_setext_underline;
pub use hooks::ColdHooks;
pub use html_tags::{
    BLOCK_TAGS, MATH_ENVIRONMENTS, MID_LINE_INLINE_TAGS, NON_INTERRUPTING_TAGS, VOID_TAGS,
    holds_nothing, html_comment_or_pi_len, html_tag_name, is_block_tag_name,
    is_mid_line_block_tag_name, starts_comment_or_pi,
};
pub use lines::{
    FenceMemo, FenceSearch, LN_HAS_BSLASH, LN_HAS_EAGER_BLOCKER, LN_HAS_LT, LN_HAS_PLAIN_BAIL, Ln,
    Tokens, blank, dedent, ends_with_escape, expand_tabs, indent, scan_document_lines,
    trim_end_unescaped, trim_end_unescaped_byte, trim_end_unescaped_space,
};
pub use paragraph::{ParagraphBoundary, ends_with_space_break};
use paragraph::{contiguous_lines_span, has_eager_blocker};
pub use pending::{
    PLACEHOLDER, PendingInline, PendingText, encode_placeholder_index, placeholder_index,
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

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use weavon_ast::{
    Attr, Block, Caption, Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Meta,
    MetaValue, Pandoc, Target, Text,
};
use weavon_core::{
    Error, Extension, Extensions, FormatId, LogMessage, ReaderOptions, Result, SourcePos,
};

use self::sections::{Fork, Section, ThreadExpansions, Threads};
use crate::tokens::{BracketRegion, TokenIndex, TokenRules, View};
use weavon_core::shared::{
    FastIdentifierSet, ascii_auto_identifier_into, auto_identifier, parse_roman_numeral,
};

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
    Shared(Arc<str>, usize, usize),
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
#[derive(Clone)]
pub enum NoteBody {
    Blocks(Vec<Block>),
    PlainLine(Arc<str>, usize, usize),
}

/// Phase-1 metadata for a heading, kept in `Parser::pending` instead
/// of allocating temporary `Attr::attributes` entries on every heading.
pub struct PendingHeader {
    pub level: i64,
    pub line: u32,
    pub raw_text: HeaderRaw,
    pub label: Option<Text>,
    pub has_lbracket: bool,
}

pub(crate) struct InlineCheckpoint {
    note_number: i64,
    used_notes: usize,
    log: usize,
    pub(crate) emphasis_failures: usize,
    block_tag_cuts: usize,
    crossing_closers: usize,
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
    pub abbreviation_ends: Arc<crate::inline::AbbreviationEnds>,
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
    pub defs: Definitions,
    /// The definitions of the document, for a thread of the inline phase.
    shared: Option<Arc<Definitions>>,
    /// `None` outside a thread of the inline phase.
    expansions: Option<ThreadExpansions>,
    /// What this block parser leaves for the inline phase.
    pub pending: Pending,
    pub expansion_left: u64,
    pub deadline: Option<std::time::Instant>,
    /// The cancel token of the context. `can_read` checks it with the deadline.
    pub cancel: Option<weavon_core::CancelToken>,
    /// The largest number of cells of one grid table (`max_table_cells`).
    pub max_table_cells: usize,
    pub read_error: Option<Error>,
    pub deadline_steps: usize,
    pub note_pos: Vec<(Text, SourcePos)>,
    /// The keys of the note references in the order of use. A parse that
    /// Pandoc discards truncates it.
    pub used_notes: Vec<Text>,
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
    pub example_count: i64,
    pub note_number: i64,
    pub in_note: bool,
    /// The bytes that splits of paragraphs at block tags can still read again.
    pub split_budget: usize,
    /// The characters that the note count of the labels of failed images
    /// can still read again.
    pub label_budget: usize,
    /// The bytes of failed citation groups that the reader can still read
    /// again.
    pub failed_cite_budget: usize,
    /// The number of citation groups that the reader now tries.
    pub open_cite_groups: usize,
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
    /// The raw TeX texts that can add folders to the resource path, and
    /// whether the document keeps the text.
    pub graphicspath_texts: Vec<(Text, bool)>,
    /// An escaped period emitted `ESCAPED_PERIOD` under `Smart`, so the final
    /// cleanup walk is needed.
    pub has_escaped_period: bool,
    /// True once raw TeX may have defined a LaTeX macro for `latex_macros`.
    pub has_macros: bool,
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
    /// The line where the input ends, for messages, or 0 when a thread does
    /// not know it. See [`Parser::last_line`].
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
    /// Counter bumped whenever phase-1 creates a `RawBlock("tex")` or grid
    /// table that requires phase-2 processing even without placeholders.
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
    /// The index of the first placeholder that this parser makes.
    pending_base: usize,
    /// The definitions that a thread found, each with the number of messages
    /// before it. `None` in the parser of the document.
    later: Option<Vec<(usize, Text, u32, Definition)>>,
    /// See [`Parser::doubt`].
    doubtful: bool,
    /// See [`Parser::leave_open`].
    open: bool,
    /// The levels of nesting that fit on the stack of a thread.
    thread_depth: usize,
    /// Some text has more levels than `thread_depth`.
    deep: bool,
    /// See [`Parser::note_ordered_tex`].
    ordered_tex: bool,
    /// Some citation took its note number from `note_number`.
    pub numbers_cites: bool,
    /// The number of headings with an identifier.
    finished_headers: usize,
    /// The sections that threads read, the next one last.
    ready: Vec<Section>,
    /// The first line of the next section.
    stop_line: u32,
    /// The line where a thread came to the end of its section.
    stopped_at: u32,
    /// The top-level blocks before the lines that this parser reads next.
    top_blocks: Vec<Block>,
}

/// The characters that Pandoc trims as white space in Markdown. Other
/// Unicode spaces, such as U+00A0, are text.
pub const SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

pub fn is_hrule(s: &str) -> bool {
    let bytes = Parser::trim_space(s).as_bytes();
    crate::step(1);
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !matches!(first, b'*' | b'-' | b'_') || bytes.last() != Some(&first) {
        return false;
    }
    let mut count = 0usize;
    for &b in bytes {
        if b == first {
            count += 1;
        } else if b != b' ' {
            return false;
        }
    }
    count >= 3
}

impl Parser {
    pub fn new(
        options: &ReaderOptions,
        abbreviation_ends: Arc<crate::inline::AbbreviationEnds>,
        source: &str,
        max_depth: usize,
        cold: &'static ColdHooks,
        cold_state: Box<dyn std::any::Any>,
    ) -> Self {
        Self::new_with_tables(
            options,
            (
                crate::inline::build_plain_table(options.extensions),
                crate::inline::build_seq_table(options.extensions),
            ),
            abbreviation_ends,
            source,
            max_depth,
            cold,
            cold_state,
        )
    }

    pub fn new_with_tables(
        options: &ReaderOptions,
        (plain_table, seq_table): ([u8; 256], [u8; 256]),
        abbreviation_ends: Arc<crate::inline::AbbreviationEnds>,
        source: &str,
        max_depth: usize,
        cold: &'static ColdHooks,
        cold_state: Box<dyn std::any::Any>,
    ) -> Self {
        Parser {
            cold,
            cold_state,
            has_spans: false,
            inline_sink: None,
            exts: options.extensions,
            plain_table,
            seq_table,
            abbreviation_ends,
            columns: usize::try_from(options.columns).unwrap_or(72),
            tab_stop: usize::try_from(options.tab_stop).unwrap_or(4).clamp(1, 256),
            indented_code_classes: options.indented_code_classes.clone(),
            source: text_from(source),
            source_lines: Vec::new(),
            source_line: 1,
            inline_directory: Text::default(),
            max_depth,
            depth: 0,
            log: Vec::new(),
            defs: Definitions::default(),
            shared: None,
            expansions: None,
            pending: Pending::default(),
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
            example_count: 0,
            note_number: 0,
            in_note: false,
            inline_cells: false,
            strip_comments: options.strip_comments,
            kept_html: false,
            graphicspath_texts: Vec::new(),
            has_escaped_period: false,
            has_macros: false,
            markdown_inside: false,
            in_fenced_div: false,
            split_budget: 0,
            label_budget: 0,
            failed_cite_budget: 0,
            open_cite_groups: 0,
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
            phase2_extra: 0,
            top_header_blocks: Vec::new(),
            top_resolve_blocks: Vec::new(),
            tracking_top: false,
            ln_buffers: Vec::new(),
            track_spans: false,
            pending_base: 0,
            later: None,
            doubtful: false,
            open: false,
            thread_depth: sections::THREAD_DEPTH,
            deep: false,
            ordered_tex: false,
            numbers_cites: false,
            finished_headers: 0,
            ready: Vec::new(),
            stop_line: u32::MAX,
            stopped_at: 0,
            top_blocks: Vec::new(),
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
                .push((line, source_directory(&source.name).into_text()));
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
        if self
            .expansions
            .as_mut()
            .is_none_or(|expansions| expansions.take(bytes))
            && let Some(left) = self.expansion_left.checked_sub(bytes)
        {
            self.expansion_left = left;
            return true;
        }
        self.fail(Error::App(
            "Markdown references exceed the expansion limit.".into_text(),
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

    /// Stops the read with an error. `can_read` then returns `false`.
    pub fn fail(&mut self, error: Error) {
        if self.read_error.is_none() {
            self.read_error = Some(error);
        }
    }

    /// Parses a whole document. More than one thread can read a long text,
    /// each with parsers from `fork`.
    pub fn parse_document(&mut self, text: &str, fork: &Fork<'_>) -> Result<Pandoc> {
        self.check_now()?;
        if let Some(threads) = Threads::new(self, text.len(), fork)
            && let Some((parser, doc)) = threads.read(text)
        {
            *self = parser;
            return doc;
        }
        self.start_document(text.len());
        let blocks = self.read_lines(text, 1, true)?;
        self.finish_document(blocks, None)
    }

    fn check_now(&mut self) -> Result<()> {
        if !self.can_read_now()
            && let Some(error) = self.read_error.take()
        {
            return Err(error);
        }
        Ok(())
    }

    fn start_document(&mut self, len: usize) {
        self.split_budget = len.saturating_mul(4).saturating_add(4096);
        self.label_budget = len.saturating_add(4096);
        self.failed_cite_budget = len.saturating_mul(8).saturating_add(4096);
    }

    /// Reads the top-level blocks of `text`, which starts on line `first`
    /// of the document and ends with it when `to_end` is set.
    fn read_lines(&mut self, text: &str, first: u32, to_end: bool) -> Result<Vec<Block>> {
        self.check_now()?;
        let tab_stop = self.tab_stop;
        let body = text.strip_suffix('\n').unwrap_or(text);
        let mut lines = self.take_ln_buf();
        let want = body.len() / 24 + 16;
        if lines.capacity() < want {
            lines.reserve(want - lines.len());
        }
        if !text.is_empty() {
            let doc_src: Arc<str> = Arc::from(body);
            if self.track_spans {
                self.has_spans = true;
                (self.cold.span_init)(self, Arc::clone(&doc_src));
            }
            if !scan_document_lines(&doc_src, tab_stop, first, &mut lines, || self.can_read())
                && let Some(error) = self.read_error.take()
            {
                return Err(error);
            }
        }
        if to_end {
            self.end_document(&mut lines, first);
        } else {
            lines.push(Ln::past());
            self.end_line = 0;
        }
        let mut start = 0;
        if first == 1 {
            if self.ext(Extension::PandocTitleBlock) {
                start = (self.cold.title_block)(self, &lines);
            }
            if start == 0 && self.ext(Extension::MmdTitleBlock) {
                start = (self.cold.mmd_title_block)(self, &lines);
            }
        }
        self.tracking_top = true;
        let blocks = self.blocks(lines.get(start..).unwrap_or(&[]));
        self.tracking_top = false;
        if lines.last().is_some_and(Ln::was_read) {
            self.doubt();
        }
        self.put_ln_buf(lines);
        blocks
    }

    /// Adds the end of the input to `lines`, the last lines of the document
    /// from line `first` on.
    fn end_document(&mut self, lines: &mut Vec<Ln>, first: u32) {
        let line = |index: usize| {
            u32::try_from(index)
                .unwrap_or(u32::MAX)
                .saturating_add(first - 1)
        };
        // Pandoc reports the end of the input 3 lines after the last
        // non-empty line, or 2 lines after the last line when that is later
        // (oracle probes with an unclosed div and blank lines at the end: a
        // line of spaces counts as non-empty).
        let content = lines
            .iter()
            .rposition(|l| !l.t().is_empty())
            .map_or(0, |k| k + 1);
        let count = line(lines.len());
        self.end_line = line(content).saturating_add(3).max(count.saturating_add(2));
        let empty1 = lines.last().map_or_else(
            || Ln::new("", count.saturating_add(1)),
            |l| l.as_empty_with_n(count.saturating_add(1)),
        );
        let empty2 = empty1.as_empty_with_n(count.saturating_add(2));
        lines.push(empty1);
        lines.push(empty2);
    }

    /// Reads the inlines of `blocks`, the blocks of the whole document.
    fn finish_document(
        &mut self,
        mut blocks: Vec<Block>,
        threads: Option<&Threads<'_>>,
    ) -> Result<Pandoc> {
        let pending = std::mem::take(&mut self.pending);
        match self.defs.pending.first_mut() {
            Some(first) => *first = pending,
            None => self.defs.pending.push(pending),
        }
        if self.has_spans {
            (self.cold.span_blocks_done)(self);
        }
        self.check_now()?;
        // The metadata text is read after all references are known, but
        // before the text of the body: its headings, notes and citations
        // count first.
        let mut meta = std::mem::take(&mut self.meta);
        for value in meta.0.values_mut() {
            self.assign_meta_header_ids(value);
        }
        let top_headers = std::mem::take(&mut self.top_header_blocks);
        self.assign_top_header_ids(&mut blocks, &top_headers);
        for value in meta.0.values_mut() {
            self.resolve_meta_in_place(value);
        }
        self.check_now()?;
        let top_resolve = std::mem::take(&mut self.top_resolve_blocks);
        self.resolve_document(&mut blocks, &top_resolve, threads);
        self.check_now()?;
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
            let mark = weavon_ast::join_text!(crate::inline::ESCAPED_PERIOD, ".");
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
            return Ok(vec![Block::Para(vec![Inline::Str(text_from(
                text.trim_matches(SPACE),
            ))])]);
        }
        let open = self.depth > 0 && lines.last().is_some_and(Ln::is_past);
        if self.stop_if_too_deep(self.depth) || (open && self.leave_open()) {
            return Ok(Vec::new());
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
        let track_this = self.depth == 1 && self.tracking_top;
        let mut out = if track_this {
            let mut out = std::mem::take(&mut self.top_blocks);
            out.reserve((lines.len() / 5).max(16));
            out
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
            if track_this && line.n >= self.stop_line {
                if self.later.is_some() {
                    self.stopped_at = line.n;
                    break;
                }
                if let Some(span) = self.take_section(line.n, &mut out) {
                    i += (span.next_line - line.n) as usize;
                    continue;
                }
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
            let mark_out = out.len();
            let mark_pending_inlines = self.pending.inlines.len();
            let mark_pending_headers = self.pending.headers.len();
            let mark_phase2_extra = self.phase2_extra;
            let used = self.block_at(lines, i, prev_blank, fences, &mut out)?;
            if track_this && out.len() > mark_out {
                let headers_grew = self.pending.headers.len() > mark_pending_headers;
                if headers_grew {
                    self.top_header_blocks.extend(mark_out..out.len());
                }
                if headers_grew
                    || self.pending.inlines.len() > mark_pending_inlines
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
        let first_pass = self.defs.take_first_pass();
        let known = std::mem::replace(&mut self.defs, first_pass);
        let inlines = self.without_effects(|p| p.parse_inlines(text));
        self.defs.examples = std::mem::replace(&mut self.defs, known).examples;
        inlines
    }

    /// Runs `f` and then restores the note number, the used notes, the
    /// messages and the failure counts, so that a parse made only for an
    /// identifier leaves no trace.
    pub fn without_effects<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let checkpoint = self.checkpoint();
        let out = f(self);
        self.restore(checkpoint);
        out
    }

    pub(crate) fn checkpoint(&self) -> InlineCheckpoint {
        InlineCheckpoint {
            note_number: self.note_number,
            used_notes: self.used_notes.len(),
            log: self.log.len(),
            emphasis_failures: self.emphasis_failures,
            block_tag_cuts: self.block_tag_cuts,
            crossing_closers: self.crossing_closers,
        }
    }

    pub(crate) fn restore(&mut self, checkpoint: InlineCheckpoint) {
        self.note_number = checkpoint.note_number;
        self.used_notes.truncate(checkpoint.used_notes);
        self.log.truncate(checkpoint.log);
        self.emphasis_failures = checkpoint.emphasis_failures;
        self.block_tag_cuts = checkpoint.block_tag_cuts;
        self.crossing_closers = checkpoint.crossing_closers;
    }

    /// Returns the format of an explicit raw element (`{=html}`): a raw HTML
    /// comment that `--strip-comments` keeps takes `KEPT_HTML`.
    pub fn raw_format(&mut self, format: &str, text: &str) -> Format {
        if self.strip_comments && format == FormatId::Html && crate::inline::is_one_comment(text) {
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

//! The inline phase: Pandoc's inline grammar for Markdown.

mod delimiters;
mod links;
mod spans;
mod text;

pub use links::{autolink_len, bare_email_len, cite_key, find_cite_key, is_email, split_citations};
pub use text::trim_inlines;
#[cfg(any(test, feature = "test-hooks"))]
pub use text::unescape;
pub use text::{
    AbbreviationEnds, decode_entities, decode_entities_cow, entity_at, is_comment_block,
    is_one_comment, merge, normalize, raw_content, unescape_cow,
};
use text::{SPECIAL_BYTE, drain_merged, join_in_place};

use crate::block::SPACE;
use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use weavon_ast::{
    Attr, Block, Citation, CitationMode, Format, Inline, MathType, QuoteType, Target, Text,
};
use weavon_core::Extension;

use crate::block::{Parser, escape_uri_cow};

pub use weavon_core::shared::{FastHashMap, FastHashSet, FxHasher};
pub type MemoMap = FastHashMap<MemoKey, usize>;

/// The format of a marker inline that the parser removes after merging.
const NOTHING: &str = "\u{0}nothing";

/// The number of characters that the raw TeX of one command can use.
pub const RAW_TEX_WINDOW: usize = 1024;

/// Comes before an escaped period in a `Str`, so that the word before it
/// is no abbreviation: Pandoc joins only a word that holds its period.
/// The end of the read removes it. A noncharacter, so that input text
/// holds it only by a rare mistake.
pub const ESCAPED_PERIOD: char = '\u{fdd0}';

/// The format of a raw HTML comment that `{=html}` gave, with
/// `--strip-comments`: it stays (oracle probes), and the end of the read
/// makes it `html` again.
pub const KEPT_HTML: &str = "\u{0}kept-html";

/// What ends a sequence of inlines.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stop {
    DoubleQuote,
    SingleQuote,
    Strikeout,
    Mark,
}

/// The kind of text that a window parse reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// The text of a block, trimmed at both ends.
    Text,
    /// The text of a link or an image: trimmed, and it ends at a block tag.
    Label,
    /// The text of a bracketed span or an inline note: it keeps its white
    /// space at the ends, and it ends at a block tag.
    Content,
    /// The contents of a native span: it keeps its white space at the ends,
    /// and it ends at a block tag.
    Element,
}

/// A UTF-8 byte window `lo..hi` of one source string. A sub-parse of a label
/// or of span contents reads the buffer of its parent by absolute byte offset,
/// with no copy and no UTF-32 conversion.
#[derive(Clone, Copy)]
pub struct Slice<'s> {
    pub all: &'s str,
    pub lo: usize,
    pub hi: usize,
}

impl<'s> Slice<'s> {
    #[inline]
    pub fn full(all: &'s str) -> Self {
        Slice {
            all,
            lo: 0,
            hi: all.len(),
        }
    }

    /// The end byte offset of the window: positions are absolute.
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.hi
    }

    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.hi <= self.lo
    }

    #[inline(always)]
    pub fn bytes(&self) -> &'s [u8] {
        self.all.as_bytes()
    }

    /// Returns the byte at absolute offset `at` if inside `lo..hi`.
    #[inline(always)]
    pub fn byte(&self, at: usize) -> Option<u8> {
        if at < self.lo || at >= self.hi {
            return None;
        }
        self.all.as_bytes().get(at).copied()
    }

    /// Returns the UTF-8 character starting at absolute byte offset `at`.
    #[inline]
    pub fn char_at(&self, at: usize) -> Option<char> {
        let b = self.byte(at)?;
        if b < 0x80 {
            Some(char::from(b))
        } else {
            self.all.get(at..self.hi)?.chars().next()
        }
    }

    /// Returns the UTF-8 character immediately before absolute byte offset `at`.
    #[inline]
    fn char_before(&self, at: usize) -> Option<char> {
        if at <= self.lo || at > self.hi {
            return None;
        }
        let b = *self.all.as_bytes().get(at - 1)?;
        if b < 0x80 {
            Some(char::from(b))
        } else {
            self.all.get(self.lo..at)?.chars().next_back()
        }
    }

    /// Advances `at` by one Unicode scalar value within the window.
    #[inline]
    pub fn next_pos(&self, at: usize) -> usize {
        match self.byte(at) {
            Some(b) if b < 0x80 => at + 1,
            Some(_) => self
                .all
                .get(at..self.hi)
                .and_then(|s| s.chars().next())
                .map_or(self.hi, |c| at + c.len_utf8()),
            None => at.saturating_add(1).min(self.hi),
        }
    }

    /// Returns the UTF-8 substring for `range` if within `lo..hi` and on
    /// character boundaries.
    #[inline]
    pub fn slice(&self, range: Range<usize>) -> Option<&'s str> {
        if range.start < self.lo || range.end > self.hi || range.start > range.end {
            return None;
        }
        self.all.get(range)
    }

    /// Returns `true` when `pat` starts at absolute byte offset `at` inside the window.
    #[inline]
    pub fn starts_with_at(&self, at: usize, pat: &str) -> bool {
        let end = at.saturating_add(pat.len());
        at >= self.lo && end <= self.hi && self.all.as_bytes().get(at..end) == Some(pat.as_bytes())
    }

    /// Rounds `idx` up to the nearest UTF-8 character boundary within `self.hi`.
    #[inline]
    pub fn ceil_char_boundary(&self, mut idx: usize) -> usize {
        idx = idx.min(self.hi);
        while idx < self.hi && !self.all.is_char_boundary(idx) {
            idx += 1;
        }
        idx
    }
}

pub struct Inl<'p, 's> {
    pub p: &'p mut Parser,
    pub s: Slice<'s>,
    pub i: usize,
    pub in_link: bool,
    /// The kind of text. Each kind but `Window::Text` ends at the first
    /// block tag that the parse reaches.
    pub window: Window,
    pub depth: usize,
    pub ix: Index,
    /// The number of open superscripts and subscripts.
    pub scripts: usize,
    /// A position where the text before it does not tell whether a word
    /// ends there, and the answer: the end of an emphasis ends a word, the
    /// end of a short script or of a raw TeX command does not (oracle:
    /// `*a*_b_` keeps the underscores, `\foo_b_` gives an emphasis).
    pub word_end: (usize, bool),
    /// The innermost quotation determines which quote can open next.
    pub quote: Option<QuoteType>,
    /// The shared result buffer of emphasis attempts.
    buf: Vec<Inline>,
    /// An empty list with capacity that `inline_into_buffer` reuses, so
    /// that each inline does not make a new list.
    spare: Vec<Inline>,
    /// The current closing sequence and its inline depth.
    sequence: Option<(MemoKey, usize)>,
    /// The most recent successful contents of each nested quote type.
    quote_suffixes: [Option<(MemoKey, usize)>; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InlineDestination {
    Result,
    EmphasisBuffer,
}

/// A construct whose failure the memo keeps.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Construct {
    /// An emphasis opener: the delimiter and the length of its run.
    Emphasis(char, usize),
    /// A quote, script, strikeout or mark opener, by its stop.
    Opener(Stop),
    /// The contents of a delimited sequence from a position, by its stop.
    Contents(Stop),
}

/// The memo key: the construct, its start, and the context flags
/// (`Inl::memo_flags`). The text and the extensions are fixed for one `Inl`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct MemoKey {
    pub at: usize,
    construct: Construct,
    flags: u8,
}

/// A character class that `find` searches for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Find {
    Char(char),
    /// A `'` that can close a single quote.
    QuoteCloser,
    /// An unescaped dollar or percent sign.
    MathBoundary,
    /// An unescaped TeX group delimiter.
    MathBrace,
    /// Unescaped space or newline in a script.
    ScriptSpace,
    /// Two `$` characters.
    DoubleDollar,
    /// A blank line inside the text.
    BlankLine,
    /// Two `~` characters.
    DoubleTilde,
    /// Two `=` characters.
    DoubleEquals,
    /// A character with an even number of backslashes before it.
    Unescaped(char),
    /// A white-space character.
    Space,
    /// A run of the emphasis delimiter that can close an emphasis.
    Ender(char, usize),
}

/// Shared lookup tables with a dirty flag so untouched parses reset in O(1).
#[derive(Default)]
pub struct TablesCell(RefCell<Tables>);

impl TablesCell {
    #[inline(always)]
    pub fn borrow(&self) -> std::cell::Ref<'_, Tables> {
        self.0.borrow()
    }

    #[inline(always)]
    pub fn borrow_mut(&self) -> std::cell::RefMut<'_, Tables> {
        let mut t = self.0.borrow_mut();
        t.dirty = true;
        t
    }

    #[inline(always)]
    fn reset(&self) {
        let mut t = self.0.borrow_mut();
        if t.dirty {
            t.reset();
        }
    }
}

/// The memo of one parse, and the lookup tables that it shares with the
/// sub-parses of windows of its buffer.
#[derive(Default)]
pub struct Index {
    pub tables: Rc<TablesCell>,
    /// The memo of failed attempts, with the largest depth of a failure.
    /// A failure holds at each depth that is not larger. If the depth limit
    /// did not stop a parse inside the attempt, a smaller depth gives the
    /// same parse. If it did, the input is deeper than the limit, and the
    /// result stays limited in this way so that the time stays linear.
    memo: MemoMap,
}

/// Fixed-slot count for `Tables::finds_fast`.
const FAST_FIND_SLOTS: usize = 28;

#[inline]
fn find_slot(kind: Find) -> Option<usize> {
    Some(match kind {
        Find::Char('@') => 0,
        Find::Char('^') => 1,
        Find::Char('}') => 2,
        Find::Char('>') => 3,
        Find::Char('<') => 4,
        Find::Char('"') => 5,
        Find::Char('\'') => 6,
        Find::Char(']') => 7,
        Find::Char('[') => 8,
        Find::Char('\n') => 9,
        Find::Unescaped('"') => 10,
        Find::Unescaped('\'') => 11,
        Find::Unescaped('~') => 12,
        Find::Unescaped('^') => 13,
        Find::Unescaped('[') => 14,
        Find::QuoteCloser => 15,
        Find::MathBoundary => 16,
        Find::MathBrace => 17,
        Find::ScriptSpace => 18,
        Find::DoubleDollar => 19,
        Find::BlankLine => 20,
        Find::DoubleTilde => 21,
        Find::DoubleEquals => 22,
        Find::Space => 23,
        Find::Ender('*', 1) => 24,
        Find::Ender('*', 2) => 25,
        Find::Ender('_', 1) => 26,
        Find::Ender('_', 2) => 27,
        _ => return None,
    })
}

/// Lazily built lookup tables over the whole buffer, so that a failed opener
/// does not scan the rest of the text again. A sub-parse window starts after
/// a `[` or a `>` and ends before the matching `]` or `<`, so a match that
/// the tables give inside the window is a match of the window text too; a
/// match past the end of the window is no match.
#[derive(Default)]
pub struct Tables {
    /// True once any field has been populated since the last reset.
    dirty: bool,
    /// For each `[`, the byte index of its `]`, or `u32::MAX`.
    brackets: Vec<u32>,
    brackets_ready: bool,
    /// Start byte offsets of maximal backtick runs of lengths 1..=4.
    code_runs_small: [Vec<usize>; 4],
    /// Start byte offsets of maximal backtick runs of length > 4.
    code_runs_large: FastHashMap<usize, Vec<usize>>,
    code_runs_ready: bool,
    /// Bitmask of valid slots in `finds_fast` (cleared in O(1) on reset).
    finds_valid: u32,
    /// Fixed-slot cache for all hot `Find` variants (zero hashing).
    finds_fast: [(usize, Option<usize>); FAST_FIND_SLOTS],
    /// Fallback map for rare `Find` variants (e.g. `Ender(_, 3)`).
    finds_extra: FastHashMap<Find, (usize, Option<usize>)>,
    /// The same for literal patterns.
    patterns: FastHashMap<Text, (usize, Option<usize>)>,
    /// The same for the CriticMarkup closers, which skip escaped
    /// characters and code spans.
    pub critic_closers: FastHashMap<&'static str, (usize, Option<usize>)>,
    /// The next closing dollar after the end of each TeX comment or braced group.
    math_comments: FastHashMap<usize, Option<MathEnd>>,
    /// The closing brace of each TeX group, if present.
    math_braces: FastHashMap<usize, Option<usize>>,
    /// For each byte offset `p`, the next unescaped `$`, `%`, or `{` at or after `p`
    /// (`u32::MAX` when none), built lazily in O(N) on the first `{` or `%` for O(1) lookup.
    next_math_boundary: Vec<u32>,
    math_boundaries_ready: bool,
    /// The positions of each `\end{name}`, by name.
    pub env_ends: Option<FastHashMap<Text, Vec<EnvEnd>>>,
    /// The TeX environments of the text, for the environments whose content
    /// `checks_nesting` checks.
    pub environments: Option<Box<dyn std::any::Any>>,
    /// For each `(`, the byte index of its `)`, or `u32::MAX`.
    parens: Vec<u32>,
    parens_ready: bool,
    /// Reusable stack for bracket and parenthesis matching.
    pair_stack: Vec<usize>,
    /// For each `<span>` tag, the byte start of its closing tag.
    spans: Option<FastHashMap<usize, usize>>,
}

/// Maximum number of distinct backtick run-length buckets retained across
/// paragraph resets. Dropping larger tables keeps subsequent short paragraphs
/// O(1) after a high-cardinality backtick paragraph.
const MAX_RETAINED_CODE_RUN_LENGTHS: usize = 64;

impl Tables {
    /// Empties the tables for a new buffer. All collections keep their capacity,
    /// except `code_runs_large` which is reset if it grew past the retained-key cap.
    fn reset(&mut self) {
        self.dirty = false;
        self.brackets_ready = false;
        self.code_runs_ready = false;
        for runs in &mut self.code_runs_small {
            runs.clear();
        }
        if self.code_runs_large.len() > MAX_RETAINED_CODE_RUN_LENGTHS {
            self.code_runs_large = FastHashMap::default();
        } else if !self.code_runs_large.is_empty() {
            for runs in self.code_runs_large.values_mut() {
                crate::step(1);
                runs.clear();
            }
        }
        self.finds_valid = 0;
        if !self.finds_extra.is_empty() {
            self.finds_extra.clear();
        }
        if !self.patterns.is_empty() {
            self.patterns.clear();
        }
        if !self.critic_closers.is_empty() {
            self.critic_closers.clear();
        }
        if !self.math_comments.is_empty() {
            self.math_comments.clear();
        }
        if !self.math_braces.is_empty() {
            self.math_braces.clear();
        }
        self.math_boundaries_ready = false;
        self.env_ends = None;
        self.environments = None;
        self.parens_ready = false;
        self.spans = None;
    }
}

/// An `\end{name}` in the text, with the TeX comment before it.
#[derive(Clone, Copy, Debug)]
pub struct EnvEnd {
    /// The position of its backslash.
    pub at: usize,
    /// The last `%` before it on its line that no backslash escapes. Raw
    /// TeX that starts before this sign holds the marker in a comment.
    pub comment: Option<usize>,
    /// The index of the next marker of the name with no such sign, or the
    /// length of the list.
    pub next_plain: usize,
}

/// A math span that `math_span` found.
pub struct MathSpan {
    /// The span is `$$…$$`.
    display: bool,
    /// The body, without the dollars.
    body: Range<usize>,
    /// The closing `$` follows a TeX comment line: the body loses its
    /// trailing spaces.
    after_comment: bool,
    /// The position after the closing dollars.
    end: usize,
}

#[derive(Clone, Copy)]
struct MathEnd {
    dollar: usize,
    after_comment: bool,
}

pub fn is_alnum(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

pub fn is_space(c: Option<char>) -> bool {
    matches!(c, Some(' ' | '\t' | '\n') | None)
}

/// Builds the extension-specialized byte classification table for
/// `Parser::try_parse_plain_inlines`:
/// 0 = ordinary ASCII word byte,
/// 1 = `' '`,
/// 2 = `'\t'` or `'\n'`,
/// 3 = bail to full inline parser,
/// 4 = `'-'` (only when `Smart` is enabled),
/// 5 = `'.'` (only when `Smart` is enabled).
pub fn build_plain_table(exts: weavon_core::Extensions) -> [u8; 256] {
    let mut t = [3u8; 256];
    let mut b = 0x21usize;
    while b < 0x7f {
        t[b] = 0;
        b += 1;
    }
    t[b' ' as usize] = 1;
    t[b'\t' as usize] = 2;
    t[b'\n' as usize] = 2;
    for &c in b"*_`\\[]!^~<$&@\"'={" {
        t[usize::from(c)] = 3;
    }
    if exts.contains(Extension::Emoji) || exts.contains(Extension::AutolinkBareUris) {
        t[b':' as usize] = 3;
    }
    if exts.contains(Extension::XTags) {
        t[b'#' as usize] = 3;
    }
    if exts.contains(Extension::Smart) {
        t[b'-' as usize] = 4;
        t[b'.' as usize] = 5;
    }
    t
}

/// Builds the extension-specialized byte classification table for
/// `Inl::seq_into_tracked`:
/// 0 = unconditionally plain ASCII literal byte,
/// 1 = needs 1-2 byte lookahead (`!`, `.` if Smart, `-` if Smart/Citations, `=` if Mark),
/// 2 = delimiter / whitespace / non-ASCII (stop plain run).
pub fn build_seq_table(exts: weavon_core::Extensions) -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut b = 0x80usize;
    while b < 256 {
        t[b] = 2;
        b += 1;
    }
    for &c in b" \t\n\\*_`[]^~<$&@\"'" {
        t[usize::from(c)] = 2;
    }
    t[b'!' as usize] = 1;
    if exts.contains(Extension::Smart) {
        t[b'.' as usize] = 1;
        t[b'-' as usize] = 1;
    } else if exts.contains(Extension::Citations) {
        t[b'-' as usize] = 1;
    }
    if exts.contains(Extension::Emoji) {
        t[b':' as usize] = 2;
    }
    if exts.contains(Extension::Mark) {
        t[b'=' as usize] = 1;
    }
    if exts.contains(Extension::XTags) {
        t[b'#' as usize] = 2;
    }
    if exts.contains(Extension::XCriticmarkup) {
        t[b'{' as usize] = 2;
    }
    t
}

/// Bytes that may start a non-`Str` inline construct in `inline()` / `inline_inner()`.
/// Non-ASCII bytes (`>= 0x80`) are also marked `true` so fast word scanning stays ASCII-only.
const SEQ_FAST_STOP: [bool; 256] = {
    let mut t = [false; 256];
    let mut b = 0x80usize;
    while b < 256 {
        t[b] = true;
        b += 1;
    }
    let special = b" \t\n\\*_`[]!^~<$&@\"'-.=:{#";
    let mut i = 0;
    while i < special.len() {
        t[special[i] as usize] = true;
        i += 1;
    }
    t
};

impl Parser {
    /// Tells whether the text of a bracket label is a bracketed citation, as
    /// the inline parse reads it (oracle: `[see @x]` and `[\*@x]` are
    /// citations, `[*@x*]` and `[a@b.com]` are not). The check changes no
    /// state.
    pub fn is_citation_label(&mut self, label: &str) -> bool {
        if !label.contains('@') {
            return false;
        }
        let depth = self.depth;
        self.count_only(|p| {
            let empty = Slice::full("");
            let mut inl = Inl::new(p, empty, Index::default(), false, depth);
            let single = [label];
            let owned;
            let parts: &[&str] = if label.contains(';') {
                owned = split_citations(label);
                &owned
            } else {
                &single
            };
            let ok = inl.citations(parts).is_some();
            inl.recycle_buffers();
            ok
        })
    }

    /// Fast path for plain ASCII text containing no inline Markdown delimiters,
    /// smart punctuation sequences, hard line breaks, or matching abbreviations.
    /// Produces the exact same `Vec<Inline>` as `parse_inlines_in` with zero
    /// temporary allocations.
    pub fn try_parse_plain_inlines(&mut self, text: &str) -> Option<Vec<Inline>> {
        if self.abbreviation_ends.has_empty() {
            return None;
        }
        let raw_bytes = text.as_bytes();
        // Trim leading and trailing spaces/tabs; bail if leading/trailing
        // whitespace contains `\n` or `\r` so leading `  \n` line breaks go
        // through the full parser.
        let mut lo = 0usize;
        while lo < raw_bytes.len() && matches!(raw_bytes[lo], b' ' | b'\t') {
            lo += 1;
        }
        let mut hi = raw_bytes.len();
        while hi > lo && matches!(raw_bytes[hi - 1], b' ' | b'\t') {
            hi -= 1;
        }
        if self.trailing_space_break && raw_bytes.len() - hi >= 2 {
            return None;
        }
        if lo == hi {
            crate::step(text.len());
            return Some(Vec::new());
        }
        let trimmed = text.get(lo..hi)?;
        self.try_parse_plain_trimmed(trimmed, text.len())
    }

    /// Like [`Parser::try_parse_plain_inlines`], for text already trimmed of
    /// leading/trailing ASCII whitespace (e.g. pipe table cells).
    pub fn try_parse_plain_trimmed(
        &mut self,
        trimmed: &str,
        raw_len: usize,
    ) -> Option<Vec<Inline>> {
        if self.abbreviation_ends.has_empty() {
            return None;
        }
        let bytes = trimmed.as_bytes();
        if bytes.is_empty() {
            crate::step(raw_len);
            return Some(Vec::new());
        }
        if bytes[0] == b'\n' || bytes[bytes.len() - 1] == b'\n' {
            return None;
        }
        let allow_newline = !self.ext(Extension::HardLineBreaks)
            && !self.ext(Extension::IgnoreLineBreaks)
            && !self.ext(Extension::EastAsianLineBreaks);
        let smart = self.ext(Extension::Smart);
        let old_dashes = smart && self.ext(Extension::OldDashes);
        let only_dot = self.abbreviation_ends.is_only_dot();

        let len = bytes.len();
        if len > (u32::MAX >> 1) as usize || !self.can_read() {
            return None;
        }
        // Single-pass validation with direct disjoint borrow of `self.plain_spans`
        // (zero allocation on bail, exact `Vec` capacity on hit, single-word fast path).
        let spans = &mut self.plain_spans;
        let plain_table = &self.plain_table;
        let abbrev_ends = &self.abbreviation_ends;
        let mut i = 0usize;
        let mut inline_count = 0usize;
        let mut spans_ready = false;
        while i < len {
            let word_start = i;
            loop {
                while i < len && plain_table[usize::from(bytes[i])] == 0 {
                    i += 1;
                }
                if i >= len {
                    break;
                }
                let cls = plain_table[usize::from(bytes[i])];
                if cls <= 2 {
                    break;
                }
                if cls == 3 {
                    return None;
                }
                if cls == 4 {
                    // `'-'` with `Smart` enabled.
                    if bytes.get(i + 1) == Some(&b'-')
                        || (old_dashes && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
                    {
                        return None;
                    }
                } else {
                    // `'.'` with `Smart` enabled.
                    if bytes.get(i + 1) == Some(&b'.') && bytes.get(i + 2) == Some(&b'.') {
                        return None;
                    }
                }
                i += 1;
            }
            let word_end = i;
            if i == len {
                if !spans_ready {
                    crate::step(raw_len);
                    return Some(vec![Inline::Str(Text::new(trimmed))]);
                }
                inline_count += 1;
                spans.push((word_start as u32, (word_end as u32) << 1));
                break;
            }
            let mut has_newline = false;
            if bytes[i] == b' ' && i + 1 < len && bytes[i + 1] > b' ' {
                i += 1;
            } else {
                let mut spaces_before_nl = 0usize;
                while i < len {
                    match bytes[i] {
                        b' ' | b'\t' => {
                            if !has_newline {
                                spaces_before_nl += 1;
                            }
                            i += 1;
                        }
                        b'\n' => {
                            if !allow_newline || (!has_newline && spaces_before_nl >= 2) {
                                return None;
                            }
                            if has_newline && i >= 2 && matches!(bytes[i - 1], b' ' | b'\t') {
                                return None;
                            }
                            has_newline = true;
                            i += 1;
                        }
                        _ => break,
                    }
                }
            }
            if smart && !has_newline {
                let last_byte = bytes[word_end - 1];
                let maybe = if only_dot {
                    last_byte == b'.'
                } else {
                    abbrev_ends.may_end_ascii(last_byte)
                };
                if maybe {
                    let mut tail_start = word_end;
                    while tail_start > word_start {
                        let c = bytes[tail_start - 1];
                        if c.is_ascii_alphanumeric() || c == b'.' {
                            tail_start -= 1;
                        } else {
                            break;
                        }
                    }
                    if abbrev_ends.contains(&trimmed[tail_start..word_end]) {
                        return None;
                    }
                }
            }
            if !spans_ready {
                spans.clear();
                spans_ready = true;
            }
            spans.push((
                word_start as u32,
                ((word_end as u32) << 1) | u32::from(has_newline),
            ));
            inline_count += 2;
        }

        crate::step(raw_len);
        let mut out = Vec::with_capacity(inline_count);
        let word_count = spans.len();
        for (idx, &(ws, we_nl)) in spans.iter().enumerate() {
            let start = ws as usize;
            let end = (we_nl >> 1) as usize;
            out.push(Inline::Str(Text::new(&trimmed[start..end])));
            if idx + 1 < word_count {
                out.push(if (we_nl & 1) != 0 {
                    Inline::SoftBreak
                } else {
                    Inline::Space
                });
            }
        }
        Some(out)
    }

    /// Parses raw Markdown text into inlines.
    pub fn parse_inlines(&mut self, text: &str) -> Vec<Inline> {
        self.parse_inlines_with_plain(text, true)
    }

    /// Parses raw Markdown text into inlines, skipping `try_parse_plain_inlines`
    /// when the caller already knows the text is not plain ASCII.
    pub fn parse_inlines_skip_plain(&mut self, text: &str) -> Vec<Inline> {
        self.parse_inlines_with_plain(text, false)
    }

    fn parse_inlines_with_plain(&mut self, text: &str, try_plain: bool) -> Vec<Inline> {
        // A paragraph text with a source map records its inline spans.
        if self.has_spans
            && let Some(map) = (self.cold.span_take_text)(self, text)
        {
            let saved = self.inline_sink.replace(crate::block::InlineSink {
                base: text.as_ptr() as usize,
                entries: Vec::new(),
            });
            let out = self.parse_inlines_in(text, false, self.depth, try_plain);
            if let Some(sink) = std::mem::replace(&mut self.inline_sink, saved) {
                (self.cold.span_add_inlines)(self, map, sink);
            }
            return out;
        }
        self.parse_inlines_in(text, false, self.depth, try_plain)
    }

    fn parse_inlines_in(
        &mut self,
        text: &str,
        in_link: bool,
        depth: usize,
        try_plain: bool,
    ) -> Vec<Inline> {
        if try_plain
            && !in_link
            && depth < self.max_depth
            && let Some(fast) = self.try_parse_plain_inlines(text)
        {
            return fast;
        }
        crate::step(text.len());
        let slice = Slice::full(text);
        // The tables of the last parse serve again when no window kept them.
        let tables = match self.spare_tables.take() {
            Some(tables) if Rc::strong_count(&tables) == 1 && Rc::weak_count(&tables) == 0 => {
                tables.reset();
                tables
            }
            _ => Rc::default(),
        };
        let memo = self.memo_buffers.pop().unwrap_or_default();
        let ix = Index {
            tables: Rc::clone(&tables),
            memo,
        };
        let out = self.parse_window(slice, ix, in_link, Window::Text, depth);
        self.spare_tables = Some(tables);
        out
    }

    fn parse_window(
        &mut self,
        slice: Slice<'_>,
        ix: Index,
        in_link: bool,
        kind: Window,
        depth: usize,
    ) -> Vec<Inline> {
        let len = slice.hi - slice.lo;
        let cap = ((len * 2) / 5 + 4).max(4);
        let mut inl = Inl::new(self, slice, ix, in_link, depth);
        inl.window = kind;
        let (mut out, needs_join, maybe_abbrev) = inl.seq_into_tracked(Vec::with_capacity(cap));
        inl.recycle_buffers();
        if needs_join {
            join_in_place(&mut out);
        }
        if matches!(kind, Window::Text | Window::Label) {
            while matches!(out.last(), Some(Inline::Space | Inline::SoftBreak)) {
                out.pop();
            }
            let lead = out
                .iter()
                .take_while(|x| matches!(x, Inline::Space | Inline::SoftBreak))
                .count();
            if lead > 0 {
                out.drain(..lead);
            }
        }
        if self.ext(Extension::EastAsianLineBreaks) {
            out.retain(|x| !matches!(x, Inline::RawInline(b) if b.0.as_str() == NOTHING));
        }
        if self.ext(Extension::Smart)
            && (maybe_abbrev || needs_join || self.abbreviation_ends.has_empty())
        {
            return (self.cold.join_abbreviations)(
                out,
                &self.abbreviations,
                &self.abbreviation_ends,
            );
        }
        out
    }
}

impl<'p, 's> Inl<'p, 's> {
    pub fn new(p: &'p mut Parser, s: Slice<'s>, ix: Index, in_link: bool, depth: usize) -> Self {
        let buf = p.emphasis_buffers.pop().unwrap_or_default();
        let spare = p.inline_buffers.pop().unwrap_or_default();
        Inl {
            p,
            i: s.lo,
            s,
            in_link,
            window: Window::Text,
            depth,
            ix,
            scripts: 0,
            word_end: (usize::MAX, false),
            quote: None,
            buf,
            spare,
            sequence: None,
            quote_suffixes: [None; 2],
        }
    }

    pub fn recycle_buffers(mut self) {
        self.buf.clear();
        self.p.emphasis_buffers.push(self.buf);
        self.spare.clear();
        self.p.inline_buffers.push(self.spare);
        self.ix.memo.clear();
        self.p.memo_buffers.push(self.ix.memo);
    }

    fn memo_key(&self, at: usize, construct: Construct) -> MemoKey {
        MemoKey {
            at,
            construct,
            flags: self.memo_flags(),
        }
    }

    /// Returns true when an earlier attempt of `construct` at `at` failed in
    /// the current context, at the current depth or deeper.
    pub fn failed_before(&self, at: usize, construct: Construct) -> bool {
        if self.ix.memo.is_empty() {
            return false;
        }
        self.ix
            .memo
            .get(&self.memo_key(at, construct))
            .is_some_and(|depth| self.depth <= *depth)
    }

    pub fn remember_failure(&mut self, at: usize, construct: Construct) {
        let depth = self.depth;
        let entry = self
            .ix
            .memo
            .entry(self.memo_key(at, construct))
            .or_default();
        *entry = (*entry).max(depth);
    }
}

impl<'s> Inl<'_, 's> {
    /// Returns the character at byte offset `self.i + byte_offset`.
    /// Callers must pass an offset known to land on a UTF-8 character boundary
    /// (for example after ASCII delimiter bytes).
    #[inline]
    pub fn peek(&self, byte_offset: usize) -> Option<char> {
        self.s.char_at(self.i + byte_offset)
    }

    #[inline]
    pub fn cur(&self) -> Option<char> {
        self.s.char_at(self.i)
    }

    #[inline]
    pub fn cur_byte(&self) -> Option<u8> {
        self.s.byte(self.i)
    }

    #[inline]
    pub fn prev(&self) -> Option<char> {
        self.s.char_before(self.i)
    }

    #[inline(always)]
    pub fn ext(&self, e: Extension) -> bool {
        self.p.ext(e)
    }

    #[inline]
    pub fn starts_with(&self, pat: &str) -> bool {
        self.s.starts_with_at(self.i, pat)
    }

    #[inline]
    pub fn slice(&self, from: usize, to: usize) -> &'s str {
        crate::step(to.saturating_sub(from));
        self.s.slice(from..to).unwrap_or("")
    }

    #[inline]
    pub fn text(&self, from: usize, to: usize) -> Text {
        Text::new(self.slice(from, to))
    }

    /// Runs `f` on the whole buffer, so that a table holds for each window.
    pub fn widened<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let (lo, hi) = (self.s.lo, self.s.hi);
        self.s.lo = 0;
        self.s.hi = self.s.all.len();
        let out = f(self);
        self.s.lo = lo;
        self.s.hi = hi;
        out
    }

    /// Returns `k` when it is a match inside the window.
    fn inside(&self, k: u32) -> Option<usize> {
        let k = usize::try_from(k).ok()?;
        (k < self.s.hi && k != u32::MAX as usize).then_some(k)
    }

    /// Returns the first byte index at or after `from` where `kind` matches.
    pub fn find(&mut self, kind: Find, from: usize) -> Option<usize> {
        let hi = self.s.hi;
        self.widened(|inl| inl.find_in_buffer(kind, from))
            .filter(|k| *k < hi)
    }

    pub fn find_in_buffer(&mut self, kind: Find, from: usize) -> Option<usize> {
        if let Some(slot) = find_slot(kind) {
            let bit = 1u32 << slot;
            let known_empty = {
                let tables = self.ix.tables.borrow();
                if (tables.finds_valid & bit) != 0 {
                    let (start, result) = tables.finds_fast[slot];
                    if from >= start && result.is_none_or(|r| r >= from) {
                        return result;
                    }
                    if result.is_none() && from < start {
                        start
                    } else {
                        self.s.len()
                    }
                } else {
                    self.s.len()
                }
            };
            let result = self.scan_find(kind, from, known_empty);
            let mut tables = self.ix.tables.borrow_mut();
            tables.finds_fast[slot] = (from, result);
            tables.finds_valid |= bit;
            return result;
        }
        let known_empty = {
            let tables = self.ix.tables.borrow();
            match tables.finds_extra.get(&kind) {
                Some(&(start, result)) if from >= start && result.is_none_or(|r| r >= from) => {
                    return result;
                }
                Some(&(start, None)) if from < start => start,
                _ => self.s.len(),
            }
        };
        let result = self.scan_find(kind, from, known_empty);
        self.ix
            .tables
            .borrow_mut()
            .finds_extra
            .insert(kind, (from, result));
        result
    }

    fn scan_find(&self, kind: Find, from: usize, limit: usize) -> Option<usize> {
        let bytes = self.s.bytes();
        let limit = limit.min(self.s.hi);
        if from >= limit {
            return None;
        }
        let region = &bytes[from..limit];
        let found = match kind {
            Find::Char(c) if c.is_ascii() => {
                let target = c as u8;
                region
                    .iter()
                    .position(|&b| b == target)
                    .map(|rel| from + rel)
            }
            Find::Char(c) => self.s.all.get(from..limit)?.find(c).map(|rel| from + rel),
            Find::QuoteCloser => {
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit].iter().position(|&b| b == b'\'') {
                        let at = k + rel;
                        if !is_alnum(self.s.char_at(at + 1)) {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::MathBoundary => {
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit]
                        .iter()
                        .position(|&b| matches!(b, b'$' | b'%' | b'{'))
                    {
                        let at = k + rel;
                        if !self.escaped(at) {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::MathBrace => {
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit]
                        .iter()
                        .position(|&b| matches!(b, b'{' | b'}' | b'%'))
                    {
                        let at = k + rel;
                        if !self.escaped(at) {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::ScriptSpace => {
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit]
                        .iter()
                        .position(|&b| matches!(b, b' ' | b'\n' | b'\t'))
                    {
                        let at = k + rel;
                        if !self.escaped(at) {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::DoubleDollar => {
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit].iter().position(|&b| b == b'$') {
                        let at = k + rel;
                        if self.s.byte(at + 1) == Some(b'$') && !self.escaped(at) {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::BlankLine => {
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit].iter().position(|&b| b == b'\n') {
                        let at = k + rel;
                        if self.s.byte(at + 1) == Some(b'\n') {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::DoubleTilde => {
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit].iter().position(|&b| b == b'~') {
                        let at = k + rel;
                        if self.s.byte(at + 1) == Some(b'~') {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::DoubleEquals => {
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit].iter().position(|&b| b == b'=') {
                        let at = k + rel;
                        if self.s.byte(at + 1) == Some(b'=') {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::Unescaped(c) if c.is_ascii() => {
                let target = c as u8;
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit].iter().position(|&b| b == target) {
                        let at = k + rel;
                        if !self.escaped(at) {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::Unescaped(c) => {
                let mut k = from;
                let mut hit = None;
                while let Some(rel) = self.s.all.get(k..limit).and_then(|s| s.find(c)) {
                    let at = k + rel;
                    if !self.escaped(at) {
                        hit = Some(at);
                        break;
                    }
                    k = at + c.len_utf8();
                }
                hit
            }
            Find::Space => {
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    let b = bytes[k];
                    if b < 0x80 {
                        if b.is_ascii_whitespace() {
                            hit = Some(k);
                            break;
                        }
                        k += 1;
                    } else if let Some(ch) = self.s.char_at(k) {
                        if ch.is_whitespace() {
                            hit = Some(k);
                            break;
                        }
                        k += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                hit
            }
            Find::Ender(c, n) => {
                let target = c as u8;
                let mut k = from;
                let mut hit = None;
                while k < limit {
                    if let Some(rel) = bytes[k..limit].iter().position(|&b| b == target) {
                        let at = k + rel;
                        if self.ender_at(at, c, n) {
                            hit = Some(at);
                            break;
                        }
                        k = at + 1;
                    } else {
                        break;
                    }
                }
                hit
            }
        };
        let scanned = found.map_or(limit - from, |at| at - from + 1);
        crate::step(scanned);
        found
    }

    /// Returns the first byte index at or after `from` where the literal `pat` starts.
    pub fn find_pattern(&mut self, pat: &str, from: usize) -> Option<usize> {
        let end = self.s.hi.checked_sub(pat.len())?;
        self.widened(|inl| inl.find_pattern_in_buffer(pat, from))
            .filter(|k| *k <= end)
    }

    pub fn find_pattern_in_buffer(&mut self, pat: &str, from: usize) -> Option<usize> {
        let tables = Rc::clone(&self.ix.tables);
        if let Some(&(start, result)) = tables.borrow().patterns.get(pat)
            && from >= start
            && result.is_none_or(|r| r >= from)
        {
            return result;
        }
        let limit = match tables.borrow().patterns.get(pat) {
            Some(&(start, None)) if from < start => self
                .s
                .ceil_char_boundary(start.saturating_add(pat.len().saturating_sub(1))),
            _ => self.s.hi,
        };
        let result = self
            .s
            .all
            .get(from..limit)
            .and_then(|haystack| haystack.find(pat))
            .map(|rel| from + rel);
        let scanned = result.map_or(limit.saturating_sub(from), |at| at - from + 1);
        crate::step(scanned);
        tables
            .borrow_mut()
            .patterns
            .insert(Text::new(pat), (from, result));
        result
    }

    fn ender_at(&self, at: usize, c: char, n: usize) -> bool {
        let target = c as u8;
        for k in 0..n {
            if self.s.byte(at + k) != Some(target) {
                return false;
            }
        }
        c == '*' || !self.ext(Extension::IntrawordUnderscores) || !is_alnum(self.s.char_at(at + n))
    }

    fn at_stop(&self, stop: Stop) -> bool {
        match stop {
            Stop::DoubleQuote => self.cur_byte() == Some(b'"'),
            Stop::SingleQuote => self.cur_byte() == Some(b'\'') && !is_alnum(self.peek(1)),
            Stop::Strikeout => self.starts_with("~~"),
            Stop::Mark => self.starts_with("=="),
        }
    }

    pub fn seq(&mut self) -> Vec<Inline> {
        self.seq_into_tracked(Vec::new()).0
    }

    /// Lookahead check for a class-1 byte (`!`, `.`, `-`, `=`) in `seq_into_tracked`.
    #[inline]
    fn is_plain_lookahead(bytes: &[u8], k: usize, hi: usize, flags: u8) -> bool {
        const SMART: u8 = 1 << 0;
        const OLD_DASHES: u8 = 1 << 1;
        const CITATIONS: u8 = 1 << 2;
        const MARK: u8 = 1 << 3;
        match bytes[k] {
            b'.' => k + 2 >= hi || bytes[k + 1] != b'.' || bytes[k + 2] != b'.',
            b'-' => {
                let next = if k + 1 < hi { bytes[k + 1] } else { 0 };
                ((flags & CITATIONS) == 0 || next != b'@')
                    && ((flags & SMART) == 0
                        || (next != b'-' && ((flags & OLD_DASHES) == 0 || !next.is_ascii_digit())))
            }
            b'!' => k + 1 >= hi || bytes[k + 1] != b'[',
            b'=' => (flags & MARK) == 0 || k + 1 >= hi || bytes[k + 1] != b'=',
            _ => false,
        }
    }

    /// Parses inlines into `out`, tracking whether `join_in_place` or
    /// `join_abbreviations` may still have work to do.
    fn seq_into_tracked(&mut self, mut out: Vec<Inline>) -> (Vec<Inline>, bool, bool) {
        let bytes = self.s.bytes();
        let allow_fast = !self.at_limit() && !self.ext(Extension::AutolinkBareUris);
        let smart = self.ext(Extension::Smart);
        let only_dot = self.p.abbreviation_ends.is_only_dot();
        let look_flags = u8::from(smart)
            | (u8::from(smart && self.ext(Extension::OldDashes)) << 1)
            | (u8::from(self.ext(Extension::Citations)) << 2)
            | (u8::from(self.ext(Extension::Mark)) << 3);
        let simple_nl = !self.ext(Extension::HardLineBreaks)
            && !self.ext(Extension::IgnoreLineBreaks)
            && !self.ext(Extension::EastAsianLineBreaks);
        let mut prev_kind = 0u8; // 0 = other, 1 = Str, 2 = ws
        let mut needs_join = false;
        let mut maybe_abbrev = false;
        while self.i < self.s.hi && self.p.can_read() {
            let hi = self.s.hi;
            if allow_fast {
                let seq_table = &self.p.seq_table;
                let b = bytes[self.i];
                let cls = seq_table[usize::from(b)];
                if cls == 0 || (cls == 1 && Self::is_plain_lookahead(bytes, self.i, hi, look_flags))
                {
                    let start = self.i;
                    let mut k = start + 1;
                    loop {
                        while k < hi && seq_table[usize::from(bytes[k])] == 0 {
                            k += 1;
                        }
                        if k < hi
                            && seq_table[usize::from(bytes[k])] == 1
                            && Self::is_plain_lookahead(bytes, k, hi, look_flags)
                        {
                            k += 1;
                            continue;
                        }
                        break;
                    }
                    self.i = k;
                    crate::step(1 + (k - start));
                    let slice = self.s.all.get(start..k).unwrap_or("");
                    if prev_kind == 1
                        && let Some(Inline::Str(prev)) = out.last_mut()
                    {
                        prev.push_str(slice);
                    } else {
                        out.push(Inline::Str(Text::new(slice)));
                        prev_kind = 1;
                    }
                    if smart {
                        let last_b = bytes[k - 1];
                        if only_dot {
                            if last_b == b'.' && k < hi && matches!(bytes[k], b' ' | b'\t') {
                                maybe_abbrev = true;
                            }
                        } else if self.p.abbreviation_ends.may_end_ascii(last_b) {
                            maybe_abbrev = true;
                        }
                    }
                    if k + 1 < hi {
                        let sep = bytes[k];
                        if sep == b' ' && !matches!(bytes[k + 1], b' ' | b'\t' | b'\n') {
                            self.i = k + 1;
                            crate::step(1);
                            out.push(Inline::Space);
                            prev_kind = 2;
                        } else if sep == b'\n' && simple_nl && !matches!(bytes[k + 1], b' ' | b'\t')
                        {
                            self.i = k + 1;
                            crate::step(1);
                            out.push(Inline::SoftBreak);
                            prev_kind = 2;
                        }
                    }
                    continue;
                }
                if b == b' '
                    && self.i + 1 < hi
                    && !matches!(bytes[self.i + 1], b' ' | b'\t' | b'\n')
                {
                    self.i += 1;
                    crate::step(1);
                    if prev_kind == 2 {
                        needs_join = true;
                    }
                    out.push(Inline::Space);
                    prev_kind = 2;
                    continue;
                }
                if b == b'\n'
                    && simple_nl
                    && self.i + 1 < hi
                    && !matches!(bytes[self.i + 1], b' ' | b'\t')
                {
                    self.i += 1;
                    crate::step(1);
                    if prev_kind == 2 {
                        needs_join = true;
                    }
                    out.push(Inline::SoftBreak);
                    prev_kind = 2;
                    continue;
                }
            }
            let start = self.i;
            let before = out.len();
            self.inline(InlineDestination::Result, &mut out);
            if self.i == start {
                self.i = self.s.next_pos(self.i);
            }
            let added = out.len() - before;
            if added == 1 {
                let kind = text::inline_merge_kind(&out[before]);
                if kind != 0 && kind == prev_kind {
                    needs_join = true;
                }
                match &out[before] {
                    Inline::Str(s) => {
                        if s.is_empty() {
                            needs_join = true;
                        }
                        if smart {
                            maybe_abbrev = true;
                        }
                    }
                    Inline::Emph(_)
                    | Inline::Strong(_)
                    | Inline::Underline(_)
                    | Inline::Strikeout(_)
                    | Inline::Superscript(_)
                    | Inline::Subscript(_)
                    | Inline::Quoted(..)
                        if smart =>
                    {
                        maybe_abbrev = true;
                    }
                    _ => {}
                }
                prev_kind = kind;
            } else if added > 1 {
                needs_join = true;
                if smart {
                    maybe_abbrev = true;
                }
                prev_kind = 0;
            }
        }
        (out, needs_join, maybe_abbrev)
    }

    /// Returns the context flags that change the result of a sequence: inside
    /// a link, inside a superscript or a subscript, inside a single quote,
    /// inside a double quote. Each context has its own bit.
    fn memo_flags(&self) -> u8 {
        u8::from(self.in_link)
            | (u8::from(self.scripts > 0) << 1)
            | (u8::from(self.quote == Some(QuoteType::SingleQuote)) << 2)
            | (u8::from(self.quote == Some(QuoteType::DoubleQuote)) << 3)
    }

    /// Parses inlines up to `stop` and returns them when the stop is found.
    ///
    /// A sequence that starts at a position with the same stop and flags
    /// always ends the same way. When one such sequence finds no stop, each
    /// position where it read an inline is remembered: a sequence that
    /// starts there reads the same inlines. A later sequence that reaches or
    /// starts at one of them fails at once. Thus each position is read at
    /// most one time for each stop.
    pub fn seq_closing(&mut self, stop: Stop) -> Option<Vec<Inline>> {
        let begin = self.i;
        let mut visited = Vec::new();
        // A failed sequence is not in the result, so its note numbers do not count.
        let note_number = self.p.note_number;
        // The contents go into the shared buffer, so that a nested emphasis
        // that fails does not copy its contents into this sequence.
        let mark = self.buf.len();
        let span_mark = self.p.inline_sink.as_ref().map(|sink| sink.entries.len());
        let key = self.memo_key(begin, Construct::Contents(stop));
        let outer = self.sequence.replace((key, self.depth));
        // Reuse a quote suffix only for a direct child of another sequence.
        // With fewer bytes than remaining levels, depth cannot change its end.
        let nested_quote = match (stop, outer) {
            (Stop::SingleQuote | Stop::DoubleQuote, Some((parent, depth)))
                if depth + 1 == self.depth
                    && self.s.hi.saturating_sub(begin)
                        < self.p.max_depth.saturating_sub(self.depth) =>
            {
                Some((usize::from(stop == Stop::DoubleQuote), parent, depth))
            }
            _ => None,
        };
        let found = loop {
            if !self.p.can_read() || self.failed_before(self.i, Construct::Contents(stop)) {
                break false;
            }
            if self.at_stop(stop) {
                break true;
            }
            if self.i >= self.s.len() {
                break false;
            }
            // A failed outer sequence discards this quote. Skip its known
            // suffix when the outer sequence must fail just after its closer.
            if let Some((slot, parent, depth)) = nested_quote
                && let Some((suffix, end)) = self.quote_suffixes[slot]
                && self.i == suffix.at
                && suffix.flags == key.flags
                && self.buf.len() > mark
                && end < self.s.hi
                && self
                    .ix
                    .memo
                    .get(&MemoKey {
                        at: end + 1,
                        ..parent
                    })
                    .is_some_and(|&d| d >= depth)
            {
                self.i = end;
                break true;
            }
            visited.push(self.i);
            if self.at_limit() {
                match self.literal_stop(stop) {
                    Some(end) => self.literal_to(end),
                    None => break false,
                }
                continue;
            }
            self.inline_into_buffer();
        };
        self.sequence = outer;
        if found {
            if let Some((slot, _, _)) = nested_quote {
                self.quote_suffixes[slot] = Some((key, self.i));
            }
            return Some(self.buf.drain(mark..).collect());
        }
        self.buf.truncate(mark);
        if let (Some(len), Some(sink)) = (span_mark, self.p.inline_sink.as_mut()) {
            sink.entries.truncate(len);
        }
        self.p.note_number = note_number;
        self.remember_failure(begin, Construct::Contents(stop));
        for at in visited {
            self.remember_failure(at, Construct::Contents(stop));
        }
        None
    }

    /// Returns true at the depth limit. There `inline` gives each character
    /// as literal text, so a loop only looks for its own closer. The loops
    /// find the closer with `find`, so that the passes of many failed
    /// attempts over the rest of the text do not read each character again.
    fn at_limit(&self) -> bool {
        self.depth >= self.p.max_depth
    }

    /// Appends the text up to `end` to the buffer as one literal `Str`.
    fn literal_to(&mut self, end: usize) {
        if end > self.i {
            let text = self.text(self.i, end);
            self.buf.push(Inline::Str(text));
            self.i = end;
        }
    }

    /// Returns the position of `stop` when the text from here is literal.
    /// The caller checked that the current position is no stop.
    fn literal_stop(&mut self, stop: Stop) -> Option<usize> {
        let from = self.s.next_pos(self.i);
        match stop {
            Stop::DoubleQuote => self.find(Find::Char('"'), from),
            Stop::SingleQuote => self.find(Find::QuoteCloser, from),
            Stop::Strikeout => self.find(Find::DoubleTilde, from),
            Stop::Mark => self.find(Find::DoubleEquals, from),
        }
    }

    /// Moves a literal emphasis loop to the next ender of `n` characters, or
    /// to the end of the text. The caller checked that the current position
    /// is no ender. An active sequence fails at the end of the text and
    /// discards the result, so no text is made for it.
    fn literal_to_ender(&mut self, c: char, n: usize) {
        let from = self.s.next_pos(self.i);
        match self.find(Find::Ender(c, n), from) {
            Some(end) => self.literal_to(end),
            None if self.sequence.is_some() => self.i = self.s.len(),
            None => self.literal_to(self.s.len()),
        }
    }

    /// Parses one inline and appends it to `out`.
    fn inline(&mut self, destination: InlineDestination, out: &mut Vec<Inline>) {
        if !self.p.can_read() {
            self.i = self.s.len();
            return;
        }
        let Some(c) = self.cur() else {
            return;
        };
        crate::step(1);
        if self.at_limit() {
            self.i += c.len_utf8();
            let mut t = Text::default();
            t.push(c);
            out.push(Inline::Str(t));
            return;
        }
        self.depth += 1;
        let (start, before) = (self.i, out.len());
        if matches!(c, '*' | '_') {
            self.enclosure(c, destination, out);
        } else {
            self.inline_inner(c, out);
        }
        self.depth -= 1;
        if let Some(sink) = self.p.inline_sink.as_mut()
            && sink.base == self.s.all.as_ptr() as usize
            && out.len() == before + 1
            && let Some(inline) = out.last()
            && !matches!(inline, Inline::Str(_) | Inline::Space | Inline::SoftBreak)
        {
            sink.entries
                .push((weavon_core::NodeKind::of_inline(inline), start, self.i));
        }
    }

    /// Parses one inline inside an emphasis and appends it to the emphasis buffer.
    fn inline_into_buffer(&mut self) {
        let hi = self.s.hi;
        if self.i < hi
            && !self.at_limit()
            && !self.ext(Extension::AutolinkBareUris)
            && self.p.can_read()
        {
            let bytes = self.s.bytes();
            let b = bytes[self.i];
            if !SEQ_FAST_STOP[usize::from(b)] {
                let start = self.i;
                let mut k = start + 1;
                if self.ext(Extension::XCriticmarkup) {
                    while k < hi && !SPECIAL_BYTE[usize::from(bytes[k])] && bytes[k] != b'{' {
                        k += 1;
                    }
                } else {
                    while k < hi && !SPECIAL_BYTE[usize::from(bytes[k])] {
                        k += 1;
                    }
                }
                self.i = k;
                crate::step(1 + (k - start));
                self.buf.push(Inline::Str(Text::new(
                    self.s.all.get(start..k).unwrap_or(""),
                )));
                return;
            }
            if b == b' ' && self.i + 1 < hi && !matches!(bytes[self.i + 1], b' ' | b'\t' | b'\n') {
                self.i += 1;
                crate::step(1);
                self.buf.push(Inline::Space);
                return;
            }
        }
        let start = self.i;
        // A nested call takes an empty list and gives back its own one.
        let mut out = std::mem::take(&mut self.spare);
        self.inline(InlineDestination::EmphasisBuffer, &mut out);
        self.buf.append(&mut out);
        self.spare = out;
        if self.i == start {
            self.i = self.s.next_pos(self.i);
        }
    }

    fn inline_inner(&mut self, c: char, out: &mut Vec<Inline>) {
        let handled = match c {
            ' ' | '\t' => return self.whitespace(out),
            '\n' => return self.newline(out),
            '\\' => return self.escape(out),
            '`' => return self.code(out),
            '[' => self.bracket(false, out),
            '!' if self.peek(1) == Some('[') => {
                if self.ext(Extension::XEmbeds) && (self.p.cold.inline_embed)(self, out) {
                    return;
                }
                let ok = self.bracket(true, out);
                if !ok {
                    self.count_label_notes(self.i + 1);
                }
                ok
            }
            '^' => (self.p.cold.inline_caret)(self, out),
            '~' => (self.p.cold.inline_tilde)(self, out),
            '<' => self.angle(out),
            '$' if self.ext(Extension::TexMathDollars) => self.dollar_math(out),
            '&' => (self.p.cold.inline_entity)(self, out),
            '@' if self.ext(Extension::Citations) || self.ext(Extension::ExampleLists) => {
                (self.p.cold.inline_at_sign)(self, out)
            }
            '"' if self.ext(Extension::Smart) && self.after_word() => {
                self.i += 1;
                return out.push(Inline::Str("\u{201d}".into()));
            }
            '"' if self.ext(Extension::Smart) => {
                if !(self.p.cold.inline_double_quoted)(self, out) {
                    self.i += 1;
                    out.push(Inline::Str("\u{201d}".into()));
                }
                return;
            }
            '\'' if self.ext(Extension::Smart) => {
                return (self.p.cold.inline_single_quote)(self, out);
            }
            '-' if self.peek(1) == Some('@')
                && self.ext(Extension::Citations)
                && !is_alnum(self.prev()) =>
            {
                (self.p.cold.inline_suppress_cite)(self, out)
            }
            '-' if self.ext(Extension::Smart) => (self.p.cold.inline_dash)(self, out),
            '.' if self.ext(Extension::Smart) && self.starts_with("...") => {
                self.i += 3;
                out.push(Inline::Str("\u{2026}".into()));
                true
            }
            '=' if self.ext(Extension::Mark) && self.starts_with("==") => {
                (self.p.cold.inline_mark)(self, out)
            }
            ':' if self.ext(Extension::Emoji) => (self.p.cold.inline_emoji)(self, out),
            '#' if self.ext(Extension::XTags) => (self.p.cold.inline_tag)(self, out),
            '{' if self.ext(Extension::XCriticmarkup) => (self.p.cold.inline_critic)(self, out),
            _ => false,
        };
        if handled {
            return;
        }
        if self.ext(Extension::AutolinkBareUris) && (self.p.cold.inline_bare_uri)(self, out) {
            return;
        }
        self.str_run(out);
    }
}

//! A port of `Skylighting.Tokenizer` from skylighting-core 0.15: it splits
//! code into typed tokens with the rules of a KDE syntax definition.
//!
//! The tokenizer works line by line, with a stack of contexts. In each step
//! it tries the rules of the top context at the current position. A rule that
//! fails leaves no trace: the line state goes back to its value before the
//! attempt. The context stack changes only after a rule has matched, so the
//! state that a failed attempt can change is the scalar line state.

#[cfg(any(test, feature = "test-hooks"))]
use std::collections::HashMap;
use std::time::Instant;

use crate::regex::{self, AddressMap, DEADLINE_STEPS};
/// Trait implemented by `weavon_highlight::Registry` so the hot tokenizer
/// can resolve cross-syntax contexts without depending on the cold registry crate.
pub trait SyntaxLookup {
    /// Looks up a syntax definition by full name.
    fn get(&self, name: &str) -> Option<&Syntax>;

    /// Looks up a context in `syntax` by name (empty name selects the starting
    /// context), decoding lazily when `syntax` is a lazy built-in definition.
    fn context<'a>(&'a self, syntax: &'a Syntax, name: &str) -> Option<&'a Context> {
        lookup_context(syntax, name)
    }

    /// True when `syntax` is the registry's own resolved definition for
    /// `syntax.name`, allowing same-syntax targets to resolve directly from
    /// `syntax` without another registry lookup.
    fn is_own(&self, syntax: &Syntax) -> bool {
        self.get(&syntax.name)
            .is_some_and(|own| std::ptr::eq(own, syntax))
    }

    /// True when this registry has no overlays and embedded cross-syntax start
    /// masks apply.
    fn uses_embedded_cross_masks(&self) -> bool {
        false
    }

    /// Conservative `(ascii_mask, allow_non_ascii)` start bytes for a cross-syntax
    /// `IncludeRules` target when [`Self::uses_embedded_cross_masks`] is true.
    fn cross_include_mask(&self, _syntax: &str, _context: &str) -> Option<(u128, bool)> {
        None
    }
}
pub use crate::regex::RegexHooks;
use crate::syntax::{Context, ContextName, ContextSwitch, Syntax};
use crate::token::{SourceLine, Token, TokenType};

mod fast_tokens;
mod frames;
mod matchers;
mod rules;

use frames::{Captures, Frame, FrameStack};

/// The limit of steps without progress (skylighting `loopLimit`). After it,
/// the rest of the line gets the attribute of the current context.
const LOOP_LIMIT: usize = 1024;

/// The deepest nesting of rule attempts through child rules and
/// `IncludeRules`, if `max_depth` is not smaller. A deeper attempt is an
/// error.
pub const MAX_RULE_DEPTH: usize = 32;

/// The regular expression work budget of a line, per byte of the line, in
/// matcher steps. It keeps the regular expression work of a line linear in
/// the line length, also for a pattern that scans the rest of the line at
/// each position. When the budget of a line is used up, `RegExpr` rules do
/// not match for the rest of that line.
pub const REGEX_STEPS_PER_BYTE: usize = 1_500;

/// The largest number of rule attempts for one token. Includes that fan out
/// in a bad definition could otherwise take exponential time. Above the
/// limit, tokenization stops with an error.
pub const MAX_RULE_ATTEMPTS: usize = 100_000;

/// Highlights `text` with `syntax`. `registry` supplies the contexts of
/// other syntaxes for context switches and `IncludeRules`. `max_depth` is
/// the largest size of the context stack; a deeper push is an error.
///
/// ```ignore
/// use weavon_highlight::{Registry, highlight};
/// let registry = Registry::embedded();
/// let Some(rust) = registry.lookup("rust") else { return };
/// let lines = highlight(registry, rust, "let x = 1; // note\nx\n", 64);
/// let texts: Option<Vec<String>> = lines
///     .ok()
///     .map(|ls| ls.iter().map(|l| l.iter().map(|t| t.1.as_str()).collect()).collect());
/// assert_eq!(texts, Some(vec!["let x = 1; // note".to_string(), "x".to_string()]));
/// ```
///
/// # Errors
///
/// Returns the error text of skylighting, for example for a context switch
/// to an unknown context, a regular expression that does not compile, or a
/// context stack deeper than `max_depth`. Pandoc then shows plain code.
pub fn highlight(
    registry: &dyn SyntaxLookup,
    hooks: RegexHooks,
    syntax: &Syntax,
    text: &str,
    max_depth: usize,
) -> Result<Vec<SourceLine>, String> {
    tokenize(registry, hooks, syntax, text, max_depth)
}

/// The number of context targets that [`Tokenizer::target`] keeps in a
/// list.
const LISTED_TARGETS: usize = 16;

/// The switch of a fallthrough without a target.
const POP: &[ContextSwitch] = &[ContextSwitch::Pop];

const LINE_STEPS: usize = DEADLINE_STEPS / 64;

const TOKEN_STEPS: usize = DEADLINE_STEPS / 256;

/// The reason that [`highlight_with_deadline`] gives no tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HighlightError {
    /// The error text of skylighting, as [`highlight`] gives it.
    Failed(String),
    /// The deadline passed before the highlighter got to the last line.
    DeadlinePassed,
}

impl std::fmt::Display for HighlightError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed(message) => f.write_str(message),
            Self::DeadlinePassed => f.write_str("The highlight deadline passed."),
        }
    }
}

impl std::error::Error for HighlightError {}

impl From<String> for HighlightError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

/// Highlights `text` as [`highlight`] does, and stops when `deadline`
/// passes. The highlighter checks the deadline before the first line and
/// then after each part of the work, also in a long line. `None` is no
/// deadline.
///
/// ```ignore
/// use std::time::Instant;
/// use weavon_highlight::{HighlightError, Registry, highlight_with_deadline};
/// let registry = Registry::embedded();
/// let Some(rust) = registry.lookup("rust") else { return };
/// let late = highlight_with_deadline(registry, rust, "let x;", 64, Some(Instant::now()));
/// assert_eq!(late, Err(HighlightError::DeadlinePassed));
/// assert!(highlight_with_deadline(registry, rust, "let x;", 64, None).is_ok());
/// ```
///
/// # Errors
///
/// Returns [`HighlightError::DeadlinePassed`] when the deadline passes,
/// and otherwise the errors of [`highlight`] as
/// [`HighlightError::Failed`].
pub fn highlight_with_deadline(
    registry: &dyn SyntaxLookup,
    hooks: RegexHooks,
    syntax: &Syntax,
    text: &str,
    max_depth: usize,
    deadline: Option<Instant>,
) -> Result<Vec<SourceLine>, HighlightError> {
    let mut tokenizer = Tokenizer::new(registry, hooks, syntax, text, max_depth)?;
    tokenizer.memory.deadline = deadline;
    tokenizer.run_lines(text)
}

#[cold]
#[inline(never)]
fn err_too_many_attempts() -> HighlightError {
    HighlightError::Failed(weavon_ast::join_text!(
        "More than ",
        MAX_RULE_ATTEMPTS,
        " rule attempts at one position"
    ))
}

#[cold]
#[inline(never)]
fn err_rule_depth(limit: usize) -> HighlightError {
    HighlightError::Failed(weavon_ast::join_text!(
        "Child rules or IncludeRules nest deeper than ",
        limit
    ))
}

/// Reusable scratch state for [`SliceSessionCore::tokenize_slices`], caching
/// resolved context targets and internal buffers across code blocks that share
/// a `Registry`.
pub struct SliceSessionCore<'s> {
    registry: &'s dyn SyntaxLookup,
    hooks: RegexHooks,
    last_syntax: Option<(*const Syntax, &'s Context, Option<&'s Syntax>)>,
    targets: Vec<(*const ContextName, &'s Context)>,
    more_targets: AddressMap<*const ContextName, &'s Context>,
    including: Vec<&'s Context>,
    memory: regex::LineMemory,
    range_memo: AddressMap<char, (usize, Option<usize>)>,
    stop_masks: Vec<(*const Context, Option<(u128, usize)>)>,
    pieces: Vec<Piece>,
}

impl<'s> SliceSessionCore<'s> {
    /// Creates a new reusable session bound to `registry`.
    pub fn new(registry: &'s dyn SyntaxLookup, hooks: RegexHooks) -> Self {
        Self {
            registry,
            hooks,
            last_syntax: None,
            targets: Vec::new(),
            more_targets: AddressMap::default(),
            including: Vec::new(),
            memory: regex::LineMemory::default(),
            range_memo: AddressMap::default(),
            stop_masks: Vec::new(),
            pieces: Vec::new(),
        }
    }

    /// Calls `emit` with the zero-based line index, token type, and a slice of
    /// `text`, as [`tokenize_slices`] does while reusing cached context targets
    /// and scratch buffers across calls.
    pub fn tokenize_slices<'text>(
        &mut self,
        syntax: &'s Syntax,
        text: &'text str,
        max_depth: usize,
        emit: impl FnMut(usize, TokenType, &'text str),
    ) -> Result<(), String> {
        self.tokenize_slices_counted(syntax, text, max_depth, None, emit)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Calls `emit` with the zero-based line index, token type, and a slice of
    /// `text`, optionally checking `deadline`, and returns the total line count.
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn tokenize_slices_counted<'text>(
        &mut self,
        syntax: &'s Syntax,
        text: &'text str,
        max_depth: usize,
        deadline: Option<Instant>,
        mut emit: impl FnMut(usize, TokenType, &'text str),
    ) -> Result<usize, HighlightError> {
        let syntax_ptr = std::ptr::from_ref(syntax);
        let (start, own) = match self.last_syntax {
            Some((ptr, start, own)) if ptr == syntax_ptr => (start, own),
            _ => {
                let start = self
                    .registry
                    .context(syntax, &syntax.starting_context)
                    .ok_or_else(|| {
                        HighlightError::Failed("No starting context specified".into())
                    })?;
                let own = self.registry.is_own(syntax).then_some(syntax);
                self.last_syntax = Some((syntax_ptr, start, own));
                (start, own)
            }
        };
        let mut tokenizer =
            Tokenizer::new_resolved(self.registry, self.hooks, start, own, text, max_depth);
        std::mem::swap(&mut tokenizer.targets, &mut self.targets);
        std::mem::swap(&mut tokenizer.more_targets, &mut self.more_targets);
        std::mem::swap(&mut tokenizer.including, &mut self.including);
        std::mem::swap(&mut tokenizer.memory, &mut self.memory);
        std::mem::swap(&mut tokenizer.range_memo, &mut self.range_memo);
        std::mem::swap(&mut tokenizer.stop_masks, &mut self.stop_masks);
        tokenizer.including.clear();
        tokenizer.memory.deadline = deadline;
        let result = (|| {
            let mut count = 0usize;
            for (i, line) in lines(text).enumerate() {
                count = i + 1;
                tokenizer.scan_line(line, i + 1, &mut self.pieces)?;
                for &(kind, start, end) in &self.pieces {
                    if let Some(slice) = line.get(start..end) {
                        emit(i, kind, slice);
                    }
                }
            }
            Ok(count)
        })();
        std::mem::swap(&mut tokenizer.targets, &mut self.targets);
        std::mem::swap(&mut tokenizer.more_targets, &mut self.more_targets);
        std::mem::swap(&mut tokenizer.including, &mut self.including);
        std::mem::swap(&mut tokenizer.memory, &mut self.memory);
        std::mem::swap(&mut tokenizer.range_memo, &mut self.range_memo);
        std::mem::swap(&mut tokenizer.stop_masks, &mut self.stop_masks);
        result
    }
}

/// Calls `emit` with the zero-based line index, token type, and a slice of `text`.
///
/// Empty lines produce no calls. Line feeds are excluded from the slices.
/// A token whose text spans a gap in the input is emitted as separate slices.
/// The tokenizer keeps its context across lines.
///
/// # Errors
///
/// Returns the same error as [`highlight`]. The callback can receive slices
/// before an error occurs.
pub fn tokenize_slices<'text>(
    registry: &dyn SyntaxLookup,
    hooks: RegexHooks,
    syntax: &Syntax,
    text: &'text str,
    max_depth: usize,
    emit: impl FnMut(usize, TokenType, &'text str),
) -> Result<(), String> {
    SliceSessionCore::new(registry, hooks).tokenize_slices(syntax, text, max_depth, emit)
}

/// The crate-internal entry point; see [`highlight`].
pub fn tokenize(
    registry: &dyn SyntaxLookup,
    hooks: RegexHooks,
    syntax: &Syntax,
    text: &str,
    max_depth: usize,
) -> Result<Vec<SourceLine>, String> {
    Tokenizer::new(registry, hooks, syntax, text, max_depth)?.run(text)
}

/// The largest regular expression work of one line of `text`, in matcher
/// steps per byte of the line. The budget tests of the clean-room languages
/// use it, with the context stack limit of the writers (128).
#[cfg(any(test, feature = "test-hooks"))]
pub fn worst_regex_steps_per_byte(
    registry: &dyn SyntaxLookup,
    hooks: RegexHooks,
    syntax: &Syntax,
    text: &str,
) -> Result<usize, String> {
    let mut tk = Tokenizer::new(registry, hooks, syntax, text, 128)?;
    let mut worst = 0;
    let mut pieces = Vec::new();
    for (i, l) in lines(text).enumerate() {
        let before = tk.regex_steps;
        tk.scan_line(l, i + 1, &mut pieces)
            .map_err(|e| e.to_string())?;
        worst = worst.max((tk.regex_steps - before) / (l.len() + 1));
    }
    Ok(worst)
}

/// The lines of a text as `Data.ByteString.lines` gives them: a final
/// newline gives no extra empty line, and `\r` stays in the line.
pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let none = text.is_empty();
    body.split('\n').filter(move |_| !none)
}

/// `Data.Char.isSpace` on one byte of `Data.ByteString.Char8`.
fn is_space_byte(b: u8) -> bool {
    matches!(b, 9..=13 | 32 | 0xa0)
}

/// Haskell `lookupContext`: an empty name means the starting context.
pub fn lookup_context<'s>(syntax: &'s Syntax, name: &str) -> Option<&'s Context> {
    if name.is_empty() {
        if syntax.starting_context.is_empty() {
            None
        } else {
            syntax.context(&syntax.starting_context)
        }
    } else {
        syntax.context(name)
    }
}

/// A token of the current line before `normalize`: the type and the
/// byte range of the text in the line.
pub type Piece = (TokenType, usize, usize);

/// `normalizeHighlighting`: drops empty tokens and joins a token with the
/// directly following tokens of the same type. Each token of the result
/// gets one allocation for its text.
#[cfg(any(test, feature = "test-hooks"))]
pub fn normalize(line: &str, pieces: &[Piece]) -> Vec<Token> {
    normalize_inner(line, pieces)
}
fn normalize_inner(line: &str, pieces: &[Piece]) -> Vec<Token> {
    let mut count = 0;
    join_pieces(pieces, |_, _| count += 1);
    let mut out = Vec::with_capacity(count);
    join_pieces(pieces, |tt, group| {
        let len = group.iter().map(|(_, s, e)| e - s).sum();
        let mut text = String::with_capacity(len);
        for (_, s, e) in group {
            text.push_str(line.get(*s..*e).unwrap_or(""));
        }
        out.push((tt, text));
    });
    out
}

/// Calls `emit` for each token of [`normalize`] with the pieces that make
/// its text, in order.
fn join_pieces(pieces: &[Piece], mut emit: impl FnMut(TokenType, &[Piece])) {
    // The type and the pieces of the last token of the result.
    let mut last: Option<(TokenType, usize, usize)> = None;
    // True when the last token can take more text: the pieces between it
    // and the current one were all of its type.
    let mut open = false;
    for (i, &(tt, start, end)) in pieces.iter().enumerate() {
        match &mut last {
            Some((last_tt, _, to)) if open && *last_tt == tt => *to = i + 1,
            _ if start == end => open = false,
            _ => {
                if let Some((last_tt, from, to)) = last {
                    emit(last_tt, pieces.get(from..to).unwrap_or(&[]));
                }
                last = Some((tt, i, i + 1));
                open = true;
            }
        }
    }
    if let Some((last_tt, from, to)) = last {
        emit(last_tt, pieces.get(from..to).unwrap_or(&[]));
    }
}

/// `Ok(None)` is a failed attempt; `Err` stops tokenization.
type Attempt<T> = Result<Option<T>, HighlightError>;

/// A byte range of the current line.
pub type Span = (usize, usize);

#[derive(Clone, Copy)]
struct Cursor {
    byte_pos: usize,
    endline: bool,
    prev_char: char,
    char_column: usize,
    loop_counter: usize,
}

impl Cursor {
    fn new(endline: bool) -> Self {
        Self {
            byte_pos: 0,
            endline,
            prev_char: '\n',
            char_column: 0,
            loop_counter: 0,
        }
    }
}

struct Snapshot<'l> {
    cursor: Cursor,
    line_continuation: bool,
    captures: Captures<'l>,
}

/// Matches a pattern at the start of a text with at most the given steps.
#[cfg(any(test, feature = "test-hooks"))]
pub type SetSearch = fn(
    &HashMap<usize, regex::Regex>,
    &regex::Regex,
    &str,
    usize,
) -> (Option<regex::RegexMatch>, usize);

/// Compares each call of a static pattern with the set search. `diffs` counts
/// the calls with different results.
#[cfg(any(test, feature = "test-hooks"))]
pub struct EngineCheck {
    pub set_search: SetSearch,
    pub calls: usize,
    pub diffs: usize,
}

pub struct Tokenizer<'s, 'l> {
    registry: &'s dyn SyntaxLookup,
    uses_embedded_cross_masks: bool,
    hooks: RegexHooks,
    /// The syntax of the call when the registry holds it under its name:
    /// most targets are in it, and it needs no registry lookup.
    own: Option<&'s Syntax>,
    stack: FrameStack<'s, 'l>,
    max_depth: usize,
    until_check: usize,
    line: &'l str,
    cursor: Cursor,
    line_continuation: bool,
    /// A byte index, as skylighting computes it, compared with the
    /// character column.
    first_nonspace: Option<usize>,
    captures: Captures<'l>,
    rule_depth: usize,
    /// The contexts whose rules an `IncludeRules` is trying now, to stop a
    /// cycle of includes.
    including: Vec<&'s Context>,
    /// The contexts of the targets of includes and pushes, by the address
    /// of the target name in the rule or context. Most highlight calls use
    /// few targets: the first [`LISTED_TARGETS`] are in a list, which is
    /// faster than a hash table; the others are in `more_targets`.
    targets: Vec<(*const ContextName, &'s Context)>,
    more_targets: AddressMap<*const ContextName, &'s Context>,
    /// The regular expression steps that the current line can still use.
    regex_budget: usize,
    /// The budget per byte of a line ([`REGEX_STEPS_PER_BYTE`]).
    pub regex_steps_per_byte: usize,
    memory: regex::LineMemory,
    /// All regular expression steps of the run, for the measurements.
    #[cfg(any(test, feature = "test-hooks"))]
    pub regex_steps: usize,
    #[cfg(any(test, feature = "test-hooks"))]
    pub regex_profile: HashMap<&'s str, (usize, usize)>,
    #[cfg(any(test, feature = "test-hooks"))]
    pub compare_engines: Option<EngineCheck>,
    attempts: usize,
    /// For `RangeDetect`: for each end character, the position of a search
    /// and its result in the current line.
    range_memo: AddressMap<char, (usize, Option<usize>)>,
    /// Cached capture-independent stop masks across frames and code blocks.
    stop_masks: Vec<(*const Context, Option<(u128, usize)>)>,
    /// For keyword rules: the byte position in the current line, the
    /// delimiters (ASCII only) and the byte length of the word there.
    word_end: Option<(usize, u128, usize)>,
    /// Work counter for the linear-time test.
    #[cfg(any(test, feature = "test-hooks"))]
    pub steps: usize,
}

impl<'s, 'l> Tokenizer<'s, 'l> {
    pub fn new(
        registry: &'s dyn SyntaxLookup,
        hooks: RegexHooks,
        syntax: &'s Syntax,
        text: &'l str,
        max_depth: usize,
    ) -> Result<Self, String> {
        let start = registry
            .context(syntax, &syntax.starting_context)
            .ok_or_else(|| "No starting context specified".to_string())?;
        let own = registry.is_own(syntax).then_some(syntax);
        Ok(Self::new_resolved(
            registry, hooks, start, own, text, max_depth,
        ))
    }

    fn new_resolved(
        registry: &'s dyn SyntaxLookup,
        hooks: RegexHooks,
        start: &'s Context,
        own: Option<&'s Syntax>,
        text: &'l str,
        max_depth: usize,
    ) -> Self {
        Tokenizer {
            registry,
            uses_embedded_cross_masks: registry.uses_embedded_cross_masks(),
            hooks,
            own,
            stack: FrameStack::with_root(Frame::new(start)),
            max_depth: max_depth.max(1),
            until_check: 0,
            line: "",
            cursor: Cursor::new(text.is_empty()),
            line_continuation: false,
            first_nonspace: None,
            captures: Captures::default(),
            rule_depth: 0,
            including: Vec::new(),
            targets: Vec::new(),
            more_targets: AddressMap::default(),
            regex_budget: 0,
            regex_steps_per_byte: REGEX_STEPS_PER_BYTE,
            memory: regex::LineMemory::default(),
            #[cfg(any(test, feature = "test-hooks"))]
            regex_steps: 0,
            #[cfg(any(test, feature = "test-hooks"))]
            regex_profile: HashMap::new(),
            #[cfg(any(test, feature = "test-hooks"))]
            compare_engines: None,
            attempts: 0,
            range_memo: AddressMap::default(),
            stop_masks: Vec::new(),
            word_end: None,
            #[cfg(any(test, feature = "test-hooks"))]
            steps: 0,
        }
    }

    fn charge(&mut self, n: usize) {
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.steps += n;
        }
        let _ = n;
    }

    #[inline(always)]
    fn spend(&mut self, steps: usize) -> Result<(), HighlightError> {
        match self.until_check.checked_sub(steps) {
            Some(left) => {
                self.until_check = left;
                Ok(())
            }
            None => self.check_deadline(),
        }
    }

    #[cold]
    #[inline(never)]
    fn check_deadline(&mut self) -> Result<(), HighlightError> {
        self.until_check = DEADLINE_STEPS;
        match self.memory.deadline {
            Some(deadline) if Instant::now() >= deadline => Err(HighlightError::DeadlinePassed),
            _ => Ok(()),
        }
    }

    pub fn run(&mut self, text: &'l str) -> Result<Vec<SourceLine>, String> {
        self.run_lines(text).map_err(|error| error.to_string())
    }

    fn run_lines(&mut self, text: &'l str) -> Result<Vec<SourceLine>, HighlightError> {
        let mut pieces = Vec::new();
        let mut out = Vec::new();
        for (i, line) in lines(text).enumerate() {
            self.scan_line(line, i + 1, &mut pieces)?;
            out.push(normalize_inner(line, &pieces));
        }
        Ok(out)
    }

    #[inline(always)]
    fn top(&self) -> Option<&Frame<'s, 'l>> {
        self.stack.last()
    }

    #[inline(always)]
    fn top_context(&self) -> Result<&'s Context, HighlightError> {
        self.top()
            .map(|f| f.context)
            .ok_or_else(|| "Empty context stack".to_string().into())
    }

    #[inline(always)]
    fn rest(&self) -> &'l str {
        self.line.get(self.cursor.byte_pos..).unwrap_or("")
    }

    /// The character at the cursor.
    #[inline(always)]
    fn next_char(&self) -> Option<char> {
        match self.line.as_bytes().get(self.cursor.byte_pos) {
            Some(&b) if b < 128 => Some(char::from(b)),
            Some(_) => self.rest().chars().next(),
            None => None,
        }
    }

    fn snapshot(&self) -> Snapshot<'l> {
        Snapshot {
            cursor: self.cursor,
            line_continuation: self.line_continuation,
            captures: self.captures.clone(),
        }
    }

    fn restore(&mut self, s: Snapshot<'l>) {
        self.cursor = s.cursor;
        self.line_continuation = s.line_continuation;
        self.captures = s.captures;
    }

    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn scan_line(
        &mut self,
        line: &'l str,
        linenum: usize,
        pieces: &mut Vec<Piece>,
    ) -> Result<(), HighlightError> {
        pieces.clear();
        self.spend(LINE_STEPS)?;
        self.line = line;
        self.cursor = Cursor::new(line.is_empty());
        self.line_continuation = false;
        self.first_nonspace = line.bytes().position(|b| !is_space_byte(b));
        if !self.range_memo.is_empty() {
            self.range_memo.clear();
        }
        self.word_end = None;
        self.memory.clear();
        self.regex_budget = self.regex_steps_per_byte.saturating_mul(line.len() + 1);
        if line.is_empty() {
            self.switch_until_stable(|c| &c.line_empty_context)?;
            return Ok(());
        }
        while let Some(piece) = self.get_token()? {
            self.spend(TOKEN_STEPS)?;
            if let Some(piece) = piece {
                match pieces.last_mut() {
                    Some(last) if last.0 == piece.0 && last.2 == piece.1 => last.2 = piece.2,
                    _ => pieces.push(piece),
                }
            }
        }
        if self.cursor.endline {
            if !self.line_continuation {
                self.switch_until_stable(|c| &c.line_end_context)?;
            }
            Ok(())
        } else {
            Err(format!(
                "Could not match anything at line {linenum} column {}",
                self.cursor.char_column
            )
            .into())
        }
    }

    /// `handleEmptyLine` and `checkLineEnd`: applies the switches of each
    /// new top context until the stack stays the same or a context has no
    /// switches, at most `LOOP_LIMIT` times.
    #[inline(never)]
    fn switch_until_stable(
        &mut self,
        pick: fn(&Context) -> &Vec<ContextSwitch>,
    ) -> Result<(), HighlightError> {
        for _ in 0..LOOP_LIMIT {
            let switches = pick(self.top_context()?);
            if switches.is_empty() {
                return Ok(());
            }
            // Only the frames that the pops can reach can change.
            let len = self.stack.len();
            let pops = switches
                .iter()
                .filter(|s| matches!(s, ContextSwitch::Pop))
                .count()
                .min(len);
            let start = len - pops;
            let saved: Vec<&'s Context> = (start..len)
                .filter_map(|idx| self.stack.context_at(idx))
                .collect();
            self.switch(switches)?;
            let same = self.stack.len() == len
                && (start..len).zip(&saved).all(|(idx, c)| {
                    self.stack
                        .context_at(idx)
                        .is_some_and(|fc| std::ptr::eq(fc, *c))
                });
            if same {
                return Ok(());
            }
        }
        Ok(())
    }

    fn switch(&mut self, switches: &'s [ContextSwitch]) -> Result<(), HighlightError> {
        for s in switches {
            match s {
                ContextSwitch::Pop => {
                    if self.stack.len() > 1 {
                        self.stack.pop();
                    }
                }
                ContextSwitch::Push(target) => {
                    let (syn, name) = target;
                    let context = self
                        .target(target)
                        .ok_or_else(|| format!("Unknown syntax or context: ({syn:?},{name:?})"))?;
                    if self.stack.len() >= self.max_depth {
                        return Err(format!(
                            "Context stack deeper than {} at context {name}##{syn}",
                            self.max_depth
                        )
                        .into());
                    }
                    self.stack.push(Frame::new(context));
                }
            }
        }
        Ok(())
    }

    /// The context of a target name. The cache key is the address of the
    /// name, which lives as long as the registry.
    #[inline]
    #[cfg_attr(weavon_dist, optimize(speed))]
    fn target(&mut self, target: &'s ContextName) -> Option<&'s Context> {
        let key = std::ptr::from_ref(target);
        if let Some(&(k, context)) = self.targets.first()
            && k == key
        {
            return Some(context);
        }
        for &(k, context) in &self.targets {
            if k == key {
                return Some(context);
            }
        }
        if !self.more_targets.is_empty()
            && let Some(&context) = self.more_targets.get(&key)
        {
            return Some(context);
        }
        self.resolve_target_cold(target, key)
    }

    #[cold]
    #[inline(never)]
    fn resolve_target_cold(
        &mut self,
        target: &'s ContextName,
        key: *const ContextName,
    ) -> Option<&'s Context> {
        let (syn, name) = target;
        let syntax = match self.own {
            Some(own) if own.name == *syn => Some(own),
            _ => self.registry.get(syn),
        };
        let context = syntax.and_then(|s| self.registry.context(s, name))?;
        if self.targets.len() < LISTED_TARGETS {
            self.targets.push((key, context));
        } else {
            self.more_targets.insert(key, context);
        }
        Some(context)
    }

    fn add_captures(&mut self) {
        if !self.captures.is_empty() {
            let captures = self.captures.clone();
            if let Some(top) = self.stack.last_mut() {
                top.captures = captures;
                if let Some(dynamic) = top.dynamic.as_mut() {
                    dynamic.clear();
                }
                top.stop_mask = None;
            }
        }
    }

    fn get_capture(&self, n: usize) -> Option<&str> {
        self.top().and_then(|f| f.captures.get(n))
    }
}

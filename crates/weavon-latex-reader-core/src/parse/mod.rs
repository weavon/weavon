//! Hot parser state, token stream, argument helpers, and inline loop.

pub mod arguments;
mod conditional_marks;
mod groups;
pub mod inline_content;
pub mod known_words;
mod macros;
pub mod options;
pub mod places;
pub mod raw_fast;
mod recorders;
pub mod sections;
pub mod stream;
mod token_text;

pub use arguments::{
    name_in, name_in_cow, parameter_count, skip_option_gap, tokens_text_in, tokens_text_in_checked,
    without_comments,
};
pub use conditional_marks::{BranchEnd, CondMark, ConditionalMarks, FiProfile, Nesting, Role};
pub use groups::{GroupDepths, GroupEnds};
pub use inline_content::{
    URL_ESCAPES, add_blocks, is_declaration, is_env_word, plain_cell_inlines,
    push_extracting_spaces_from, scan_plain_group_inlines, scan_plain_inlines,
    scan_plain_inlines_end, scan_plain_source_group, skip_table_ws, unescape, unescape_checked,
};
pub use known_words::is_maybe_known_word;
pub use macros::{BodyFacts, Macro};
pub use options::{flag_word, is_tex_conditional};
pub use places::{
    Ahead, ByIndex, Closes, ClosesTables, ConditionalState, Conditionals, DivRule, NO_LIST, Skips,
};
pub use raw_fast::{CONTENT_SKIPPED_DIAGNOSTIC_CODE, is_option_space};
pub use recorders::{RecordMark, Recorders};
pub use sections::{
    Identifiers, NumberMark, SectionCounter, SectionUnit, Sectioning, Series, SeriesCounts,
};
pub use stream::{EnvironmentMarks, Rounds, after_document};
use weavon_ast::slicing::SliceExt as _;

use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;
use std::sync::Arc;

use weavon_ast::{Attr, Block, Format, Inline, MathType, Meta, QuoteType, Text};
use weavon_core::{Context, Extension, Extensions, LogMessage, SourcePos};

use crate::FieldOptions;
use crate::inlines::Inlines;
use crate::scope::Scoped;
pub use crate::tokens::BYTES_PER_DEADLINE_CHECK;
use crate::tokens::{Kind, KindTag, MAX_SPAN_BYTES, SpanLimit, TextPool, Tok, tokenize};

/// The expansion depth at which Weavon stops a macro as a loop.
/// The deepest macro expansion chain Pandoc 3.14 permits before reporting a loop.
pub const MAX_EXPANSION_DEPTH: u32 = 20;
pub const MAX_OPTION_TOKENS: usize = 256;
pub const MAX_FAST_SCAN_TOKENS: usize = 1024;
/// Macro expansion token budget per input token.
pub const EXPANDED_PER_INPUT_TOKEN: usize = 20;
/// Step budget per token.
pub const ROUNDS_PER_TOKEN: usize = 64;
/// Base step budget.
pub const BASE_ROUNDS: usize = 100_000;
pub const DEADLINE_ROUNDS: usize = 256;
/// The steps of a loop without rounds between two checks of the deadline.
pub const DEADLINE_STEPS: usize = 4096;
/// Budget per input token for the lookaheads that expand macros to find the end
/// of math.
pub const SPECULATIVE_ROUNDS_PER_TOKEN: usize = 16;
pub const BASE_SPECULATIVE_ROUNDS: usize = 1 << 20;
/// Copy budget per token.
pub const COPIES_PER_TOKEN: usize = 1;
/// Base copy budget.
pub const BASE_COPIES: usize = 50_000;
/// Budget per input token for the scans of [`Parser::group_close_in_expansion`].
pub const EXPANSION_SCANS_PER_TOKEN: usize = 16;
/// Base budget for the scans of [`Parser::group_close_in_expansion`].
pub const BASE_EXPANSION_SCANS: usize = 1 << 20;
pub const RESCANS_PER_TOKEN: usize = 4;
pub const BASE_RESCANS: usize = 1 << 16;
/// Budget per input token for the work that new flags of `\newif` cause, on top
/// of [`BASE_RESCANS`]. After that, the lookaheads keep what they found.
pub const FLAG_WORK_PER_TOKEN: usize = 32;

/// Why the parser stopped before the end of the input.
#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    /// The input is nested deeper than the limit of the context.
    TooDeep,
    /// The input or cumulative included/pool text exceeds the size limit.
    InputLimit,
    /// A token that the grammar does not permit. The text is the message.
    Unexpected(Text),
    /// A nested document ends the enclosing list or table.
    NestedDocument,
    /// The table exceeds the configured cell limit.
    TableLimit,
    /// A macro expands without an end. The text is the macro name.
    Loop(Text),
    /// A parser loop made no progress, or the parser used its step budget.
    /// Both are defects of the reader. The text is the message.
    Stuck(Text),
    /// The deadline of the context passed, or its token was cancelled.
    Late,
}

impl From<SpanLimit> for Stop {
    fn from(_: SpanLimit) -> Self {
        Self::InputLimit
    }
}

/// Parser result alias.
pub type R<T> = Result<T, Stop>;

/// Marker format for deferred footnotes.
pub const FOOTNOTE_MARK: &str = "\0latex-footnote-mark";

/// Non-breaking space.
pub const NBSP: &str = "\u{a0}";

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// In tests: true makes each cache and index give way to its plain
    /// scan, so that a test can compare both.
    pub static PLAIN_SCANS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// True when the caches must give way to the plain scans (tests only).
pub fn plain_scans() -> bool {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        PLAIN_SCANS.with(std::cell::Cell::get)
    }
    #[cfg(not(any(test, feature = "test-hooks")))]
    {
        false
    }
}

/// Where a sequence of blocks ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End<'a> {
    Input,
    Close,
    BlockGroup,
    Environment(&'a str),
    Item(&'a str),
}

/// How an opening group token (`{`, `\bgroup`, `\begingroup`) is parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupMode {
    Inline,
    Block,
    UnclosedNoBlock,
}

/// Where a sequence of inlines ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Until {
    /// At the `}` of the group.
    Close,
    /// At the end of a required inline argument.
    Argument,
    /// At a paragraph break or at the start of a block.
    Paragraph,
    /// At the closing quotation mark.
    Quote(QuoteType),
    /// At the character that closes an optional argument.
    Delimiter(char),
}

/// The body of an environment, from the token after `\begin{NAME}`.
/// Pandoc reads an environment as raw TeX when its body fails before the
/// first element of the body is complete. An option or a space is such an
/// element. A failure after it stops the document.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    /// The count of consumed tokens at the start of the body.
    pub bumps: usize,
    /// The nesting depth of the rules that read the body.
    pub depth: usize,
    /// True when an element of the body is complete.
    pub committed: bool,
    /// True for a figure. Pandoc reads it as raw TeX when `$` math directly
    /// in its body fails, also after a complete element.
    pub figure: bool,
}

/// The chosen branch of a conditional of the input: the tokens from its key
/// up to `end`, at the expansion depth `depth`.
#[derive(Clone, Copy, Debug)]
pub struct Branch {
    pub end: usize,
    pub depth: u32,
    /// The key of the branch that holds this branch.
    pub parent: Option<usize>,
}

/// The state of a figure or a table environment.
#[derive(Debug, Default)]
pub struct Float {
    pub caption: Option<(Option<Vec<Inline>>, Vec<Block>)>,
    pub label: Option<Text>,
    pub is_figure: bool,
}

impl Float {
    pub fn figure() -> Self {
        Self {
            is_figure: true,
            ..Self::default()
        }
    }
}

/// Lazy source origin for expanded or re-tokenized pending tokens.
#[derive(Clone, Copy)]
pub enum Origin {
    Token(Tok),
    Pos(u32, u32),
    /// Tokens with their own positions, such as the tokens of an included
    /// file or of the body of an environment.
    Included,
}

/// LaTeX xparse signature data types (methods live in cold `weavon-latex-reader`).
#[derive(Debug, Clone)]
pub struct Signature(pub Vec<Parameter>);

#[derive(Debug, Clone)]
pub struct Parameter {
    pub kind: ParameterKind,
    pub long: bool,
    pub adjacent: bool,
    pub processors: Vec<Processor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenPattern {
    Kind(Kind),
    Word(Text),
    Letters(Text),
}

#[derive(Debug, Clone)]
pub enum ParameterKind {
    Mandatory,
    Delimited(TokenPattern, TokenPattern, Option<Vec<Tok>>),
    Test(TokenPattern),
    Verbatim,
    Body(bool),
    Embellishments(Vec<(TokenPattern, Option<Vec<Tok>>)>),
}

#[derive(Debug, Clone)]
pub enum Processor {
    Trim,
    Reverse,
    Split(TokenPattern, Option<usize>),
}

/// A token of a delimiter as it matches the input. A word of letters
/// matches only the same whole word. Each other token matches by its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DelimiterKey {
    Word(Text),
    CtrlWord(Text),
    Kind(Kind),
}

impl DelimiterKey {
    fn matches(&self, kind: Kind, text: &str) -> bool {
        match self {
            Self::Word(word) => kind == Kind::Letters && word == text,
            Self::CtrlWord(word) => kind == Kind::Word && word == text,
            Self::Kind(want) => *want == kind,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Delimiters {
    pub id: usize,
    pub chunks: Vec<Delimiter>,
}

#[derive(Debug, Clone)]
pub struct Delimiter {
    pub tokens: Vec<Tok>,
    keys: Vec<DelimiterKey>,
    pub prefix: Vec<usize>,
}

impl Delimiter {
    pub fn try_new(tokens: Vec<Tok>, context: &Context, text_of: impl Fn(&Tok) -> Text) -> R<Self> {
        let mut keys = Vec::with_capacity(tokens.len());
        for (i, tok) in tokens.iter().enumerate() {
            if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            keys.push(match tok.literal_kind() {
                Kind::Letters => DelimiterKey::Word(text_of(tok)),
                Kind::Word => DelimiterKey::CtrlWord(text_of(tok)),
                kind => DelimiterKey::Kind(kind),
            });
        }
        let mut prefix = vec![0; keys.len()];
        let mut length = 0;
        for index in 1..keys.len() {
            if index & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                && context.check_deadline().is_err()
            {
                return Err(Stop::Late);
            }
            while length > 0 && keys[length] != keys[index] {
                length = prefix[length - 1];
            }
            if keys[length] == keys[index] {
                length += 1;
            }
            *prefix.at_mut(index) = length;
        }
        Ok(Self {
            tokens,
            keys,
            prefix,
        })
    }

    /// True when the input token of `kind` and `text` is the delimiter
    /// token at `index`.
    pub fn matches(&self, index: usize, kind: Kind, text: &str) -> bool {
        self.keys.at(index).matches(kind, text)
    }

    pub fn advance(&self, mut length: usize, kind: Kind, text: &str) -> usize {
        while length > 0 && !self.matches(length, kind, text) {
            length = self.prefix.copy_at(length - 1);
        }
        length + usize::from(self.matches(length, kind, text))
    }
}

/// Macros and environment macros carried between parsers (`raw::Macros`).
#[derive(Debug, Default)]
pub struct MacroState {
    pub macros: Scoped<Macro>,
    pub environments: Scoped<EnvironmentMacro>,
    pub pool: TextPool,
}

impl MacroState {
    pub fn is_empty(&self) -> bool {
        self.macros.is_empty() && self.environments.is_empty()
    }
}

#[derive(Debug, Clone)]
pub struct EnvironmentMacro {
    pub parameters: usize,
    pub default: Option<Vec<Tok>>,
    pub signature: Option<Arc<Signature>>,
    pub begin: Vec<Tok>,
    pub end: Vec<Tok>,
}

/// Theorem style and definition state (methods live in cold `weavon-latex-reader`).
#[derive(Clone, Copy, Default)]
pub enum TheoremStyle {
    #[default]
    Plain,
    Definition,
    Remark,
}

#[derive(Clone)]
pub struct TheoremDefinition {
    pub title: Arc<[Tok]>,
    pub counter: Text,
    pub style: TheoremStyle,
    pub numbered: bool,
}

#[derive(Default)]
pub struct Theorems {
    pub style: TheoremStyle,
    by_name: HashMap<Text, usize>,
    definitions: Vec<TheoremDefinition>,
}

impl Theorems {
    pub fn contains(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    pub fn get(&self, name: &str) -> Option<&TheoremDefinition> {
        self.definitions.get(*self.by_name.get(name)?)
    }

    pub fn insert(&mut self, name: Text, definition: TheoremDefinition) {
        if let Some(&idx) = self.by_name.get(&name) {
            if let Some(slot) = self.definitions.get_mut(idx) {
                *slot = definition;
            }
        } else {
            let idx = self.definitions.len();
            self.definitions.push(definition);
            self.by_name.insert(name, idx);
        }
    }
}

/// Translation tables loaded per language tag.
pub type TranslationTables = Vec<(&'static str, BTreeMap<Text, Text>)>;

/// Static function-pointer hooks into cold modules compiled at `opt-level = "z"`.
pub struct ColdHooks {
    pub expand_slow: for<'a, 'c> fn(&mut Parser<'a, 'c>) -> R<()>,
    pub expand_tokens: for<'a, 'c> fn(&mut Parser<'a, 'c>, Vec<Tok>) -> R<Vec<Tok>>,
    pub check_argument_slow: for<'a, 'c> fn(&Parser<'a, 'c>, &str, usize) -> R<()>,
    pub command: for<'a, 'c> fn(&mut Parser<'a, 'c>, &str, &str, u32, &mut Inlines, Until) -> R<()>,
    pub accent: for<'a, 'c> fn(&mut Parser<'a, 'c>, char, &mut Inlines) -> R<()>,
    pub auto_identifier_large: fn(&[Inline], Extensions, &Context) -> R<Text>,
    pub definition: for<'a, 'c> fn(&mut Parser<'a, 'c>, &str, Origin) -> R<()>,
    pub is_active_definition: for<'a, 'c> fn(&Parser<'a, 'c>, &str) -> bool,
    pub field_definition_name: for<'a, 'c> fn(&Parser<'a, 'c>) -> Option<Text>,
    pub consume_field_definition: for<'a, 'c> fn(&mut Parser<'a, 'c>, &str) -> R<()>,
    pub group_mode: for<'a, 'c> fn(&Parser<'a, 'c>) -> GroupMode,
    pub inline_cmd_holds_block: for<'a, 'c> fn(&Parser<'a, 'c>, &str) -> bool,
    pub color_holds_block: for<'a, 'c> fn(&Parser<'a, 'c>) -> bool,
    pub raw_inline_suffix: for<'a, 'c> fn(&mut Parser<'a, 'c>) -> R<()>,
    pub expands_raw_token: for<'a, 'c> fn(&Parser<'a, 'c>, &Tok) -> bool,
    pub dollar_math: for<'a, 'c> fn(&mut Parser<'a, 'c>, &mut Inlines) -> R<()>,
    pub math_until:
        for<'a, 'c> fn(&mut Parser<'a, 'c>, Kind, MathType, Option<Origin>) -> R<Inline>,
    pub stray_end: for<'a, 'c> fn(&mut Parser<'a, 'c>, End<'_>) -> Stop,
    pub match_environments: for<'a, 'c> fn(&Parser<'a, 'c>) -> EnvironmentMarks,
    pub evaluated_condition: for<'a, 'c> fn(&Parser<'a, 'c>, &str) -> Option<bool>,
    pub after_conditional_word: for<'a, 'c> fn(&Parser<'a, 'c>, usize) -> Option<usize>,
    pub read_changed_words: for<'a, 'c> fn(&Parser<'a, 'c>),
    pub read_conditional: for<'a, 'c> fn(&mut Parser<'a, 'c>) -> bool,
    pub is_inline_environment: fn(&str) -> bool,
    pub is_latex_block_only: fn(&str) -> bool,
    pub block_command: for<'a, 'c> fn(&mut Parser<'a, 'c>, &str, &mut Vec<Block>) -> R<bool>,
    pub raw_block_command: for<'a, 'c> fn(&mut Parser<'a, 'c>, &mut Vec<Block>) -> R<bool>,
    pub begin_environment: for<'a, 'c> fn(&mut Parser<'a, 'c>, &str, &mut Vec<Block>) -> R<bool>,
    pub substantive_skipped_latex: fn(&str) -> Option<&str>,
    pub emit_substantive_skipped_latex: fn(&str, &SourcePos, &mut Context),
}

/// Returns `true` if a control word starting with `(b0, b1)` (with length `len >= 5`)
/// can match any built-in expandable command in `expand_slow`.
#[inline(always)]
pub fn is_builtin_expandable_prefix(b0: u8, b1: u8, len: usize) -> bool {
    len >= 5
        && match (b0, b1) {
            (b't', b'o') => len >= 10,
            (b'b', b'g')
            | (b'c', b's')
            | (b'e', b'g' | b'x')
            | (b'x', b's')
            | (b'i', b'f' | b'n')
            | (b'n', b'e')
            | (b'd', b'i')
            | (b'f', b'p')
            | (b's', b'k')
            | (b'B', b'o')
            | (b'E', b'x')
            | (b'I', b'f')
            | (b'P', b'r')
            | (b'S', b'h')
            | (b'U', b's') => true,
            _ => false,
        }
}

#[inline]
pub fn is_stream_noop(name: &str) -> bool {
    matches!(name, "xspace" | "expandafter")
}

pub struct Parser<'a, 'c> {
    pub cold: &'static ColdHooks,
    pub tokens: Vec<Tok>,
    pub position: usize,
    pub pending: Vec<Tok>,
    pub pending_origins: Vec<(usize, Origin)>,
    pub last_origin: Option<Origin>,
    pub last_popped_included: bool,
    pub last_word_origin: Option<Origin>,
    pub expansion_call: Option<(Tok, Origin, bool)>,
    /// The expansion depth of the last consumed token.
    pub last_depth: u8,
    pub after_newcommand_at: Option<usize>,
    pub block_start: bool,
    pub overlay_end: usize,
    /// The spaces between a control word and the overlay after it.
    pub overlay_spaces: Text,
    pub fi_profile: FiProfile,
    pub macros: Scoped<Macro>,
    pub environments: Scoped<EnvironmentMacro>,
    pub group_level: u32,
    pub global: bool,
    pub code_text: usize,
    pub math_mode: Option<bool>,
    pub extensions: Extensions,
    pub native_features: bool,
    pub image_suffix: Text,
    pub image_suffix_bytes_left: u64,
    pub depth: usize,
    pub max_depth: usize,
    pub expanded: usize,
    pub max_expanded: usize,
    pub budget_spent: std::cell::Cell<bool>,
    pub recorders: Recorders,
    pub floats: Vec<Float>,
    pub level_offset: i64,
    pub identifiers: Identifiers,
    pub sections: SectionCounter,
    pub section_numbers: Vec<(Text, Text)>,
    pub has_section_refs: bool,
    pub theorems: Theorems,
    pub series: SeriesCounts,
    pub note_count: u64,
    pub active_note: Option<u64>,
    pub footnote_marks: HashMap<Text, usize>,
    pub footnote_text: Vec<Option<Vec<weavon_ast::Block>>>,
    pub meta: Meta,
    pub context: &'c mut Context,
    pub finished: bool,
    pub input: &'a str,
    pub spans: Option<weavon_core::SpanRecorder>,
    pub source_end: usize,
    pub pool: TextPool,
    pub max_input_bytes: usize,
    pub included_bytes: usize,
    pub line_offsets: std::cell::OnceCell<Vec<usize>>,
    pub utf8_checkpoints: std::cell::OnceCell<Vec<usize>>,
    pub last_line_idx: std::cell::Cell<usize>,
    pub line_cursor: std::cell::Cell<(usize, u32, usize, u32)>,
    pub inline_bufs: Vec<Vec<Inline>>,
    pub bumps: usize,
    pub unread: usize,
    pub rounds: usize,
    /// True after a check found a cancel or the deadline. The next
    /// [`Parser::round`] stops the parser.
    pub late: std::cell::Cell<bool>,
    /// The work of the lookaheads that expand macros to find the end of math.
    pub speculative_rounds: usize,
    pub input_tokens: usize,
    /// No token from this index on is a run of text.
    pub text_runs_end: usize,
    pub source_name: Text,
    pub copies: usize,
    pub copied: usize,
    pub repeated_cell_bytes: usize,
    pub div_rule: DivRule,
    pub environment_marks: std::cell::OnceCell<EnvironmentMarks>,
    pub group_ends: std::cell::OnceCell<GroupEnds>,
    pub literal_group_ends: std::cell::OnceCell<GroupEnds>,
    /// The [`GroupDepths`] of the input tokens.
    pub group_depths: std::cell::OnceCell<GroupDepths>,
    pub closes: ClosesTables,
    /// For each input token, `index + 1` of the next token that starts a block,
    /// plus whether any conditional or include command appears in the input.
    pub next_block_tokens: std::cell::OnceCell<(Vec<u32>, bool)>,
    /// Budget for bounded local block-group scans before building `next_block_tokens`.
    pub group_block_scans: std::cell::Cell<usize>,
    pub failed_arguments: Option<(usize, usize, usize)>,
    pub failed_unknown_block_end: usize,
    /// By [`Delimiters::id`], the places where the macro has no match.
    pub failed_delimiters: Vec<Option<RangeInclusive<usize>>>,
    pub next_delimiter_id: usize,
    pub restricted_inlines: bool,
    pub in_list: bool,
    /// The value of `copies` in a `(...)` note of `\cites`.
    pub note_copies: Option<usize>,
    pub field: Option<FieldOptions>,
    pub cell_copies: usize,
    pub top_depth: usize,
    pub in_preamble: bool,
    /// The end of the package file that the parser reads, or `None` outside
    /// a package file. An error at the end of a package file names it.
    pub package_end: Option<SourcePos>,
    pub file_contents: HashMap<Text, Text>,
    /// A macro of the document has a conditional word in its body.
    pub macros_open: bool,
    pub flags: Scoped<bool>,
    pub changed_words: Vec<Text>,
    pub flag_work: std::cell::Cell<usize>,
    pub flag_changes: usize,
    pub toggles: Scoped<bool>,
    pub conditionals: std::cell::OnceCell<std::cell::RefCell<ConditionalMarks>>,
    pub skips: Skips,
    /// The chosen branches of the conditionals of the input, by the index of
    /// their first token. See [`Parser::next_depth`].
    pub branches: ByIndex<Branch>,
    /// The start of the body of the innermost environment. See [`Body`].
    pub body: Option<Body>,
    pub quote_kinds: Vec<QuoteType>,
    pub titlecase_exclusions: Vec<Text>,
    pub case_depth: usize,
    pub translation_tables: TranslationTables,
    pub scanned: std::cell::Cell<usize>,
    /// The tokens that [`Parser::group_close_in_expansion`] read so far.
    pub expansion_scans: std::cell::Cell<usize>,
    /// The number of tokens that the lookaheads for the end of math and for
    /// conditionals in `pending` and in macros read, plus the number of closes
    /// that a new value of a flag removed.
    pub rescans: std::cell::Cell<usize>,
    /// True while the parse error of `$` math has no handler yet.
    pub math_failed: bool,
}

impl<'a, 'c> Parser<'a, 'c> {
    pub fn new(
        input: &'a str,
        extensions: Extensions,
        context: &'c mut Context,
        cold: &'static ColdHooks,
    ) -> R<Self> {
        let max_input_bytes = usize::try_from(context.limits.max_input_size)
            .unwrap_or(usize::MAX)
            .min(MAX_SPAN_BYTES);
        if input.len() > max_input_bytes {
            return Err(Stop::InputLimit);
        }
        let mut pool = TextPool::with_max_bytes(max_input_bytes);
        let tokenized = tokenize(
            input,
            &mut pool,
            extensions.contains(Extension::LiterateHaskell),
            context,
        )?;
        let level_offset = if tokenized.has_part {
            2
        } else if tokenized.has_chapter {
            1
        } else {
            0
        };
        let tokens = tokenized.tokens;
        Ok(Parser {
            cold,
            spans: context.span_recorder(),
            source_end: 0,
            input_tokens: tokenized.logical_tokens,
            text_runs_end: if tokenized.has_text_runs {
                usize::MAX
            } else {
                0
            },
            tokens,
            position: 0,
            pending: Vec::new(),
            pending_origins: Vec::new(),
            last_origin: None,
            last_popped_included: false,
            last_word_origin: None,
            expansion_call: None,
            last_depth: 0,
            after_newcommand_at: None,
            block_start: false,
            overlay_end: usize::MAX,
            overlay_spaces: Text::default(),
            fi_profile: FiProfile::default(),
            macros: Scoped::default(),
            environments: Scoped::default(),
            group_level: 0,
            global: false,
            code_text: 0,
            math_mode: None,
            extensions,
            native_features: false,
            image_suffix: Text::default(),
            image_suffix_bytes_left: context.limits.max_output_size,
            depth: 0,
            max_depth: context.limits.max_nesting_depth,
            expanded: 0,
            max_expanded: context.limits.max_macro_expansions,
            budget_spent: std::cell::Cell::new(false),
            recorders: Recorders::default(),
            floats: Vec::new(),
            level_offset,
            identifiers: Identifiers::default(),
            sections: SectionCounter::default(),
            section_numbers: Vec::new(),
            has_section_refs: false,
            theorems: Theorems::default(),
            series: SeriesCounts::default(),
            note_count: 0,
            active_note: None,
            footnote_marks: HashMap::new(),
            footnote_text: Vec::new(),
            meta: Meta::default(),
            context,
            finished: false,
            input,
            pool,
            max_input_bytes,
            included_bytes: 0,
            line_offsets: std::cell::OnceCell::new(),
            utf8_checkpoints: std::cell::OnceCell::new(),
            last_line_idx: std::cell::Cell::new(0),
            line_cursor: std::cell::Cell::new((0, 1, 0, 0)),
            inline_bufs: Vec::new(),
            bumps: 0,
            unread: 0,
            rounds: 0,
            late: std::cell::Cell::new(false),
            speculative_rounds: 0,
            source_name: Text::default(),
            copies: 0,
            copied: 0,
            repeated_cell_bytes: 0,
            div_rule: DivRule::default(),
            environment_marks: std::cell::OnceCell::new(),
            group_ends: std::cell::OnceCell::new(),
            literal_group_ends: std::cell::OnceCell::new(),
            group_depths: std::cell::OnceCell::new(),
            closes: ClosesTables::default(),
            next_block_tokens: std::cell::OnceCell::new(),
            group_block_scans: std::cell::Cell::new(0),
            failed_arguments: None,
            failed_unknown_block_end: 0,
            failed_delimiters: Vec::new(),
            next_delimiter_id: 0,
            restricted_inlines: false,
            in_list: false,
            note_copies: None,
            field: None,
            cell_copies: 0,
            top_depth: 0,
            in_preamble: false,
            package_end: None,
            file_contents: HashMap::new(),
            scanned: std::cell::Cell::new(0),
            expansion_scans: std::cell::Cell::new(0),
            rescans: std::cell::Cell::new(0),
            math_failed: false,
            quote_kinds: Vec::new(),
            titlecase_exclusions: Vec::new(),
            case_depth: 0,
            translation_tables: Vec::new(),
            flags: Scoped::default(),
            changed_words: Vec::new(),
            flag_work: std::cell::Cell::new(0),
            macros_open: false,
            flag_changes: 0,
            toggles: Scoped::default(),
            skips: Skips::default(),
            branches: ByIndex::default(),
            body: None,
            conditionals: std::cell::OnceCell::new(),
        })
    }

    #[inline]
    pub fn take_inlines(&mut self) -> Inlines {
        self.take_inlines_cap(16)
    }

    #[inline]
    pub fn take_inlines_cap(&mut self, cap: usize) -> Inlines {
        Inlines(
            self.inline_bufs
                .pop()
                .unwrap_or_else(|| Vec::with_capacity(cap)),
        )
    }

    #[inline]
    pub fn recycle_inlines(&mut self, mut inlines: Inlines) {
        inlines.0.clear();
        if inlines.0.capacity() >= 16 && self.inline_bufs.len() < 32 {
            self.inline_bufs.push(inlines.0);
        }
    }

    #[inline]
    pub fn finish_inlines(&mut self, inlines: Inlines) -> Vec<Inline> {
        if inlines.0.is_empty() {
            self.recycle_inlines(inlines);
            return Vec::new();
        }
        if inlines.0.capacity() == inlines.0.len() || inlines.0.len() >= 4096 {
            return inlines.0;
        }
        let mut inlines = inlines;
        let exact = inlines.drain_exact();
        self.recycle_inlines(inlines);
        exact
    }

    #[inline]
    pub fn finish_inlines_trimmed(&mut self, mut inlines: Inlines) -> Vec<Inline> {
        let is_space = |inline: &Inline| matches!(inline, Inline::Space | Inline::SoftBreak);
        while inlines.0.last().is_some_and(is_space) {
            inlines.0.pop();
        }
        if inlines.0.is_empty() {
            self.recycle_inlines(inlines);
            return Vec::new();
        }
        if !inlines.0.first().is_some_and(is_space) && inlines.0.capacity() == inlines.0.len() {
            return inlines.0;
        }
        if inlines.0.len() >= 4096 {
            let lead = inlines.0.iter().take_while(|i| is_space(i)).count();
            if lead > 0 {
                inlines.0.drain(..lead);
            }
            return inlines.0;
        }
        let exact = inlines.drain_trimmed_exact();
        self.recycle_inlines(inlines);
        exact
    }

    #[inline]
    pub fn start_record(&mut self) {
        self.recorders.start("");
    }

    #[inline]
    pub fn start_record_with(&mut self, prefix: &str) {
        self.recorders.start(prefix);
    }

    #[inline]
    pub fn stop_record(&mut self) -> Text {
        self.recorders.stop()
    }

    #[inline]
    pub fn raw_tex(&self) -> bool {
        self.extensions.contains(Extension::RawTex)
    }

    pub fn source_start(&self) -> Option<usize> {
        self.spans.as_ref()?;
        let tok = self.peek_raw()?;
        (tok.depth == 0 && tok.span.is_source()).then(|| tok.span.byte_start())
    }

    pub fn record_span(&mut self, kind: weavon_core::NodeKind, start: usize) {
        let next = self
            .tokens
            .get(self.raw_position())
            .filter(|tok| tok.span.is_source() && tok.span.byte_start() >= start)
            .map_or(self.source_end.max(start), |tok| tok.span.byte_start());
        let end = if self.pending.is_empty() {
            next
        } else {
            self.source_end.max(start)
        };
        let Some(text) = self.input.get(start..end) else {
            return;
        };
        let end = start + text.trim_end().len();
        if let (Some(recorder), Some(span)) = (
            self.spans.as_mut(),
            weavon_core::SourceSpan::from_range(start..end),
        ) {
            recorder.record(kind, span);
        }
    }

    pub fn unexpected_word(&self) -> Stop {
        self.peek_raw()
            .map_or(Stop::Unexpected(Text::default()), |tok| {
                let spelling = self.diagnostic_spelling(tok, self.ahead().nth(1));
                self.error_at(tok, &weavon_ast::join_text!("unexpected ", spelling))
            })
    }

    pub fn diagnostic_spelling(&self, tok: &Tok, next: Option<&Tok>) -> Text {
        let raw_text = self.tok_text(tok);
        let text = if tok.tag() == KindTag::TextRun {
            raw_text.split(' ').next().unwrap_or(raw_text)
        } else {
            raw_text
        };
        match tok.kind() {
            Kind::Par | Kind::Newline if text.starts_with('\n') => "\n".into(),
            Kind::Word | Kind::Par => match next.filter(|next| next.tag() == KindTag::Space) {
                Some(space) => {
                    let mut out = weavon_core::shared::text_from(text);
                    out.push_str(self.tok_text(space));
                    out
                }
                None => weavon_core::shared::text_from(text),
            },
            _ => weavon_core::shared::text_from(text),
        }
    }

    #[inline]
    pub fn is_env_name_ahead(&self, expected: &str) -> bool {
        if !self.finished
            && self.pending.is_empty()
            && self.skips.is_empty()
            && let Some([open, letters, close]) =
                self.tokens.get(self.position + 1..self.position + 4)
            && open.tag() == KindTag::Open
            && letters.tag() == KindTag::Letters
            && letters.span.is_source()
            && close.tag() == KindTag::Close
        {
            let s = letters.span.byte_start();
            return self.input.at(s..s + letters.span.len()) == expected;
        }
        self.environment_name_ahead_cow().as_deref() == Some(expected)
    }

    pub fn environment_name_ahead_cow(&self) -> Option<std::borrow::Cow<'a, str>> {
        if !self.finished
            && self.pending.is_empty()
            && self.skips.is_empty()
            && let Some([open, letters, close]) =
                self.tokens.get(self.position + 1..self.position + 4)
            && open.tag() == KindTag::Open
            && letters.tag() == KindTag::Letters
            && letters.span.is_source()
            && close.tag() == KindTag::Close
        {
            let s = letters.span.byte_start();
            return Some(std::borrow::Cow::Borrowed(
                self.input.at(s..s + letters.span.len()),
            ));
        }
        name_in_cow(self.ahead_from(1).take(64), self.input, &self.pool)
    }

    pub fn environment_name_ahead(&self) -> Option<Text> {
        self.environment_name_ahead_cow()
            .map(|name| weavon_core::shared::text_from(&name))
    }

    pub fn environment_name_ahead_of_argument(&self) -> Option<std::borrow::Cow<'a, str>> {
        name_in_cow(self.ahead().take(64), self.input, &self.pool)
    }

    #[inline]
    pub fn word_bytes_cannot_expand(&self, bytes: &[u8]) -> bool {
        if !self.flags.is_empty() {
            return false;
        }
        if bytes.len() < 2 || bytes[0] != b'\\' {
            return false;
        }
        let w = bytes.at(1..);
        let b0 = w.copy_at(0);
        if !self.macros.is_empty() && self.macros.may_contain_byte(b0) {
            return false;
        }
        if !self.environments.is_empty() && matches!(b0, b'b' | b'e') {
            return false;
        }
        w.len() < 5 || !is_builtin_expandable_prefix(b0, w[1], w.len())
    }

    #[inline]
    fn word_cannot_expand(&self, tok: &Tok) -> bool {
        self.word_bytes_cannot_expand(tok.text(self.input, &self.pool).as_bytes())
    }

    /// False when `tok` as the next token cannot expand.
    #[inline]
    pub fn can_expand(&self, tok: &Tok) -> bool {
        if tok.frozen {
            return false;
        }
        match tok.tag() {
            KindTag::Word => !self.word_cannot_expand(tok),
            KindTag::Symbol
                if !self.macros.is_empty() && self.extensions.contains(Extension::LatexMacros) =>
            {
                let p = tok.raw_payload();
                let b = if p < 128 { p as u8 } else { 127 };
                self.macros.may_contain_byte(b)
            }
            _ => false,
        }
    }

    #[inline]
    pub fn expand(&mut self) -> R<()> {
        if self.peek_raw().is_some_and(|tok| self.can_expand(tok)) {
            (self.cold.expand_slow)(self)
        } else {
            Ok(())
        }
    }
}

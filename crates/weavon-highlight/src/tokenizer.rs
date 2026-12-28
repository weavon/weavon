//! Thin wrappers around `weavon-highlight-core`'s hot tokenizer, supplying
//! cold regex hooks from `crate::regex::COLD_HOOKS`.

pub(crate) mod rule_index;
pub(crate) mod static_prefix;
#[cfg(test)]
mod tests;

use std::time::Instant;

use crate::regex::COLD_HOOKS;
use crate::registry::Registry;
use crate::syntax::Syntax;
use crate::token::{SourceLine, TokenType};

#[cfg(test)]
pub(crate) use crate::token::Token;
pub use weavon_highlight_core::tokenizer::HighlightError;
#[cfg(test)]
pub(crate) use weavon_highlight_core::tokenizer::{
    EngineCheck, REGEX_STEPS_PER_BYTE, Tokenizer, lines, normalize,
};

/// Highlights `text` with `syntax`. `registry` supplies the contexts of
/// other syntaxes for context switches and `IncludeRules`. `max_depth` is
/// the largest size of the context stack; a deeper push is an error.
///
/// ```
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
#[inline]
pub fn highlight(
    registry: &Registry,
    syntax: &Syntax,
    text: &str,
    max_depth: usize,
) -> Result<Vec<SourceLine>, String> {
    weavon_highlight_core::tokenizer::highlight(
        registry.as_lookup(),
        COLD_HOOKS,
        syntax,
        text,
        max_depth,
    )
}

/// Highlights `text` as [`highlight`] does, and stops when `deadline`
/// passes. The highlighter checks the deadline before the first line and
/// then after each part of the work, also in a long line. `None` is no
/// deadline.
///
/// ```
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
#[inline]
pub fn highlight_with_deadline(
    registry: &Registry,
    syntax: &Syntax,
    text: &str,
    max_depth: usize,
    deadline: Option<Instant>,
) -> Result<Vec<SourceLine>, HighlightError> {
    weavon_highlight_core::tokenizer::highlight_with_deadline(
        registry.as_lookup(),
        COLD_HOOKS,
        syntax,
        text,
        max_depth,
        deadline,
    )
}

/// Reusable scratch state for [`SliceSession::tokenize_slices`], caching
/// resolved context targets and internal buffers across code blocks that share
/// a [`Registry`].
pub struct SliceSession<'s>(weavon_highlight_core::SliceSessionCore<'s>);

impl<'s> SliceSession<'s> {
    /// Creates an empty session bound to `registry`.
    #[inline]
    pub fn new(registry: &'s Registry) -> Self {
        Self(weavon_highlight_core::SliceSessionCore::new(
            registry.as_lookup(),
            COLD_HOOKS,
        ))
    }

    /// Highlights `text` into borrowed `(line_index, token_type, slice)` callbacks,
    /// reusing cached context targets and scratch buffers from earlier calls.
    ///
    /// # Errors
    ///
    /// Returns the same error as [`highlight`].
    #[inline(always)]
    pub fn tokenize_slices<'text>(
        &mut self,
        syntax: &'s Syntax,
        text: &'text str,
        max_depth: usize,
        emit: impl FnMut(usize, TokenType, &'text str),
    ) -> Result<(), String> {
        self.0.tokenize_slices(syntax, text, max_depth, emit)
    }

    /// Highlights `text` into borrowed `(line_index, token_type, slice)` callbacks
    /// and returns the number of lines (`text` lines, `0` for empty input).
    ///
    /// # Errors
    ///
    /// Returns [`HighlightError::DeadlinePassed`] when `deadline` passes, or
    /// [`HighlightError::Failed`] for syntax or depth errors.
    #[inline(always)]
    pub fn tokenize_slices_counted<'text>(
        &mut self,
        syntax: &'s Syntax,
        text: &'text str,
        max_depth: usize,
        deadline: Option<Instant>,
        emit: impl FnMut(usize, TokenType, &'text str),
    ) -> Result<usize, HighlightError> {
        self.0
            .tokenize_slices_counted(syntax, text, max_depth, deadline, emit)
    }
}

/// Highlights `text` into borrowed `(line_index, token_type, slice)` callbacks
/// without allocating intermediate `Vec<SourceLine>` or per-token `String`s.
///
/// # Errors
///
/// Returns the same error as [`highlight`]. The callback can receive slices
/// before an error occurs.
#[inline(always)]
pub fn tokenize_slices<'text>(
    registry: &Registry,
    syntax: &Syntax,
    text: &'text str,
    max_depth: usize,
    emit: impl FnMut(usize, TokenType, &'text str),
) -> Result<(), String> {
    weavon_highlight_core::tokenizer::tokenize_slices(
        registry.as_lookup(),
        COLD_HOOKS,
        syntax,
        text,
        max_depth,
        emit,
    )
}

#[cfg(test)]
pub(crate) fn tokenize(
    registry: &Registry,
    syntax: &Syntax,
    text: &str,
    max_depth: usize,
) -> Result<Vec<SourceLine>, String> {
    weavon_highlight_core::tokenizer::tokenize(registry, COLD_HOOKS, syntax, text, max_depth)
}

#[cfg(test)]
pub(crate) fn worst_regex_steps_per_byte(
    registry: &Registry,
    syntax: &Syntax,
    text: &str,
) -> Result<usize, String> {
    weavon_highlight_core::tokenizer::worst_regex_steps_per_byte(registry, COLD_HOOKS, syntax, text)
}

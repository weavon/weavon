//! Fast same-line literal token checks and shared view/rule types for
//! `weavon-markdown`'s cold `TokenIndex`.

use weavon_core::{Extension, Extensions};

use crate::block::{Ln, starts_comment_or_pi};

mod same_line;

pub use same_line::same_line_tokens_stay_on_line;

/// A line index and a byte offset in that line.
pub type Position = (usize, usize);

/// The active inline syntax and the blank-line rule of the calling block.
#[derive(Clone, Copy, Default)]
pub struct TokenRules {
    pub math: bool,
    pub raw_html: bool,
    pub comment_over_blank: bool,
    pub single_backslash_math: bool,
    pub double_backslash_math: bool,
    pub attributes: bool,
    pub all_symbols_escapable: bool,
    /// A math environment of raw TeX, such as `\begin{align}`, is an inline
    /// literal up to its `\end`.
    pub raw_tex: bool,
}

impl TokenRules {
    /// Takes the token syntax from the reader extensions.
    pub fn from_extensions(exts: Extensions, comment_over_blank: bool) -> Self {
        Self {
            math: exts.contains(Extension::TexMathDollars),
            raw_html: exts.contains(Extension::RawHtml),
            comment_over_blank,
            single_backslash_math: exts.contains(Extension::TexMathSingleBackslash),
            double_backslash_math: exts.contains(Extension::TexMathDoubleBackslash),
            attributes: exts.contains(Extension::BracketedSpans)
                || exts.contains(Extension::InlineCodeAttributes)
                || exts.contains(Extension::LinkAttributes),
            all_symbols_escapable: exts.contains(Extension::AllSymbolsEscapable),
            raw_tex: exts.contains(Extension::RawTex),
        }
    }
}

/// The lines of a slice, starting at line index `at`.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub lines: &'a [Ln],
    pub at: usize,
}

impl<'a> View<'a> {
    pub fn text(self, j: usize) -> Option<&'a str> {
        self.lines.get(j.checked_sub(self.at)?).map(Ln::t)
    }

    pub fn byte(self, (j, i): Position) -> Option<u8> {
        self.text(j)?.as_bytes().get(i).copied()
    }

    pub fn advance(self, (j, i): Position, n: usize) -> Position {
        (j, i + n)
    }

    /// The index line after the last line of the view.
    pub fn end(self) -> usize {
        self.at + self.lines.len()
    }
}

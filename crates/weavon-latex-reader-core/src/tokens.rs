//! The token level: TeX category codes of a plain LaTeX document.
//!
//! The tokenizer keeps byte spans into the input (or a side arena for
//! synthetic and included tokens), so that `Tok` is `Copy` with no per-token
//! heap allocation while preserving exact source text for `raw_tex` and math.

use std::collections::HashMap;

use weavon_ast::Text;
use weavon_core::Context;

use crate::parse::{R, Stop};

mod kind;
mod pool;
mod tokenizer;
mod verbatim;

pub use kind::{Kind, KindTag, Tok};
pub use pool::{SpanLimit, TextPool, TextSpan};
pub(crate) use tokenizer::MAX_TEXT_RUN;
use tokenizer::Tokenizer;
pub use verbatim::listings_language;

/// The longest environment name that the tokenizer looks for after `\begin`.
const MAX_NAME_LENGTH: usize = 64;
/// The longest verbatim URL argument; a longer one is read as tokens.
const MAX_URL_LENGTH: usize = 8192;
pub const BYTES_PER_DEADLINE_CHECK: usize = 1 << 14;

/// High bit of `TextSpan::start`: 0 means slice of `Parser::input`, 1 means
/// slice of `TextPool::arena`.
const ARENA_BIT: u32 = 1 << 31;

/// Maximum byte length representable by either backing store of `TextSpan`
/// (`< 2 GiB`, keeping the high bit reserved for `ARENA_BIT`).
pub const MAX_SPAN_BYTES: usize = (ARENA_BIT - 1) as usize;

const _: () = assert!(std::mem::size_of::<Tok>() <= 16);

/// Computes the 1-based `(line, column)` of a byte offset in `input`.
#[cfg(test)]
pub fn line_column_at(input: &str, byte_offset: usize) -> (u32, u32) {
    let clamped = byte_offset.min(input.len());
    let prefix = input.get(..clamped).unwrap_or(input);
    let mut line = 1u32;
    let mut last_nl = 0usize;
    for (idx, b) in prefix.bytes().enumerate() {
        if b == b'\n' {
            line = line.saturating_add(1);
            last_nl = idx + 1;
        }
    }
    let col = prefix[last_nl..].chars().count() + 1;
    (line, u32::try_from(col).unwrap_or(u32::MAX))
}

/// Result of tokenizing the primary document input.
pub struct Tokenized {
    pub tokens: Vec<Tok>,
    pub logical_tokens: usize,
    pub has_text_runs: bool,
    pub has_part: bool,
    pub has_chapter: bool,
}

/// Splits the primary input into tokens with source spans pointing into `input`.
pub fn tokenize(
    input: &str,
    pool: &mut TextPool,
    literate_haskell: bool,
    context: &Context,
) -> R<Tokenized> {
    if context.check_deadline().is_err() {
        return Err(Stop::Late);
    }
    let base_start = TextSpan::try_source(0, input.len())?.start;
    // Growing the buffer after the first deadline check can copy its full capacity.
    let capacity = (input.len() / 4 + 32).min(BYTES_PER_DEADLINE_CHECK);
    let mut tokenizer = Tokenizer {
        context,
        input,
        bytes: input.as_bytes(),
        pos: 0,
        at_letter: false,
        expl_syntax: false,
        literate_haskell,
        coalesce_text_runs: !literate_haskell,
        extra_logical_tokens: 0,
        has_text_runs: false,
        out: Vec::with_capacity(capacity),
        line_end: 0,
        line_last: HashMap::new(),
        pool,
        base_start,
        has_part: false,
        has_chapter: false,
        stop_at_endinput: false,
        open_groups: 0,
        error: None,
    };
    tokenizer.run()?;
    let logical_tokens = tokenizer.out.len() + tokenizer.extra_logical_tokens;
    Ok(Tokenized {
        tokens: tokenizer.out,
        logical_tokens,
        has_text_runs: tokenizer.has_text_runs,
        has_part: tokenizer.has_part,
        has_chapter: tokenizer.has_chapter,
    })
}

/// Tokenizes auxiliary text (included files, `\DeclareMathOperator`, etc.) into
/// `pool.arena`, returning tokens whose spans are arena-backed.
pub fn tokenize_into_arena(
    text: &str,
    pool: &mut TextPool,
    literate_haskell: bool,
    context: &Context,
) -> R<Vec<Tok>> {
    if context.check_deadline().is_err() {
        return Err(Stop::Late);
    }
    if text.is_empty() {
        return Ok(Vec::new());
    }
    pool.check_additional(text.len())?;
    let base = pool.arena.len();
    let base_start = TextSpan::try_arena(base, text.len())?.start;
    let capacity = (text.len() / 3 + 8).min(BYTES_PER_DEADLINE_CHECK);
    let mut tokenizer = Tokenizer {
        context,
        input: text,
        bytes: text.as_bytes(),
        pos: 0,
        at_letter: false,
        expl_syntax: false,
        literate_haskell,
        coalesce_text_runs: false,
        extra_logical_tokens: 0,
        has_text_runs: false,
        out: Vec::with_capacity(capacity),
        line_end: 0,
        line_last: HashMap::new(),
        pool,
        base_start,
        has_part: false,
        has_chapter: false,
        stop_at_endinput: false,
        open_groups: 0,
        error: None,
    };
    tokenizer.run()?;
    let tokens = tokenizer.out;
    pool.arena.push_str(text);
    Ok(tokens)
}

/// Tokenizes an included file with source-relative spans pointing into `text`,
/// stopping immediately at the first top-level `\endinput` so ignored tails are
/// neither tokenized nor retained in the parser's `TextPool`.
pub fn tokenize_for_include(
    text: &str,
    pool: &mut TextPool,
    literate_haskell: bool,
    context: &Context,
) -> R<Vec<Tok>> {
    if context.check_deadline().is_err() {
        return Err(Stop::Late);
    }
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let base_start = TextSpan::try_source(0, text.len())?.start;
    let capacity = (text.len() / 3).min(4096) + 8;
    let mut tokenizer = Tokenizer {
        context,
        input: text,
        bytes: text.as_bytes(),
        pos: 0,
        at_letter: false,
        expl_syntax: false,
        literate_haskell,
        coalesce_text_runs: false,
        extra_logical_tokens: 0,
        has_text_runs: false,
        out: Vec::with_capacity(capacity),
        line_end: 0,
        line_last: HashMap::new(),
        pool,
        base_start,
        has_part: false,
        has_chapter: false,
        stop_at_endinput: true,
        open_groups: 0,
        error: None,
    };
    tokenizer.run()?;
    Ok(tokenizer.out)
}

#[cfg(test)]
mod tests {
    use weavon_core::CancelToken;

    use super::*;

    #[test]
    fn a_cancelled_context_stops_each_tokenizer() {
        let token = CancelToken::new();
        token.cancel();
        let mut context = Context::pure();
        context.set_cancel_token(Some(token));
        let mut pool = TextPool::default();
        let main = tokenize("a", &mut pool, false, &context);
        assert_eq!(main.map(|main| main.tokens), Err(Stop::Late));
        let part = tokenize_into_arena("a", &mut pool, false, &context);
        assert_eq!(part, Err(Stop::Late));
        let file = tokenize_for_include("a", &mut pool, false, &context);
        assert_eq!(file, Err(Stop::Late));
    }

    #[test]
    fn one_long_token_only_reserves_the_first_window() {
        let input = "x".repeat(8 * BYTES_PER_DEADLINE_CHECK);
        let tokens = tokenize(&input, &mut TextPool::default(), false, &Context::pure())
            .expect("tokenize")
            .tokens;
        assert_eq!(tokens.len(), 1);
        assert!(tokens.capacity() <= BYTES_PER_DEADLINE_CHECK);
    }

    #[test]
    fn the_last_partial_window_does_not_grow_a_full_document_of_tokens() {
        for unit in ["[", "%\n"] {
            let input = format!(
                "\\foo{}[a]\n",
                unit.repeat(8 * BYTES_PER_DEADLINE_CHECK / unit.len())
            );
            let tokens = tokenize(&input, &mut TextPool::default(), false, &Context::pure())
                .expect("tokenize")
                .tokens;
            assert_eq!(tokens.len(), input.len() - 3);
            assert!(
                tokens.capacity() <= input.len(),
                "{unit:?} reserved {} tokens for {} bytes",
                tokens.capacity(),
                input.len()
            );
        }
    }

    #[test]
    fn a_run_of_many_windows_is_one_token() {
        const WINDOW: usize = BYTES_PER_DEADLINE_CHECK;
        for (start, part, end) in [
            ("", "a", " "),
            ("", "é", " "),
            ("a", " ", "b"),
            ("%", "a", "\n"),
            ("\\", "a", " "),
            ("\\a", "é", " "),
            ("\\verb|", "a", "| "),
            ("\\begin{verbatim}", "a", "\\end{verbatim}"),
            ("\\begin{verbatim}", "é", "\\end{verbatim}"),
            ("\\begin{verbatim}", "\\", "\\end{verbatim}"),
        ] {
            for len in (WINDOW - 20..WINDOW + 3).chain(2 * WINDOW - 20..2 * WINDOW + 3) {
                let run = part.repeat(len / part.len());
                let input = format!("{start}{run}{end}");
                let mut pool = TextPool::default();
                let tokens = tokenize(&input, &mut pool, false, &Context::pure())
                    .expect("tokenize")
                    .tokens;
                let longest = tokens
                    .iter()
                    .map(|tok| tok.text(&input, &pool))
                    .max_by_key(|text| text.len());
                assert!(
                    longest.is_some_and(|text| text.contains(&run) && !text.contains(end)),
                    "{start:?} {part:?} {len}"
                );
            }
        }
    }

    #[test]
    fn control_words_symbols_and_groups() {
        let input = "\\emph{a1}\\% x";
        let mut pool = TextPool::default();
        let tokens = tokenize(input, &mut pool, false, &Context::pure())
            .expect("tokenize")
            .tokens;
        let summary: Vec<(Kind, &str)> = tokens
            .iter()
            .map(|tok| (tok.kind(), tok.text(input, &pool)))
            .collect();
        assert_eq!(
            summary,
            vec![
                (Kind::Word, "\\emph"),
                (Kind::Open, "{"),
                (Kind::Letters, "a1"),
                (Kind::Close, "}"),
                (Kind::Symbol('%'), "\\%"),
                (Kind::Space, " "),
                (Kind::Letters, "x"),
            ]
        );
    }

    #[test]
    fn blank_lines_make_one_paragraph_break() {
        let input = "a\n \n\nb\nc";
        let mut pool = TextPool::default();
        let kinds: Vec<Kind> = tokenize(input, &mut pool, false, &Context::pure())
            .expect("tokenize")
            .tokens
            .into_iter()
            .map(|tok| tok.kind())
            .collect();
        assert_eq!(
            kinds,
            vec![
                Kind::Letters,
                Kind::Par,
                Kind::Letters,
                Kind::Newline,
                Kind::Letters,
            ]
        );
    }

    #[test]
    fn verbatim_forms_keep_their_text() {
        let input = "\\verb|a %b|";
        let mut pool = TextPool::default();
        let tokens = tokenize(input, &mut pool, false, &Context::pure())
            .expect("tokenize")
            .tokens;
        assert!(matches!(tokens[1].kind(), Kind::Verb { .. }));
        assert_eq!(tokens[1].verb_body(input, &pool), "a %b");

        let input = "\\begin{verbatim}x}%\n\\end{verbatim}";
        let mut pool = TextPool::default();
        let tokens = tokenize(input, &mut pool, false, &Context::pure())
            .expect("tokenize")
            .tokens;
        assert_eq!(tokens[4].kind(), Kind::Verbatim);
        assert_eq!(tokens[4].text(input, &pool), "x}%\n");
        assert!(tokens[5].is_word("end", input, &pool));
    }

    #[test]
    fn positions_count_lines_and_columns() {
        let input = "a\n \\b";
        let mut pool = TextPool::default();
        let tokens = tokenize(input, &mut pool, false, &Context::pure())
            .expect("tokenize")
            .tokens;
        let last = &tokens[tokens.len() - 1];
        assert_eq!(line_column_at(input, last.span.byte_start()), (2, 2));
    }

    #[test]
    fn tok_size_is_at_most_16_bytes() {
        assert!(std::mem::size_of::<Tok>() <= 16);
    }

    #[test]
    fn text_span_and_pool_reject_bounds_overflow_without_panicking() {
        assert!(TextSpan::try_source(MAX_SPAN_BYTES, 0).is_ok());
        assert_eq!(TextSpan::try_source(MAX_SPAN_BYTES, 1), Err(SpanLimit));
        assert!(TextSpan::try_arena(MAX_SPAN_BYTES, 0).is_ok());
        assert_eq!(TextSpan::try_arena(MAX_SPAN_BYTES, 1), Err(SpanLimit));

        let near_end = TextSpan::try_arena(MAX_SPAN_BYTES - 4, 4).expect("fits");
        assert_eq!(near_end.try_offset_arena(1), Err(SpanLimit));
        assert_eq!(near_end.try_offset_arena(u32::MAX), Err(SpanLimit));

        let mut pool = TextPool::with_max_bytes(8);
        assert!(pool.push_str("12345").is_ok());
        assert_eq!(pool.push_str("6789"), Err(SpanLimit));
        assert_eq!(pool.arena_len(), 5);
        assert_eq!(
            tokenize_into_arena("abcd", &mut pool, false, &Context::pure()),
            Err(Stop::InputLimit)
        );
        assert_eq!(pool.arena_len(), 5);

        let mut other = TextPool::with_max_bytes(8);
        other.push_str("6789").expect("fits other");
        assert_eq!(pool.merge_from(other), Err(SpanLimit));
        assert_eq!(pool.arena_len(), 5);
    }

    #[test]
    fn unicode_control_words_and_non_letter_symbols() {
        let input = r"\café\α\foo1\'e\_\%\§";
        let mut pool = TextPool::default();
        let tokens = tokenize(input, &mut pool, false, &Context::pure())
            .expect("tokenize")
            .tokens;
        let summary: Vec<(Kind, &str)> = tokens
            .iter()
            .map(|tok| (tok.kind(), tok.text(input, &pool)))
            .collect();
        assert_eq!(
            summary,
            vec![
                (Kind::Word, r"\café"),
                (Kind::Word, r"\α"),
                (Kind::Word, r"\foo"),
                (Kind::Letters, "1"),
                (Kind::Symbol('\''), r"\'"),
                (Kind::Letters, "e"),
                (Kind::Symbol('_'), r"\_"),
                (Kind::Symbol('%'), r"\%"),
                (Kind::Symbol('§'), r"\§"),
            ]
        );
    }
}

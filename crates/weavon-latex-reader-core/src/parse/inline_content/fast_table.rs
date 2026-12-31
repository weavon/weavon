use super::*;
use weavon_ast::{Cell, Row};
use weavon_core::shared::text_from;

impl<'a, 'c> Parser<'a, 'c> {
    #[inline(never)]
    #[allow(
        clippy::too_many_arguments,
        reason = "internal zero-copy row scanner passing borrow state"
    )]
    pub fn scan_fast_table_row(
        &self,
        mut pos: usize,
        name: &str,
        columns: usize,
        code_text: bool,
        macro_mask: u128,
        env_non_empty: bool,
        extra_bumps: &mut usize,
        steps: &mut usize,
        scratch: &mut Inlines,
    ) -> R<Option<(Row, usize)>> {
        let tokens = &self.tokens;
        let input = self.input;
        let mut cells = Vec::with_capacity(columns);
        loop {
            if cells.len() >= columns {
                return Ok(None);
            }
            *steps += 1;
            if *steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            pos = skip_table_ws(tokens, pos, false, steps, self.context)?;
            if let Some((cell, next_pos, row_done)) = try_single_word_cell(tokens, pos, input) {
                cells.push(cell);
                pos = next_pos;
                if row_done {
                    if let Some(after_end) = finish_row_terminator(tokens, pos, &cells) {
                        pos = after_end;
                        break;
                    }
                    return Ok(None);
                }
                continue;
            }
            scratch.0.clear();
            let window = self.cell_window(pos, scratch)?;
            let mut plain =
                self.context.deadline().is_some() || self.context.cancel_token().is_some();
            let row_done = loop {
                *steps += 1;
                if *steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                    if plain {
                        discard_plain(scratch);
                    }
                    return Err(Stop::Late);
                }
                let end = tokens.len().min(pos + window);
                let (next_pos, added, all_inline) = plain_scan::scan_plain_inlines_tracked(
                    tokens,
                    input,
                    pos..end,
                    NO_DELIMITER,
                    code_text,
                    scratch,
                );
                plain &= all_inline;
                *extra_bumps += added;
                pos = next_pos;
                if pos >= end && pos < tokens.len() {
                    if self.context.check_deadline().is_err() {
                        if plain {
                            discard_plain(scratch);
                        }
                        return Err(Stop::Late);
                    }
                    continue;
                }
                let Some(&tok) = tokens.get(pos) else {
                    if plain && self.context.check_deadline().is_err() {
                        discard_plain(scratch);
                        return Err(Stop::Late);
                    }
                    return Ok(None);
                };
                match tok.tag() {
                    KindTag::Tab => {
                        pos += 1;
                        break false;
                    }
                    KindTag::Symbol if tok.raw_payload() == u32::from(b'\\') => {
                        break true;
                    }
                    KindTag::Dollar => {
                        plain = false;
                        if let Some((after_math, added, math)) = plain_scan::scan_fast_inline_math(
                            tokens,
                            input,
                            pos,
                            true,
                            false,
                            macro_mask,
                            env_non_empty,
                        ) {
                            scratch.0.push(Inline::Math(MathType::InlineMath, math));
                            *extra_bumps += added;
                            pos = after_math;
                            continue;
                        }
                        return Ok(None);
                    }
                    KindTag::Other
                        if !code_text
                            && tok.raw_payload() == u32::from(b'-')
                            && tokens.get(pos + 1).is_some_and(|t| {
                                t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'-')
                            }) =>
                    {
                        let is_em = tokens.get(pos + 2).is_some_and(|t| {
                            t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'-')
                        });
                        scratch.push_str(if is_em { "\u{2014}" } else { "\u{2013}" });
                        if let Some(Inline::Str(last)) = scratch.0.last()
                            && last.is_heap_allocated()
                        {
                            plain = false;
                        }
                        pos += if is_em { 3 } else { 2 };
                        continue;
                    }
                    KindTag::Word if tok.span.is_source() && !tok.frozen => {
                        let s = tok.span.byte_start();
                        let src = input.at(s..s + tok.span.len());
                        let w = src.strip_prefix('\\').unwrap_or(src);
                        if self.extensions.contains(Extension::LatexMacros)
                            && self.macros.contains_key(w)
                        {
                            return Ok(None);
                        }
                        if w == "end" && is_env_word(tokens, pos, input, "end", name) {
                            break true;
                        }
                        plain = false;
                        if matches!(w, "textbf" | "emph" | "textit" | "textsl" | "texttt")
                            && !overlay_may_follow(tokens, pos)
                            && tokens
                                .get(pos + 1)
                                .is_some_and(|t| t.tag() == KindTag::Open && t.span.len() == 1)
                            && let Some((after_cmd, added, _)) = try_fast_inline_cmd(
                                w.as_bytes(),
                                tokens.at(..tokens.len().min(pos + MAX_FAST_SCAN_TOKENS)),
                                input,
                                pos + 2,
                                code_text,
                                false,
                                false,
                                None,
                                scratch,
                            )
                        {
                            *extra_bumps += added;
                            pos = after_cmd;
                            continue;
                        }
                        return Ok(None);
                    }
                    _ => return Ok(None),
                }
            };
            if self.context.check_deadline().is_err() {
                if plain {
                    discard_plain(scratch);
                }
                return Err(Stop::Late);
            }
            let trimmed = take_cell(scratch);
            let cell = if trimmed.is_empty() {
                Cell::default()
            } else {
                Cell {
                    content: vec![Block::Plain(trimmed)],
                    ..Cell::default()
                }
            };
            cells.push(cell);
            if row_done {
                if tokens
                    .get(pos)
                    .is_some_and(|tok| tok.tag() == KindTag::Symbol)
                {
                    let Some(after_end) = finish_row_terminator(tokens, pos, &cells) else {
                        return Ok(None);
                    };
                    pos = after_end;
                }
                break;
            }
        }
        while cells.len() < columns {
            cells.push(Cell::default());
        }
        Ok(Some((
            Row {
                attr: Attr::default(),
                cells,
            },
            pos,
        )))
    }

    fn cell_window(&self, pos: usize, scratch: &mut Inlines) -> R<usize> {
        let tokens = &self.tokens;
        let mut window = MAX_FAST_SCAN_TOKENS;
        if pos < self.text_runs_end && tokens.len().saturating_sub(pos) > window {
            let mut size = 0;
            for (index, tok) in tokens.at(pos..).iter().enumerate() {
                if self.must_stop_at(index) {
                    return Err(Stop::Late);
                }
                size += match tok.tag() {
                    KindTag::TextRun => tok.raw_payload() as usize * 2 - 1,
                    KindTag::Space => 1,
                    _ => break,
                };
            }
            if size > DEADLINE_STEPS {
                scratch.0.reserve(size + 1);
                window = DEADLINE_STEPS / crate::tokens::MAX_TEXT_RUN;
            }
        }
        Ok(window)
    }
}

#[cfg(test)]
fn inline_only(item: &Inline) -> bool {
    match item {
        Inline::Str(text) => !text.is_heap_allocated(),
        Inline::Space | Inline::SoftBreak => true,
        _ => false,
    }
}

fn discard_plain(scratch: &mut Inlines) {
    std::mem::forget(scratch.0.drain(..));
}

fn take_cell(scratch: &mut Inlines) -> Vec<Inline> {
    if scratch.0.len() <= DEADLINE_STEPS {
        return scratch.drain_trimmed_exact();
    }
    let mut items = std::mem::take(&mut scratch.0);
    while matches!(items.last(), Some(Inline::Space | Inline::SoftBreak)) {
        items.pop();
    }
    let lead = items
        .iter()
        .take_while(|i| matches!(i, Inline::Space | Inline::SoftBreak))
        .count();
    items.drain(..lead);
    items
}

#[inline(never)]
fn finish_row_terminator(tokens: &[Tok], mut pos: usize, cells: &[Cell]) -> Option<usize> {
    pos += 1;
    let starred = tokens
        .get(pos)
        .is_some_and(|tok| tok.tag() == KindTag::Other && tok.raw_payload() == u32::from(b'*'));
    if starred {
        pos += 1;
    }
    let mut look = pos;
    while tokens.get(look).is_some_and(|t| is_option_space(t.tag())) {
        look += 1;
    }
    if tokens
        .get(look)
        .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'['))
    {
        return None;
    }
    if !starred
        && cells.len() == 1
        && cells[0].content.is_empty()
        && tokens.get(pos).is_some_and(|t| t.tag() == KindTag::Open)
    {
        return None;
    }
    Some(pos)
}

#[inline]
fn try_single_word_cell(tokens: &[Tok], pos: usize, input: &str) -> Option<(Cell, usize, bool)> {
    let tok = *tokens.get(pos)?;
    if !tok.span.is_source() || tok.tag() != KindTag::Letters {
        return None;
    }
    let mut next = pos + 1;
    while tokens.get(next).is_some_and(|t| is_option_space(t.tag())) {
        next += 1;
    }
    let term = *tokens.get(next)?;
    let (next_pos, row_done) = match term.tag() {
        KindTag::Tab => (next + 1, false),
        KindTag::Symbol if term.raw_payload() == u32::from(b'\\') => (next, true),
        _ => return None,
    };
    let s = tok.span.byte_start();
    let text = input.at(s..s + tok.span.len());
    Some((
        Cell {
            content: vec![Block::Plain(vec![Inline::Str(text_from(text))])],
            ..Cell::default()
        },
        next_pos,
        row_done,
    ))
}

#[inline(never)]
pub fn is_env_word(tokens: &[Tok], pos: usize, input: &str, cmd: &str, name: &str) -> bool {
    let Some([word, open, letters, close]) = tokens.get(pos..pos + 4) else {
        return false;
    };
    if word.tag() != KindTag::Word
        || !word.span.is_source()
        || word.frozen
        || open.tag() != KindTag::Open
        || open.span.len() != 1
        || letters.tag() != KindTag::Letters
        || !letters.span.is_source()
        || close.tag() != KindTag::Close
        || close.span.len() != 1
    {
        return false;
    }
    let ws = word.span.byte_start();
    let wsrc = input.at(ws..ws + word.span.len());
    if wsrc.strip_prefix('\\') != Some(cmd) {
        return false;
    }
    let ls = letters.span.byte_start();
    input.at(ls..ls + letters.span.len()) == name
}

#[inline]
pub fn skip_table_ws(
    tokens: &[Tok],
    mut pos: usize,
    skip_par: bool,
    steps: &mut usize,
    context: &Context,
) -> R<usize> {
    while tokens
        .get(pos)
        .is_some_and(|t| is_option_space(t.tag()) || (skip_par && t.tag() == KindTag::Par))
    {
        pos += 1;
        *steps += 1;
        if *steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
    }
    Ok(pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use weavon_core::{CancelToken, Context, Extensions};

    #[test]
    fn a_long_cell_keeps_its_buffer_and_trims_spaces() {
        let mut scratch = Inlines(vec![Inline::Str("word".into()); DEADLINE_STEPS]);
        scratch.0.push(Inline::Space);
        let buffer = scratch.0.as_ptr();
        let cell = take_cell(&mut scratch);
        assert_eq!(cell.len(), DEADLINE_STEPS);
        assert_eq!(cell.last(), Some(&Inline::Str("word".into())));
        assert_eq!(cell.as_ptr(), buffer);
        assert!(scratch.0.is_empty());
    }

    fn dummy_hooks() -> &'static ColdHooks {
        fn unimpl_expand(_: &mut Parser<'_, '_>) -> R<()> {
            Ok(())
        }
        fn unimpl_expand_tokens(_: &mut Parser<'_, '_>, t: Vec<Tok>) -> R<Vec<Tok>> {
            Ok(t)
        }
        fn unimpl_check(_: &Parser<'_, '_>, _: &str, _: usize) -> R<()> {
            Ok(())
        }
        fn unimpl_cmd(
            _: &mut Parser<'_, '_>,
            _: &str,
            _: &str,
            _: u32,
            _: &mut Inlines,
            _: Until,
        ) -> R<()> {
            Ok(())
        }
        fn unimpl_accent(_: &mut Parser<'_, '_>, _: char, _: &mut Inlines) -> R<()> {
            Ok(())
        }
        fn unimpl_auto_id(_: &[Inline], _: Extensions, _: &Context) -> R<Text> {
            Ok(Text::default())
        }
        fn unimpl_def(_: &mut Parser<'_, '_>, _: &str, _: Origin) -> R<()> {
            Ok(())
        }
        fn unimpl_active(_: &Parser<'_, '_>, _: &str) -> bool {
            false
        }
        fn unimpl_field_name(_: &Parser<'_, '_>) -> Option<Text> {
            None
        }
        fn unimpl_field_consume(_: &mut Parser<'_, '_>, _: &str) -> R<()> {
            Ok(())
        }
        fn unimpl_bool(_: &Parser<'_, '_>) -> bool {
            false
        }
        fn unimpl_raw(_: &mut Parser<'_, '_>) -> R<()> {
            Ok(())
        }
        fn unimpl_expands_raw(_: &Parser<'_, '_>, _: &Tok) -> bool {
            false
        }
        fn unimpl_math(_: &mut Parser<'_, '_>, _: &mut Inlines) -> R<()> {
            Ok(())
        }
        fn unimpl_math_until(
            _: &mut Parser<'_, '_>,
            _: Kind,
            _: MathType,
            _: Option<Origin>,
        ) -> R<Inline> {
            Ok(Inline::Space)
        }
        fn unimpl_stray(_: &mut Parser<'_, '_>, _: End<'_>) -> Stop {
            Stop::Late
        }
        fn unimpl_marks(_: &Parser<'_, '_>) -> EnvironmentMarks {
            EnvironmentMarks::default()
        }
        fn unimpl_eval_cond(_: &Parser<'_, '_>, _: &str) -> Option<bool> {
            None
        }
        fn unimpl_after_cond(_: &Parser<'_, '_>, _: usize) -> Option<usize> {
            None
        }
        fn unimpl_read_changed(_: &Parser<'_, '_>) {}
        fn unimpl_read_cond(_: &mut Parser<'_, '_>) -> bool {
            false
        }
        fn unimpl_name(_: &str) -> bool {
            false
        }
        fn unimpl_block(_: &mut Parser<'_, '_>, _: &str, _: &mut Vec<Block>) -> R<bool> {
            Ok(false)
        }
        fn unimpl_raw_block(_: &mut Parser<'_, '_>, _: &mut Vec<Block>) -> R<bool> {
            Ok(false)
        }
        fn unimpl_env(_: &mut Parser<'_, '_>, _: &str, _: &mut Vec<Block>) -> R<bool> {
            Ok(false)
        }
        fn unimpl_group_mode(_: &Parser<'_, '_>) -> GroupMode {
            GroupMode::Inline
        }
        fn unimpl_cmd_bool(_: &Parser<'_, '_>, _: &str) -> bool {
            false
        }
        static HOOKS: ColdHooks = ColdHooks {
            expand_slow: unimpl_expand,
            expand_tokens: unimpl_expand_tokens,
            check_argument_slow: unimpl_check,
            command: unimpl_cmd,
            accent: unimpl_accent,
            auto_identifier_large: unimpl_auto_id,
            definition: unimpl_def,
            is_active_definition: unimpl_active,
            field_definition_name: unimpl_field_name,
            consume_field_definition: unimpl_field_consume,
            group_mode: unimpl_group_mode,
            inline_cmd_holds_block: unimpl_cmd_bool,
            color_holds_block: unimpl_bool,
            raw_inline_suffix: unimpl_raw,
            expands_raw_token: unimpl_expands_raw,
            dollar_math: unimpl_math,
            math_until: unimpl_math_until,
            stray_end: unimpl_stray,
            match_environments: unimpl_marks,
            evaluated_condition: unimpl_eval_cond,
            after_conditional_word: unimpl_after_cond,
            read_changed_words: unimpl_read_changed,
            read_conditional: unimpl_read_cond,
            is_inline_environment: unimpl_name,
            is_latex_block_only: unimpl_name,
            block_command: unimpl_block,
            raw_block_command: unimpl_raw_block,
            begin_environment: unimpl_env,
            substantive_skipped_latex: |_| None,
            emit_substantive_skipped_latex: |_, _, _| {},
        };
        &HOOKS
    }

    #[test]
    fn fast_table_row_checks_deadline_and_cancel_within_one_scan_chunk() {
        let cell = ", ".repeat(2_000);
        let input = format!("{cell}\\\\");
        {
            let mut context = Context::pure();
            let parser =
                Parser::new(&input, Extensions::empty(), &mut context, dummy_hooks()).unwrap();
            let mut extra = 0usize;
            let mut steps = 0usize;
            let mut scratch = Inlines::default();
            let ok = parser.scan_fast_table_row(
                0,
                "tabular",
                1,
                false,
                0,
                false,
                &mut extra,
                &mut steps,
                &mut scratch,
            );
            assert!(
                matches!(ok, Ok(Some(_))),
                "expected fast table row to succeed without deadline, got {ok:?}"
            );
        }
        for use_cancel in [false, true] {
            let mut context = Context::pure();
            let parser =
                Parser::new(&input, Extensions::empty(), &mut context, dummy_hooks()).unwrap();
            if use_cancel {
                let token = CancelToken::new();
                token.cancel();
                parser.context.set_cancel_token(Some(token));
            } else {
                parser.context.set_deadline(Some(Instant::now()));
            }
            let mut extra = 0usize;
            let mut steps = 0usize;
            let mut scratch = Inlines::default();
            let result = parser.scan_fast_table_row(
                0,
                "tabular",
                1,
                false,
                0,
                false,
                &mut extra,
                &mut steps,
                &mut scratch,
            );
            assert!(
                matches!(result, Err(Stop::Late)),
                "expected Stop::Late (use_cancel={use_cancel}), got {result:?}"
            );
        }
    }
    #[test]
    fn a_cancelled_cell_can_skip_drops_only_for_inline_values() {
        assert!(inline_only(&Inline::Str("a".into())));
        assert!(inline_only(&Inline::Space));
        assert!(!inline_only(&Inline::Str("b".repeat(100).into())));
        assert!(!inline_only(&Inline::LineBreak));
    }
}

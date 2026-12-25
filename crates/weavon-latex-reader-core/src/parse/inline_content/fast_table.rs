use super::*;
use weavon_ast::{Alignment, Cell, ColSpec, ColWidth, Row, Table, TableBody, TableHead};
use weavon_core::shared::text_from;

impl<'a, 'c> Parser<'a, 'c> {
    /// Zero-copy fast path for plain `tabular` and `longtable` environments.
    /// Returns `Ok(false)` without mutating parser state when any complex
    /// construct requires the full table parser.
    #[inline(never)]
    pub(super) fn try_fast_table(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        if plain_scans()
            || self.raw_tex()
            || self.environments.contains_key(name)
            || self.theorems.contains(name)
            || !self.pending.is_empty()
            || !self.recorders.is_empty()
            || !self.skips.is_empty()
            || self.spans.is_some()
            || !self.flags.is_empty()
            || self.macros_open
            || self.math_mode == Some(true)
            || self.finished
            || self.depth + 2 > self.max_depth
            || self.macros.may_contain_byte(b'\\')
        {
            return Ok(false);
        }
        let tokens = &self.tokens;
        let input = self.input;
        let start_pos = self.position;
        if !is_env_word(tokens, start_pos, input, "begin", name) {
            return Ok(false);
        }
        let mut pos = start_pos + 4;
        let Some(after_opt) = skip_fast_table_option(tokens, pos) else {
            return Ok(false);
        };
        pos = after_opt;
        let cell_limit = self.context.limits.max_table_cells;
        let Some((col_specs, after_spec)) = parse_fast_col_specs(tokens, pos, input, cell_limit)
        else {
            return Ok(false);
        };
        pos = after_spec;
        let columns = col_specs.len();
        let is_longtable = name == "longtable";
        let allow_endlastfoot = is_longtable && !self.context.records_info();
        let code_text = self.code_text > 0;
        let macro_mask = if self.extensions.contains(Extension::LatexMacros) {
            self.macros.active_first_byte_mask()
        } else {
            0
        };
        let env_non_empty = !self.environments.is_empty();
        let mut head: Vec<Row> = Vec::new();
        let mut rows: Vec<Row> = Vec::new();
        let mut saw_head_rule = false;
        let mut extra_bumps = 0usize;
        let mut steps = 0usize;
        let mut scratch = Inlines(Vec::new());
        loop {
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            pos = skip_blanks(tokens, pos, &mut steps, self.context)?;
            if tokens.get(pos).is_some_and(|tok| {
                tok.tag() == KindTag::Symbol && tok.raw_payload() == u32::from(b'\\')
            }) {
                return Ok(false);
            }
            let Some((next_pos, rule)) =
                self.skip_fast_table_rules(pos, name, is_longtable, allow_endlastfoot, &mut steps)?
            else {
                return Ok(false);
            };
            pos = next_pos;
            if rule && !saw_head_rule && !rows.is_empty() {
                saw_head_rule = true;
                if rows.len() == 1
                    && let Some(first) = rows.pop()
                {
                    head.push(first);
                }
            }
            if is_env_word(tokens, pos, input, "end", name) {
                if self.extensions.contains(Extension::LatexMacros)
                    && self.macros.contains_key("end")
                {
                    return Ok(false);
                }
                pos += 4;
                break;
            }
            let total_rows = head.len().saturating_add(rows.len());
            if pos >= tokens.len()
                || total_rows.saturating_add(1).saturating_mul(columns) > cell_limit
            {
                return Ok(false);
            }
            let Some((row, next_pos)) = self.scan_fast_table_row(
                pos,
                name,
                columns,
                code_text,
                macro_mask,
                env_non_empty,
                &mut extra_bumps,
                &mut steps,
                &mut scratch,
            )?
            else {
                return Ok(false);
            };
            pos = next_pos;
            rows.push(row);
        }
        self.bumps += (pos - start_pos) + extra_bumps;
        self.position = pos;
        self.expansion_call = None;
        blocks.push(Block::Table(Box::new(Table {
            col_specs,
            head: TableHead {
                attr: Attr::default(),
                rows: head,
            },
            bodies: vec![TableBody {
                body: rows,
                ..TableBody::default()
            }],
            ..Table::default()
        })));
        Ok(true)
    }

    fn skip_fast_table_rules(
        &self,
        mut pos: usize,
        name: &str,
        is_longtable: bool,
        allow_endlastfoot: bool,
        steps: &mut usize,
    ) -> R<Option<(usize, bool)>> {
        let tokens = &self.tokens;
        let input = self.input;
        let mut rule = false;
        loop {
            pos = skip_blanks(tokens, pos, steps, self.context)?;
            let Some(&tok) = tokens.get(pos) else {
                return Ok(Some((pos, rule)));
            };
            if tok.tag() != KindTag::Word || !tok.span.is_source() || tok.frozen {
                return Ok(Some((pos, rule)));
            }
            let start = tok.span.byte_start();
            let src = input.at(start..start + tok.span.len());
            let w = src.strip_prefix('\\').unwrap_or(src);
            if self.extensions.contains(Extension::LatexMacros) && self.macros.contains_key(w) {
                return Ok(None);
            }
            match w {
                "hline" | "toprule" | "midrule" | "bottomrule" => {
                    pos += 1;
                    rule = true;
                }
                "noalign" => {
                    if tokens
                        .get(pos + 1)
                        .is_some_and(|t| t.tag() == KindTag::Open && t.span.len() == 1)
                        && tokens
                            .get(pos + 2)
                            .is_some_and(|t| t.tag() == KindTag::Close && t.span.len() == 1)
                    {
                        pos += 3;
                    } else {
                        return Ok(None);
                    }
                }
                "endfirsthead" | "endhead" if is_longtable => {
                    pos += 1;
                    rule = true;
                }
                "endlastfoot" if allow_endlastfoot => {
                    let mut look = pos + 1;
                    while tokens.get(look).is_some_and(|t| t.tag() == KindTag::Space) {
                        look += 1;
                    }
                    if !tokens
                        .get(look)
                        .is_some_and(|t| matches!(t.tag(), KindTag::Newline | KindTag::Par))
                    {
                        return Ok(None);
                    }
                    let after = skip_blanks(tokens, look + 1, steps, self.context)?;
                    if after >= tokens.len()
                        || is_env_word(tokens, after, input, "end", name)
                        || tokens.get(after).is_some_and(|t| {
                            t.tag() == KindTag::Tab
                                || (t.tag() == KindTag::Symbol
                                    && t.raw_payload() == u32::from(b'\\'))
                        })
                    {
                        return Ok(None);
                    }
                    pos = after;
                }
                _ => return Ok(Some((pos, rule))),
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal zero-copy row scanner passing borrow state"
    )]
    fn scan_fast_table_row(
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
            pos = skip_cell_leading(tokens, pos, steps, self.context)?;
            // Fast path for a single source Letters/TextRun token followed by optional spaces and `&` or `\\`.
            if let Some((cell, next_pos, row_done)) =
                try_single_token_cell(tokens, pos, input, extra_bumps)
            {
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
            let row_done = loop {
                *steps += 1;
                if *steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                    return Err(Stop::Late);
                }
                let end = tokens.len().min(pos + MAX_FAST_SCAN_TOKENS);
                let (next_pos, added) = plain_scan::scan_plain_inlines(
                    tokens,
                    input,
                    pos..end,
                    NO_DELIMITER,
                    code_text,
                    scratch,
                );
                *extra_bumps += added;
                pos = next_pos;
                if pos == end && end < tokens.len() {
                    continue;
                }
                let Some(&tok) = tokens.get(pos) else {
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
            let trimmed = scratch.drain_trimmed_exact();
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
}

#[inline]
fn finish_row_terminator(tokens: &[Tok], mut pos: usize, cells: &[Cell]) -> Option<usize> {
    // Consume `\\`.
    pos += 1;
    let starred = tokens
        .get(pos)
        .is_some_and(|tok| tok.tag() == KindTag::Other && tok.raw_payload() == u32::from(b'*'));
    if starred {
        pos += 1;
    }
    let mut look = pos;
    while tokens.get(look).is_some_and(|t| {
        matches!(
            t.tag(),
            KindTag::Space | KindTag::Newline | KindTag::Comment
        )
    }) {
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
fn try_single_token_cell(
    tokens: &[Tok],
    pos: usize,
    input: &str,
    extra_bumps: &mut usize,
) -> Option<(Cell, usize, bool)> {
    let tok = *tokens.get(pos)?;
    if !tok.span.is_source() || !matches!(tok.tag(), KindTag::Letters | KindTag::TextRun) {
        return None;
    }
    let mut next = pos + 1;
    while tokens.get(next).is_some_and(|t| {
        matches!(
            t.tag(),
            KindTag::Space | KindTag::Newline | KindTag::Comment
        )
    }) {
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
    let inlines = if tok.tag() == KindTag::Letters {
        vec![Inline::Str(text_from(text))]
    } else {
        let words = tok.raw_payload() as usize;
        *extra_bumps += words * 2 - 2;
        let mut vec = Vec::with_capacity(words * 2 - 1);
        let mut iter = text.split(' ');
        if let Some(first) = iter.next() {
            vec.push(Inline::Str(text_from(first)));
            for word in iter {
                vec.push(Inline::Space);
                vec.push(Inline::Str(text_from(word)));
            }
        }
        vec
    };
    Some((
        Cell {
            content: vec![Block::Plain(inlines)],
            ..Cell::default()
        },
        next_pos,
        row_done,
    ))
}

#[inline]
fn is_env_word(tokens: &[Tok], pos: usize, input: &str, cmd: &str, name: &str) -> bool {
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
fn skip_blanks(tokens: &[Tok], mut pos: usize, steps: &mut usize, context: &Context) -> R<usize> {
    while tokens.get(pos).is_some_and(|t| {
        matches!(
            t.tag(),
            KindTag::Space | KindTag::Newline | KindTag::Comment | KindTag::Par
        )
    }) {
        pos += 1;
        *steps += 1;
        if *steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
    }
    Ok(pos)
}

#[inline]
fn skip_cell_leading(
    tokens: &[Tok],
    mut pos: usize,
    steps: &mut usize,
    context: &Context,
) -> R<usize> {
    while tokens.get(pos).is_some_and(|t| {
        matches!(
            t.tag(),
            KindTag::Space | KindTag::Newline | KindTag::Comment
        )
    }) {
        pos += 1;
        *steps += 1;
        if *steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
    }
    Ok(pos)
}

fn skip_fast_table_option(tokens: &[Tok], mut pos: usize) -> Option<usize> {
    let mut look = pos;
    while tokens.get(look).is_some_and(|t| {
        matches!(
            t.tag(),
            KindTag::Space | KindTag::Newline | KindTag::Comment
        )
    }) {
        look += 1;
    }
    if !tokens
        .get(look)
        .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'['))
    {
        return Some(pos);
    }
    pos = look + 1;
    let limit = tokens.len().min(pos + 32);
    while pos < limit {
        let tok = tokens[pos];
        match tok.tag() {
            KindTag::Other if tok.raw_payload() == u32::from(b']') => {
                pos += 1;
                // Keep scanning if another `[...]` follows.
                return skip_fast_table_option(tokens, pos);
            }
            KindTag::Letters | KindTag::Space | KindTag::Other => pos += 1,
            _ => return None,
        }
    }
    None
}

fn parse_fast_col_specs(
    tokens: &[Tok],
    mut pos: usize,
    input: &str,
    cell_limit: usize,
) -> Option<(Vec<ColSpec>, usize)> {
    while tokens.get(pos).is_some_and(|t| {
        matches!(
            t.tag(),
            KindTag::Space | KindTag::Newline | KindTag::Comment
        )
    }) {
        pos += 1;
    }
    if !tokens
        .get(pos)
        .is_some_and(|t| t.tag() == KindTag::Open && t.span.len() == 1)
    {
        return None;
    }
    pos += 1;
    let limit = tokens.len().min(pos + 128);
    let mut specs = Vec::with_capacity(8);
    while pos < limit {
        let tok = tokens[pos];
        match tok.tag() {
            KindTag::Close if tok.span.len() == 1 => {
                return (!specs.is_empty()).then_some((specs, pos + 1));
            }
            KindTag::Letters if tok.span.is_source() => {
                let s = tok.span.byte_start();
                for &b in input.at(s..s + tok.span.len()).as_bytes() {
                    let align = match b {
                        b'l' => Alignment::AlignLeft,
                        b'c' => Alignment::AlignCenter,
                        b'r' => Alignment::AlignRight,
                        _ => return None,
                    };
                    if specs.len() >= cell_limit {
                        return None;
                    }
                    specs.push(ColSpec {
                        align,
                        width: ColWidth::ColWidthDefault,
                    });
                }
                pos += 1;
            }
            KindTag::Other
                if tok.raw_payload() == u32::from(b'@') || tok.raw_payload() == u32::from(b'!') =>
            {
                pos += 1;
                if !tokens
                    .get(pos)
                    .is_some_and(|t| t.tag() == KindTag::Open && t.span.len() == 1)
                {
                    return None;
                }
                pos += 1;
                let mut depth = 1usize;
                while pos < limit && depth > 0 {
                    match tokens[pos].literal_tag() {
                        KindTag::Open => depth += 1,
                        KindTag::Close => depth -= 1,
                        _ => {}
                    }
                    pos += 1;
                }
                if depth != 0 {
                    return None;
                }
            }
            KindTag::Other if tok.raw_payload() == u32::from(b'|') => pos += 1,
            KindTag::Space | KindTag::Newline | KindTag::Comment => pos += 1,
            _ => return None,
        }
    }
    None
}

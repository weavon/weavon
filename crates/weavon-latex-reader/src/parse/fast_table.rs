use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_latex_reader_core::parse::{discard_plain_rows, is_env_word, skip_table_ws};

impl<'a, 'c> Cold<'_, 'a, 'c> {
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
        let mut steps = 0usize;
        let Some(after_opt) = skip_fast_table_option(tokens, pos, &mut steps, self.context)? else {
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
        let mut scratch = Inlines(Vec::new());
        let mut table_plain =
            self.context.deadline().is_some() || self.context.cancel_token().is_some();
        let parsed = (|| -> R<Option<usize>> {
            loop {
                steps += 1;
                if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                    return Err(Stop::Late);
                }
                pos = skip_table_ws(tokens, pos, true, &mut steps, self.context)?;
                if tokens.get(pos).is_some_and(|tok| {
                    tok.tag() == KindTag::Symbol && tok.raw_payload() == u32::from(b'\\')
                }) {
                    return Ok(None);
                }
                let Some((next_pos, rule)) =
                    self.skip_fast_table_rules(pos, is_longtable, saw_head_rule, &mut steps)?
                else {
                    return Ok(None);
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
                if tokens.get(pos).is_some_and(|t| t.tag() == KindTag::Word)
                    && is_env_word(tokens, pos, input, "end", name)
                {
                    if self.extensions.contains(Extension::LatexMacros)
                        && self.macros.contains_key("end")
                    {
                        return Ok(None);
                    }
                    pos += 4;
                    break;
                }
                let total_rows = head.len().saturating_add(rows.len());
                if pos >= tokens.len()
                    || total_rows.saturating_add(1).saturating_mul(columns) > cell_limit
                {
                    return Ok(None);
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
                    &mut table_plain,
                )?
                else {
                    return Ok(None);
                };
                pos = next_pos;
                rows.push(row);
            }
            if self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            Ok(Some(pos))
        })();
        let pos = match parsed {
            Ok(Some(pos)) => pos,
            Ok(None) => {
                if table_plain {
                    discard_plain_rows(&mut head);
                    discard_plain_rows(&mut rows);
                }
                return Ok(false);
            }
            Err(err) => {
                if table_plain {
                    discard_plain_rows(&mut head);
                    discard_plain_rows(&mut rows);
                }
                return Err(err);
            }
        };
        self.bumps += (pos - start_pos) + extra_bumps;
        self.position = pos;
        self.expansion_call = None;
        blocks.push(Block::Table(Box::new(Table {
            col_specs: col_specs.into(),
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
        is_longtable: bool,
        saw_head_rule: bool,
        steps: &mut usize,
    ) -> R<Option<(usize, bool)>> {
        let tokens = &self.tokens;
        let input = self.input;
        let mut rule = false;
        loop {
            *steps += 1;
            if *steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            pos = skip_table_ws(tokens, pos, true, steps, self.context)?;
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
                "endhead" if is_longtable && !saw_head_rule => {
                    pos += 1;
                    rule = true;
                }
                "endfirsthead" | "endhead" | "endfoot" | "endlastfoot" if is_longtable => {
                    return Ok(None);
                }
                _ => return Ok(Some((pos, rule))),
            }
        }
    }
}

fn skip_fast_table_option(
    tokens: &[Tok],
    mut pos: usize,
    steps: &mut usize,
    context: &Context,
) -> R<Option<usize>> {
    loop {
        *steps += 1;
        if *steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        let mut look = pos;
        while tokens.get(look).is_some_and(|t| is_option_space(t.tag())) {
            look += 1;
            *steps += 1;
            if *steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
        }
        if !tokens
            .get(look)
            .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'['))
        {
            return Ok(Some(pos));
        }
        pos = look + 1;
        let limit = tokens.len().min(pos + 32);
        let mut closed = false;
        while pos < limit {
            let tok = tokens[pos];
            match tok.tag() {
                KindTag::Other if tok.raw_payload() == u32::from(b']') => {
                    pos += 1;
                    closed = true;
                    break;
                }
                KindTag::Letters | KindTag::Space | KindTag::Other => pos += 1,
                _ => return Ok(None),
            }
        }
        if !closed {
            return Ok(None);
        }
    }
}

fn parse_fast_col_specs(
    tokens: &[Tok],
    mut pos: usize,
    input: &str,
    cell_limit: usize,
) -> Option<(Vec<ColSpec>, usize)> {
    while tokens.get(pos).is_some_and(|t| is_option_space(t.tag())) {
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
            KindTag::Other if tok.raw_payload() == u32::from(b'@') => {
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

use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};
use weavon_latex_reader_core::parse::raw_fast::{
    may_start_raw_dimension, raw_options_end, skip_raw_brace_groups,
};
use weavon_latex_reader_core::parse::scan_plain_source_group;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(super) fn section_command(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        if name == "minisec" {
            self.bump();
            self.skip_word_spaces();
            self.star();
            self.skip_options()?;
            let title = self.argument_inlines_untrimmed()?;
            self.heading_fast(6, None, title, blocks)?;
            if let Some(Block::Header(b)) = blocks.last_mut() {
                b.1.classes.push("unlisted".into_text());
            }
            return Ok(true);
        }
        if let Some(unit) = SectionUnit::from_name(name) {
            let level = unit.header_level() + self.level_offset;
            if !plain_scans()
                && self.pending.is_empty()
                && self.skips.is_empty()
                && self.recorders.is_empty()
                && self.spans.is_none()
                && !self.finished
                && self.field.is_none()
                && self.flags.is_empty()
                && !self.macros_open
                && self.code_text == 0
                && self
                    .tokens
                    .get(self.position + 1)
                    .is_some_and(|t| t.tag() == KindTag::Open && t.span.len() == 1)
                && let Some((close_pos, inner_extra, inner)) =
                    scan_plain_group_inlines(&self.tokens, self.input, self.position + 2, false)
            {
                let next_pos = close_pos + 1;
                self.bumps += (next_pos - self.position) + inner_extra;
                self.position = next_pos;
                self.expansion_call = None;
                self.heading_fast(
                    level,
                    Some(Sectioning { unit, star: false }),
                    inner.0,
                    blocks,
                )?;
                return Ok(true);
            }
            self.bump();
            self.skip_overlay(true);
            self.skip_word_spaces();
            let star = self.star();
            self.skip_options()?;
            let title = self.argument_inlines_untrimmed()?;
            self.heading_fast(level, Some(Sectioning { unit, star }), title, blocks)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn fast_def(&mut self) -> R<bool> {
        let mut scan = self.position + 1;
        while self
            .tokens
            .get(scan)
            .is_some_and(|t| t.tag() == KindTag::Space)
        {
            if self.must_stop_at(scan) {
                return Err(Stop::Late);
            }
            scan += 1;
        }
        if let Some(&name_tok) = self.tokens.get(scan)
            && name_tok.tag() == KindTag::Word
            && let Some(def_name) = self.tok_word(&name_tok)
            && !weavon_ast::is_name!(
                def_name,
                "pandocbounded" | "pandocfootnotemark" | "pandocfootnotetext"
            )
            && self
                .tokens
                .get(scan + 1)
                .is_some_and(|t| t.tag() == KindTag::Open)
        {
            let def_name = text_from(def_name);
            let body_start = scan + 2;
            let mut idx = body_start;
            let mut nesting = 0usize;
            let mut close_pos = None;
            let mut has_cond = false;
            let tokens = self.scan_window();
            while let Some(&t) = tokens.get(idx) {
                match t.literal_tag() {
                    KindTag::TextRun => break,
                    KindTag::Open => nesting += 1,
                    KindTag::Close if nesting == 0 => {
                        close_pos = Some(idx);
                        break;
                    }
                    KindTag::Close => nesting -= 1,
                    KindTag::Word if !has_cond => {
                        has_cond = self.conditional_word(&t).is_some();
                    }
                    _ => {}
                }
                idx += 1;
            }
            if let Some(end_idx) = close_pos {
                let body = Arc::from(self.tokens.at(body_start..end_idx));
                let from_package = self.package_end.is_some();
                let group_level = self.group_level;
                self.define_macro(
                    def_name,
                    Macro {
                        parameters: 0,
                        default: None,
                        signature: None,
                        body,
                        delimiters: None,
                        from_package,
                        facts: BodyFacts::with_conditional_word(has_cond),
                    },
                    group_level,
                    false,
                )?;
                self.bumps += end_idx + 1 - self.position;
                self.position = end_idx + 1;
                self.expansion_call = None;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn heading_fast(
        &mut self,
        level: i64,
        section: Option<Sectioning>,
        title: Vec<Inline>,
        blocks: &mut Vec<Block>,
    ) -> R<()> {
        let mut attr = Attr::default();
        if section.is_none_or(|section| section.star) {
            attr.classes.push("unnumbered".into());
        }
        let number = section.and_then(|section| self.sections.count(section));
        if !plain_scans()
            && self.pending.is_empty()
            && self.skips.is_empty()
            && self.recorders.is_empty()
            && self.spans.is_none()
            && !self.finished
        {
            let mut pos = self.position;
            let tokens = self.scan_window();
            while tokens.get(pos).is_some_and(|t| {
                matches!(
                    t.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment | KindTag::Par
                )
            }) {
                pos += 1;
            }
            if pos > self.position {
                self.bumps += pos - self.position;
                self.position = pos;
                self.expansion_call = None;
            }
            if let Some(&tok) = self.tokens.get(self.position)
                && tok.tag() == KindTag::Word
                && tok.span.is_source()
                && !tok.frozen
                && self
                    .input
                    .at(tok.span.byte_start()..tok.span.byte_start() + tok.span.len())
                    == "\\label"
                && self
                    .tokens
                    .get(self.position + 1)
                    .is_some_and(|t| t.tag() == KindTag::Open && t.span.len() == 1)
                && let Some((close_pos, inner_extra, label_slice)) =
                    scan_plain_source_group(&self.tokens, self.input, self.position + 2, false)
            {
                let next_pos = close_pos + 1;
                self.bumps += (next_pos - self.position) + inner_extra;
                self.position = next_pos;
                self.expansion_call = None;
                attr.id = text_from(label_slice);
                self.identifiers.register(&attr.id);
                if let Some(number) = number {
                    self.section_numbers.push((attr.id.clone(), number));
                }
                blocks.push(Block::header(level, attr, title));
                return Ok(());
            }
        }
        self.skip_blank();
        if self
            .peek_raw()
            .is_some_and(|tok| self.is_word(tok, "label"))
        {
            self.bump();
            self.skip_options()?;
            attr.id = self.argument_text()?;
            self.identifiers.register(&attr.id);
            if let Some(number) = number {
                self.section_numbers.push((attr.id.clone(), number));
            }
        }
        if attr.id.is_empty() && self.extensions.contains(Extension::AutoIdentifiers) {
            let raw_id = self.auto_identifier_checked(&title)?;
            attr.id = self.identifiers.unique(&raw_id);
        }
        blocks.push(Block::header(level, attr, title));
        Ok(())
    }

    pub(super) fn try_fast_unknown_block_command(&mut self) -> R<Option<bool>> {
        let tokens = &self.tokens;
        let input = self.input;
        let start_pos = self.position;
        let mut pos = start_pos;
        let mut safe_end = start_pos;
        let mut chain_safe = true;
        let mut extra_bumps = 0usize;
        let mut steps = 0usize;
        let mut cmd_count = 0usize;
        loop {
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            let cmd_start = pos;
            let Some(&tok) = tokens.get(pos) else {
                return Ok(None);
            };
            if tok.tag() != KindTag::Word || !tok.span.is_source() || tok.frozen {
                return Ok(None);
            }
            let s = tok.span.byte_start();
            let src = input.at(s..s + tok.span.len());
            if !self.word_bytes_cannot_expand(src.as_bytes()) {
                return Ok(None);
            }
            let w = src.strip_prefix('\\').unwrap_or(src);
            let wb = w.as_bytes();
            if known_words::is_maybe_known_word_for(wb, self.native_features)
                || (cmd_count > 0 && wb.starts_with(b"start"))
            {
                return Ok(None);
            }
            let b0 = wb.first().copied().unwrap_or(0);
            pos += 1;
            cmd_count += 1;
            if b0.is_ascii_alphabetic() || b0 == b'@' || b0 >= 0x80 {
                while tokens.get(pos).is_some_and(|t| t.tag() == KindTag::Space) {
                    pos += 1;
                    steps += 1;
                    if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                        return Err(Stop::Late);
                    }
                }
            }
            if !tokens
                .get(pos)
                .is_some_and(|t| t.literal_tag() == KindTag::Open)
            {
                if tokens.get(pos).is_some_and(|t| {
                    t.tag() == KindTag::Other && matches!(t.raw_payload(), 0x2A | 0x3C)
                }) {
                    return Ok(None);
                }
                let Some(after_opts) =
                    raw_options_end(tokens, pos, self.option_source(), &mut extra_bumps)?
                else {
                    return Ok(None);
                };
                pos = after_opts;
                if may_start_raw_dimension(tokens, pos, input, &self.pool, self.context)? {
                    return Ok(None);
                }
            }
            let (after_groups, closed) = skip_raw_brace_groups(
                tokens,
                pos,
                &self.literal_group_ends,
                self.context,
                &mut extra_bumps,
                &mut steps,
            )?;
            if !closed {
                return Ok(None);
            }
            pos = after_groups;
            if chain_safe {
                for t in tokens.at(cmd_start..pos) {
                    steps += 1;
                    if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                        return Err(Stop::Late);
                    }
                    if matches!(t.tag(), KindTag::Newline | KindTag::Par | KindTag::Comment) {
                        chain_safe = false;
                        break;
                    }
                }
                if chain_safe {
                    safe_end = pos;
                }
            }
            let Some(&next) = tokens.get(pos) else {
                break;
            };
            if next.is_group_word() {
                return Ok(None);
            }
            if next.tag() == KindTag::Word {
                if !next.span.is_source() || next.frozen {
                    return Ok(None);
                }
                let ns = next.span.byte_start();
                let nsrc = input.at(ns..ns + next.span.len());
                if !self.word_bytes_cannot_expand(nsrc.as_bytes()) {
                    return Ok(None);
                }
                let nw = nsrc.strip_prefix('\\').unwrap_or(nsrc);
                if nw == "global" && !self.native_features {
                    return Ok(None);
                }
                if !known_words::is_maybe_known_word_for(nw.as_bytes(), self.native_features) {
                    if !nw.starts_with("start") {
                        continue;
                    }
                } else if is_raw_block_command(nw, self.native_features) && !nw.starts_with("start")
                    || matches!(
                        nw,
                        "newpage" | "clearpage" | "pagebreak" | "rule" | "centerline"
                    )
                {
                    return Ok(None);
                }
            }
            break;
        }
        let mut look = pos;
        while tokens.get(look).is_some_and(|t| t.tag() == KindTag::Space) {
            look += 1;
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
        }
        let ends_raw_block = match tokens.get(look) {
            None => false,
            Some(tok) if matches!(tok.tag(), KindTag::Par | KindTag::Newline) => true,
            Some(tok) if tok.tag() == KindTag::Word => {
                if !tok.span.is_source() || tok.frozen {
                    return Ok(None);
                }
                let ns = tok.span.byte_start();
                let nsrc = input.at(ns..ns + tok.span.len());
                if !self.word_bytes_cannot_expand(nsrc.as_bytes()) {
                    return Ok(None);
                }
                let nw = nsrc.strip_prefix('\\').unwrap_or(nsrc);
                nw.starts_with("start")
                    || (is_latex_block_only(nw) && !matches!(nw, "begin" | "end"))
            }
            Some(tok) if tok.tag() == KindTag::Symbol && self.can_expand(tok) => {
                return Ok(None);
            }
            Some(_) => false,
        };
        if ends_raw_block {
            self.bumps += (pos - start_pos) + extra_bumps;
            self.position = pos;
            self.expansion_call = None;
            Ok(Some(true))
        } else {
            if safe_end > start_pos {
                self.failed_unknown_block_end = safe_end;
            }
            Ok(Some(false))
        }
    }

    pub(super) fn stray_end(&mut self, end: End) -> Stop {
        match end {
            End::Environment(name) | End::Item(name) => self.expecting_end(name),
            End::BlockGroup => self.expecting_end("document"),
            End::Input if self.copies == 0 => self.unexpected(),
            End::Input | End::Close => self.unexpected_word(),
        }
    }

    fn expecting_end(&mut self, name: &str) -> Stop {
        self.bump();
        let expecting = weavon_ast::join_text!("expecting \\end{", name, "}");
        self.skip_spaces();
        match self.peek_raw() {
            Some(tok) if tok.tag() != KindTag::Open => self.error_at(
                tok,
                &weavon_ast::join_text!("unexpected ", self.tok_first_text(tok), "\n", expecting),
            ),
            _ => {
                self.argument_tokens();
                let SourcePos { line, column, .. } = self.position_of_next();
                self.error_at_position(line, column, &expecting)
            }
        }
    }
}

impl ColdRef<'_, '_, '_> {
    pub(super) fn match_environments(&self) -> EnvironmentMarks {
        let mut marks = EnvironmentMarks::with_len(self.tokens.len());
        for (index, tok) in self.scan_tokens() {
            let begins = self.is_word(tok, "begin");
            if !begins && !self.is_word(tok, "end") {
                continue;
            }
            let after = self.tokens.at(index + 1..).iter().take(64);
            let Some(name) = name_in(after, self.input, &self.pool) else {
                continue;
            };
            marks.record(name, begins, index);
        }
        marks
    }
}

use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::is_haskell_alpha;
use weavon_core::shared::{IntoText, text_from};

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// True when the literal `{` at the cursor has a matching literal `}` before
    /// the end of the current stream.
    #[inline(never)]
    pub(super) fn literal_group_closes_ahead(&self) -> R<bool> {
        if self.finished {
            return Ok(false);
        }
        if !plain_scans() {
            if self.closes.is_empty(Conditionals::Source) {
                let mut nesting = 0usize;
                let mut iter = self.ahead().skip(1);
                for _ in 0..64 {
                    let Some(tok) = iter.next() else {
                        return if self.late.get() {
                            Err(Stop::Late)
                        } else {
                            Ok(false)
                        };
                    };
                    match tok.literal_tag() {
                        KindTag::Open => nesting += 1,
                        KindTag::Close if nesting == 0 => return Ok(true),
                        KindTag::Close => nesting -= 1,
                        _ => {}
                    }
                }
            }
            let after = self.place_after(self.next_place());
            let closes = self.closes_at(after, Conditionals::Source);
            return if self.late.get() {
                Err(Stop::Late)
            } else {
                Ok(closes.brace.is_some())
            };
        }
        let mut nesting = 0usize;
        let mut steps = 0usize;
        for tok in self.ahead().skip(1) {
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.is_late() {
                return Err(Stop::Late);
            }
            match tok.literal_tag() {
                KindTag::Open => nesting += 1,
                KindTag::Close if nesting == 0 => return Ok(true),
                KindTag::Close => nesting -= 1,
                _ => {}
            }
        }
        Ok(false)
    }

    pub(super) fn verbatim(&mut self, name: &str) -> R<Option<Block>> {
        let body = match self.peek_raw().copied() {
            Some(tok) if tok.tag() == KindTag::Verbatim => {
                self.bump();
                self.tok_text_cow(&tok)
            }
            _ => std::borrow::Cow::Borrowed(""),
        };
        if name == "comment" {
            return Ok(None);
        }
        let (attr, body) = code_attributes(name, &body, self.context)?;
        if !self.native_features && self.copies <= self.cell_copies && self.peek_raw().is_none() {
            return Ok(Some(Block::code_block(attr, Text::default())));
        }
        let trimmed = body.trim_start_matches([' ', '\t']);
        let body = trimmed.strip_prefix('\n').unwrap_or(body);
        let end = body.trim_end_matches([' ', '\t']);
        let body = end.strip_suffix('\n').unwrap_or(body);
        let content = if body.len() <= BYTES_PER_DEADLINE_CHECK {
            text_from(body)
        } else {
            let mut out = Text::with_capacity(body.len());
            let mut pos = 0;
            while pos < body.len() {
                if pos > 0 && self.is_late() {
                    return Err(Stop::Late);
                }
                let mut next = body.len().min(pos + BYTES_PER_DEADLINE_CHECK);
                while next < body.len() && !body.is_char_boundary(next) {
                    next += 1;
                }
                out.push_str(body.at(pos..next));
                pos = next;
            }
            out
        };
        Ok(Some(Block::code_block(attr, content)))
    }

    /// Consumes an unknown command after its name was peeked: the name, a
    /// star, and each option and argument group. Returns the source text.
    pub(super) fn unknown_command_raw(&mut self) -> R<Text> {
        self.start_record();
        self.unknown_command_tokens(None)?;
        Ok(self.stop_record())
    }

    /// Consumes an unknown command and keeps its tokens in `consumed`. As in
    /// Pandoc, a star comes first. Then overlays such as `<2>` and options
    /// in brackets come in any order, then a dimension, then groups.
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub(super) fn unknown_command_tokens(&mut self, mut consumed: Option<&mut Vec<Tok>>) -> R<()> {
        let first = self.bump();
        let (space, holds_spaces) = first.as_ref().map_or((false, false), |tok| {
            let text = self.tok_text_cow(tok);
            (
                self.space_after_expanded(&text),
                text.ends_with([' ', '\t']),
            )
        });
        if let Some(tok) = first
            && let Some(out) = consumed.as_deref_mut()
        {
            out.push(tok);
        }
        if space {
            self.recorders.push_str(" ");
        }
        // A word such as `\bgroup ` that holds its spaces takes no more.
        if !holds_spaces {
            self.take_raw_while(consumed.as_deref_mut(), |tok| tok.tag() == KindTag::Space);
            if self.late.get() {
                return Err(Stop::Late);
            }
        }
        if self.peek_raw().is_some_and(|tok| tok.is_other('*')) {
            self.take_raw_star(consumed.as_deref_mut());
            if self.late.get() {
                return Err(Stop::Late);
            }
        }
        let mut opt_rounds = Rounds::default();
        loop {
            self.round(&mut opt_rounds)?;
            if let Some(len) = self.overlay_len(0, false) {
                for i in 0..len {
                    if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                        return Err(Stop::Late);
                    }
                    self.take_raw(consumed.as_deref_mut());
                }
                continue;
            }
            let Some((gap, _)) = self.bracket_gap() else {
                break;
            };
            if self.option_end_ahead(gap).is_none() {
                if self.late.get() {
                    return Err(Stop::Late);
                }
                break;
            }
            for i in 0..gap {
                if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                    return Err(Stop::Late);
                }
                self.take_raw(consumed.as_deref_mut());
            }
            if let Some(out) = consumed.as_deref_mut() {
                self.take_option(&mut |tok| out.push(tok))?;
            } else {
                self.skip_bracket_tokens()?;
            }
            self.take_raw_while(consumed.as_deref_mut(), |tok| is_option_space(tok.tag()));
            if self.late.get() {
                return Err(Stop::Late);
            }
        }
        self.consume_raw_dimension(consumed.as_deref_mut());
        let mut group_steps = 0usize;
        while self
            .peek_raw()
            .is_some_and(|tok| tok.literal_tag() == KindTag::Open)
        {
            if !self.literal_group_closes_ahead()? {
                break;
            }
            let mut nesting = 0usize;
            while let Some(tok) = self.peek_raw() {
                group_steps += 1;
                if group_steps & (DEADLINE_STEPS - 1) == 0 && self.is_late() {
                    return Err(Stop::Late);
                }
                let tag = tok.literal_tag();
                if let Some(tok) = self.bump()
                    && let Some(out) = consumed.as_deref_mut()
                {
                    out.push(tok);
                }
                match tag {
                    KindTag::Open => nesting += 1,
                    KindTag::Close => nesting = nesting.saturating_sub(1),
                    _ => {}
                }
                if tag == KindTag::Close && nesting == 0 {
                    break;
                }
            }
        }
        Ok(())
    }

    fn any_expands_raw(&self, tokens: &[Tok]) -> R<bool> {
        for (i, tok) in tokens.iter().enumerate() {
            if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                return Err(Stop::Late);
            }
            if self.expands_raw_token(tok) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(super) fn take_raw_flag(&mut self, mut consumed: Option<&mut Vec<Tok>>) -> Option<Text> {
        let (current, value) = self.flag_assignment(self.tok_word(self.peek_raw()?)?)?;
        self.take_raw(consumed.as_deref_mut());
        self.take_raw_while(consumed, |tok| tok.tag() == KindTag::Space);
        Some(weavon_ast::join_text!(r"\def\if", current, r"{\if", value, "}").into())
    }

    /// A macro definition as raw TeX, when `latex_macros` is off.
    pub(super) fn definition_raw(&mut self) -> R<Text> {
        self.start_record();
        let is_def = self
            .peek_raw()
            .and_then(|tok| self.tok_word(tok))
            .is_some_and(is_def_word);
        if is_def {
            self.bump();
            while let Some(tok) = self.peek_raw() {
                if tok.literal_tag() == KindTag::Open {
                    break;
                }
                self.bump();
            }
            if self.late.get() {
                return Err(Stop::Late);
            }
            self.bump();
            self.tokens_until_close_or_end_checked()?;
        } else {
            self.unknown_command_tokens(None)?;
        }
        Ok(self.stop_record())
    }

    pub(super) fn expanded_verb(&mut self, out: &mut Inlines) -> R<bool> {
        self.split_text_runs();
        let mut tokens = self.ahead();
        let Some(Kind::Other(delimiter)) = tokens.next().map(|tok| tok.kind()) else {
            return Ok(false);
        };
        let mut body = Text::default();
        let mut closing = None;
        for (index, token) in tokens.enumerate() {
            let token_text = self.tok_text(token);
            if let Some((before, after)) = token_text.split_once(delimiter)
                && !before.contains('\n')
            {
                body.push_str(before);
                let (tok_line, tok_col) = self.tok_position(token);
                let column = tok_col
                    .saturating_add(u32::try_from(before.chars().count() + 1).unwrap_or(u32::MAX));
                closing = Some((index + 2, tok_line, column, after.to_owned()));
                break;
            }
            if token_text.contains('\n') {
                break;
            }
            body.push_str(token_text);
        }
        if self.late.get() {
            return Err(Stop::Late);
        }
        let Some((count, line, column, after)) = closing else {
            return Ok(false);
        };
        for i in 0..count {
            if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                return Err(Stop::Late);
            }
            self.bump();
        }
        let lhs = self.extensions.contains(Extension::LiterateHaskell);
        let rest = self.tokenize(&after, lhs)?;
        if !rest.is_empty() {
            let pending_len = self.pending.len();
            self.pending_origins
                .push((pending_len, Origin::Pos(line, column)));
            self.unread(rest);
        }
        out.push(Inline::code(Attr::default(), body));
        Ok(true)
    }

    /// The arguments of an unknown command, as Pandoc reads them. Overlays
    /// such as `<2>` and options in brackets come in any order. Spaces, one
    /// line end and comments before and after an option belong to it.
    pub(super) fn raw_inline_suffix(&mut self) -> R<()> {
        let mut rounds = Rounds::default();
        let raw_tex = self.raw_tex();
        loop {
            self.round(&mut rounds)?;
            if self.skip_overlay(false) {
                continue;
            }
            let Some((gap, _)) = self.bracket_gap() else {
                break;
            };
            let closed = if raw_tex || gap > 0 {
                self.closed_raw_option(gap)
            } else {
                self.option_end_ahead(gap).is_some()
            };
            if !closed {
                if self.late.get() {
                    return Err(Stop::Late);
                }
                break;
            }
            self.skip_bracket_tokens()?;
            self.skip_spaces();
        }
        self.consume_raw_dimension(None);
        let mut group_rounds = Rounds::default();
        let fragment_eof_errors =
            !self.native_features && (self.copies > 0 || self.package_end.is_some());
        loop {
            self.round(&mut group_rounds)?;
            if self
                .peek_raw()
                .is_some_and(|tok| tok.literal_tag() == KindTag::Open)
            {
                if !fragment_eof_errors && !self.literal_group_closes_ahead()? {
                    break;
                }
                self.bump();
                if raw_tex {
                    let recorded = self.recorders.mark();
                    let (body, closed) = self.tokens_until_close_or_end_checked()?;
                    if !closed {
                        if fragment_eof_errors {
                            self.ends_inside("unexpected end of input")?;
                        }
                        break;
                    }
                    if self.any_expands_raw(&body)? {
                        let body = self.expand_tokens(body)?;
                        let body = self.tokens_text_checked(&body)?;
                        self.recorders.truncate(recorded);
                        self.recorders.push_str(&body);
                        self.recorders.push_str("}");
                    }
                } else if !self.skip_until_close_or_end_checked()? && fragment_eof_errors {
                    self.ends_inside("unexpected end of input")?;
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    /// Pandoc's attempt to read a command that it does not know as a raw
    /// block. The unknown commands and group words after it join the
    /// attempt. The attempt makes raw blocks when a line end or a block
    /// command follows, and else the commands go to a paragraph. Pandoc
    /// reports each skipped command, also in an attempt that fails.
    pub(super) fn unknown_block_command(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        let raw_tex = self.raw_tex();
        let warn_native =
            !raw_tex && self.native_features && !self.in_preamble && self.field.is_none();
        let report = !raw_tex && self.field.is_none() && self.context.records_info();
        let mut skipped_for_warn: Vec<(Text, Option<Origin>)> = Vec::new();
        let cacheable = self.pending.is_empty()
            && self.skips.is_empty()
            && self.flags.is_empty()
            && self.toggles.is_empty()
            && self.copies == 0;
        if cacheable && self.position < self.failed_unknown_block_end {
            return Ok(false);
        }
        let mut consumed = Vec::new();
        let mut raw_blocks = Vec::new();
        // A rewind keeps the tokens in the input, where the caches of the
        // scans ahead stay valid.
        let snapshot = self.pending.is_empty().then(|| self.snapshot()).flatten();
        let need_consumed = raw_tex || snapshot.is_none();
        let start_bumps = self.bumps;
        let origins = self.pending_origins.clone();
        let flags = self.flags.clone();
        let conditional_state = self.conditional_state();
        let mut rounds = Rounds::default();
        let toggles = self.toggles.clone();
        let start_pos = self.position;
        let mut safe_end = start_pos;
        let mut chain_safe = cacheable;
        let mut chain_len = 0usize;
        let is_block_alone = self
            .peek_raw()
            .and_then(|tok| self.tok_word(tok))
            .is_some_and(is_spacing_block);
        loop {
            self.round(&mut rounds)?;
            chain_len += 1;
            let cmd_plain_unknown = chain_safe
                && self.peek_raw().is_some_and(|tok| {
                    tok.tag() == KindTag::Word
                        && !tok.is_group_word()
                        && self.tok_word(tok).is_some_and(|name| {
                            !known_words::is_maybe_known_word_for(
                                name.as_bytes(),
                                self.native_features,
                            )
                        })
                });
            let first = consumed.len();
            let cmd_start_pos = self.position;
            let warn_origin = warn_native.then(|| self.peek_raw().map(|tok| self.tok_origin(tok)));
            if raw_tex || report || warn_native {
                self.start_record();
            }
            self.raw_block_tokens(need_consumed.then_some(&mut consumed))?;
            if chain_safe {
                if self.pending.is_empty()
                    && self.skips.is_empty()
                    && self.flags.is_empty()
                    && self.toggles.is_empty()
                {
                    let cmd_tokens = if need_consumed {
                        consumed.at(first..)
                    } else {
                        self.tokens.at(cmd_start_pos..self.position)
                    };
                    let mut has_inner_cmd = false;
                    let mut has_bracket = false;
                    let mut has_break = false;
                    let mut brace_depth = 0usize;
                    let mut unbalanced_brace = false;
                    let mut expanded_len = 0usize;
                    for (i, tok) in cmd_tokens.iter().skip(1).enumerate() {
                        if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                            return Err(Stop::Late);
                        }
                        if tok.tag() == KindTag::Word
                            || tok.is_group_word()
                            || (tok.tag() == KindTag::Symbol && self.can_expand(tok))
                        {
                            has_inner_cmd = true;
                        }
                        match tok.literal_tag() {
                            KindTag::Open => brace_depth += 1,
                            KindTag::Close => {
                                if brace_depth == 0 {
                                    unbalanced_brace = true;
                                } else {
                                    brace_depth -= 1;
                                }
                            }
                            KindTag::Newline | KindTag::Par | KindTag::Comment => {
                                has_break = true;
                            }
                            _ if brace_depth == 0 && tok.is_other('[') => {
                                has_bracket = true;
                            }
                            _ => {}
                        }
                        expanded_len += tok.bump_count();
                    }
                    if has_inner_cmd
                        && (!cmd_plain_unknown
                            || brace_depth != 0
                            || unbalanced_brace
                            || (has_bracket && (has_break || expanded_len >= MAX_OPTION_TOKENS)))
                    {
                        chain_safe = false;
                    }
                    if chain_safe {
                        safe_end = self.position;
                    }
                } else {
                    chain_safe = false;
                }
            }
            if raw_tex {
                let raw = self.stop_record();
                let command = consumed.at(first..);
                let raw = if self.any_expands_raw(command.at(1..))? {
                    let expanded = self.expand_tokens(command.to_vec())?;
                    self.tokens_text_checked(&expanded)?
                } else {
                    raw
                };
                raw_blocks.push(Block::raw_block(Format::new("latex"), raw));
            } else if report || warn_native {
                let raw = self.stop_record();
                if warn_native && let Some(command) = skipped_prose::substantive_skipped_latex(&raw)
                {
                    skipped_for_warn.push((command.into(), warn_origin.flatten()));
                }
                if report {
                    let pos = self.position_of_next();
                    self.context.report(LogMessage::SkippedContent(raw, pos));
                }
            }
            if !self.native_features && !self.flags.is_empty() {
                while let Some(raw) = self.take_raw_flag(need_consumed.then_some(&mut consumed)) {
                    chain_safe = false;
                    if raw_tex {
                        raw_blocks.push(Block::raw_block(Format::new("latex"), raw));
                    } else if report {
                        let pos = self.position_of_next();
                        self.context.report(LogMessage::SkippedContent(raw, pos));
                    }
                }
            }
            if is_block_alone || !self.raw_block_command_ahead()? {
                break;
            }
        }
        // Pandoc reads a flag command here as raw text, and a rewind drops toggles.
        self.restore_flags(flags, conditional_state);
        if is_block_alone || self.raw_blocks_end_ahead() {
            if !skipped_for_warn.is_empty() {
                self.flush_skipped_warnings(&skipped_for_warn);
            }
            blocks.append(&mut raw_blocks);
            return Ok(true);
        }
        if cacheable
            && (!report || chain_len > 16)
            && self.pending.is_empty()
            && self.skips.is_empty()
            && safe_end > start_pos
        {
            self.failed_unknown_block_end = safe_end;
        }
        self.toggles = toggles;
        if let Some(snapshot) = snapshot {
            self.restore(snapshot);
            return Ok(false);
        }
        if self.position != start_pos {
            self.forget_conditionals_since(start_bumps);
        }
        self.unread(consumed);
        // The tokens that come back keep the position of their macro call,
        // when the attempt expanded no macro.
        if self.pending_origins.len() <= origins.len()
            && (self.pending_origins.iter().zip(&origins)).all(|(now, then)| now.0 == then.0)
        {
            self.pending_origins = origins;
        }
        Ok(false)
    }

    #[cold]
    #[inline(never)]
    fn flush_skipped_warnings(&mut self, skipped: &[(Text, Option<Origin>)]) {
        for (command, origin) in skipped {
            let pos = origin
                .map(|origin| self.origin_pos(origin))
                .unwrap_or_else(|| self.position_of_next());
            skipped_prose::emit_substantive_skipped_latex(command, &pos, self.context);
        }
    }

    /// Takes the next command of an attempt to read raw blocks.
    fn raw_block_tokens(&mut self, mut consumed: Option<&mut Vec<Tok>>) -> R<()> {
        let name = self.peek_raw().and_then(|tok| self.tok_word(tok));
        let takes_glue = matches!(name, Some("hskip" | "vskip"));
        let takes_nothing = name
            .is_some_and(|name| is_size_or_fill(name) || matches!(name, "newpage" | "clearpage"));
        if !takes_glue && !takes_nothing {
            return self.unknown_command_tokens(consumed);
        }
        self.take_raw(consumed.as_deref_mut());
        if takes_glue {
            self.split_text_runs();
            for _ in 0..self.glue_tokens_ahead().unwrap_or(0) {
                self.take_raw(consumed.as_deref_mut());
            }
        } else {
            self.take_raw_while(consumed, |tok| tok.tag() == KindTag::Space);
        }
        Ok(())
    }

    /// True when the next command joins Pandoc's attempt to read raw blocks.
    fn raw_block_command_ahead(&mut self) -> R<bool> {
        Ok(match self.peek_kind()? {
            Some(Kind::Word) => self
                .peek_raw()
                .and_then(|tok| self.tok_word(tok))
                .is_some_and(|name| {
                    (!self.native_features && name == "global")
                        || matches!(name, "newpage" | "clearpage" | "pagebreak")
                        || (is_raw_block_command(name, self.native_features)
                            && !name.starts_with("start"))
                }),
            _ => false,
        })
    }

    fn raw_dimension_tokens(&self) -> Option<usize> {
        let mut iter = self.ahead();
        let mut count = 0usize;
        while iter.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
            count += 1;
        }
        if iter.next_if(|tok| tok.tag() == KindTag::Newline).is_some() {
            count += 1;
            while iter.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
                count += 1;
            }
        }
        let mut dim = 0usize;
        if iter.next_if(|tok| tok.is_other('=')).is_some() {
            dim += 1;
        }
        if iter.next_if(|tok| tok.is_other('-')).is_some() {
            dim += 1;
        }
        let first = iter.next()?;
        match first.kind() {
            Kind::Other('.') => {
                let frac = iter.next()?;
                if frac.kind() != Kind::Letters {
                    return None;
                }
                let text = self.tok_first_text(frac);
                if !text.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                    return None;
                }
                let unit = text.trim_start_matches(|c: char| c.is_ascii_digit());
                if !unit.is_empty() && !is_raw_dimension_unit(unit) {
                    return None;
                }
                dim += 2;
            }
            Kind::Letters => {
                let text = self.tok_first_text(first);
                if !text.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                    return None;
                }
                let unit = text.trim_start_matches(|c: char| c.is_ascii_digit());
                if !unit.is_empty() {
                    if !is_raw_dimension_unit(unit) {
                        return None;
                    }
                    dim += 1;
                } else {
                    dim += 1;
                    if first.tag() != KindTag::TextRun
                        && iter.peek().is_some_and(|tok| tok.is_other('.'))
                    {
                        iter.next();
                        if let Some(after) = iter.peek()
                            && after.kind() == Kind::Letters
                        {
                            let after_text = self.tok_first_text(after);
                            if after_text
                                .as_bytes()
                                .first()
                                .is_some_and(u8::is_ascii_digit)
                            {
                                let after_unit =
                                    after_text.trim_start_matches(|c: char| c.is_ascii_digit());
                                if !after_unit.is_empty() && !is_raw_dimension_unit(after_unit) {
                                    return None;
                                }
                                dim += 2;
                            } else if after_text.chars().next().is_some_and(is_haskell_alpha) {
                                return None;
                            }
                        }
                    }
                }
            }
            _ => return None,
        }
        Some(count + dim)
    }

    fn consume_raw_dimension(&mut self, mut consumed: Option<&mut Vec<Tok>>) -> bool {
        let Some(count) = self.raw_dimension_tokens() else {
            return false;
        };
        for _ in 0..count {
            if let Some(tok) = self.bump()
                && let Some(out) = consumed.as_deref_mut()
            {
                out.push(tok);
            }
        }
        true
    }

    /// True when Pandoc's attempt to read raw blocks succeeds: a line end
    /// follows after spaces, or one of these follows without a space: a
    /// command such as `\startdata`, a block command, or a rule, a centered
    /// line or a `\par` that ends its line.
    fn raw_blocks_end_ahead(&self) -> bool {
        let mut ahead = self.ahead();
        loop {
            let has_space = ahead.peek().is_some_and(|tok| tok.tag() == KindTag::Space);
            while ahead.next_if(|tok| tok.tag() == KindTag::Space).is_some() {}
            let Some(tok) = ahead.next() else {
                return false;
            };
            let arguments = match tok.kind() {
                Kind::Par if self.tok_text(tok).starts_with('\\') => {
                    if has_space {
                        return false;
                    }
                    0
                }
                Kind::Par | Kind::Newline => return true,
                Kind::Word if !has_space => match self.tok_word(tok) {
                    Some("rule") => 2,
                    Some("centerline") => 1,
                    Some(name) => {
                        return name.starts_with("start")
                            || (is_latex_block_only(name) && !matches!(name, "begin" | "end"));
                    }
                    None => return false,
                },
                _ => return false,
            };
            for _ in 0..arguments {
                skip_option_gap(&mut ahead, usize::MAX);
                read_token_group(&mut ahead, |_| {});
            }
        }
    }
}

/// True for a command that Pandoc reads as a block of its own, also when
/// text follows on the line.
pub(super) fn is_spacing_block(name: &str) -> bool {
    matches!(name, "vspace" | "hspace" | "addcontentsline")
}

/// True for a command that Pandoc reads as a raw block when a line end
/// follows.
pub(super) fn is_raw_block_command(name: &str, native: bool) -> bool {
    is_latex_unknown_command(name, native) && (native || name != "strut")
        || is_size_or_fill(name) && name != "rm"
        || matches!(name, "hskip" | "vskip" | "kern")
}

fn is_raw_dimension_unit(unit: &str) -> bool {
    matches!(
        unit,
        "pt" | "pc" | "in" | "bp" | "cm" | "mm" | "dd" | "cc" | "sp" | "em" | "ex" | "mu" | "px"
    )
}

/// The options of `lstlisting` (`[language=X]`) and of `minted` (`{X}`) at
pub(super) fn listing_extension(path: &str) -> Option<&'static str> {
    weavon_ast::match_name! { std::path::Path::new(path).extension()?.to_str()?,
        "tex" | "ltx" => Some("latex"),
        "py" => Some("python"),
        "rs" => Some("rust"),
        "c" | "h" => Some("c"),
        "cpp" | "cc" | "hpp" => Some("cpp"),
        _ => None,
    }
}

/// the start of the verbatim body.
pub(super) fn code_attributes<'a>(
    name: &str,
    body: &'a str,
    context: &Context,
) -> R<(Attr, &'a str)> {
    if name == "code" {
        return Ok((
            Attr::new(
                "",
                vec!["haskell".into_text(), "literate".into_text()],
                vec![],
            ),
            body,
        ));
    }
    let mut attr = Attr::default();
    if !weavon_ast::is_name!(name, "Verbatim" | "lstlisting" | "minted") {
        return Ok((attr, body));
    }
    let mut body = body;
    let mut minted_number_lines = false;
    if let Some((options, rest)) = split_balanced_bracket(strip_verbatim_option_gap(body), context)?
    {
        body = rest;
        for_each_kv_option(options, Some(context), &mut |key, value| {
            match (name, key, value) {
                ("lstlisting", "language", _) => attr.classes.push(listings_language(value)),
                ("Verbatim" | "lstlisting", "numbers", "left") => {
                    attr.classes.insert(0, "numberLines".into_text());
                }
                ("minted", "linenos", "true") => minted_number_lines = true,
                ("lstlisting", "label", _) => attr.id = text_from(value),
                _ => {}
            }
            let attr_key = if key == "firstnumber" {
                "startFrom"
            } else {
                key
            };
            attr.attributes
                .push((text_from(attr_key), text_from(value)));
        })?;
    }
    if name == "minted"
        && let Some((language, rest)) = strip_verbatim_option_gap(body)
            .strip_prefix('{')
            .and_then(|rest| rest.split_once('}'))
    {
        body = rest;
        attr.classes.push(text_from(language.trim()));
    }
    if minted_number_lines {
        attr.classes.push("numberLines".into_text());
    }
    Ok((attr, body))
}

fn strip_verbatim_option_gap(body: &str) -> &str {
    let mut rest = body.trim_start_matches([' ', '\t']);
    if let Some(after_pct) = rest.strip_prefix('%') {
        if let Some((_, after_nl)) = after_pct.split_once('\n') {
            rest = after_nl.trim_start_matches([' ', '\t']);
        }
    } else if let Some(after_nl) = rest.strip_prefix('\n') {
        rest = after_nl.trim_start_matches([' ', '\t']);
    }
    rest
}

fn split_balanced_bracket<'a>(text: &'a str, context: &Context) -> R<Option<(&'a str, &'a str)>> {
    let Some(inner) = text.strip_prefix('[') else {
        return Ok(None);
    };
    let mut brace_depth = 0usize;
    let mut escaped = false;
    for (step, (offset, ch)) in inner.char_indices().enumerate() {
        if step & (BYTES_PER_DEADLINE_CHECK - 1) == BYTES_PER_DEADLINE_CHECK - 1
            && context.check_deadline().is_err()
        {
            return Err(Stop::Late);
        }
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            ']' if brace_depth == 0 => {
                return Ok(Some((inner.at(..offset), inner.at(offset + 1..))));
            }
            _ => {}
        }
    }
    Ok(None)
}

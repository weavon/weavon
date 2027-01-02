use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;
use weavon_latex_reader_core::parse::raw_fast::{may_start_raw_dimension, raw_options_end};
use weavon_latex_reader_core::parse::{
    MAX_FAST_SCAN_TOKENS, is_env_word, scan_plain_inlines, scan_plain_inlines_end,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawEnd {
    First,
    Own,
}

#[derive(Clone, Copy)]
enum FastStep {
    Continue,
    Break,
    Fallback,
}

type DefinitionItems = Vec<(Vec<Inline>, Vec<Vec<Block>>)>;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    pub(super) fn begin_environment_entry(
        &mut self,
        environment: &str,
        blocks: &mut Vec<Block>,
    ) -> R<bool> {
        if matches!(environment, "tabular" | "longtable")
            && self.try_fast_table(environment, blocks)?
        {
            return Ok(false);
        }
        let plain_env = !self.raw_tex()
            && !self.environments.contains_key(environment)
            && !self.theorems.contains(environment)
            && self.pending.is_empty()
            && self.recorders.is_empty()
            && self.skips.is_empty()
            && self.spans.is_none()
            && !self.finished;
        if plain_env {
            match environment {
                "description" if !plain_scans() && !self.in_list => {
                    if self.fast_description(blocks)? {
                        return Ok(false);
                    }
                }
                "quote" | "quotation" if !plain_scans() => {
                    self.fast_quote(environment, blocks)?;
                    return Ok(false);
                }
                "enumerate" | "itemize" => {
                    if self.fast_list_env(environment, blocks)? {
                        return Ok(false);
                    }
                }
                "Shaded" | "Highlighting" => {
                    self.fast_shaded_env(environment, blocks)?;
                    return Ok(false);
                }
                _ => {}
            }
        }
        let class = self.classify_environment(environment);
        if class.kind == EnvironmentKind::Math {
            return Ok(true);
        }
        let prev_len = blocks.len();
        if let Err(err) = self.group(|parser| parser.environment(environment, class, blocks)) {
            blocks.truncate(prev_len);
            return Err(err);
        }
        Ok(false)
    }

    fn rollback_fast_env(
        &mut self,
        saved_pos: usize,
        saved_bumps: usize,
        saved_unread: Option<usize>,
        saved_quotes: usize,
        numbers: NumberMark,
    ) {
        self.position = saved_pos;
        if let Some(unread) = saved_unread {
            self.bumps = saved_bumps;
            self.unread = unread;
            self.overlay_end = usize::MAX;
        }
        self.pending.clear();
        self.pending_origins.clear();
        self.last_origin = None;
        self.expansion_call = None;
        self.truncate_pending_tables(0);
        self.math_failed = false;
        self.forget_conditionals_since(saved_bumps);
        self.quote_kinds.truncate(saved_quotes);
        self.restore_numbers(numbers);
    }

    #[cfg_attr(weavon_dist, optimize(speed))]
    fn run_fast_list_group(&mut self, environment: &str, blocks: &mut Vec<Block>) -> R<bool> {
        let saved_pos = self.position;
        let saved_bumps = self.bumps;
        let saved_unread = self.unread;
        let saved_quotes = self.quote_kinds.len();
        let numbers = self.number_mark();
        let prev_len = blocks.len();
        let res = self.group(|parser| {
            let parsed = if environment == "description" {
                parser.fast_description_inner(blocks)
            } else {
                parser.fast_list(environment, blocks)
            };
            match parsed {
                Ok(handled) => Ok(handled),
                Err(Stop::Unexpected(_)) => {
                    blocks.truncate(prev_len);
                    parser.rollback_fast_env(saved_pos, saved_bumps, None, saved_quotes, numbers);
                    if parser.native_features {
                        parser.skip_raw_environment(environment, RawEnd::Own)?;
                        return Ok(true);
                    }
                    if let Some(position) = parser.source_position() {
                        parser.div_rule.failed.insert(position, ());
                    }
                    Ok(false)
                }
                Err(err) => Err(err),
            }
        });
        match res {
            Ok(true) => Ok(true),
            Ok(false) => {
                blocks.truncate(prev_len);
                self.rollback_fast_env(
                    saved_pos,
                    saved_bumps,
                    Some(saved_unread),
                    saved_quotes,
                    numbers,
                );
                Ok(false)
            }
            Err(err) => {
                blocks.truncate(prev_len);
                Err(err)
            }
        }
    }

    fn fast_list_env(&mut self, environment: &str, blocks: &mut Vec<Block>) -> R<bool> {
        if !plain_scans()
            && self
                .source_position()
                .is_some_and(|at| self.div_rule.failed.get(at).is_some())
        {
            return Ok(false);
        }
        self.run_fast_list_group(environment, blocks)
    }

    fn fast_shaded_env(&mut self, environment: &str, blocks: &mut Vec<Block>) -> R<()> {
        let saved_pos = self.position;
        let saved_bumps = self.bumps;
        let saved_quotes = self.quote_kinds.len();
        let numbers = self.number_mark();
        let prev_len = blocks.len();
        let res = self.group(|parser| {
            let body_res: R<()> = (|| {
                parser.bump();
                parser.skip_argument_tokens();
                parser.skip_options()?;
                let inner = parser.blocks(End::Environment(environment))?;
                blocks.push(class_div(environment, inner));
                if parser.peek_raw().is_none() {
                    parser.unclosed_env(environment)?;
                }
                parser.end_environment();
                Ok(())
            })();
            match body_res {
                Ok(()) => Ok(()),
                Err(Stop::Unexpected(_)) => {
                    blocks.truncate(prev_len);
                    parser.rollback_fast_env(saved_pos, saved_bumps, None, saved_quotes, numbers);
                    let end = if parser.native_features {
                        RawEnd::Own
                    } else {
                        RawEnd::First
                    };
                    parser.skip_raw_environment(environment, end)
                }
                Err(err) => Err(err),
            }
        });
        if let Err(err) = res {
            blocks.truncate(prev_len);
            return Err(err);
        }
        Ok(())
    }

    fn fast_quote(&mut self, environment: &str, blocks: &mut Vec<Block>) -> R<()> {
        let saved_pos = self.position;
        let saved_bumps = self.bumps;
        let saved_quotes = self.quote_kinds.len();
        let numbers = self.number_mark();
        let prev_len = blocks.len();
        let res = self.group(|parser| {
            parser.bump();
            parser.skip_argument_tokens();
            let body = Body {
                bumps: parser.bumps,
                depth: parser.depth,
                committed: false,
                figure: false,
            };
            let outer = parser.body.replace(body);
            let inner_res: R<()> = (|| {
                let inner = parser.blocks(End::Environment(environment))?;
                if parser.peek_raw().is_none() {
                    parser.unclosed_env(environment)?;
                }
                parser.end_environment();
                blocks.push(Block::BlockQuote(inner));
                Ok(())
            })();
            let body = std::mem::replace(&mut parser.body, outer);
            let failed_first = inner_res.is_err() && body.is_some_and(|b| !b.committed);
            match (inner_res, failed_first) {
                (Err(Stop::Unexpected(message)), true) if message != NO_LIST => {
                    blocks.truncate(prev_len);
                    parser.rollback_fast_env(saved_pos, saved_bumps, None, saved_quotes, numbers);
                    let end = if parser.native_features {
                        RawEnd::Own
                    } else {
                        RawEnd::First
                    };
                    parser.skip_raw_environment(environment, end)
                }
                (result, _) => result,
            }
        });
        if let Err(err) = res {
            blocks.truncate(prev_len);
            return Err(err);
        }
        Ok(())
    }

    fn fast_list(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        self.skip_argument_tokens();
        let opened = self.bumps;
        self.skip_spaces();
        let first_non_blank = self.ahead().find(|tok| {
            !matches!(
                tok.tag(),
                KindTag::Par | KindTag::Space | KindTag::Newline | KindTag::Comment
            )
        });
        if first_non_blank.is_some_and(|tok| match tok.kind() {
            Kind::Other('[') => true,
            Kind::Word => {
                !self.word_bytes_cannot_expand(self.tok_text(tok).as_bytes())
                    || matches!(self.tok_word(tok), Some("setcounter" | "addtocounter"))
            }
            Kind::Symbol(_) => !self.macros.is_empty(),
            _ => false,
        }) {
            return Ok(false);
        }
        let has_div_rule = !self.in_list && !self.native_features;
        let in_list = std::mem::replace(&mut self.in_list, true);
        let outer = self.body.take();
        let list = self.fast_list_body(name, opened);
        self.body = outer;
        self.in_list = in_list;
        match list {
            Ok(block) => {
                if self.peek_raw().is_none() {
                    self.unclosed_env(name)?;
                }
                if !self.is_env_name_ahead(name) {
                    return Err(Stop::Unexpected(
                        weavon_ast::join_text!("expecting \\end{", name, "}").into(),
                    ));
                }
                if matches!(block, Block::Div(_)) && has_div_rule {
                    return Err(Stop::Unexpected(NO_LIST.into()));
                }
                blocks.push(block);
                self.end_environment();
                Ok(true)
            }
            Err(Stop::NestedDocument) => {
                if !self.skip_environment_body(name)? {
                    self.unclosed_env(name)?;
                }
                Ok(true)
            }
            Err(err) => Err(err),
        }
    }

    fn fast_list_body(&mut self, name: &str, opened: usize) -> R<Block> {
        self.skip_blank();
        let bare = if name == "enumerate" {
            true
        } else {
            self.bumps == opened
        };
        let counted = self.bumps;
        let mut items = Vec::with_capacity(4);
        let mut lead = Vec::new();
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            self.skip_blank();
            match self.fast_list_step(name, &mut items)? {
                FastStep::Continue => continue,
                FastStep::Break => break,
                FastStep::Fallback => {}
            }
            let Some(tag) = self.peek_tag()? else {
                break;
            };
            let next_word = if tag == KindTag::Word {
                self.peek_raw().and_then(|tok| self.tok_word(tok))
            } else {
                None
            };
            if next_word != Some("item") {
                if next_word == Some("end") {
                    break;
                }
                let before = self.bumps;
                let part = self.blocks(End::Item(name))?;
                if items.is_empty() {
                    lead.extend(part);
                }
                if self.bumps == before {
                    self.bump();
                }
                continue;
            }
            self.bump();
            self.skip_word_spaces();
            self.skip_overlay(false);
            let _ = self.scope(|parser| parser.bracket_inlines())?;
            self.skip_options()?;
            let content = self.blocks(End::Item(name))?;
            items.push(content);
        }
        Ok(if items.is_empty() && !(bare && self.bumps == counted) {
            class_div(name, lead)
        } else if name == "itemize" {
            Block::BulletList(items)
        } else {
            Block::ordered_list(
                ListAttributes {
                    start: 1,
                    style: ListNumberStyle::DefaultStyle,
                    delim: ListNumberDelim::DefaultDelim,
                },
                items,
            )
        })
    }

    fn skip_environment_body(&mut self, name: &str) -> R<bool> {
        let mut nesting = 0usize;
        let mut rounds = Rounds::default();
        while let Some(&tok) = self.peek_raw() {
            self.round(&mut rounds)?;
            let begins = self.is_word(&tok, "begin");
            let ends = self.is_word(&tok, "end");
            if begins || ends {
                let ahead = self.environment_name_ahead_cow();
                if ahead.as_deref() == Some(name) {
                    if ends && nesting == 0 {
                        self.bump();
                        self.skip_argument_tokens();
                        return Ok(true);
                    }
                    if begins {
                        nesting += 1;
                    } else {
                        nesting -= 1;
                    }
                }
            }
            self.bump();
        }
        Ok(false)
    }

    pub(super) fn skip_raw_environment(&mut self, name: &str, end: RawEnd) -> R<()> {
        self.bump();
        self.skip_argument_tokens();
        let mut nesting = 0usize;
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            if end == RawEnd::First {
                self.pass_to_end(name);
            } else {
                self.expand()?;
            }
            let Some(tok) = self.peek_raw() else {
                break;
            };
            let ends = self.is_word(tok, "end");
            if (ends || self.is_word(tok, "begin"))
                && self.environment_name_ahead_cow().as_deref() == Some(name)
            {
                if ends && (nesting == 0 || end == RawEnd::First) {
                    self.bump();
                    self.skip_argument_tokens();
                    return Ok(());
                }
                if ends {
                    nesting -= 1;
                } else {
                    nesting += 1;
                }
            }
            self.bump();
        }
        self.raw_unclosed_env(name)
    }

    fn pass_to_end(&mut self, name: &str) {
        if self.finished || !self.pending.is_empty() || !self.recorders.is_empty() {
            return;
        }
        let next = self.environment_marks().next_end(name, self.position);
        let end = next.unwrap_or(self.tokens.len());
        self.position = end.min(self.skips.next_from(self.position));
    }

    fn fast_list_step(&mut self, name: &str, items: &mut Vec<Vec<Block>>) -> R<FastStep> {
        if self.finished
            || !self.pending.is_empty()
            || !self.skips.is_empty()
            || !self.recorders.is_empty()
        {
            return Ok(FastStep::Fallback);
        }
        let Some(&tok) = self.tokens.get(self.position) else {
            return Ok(FastStep::Fallback);
        };
        if tok.tag() != KindTag::Word || !tok.span.is_source() || tok.frozen {
            return Ok(FastStep::Fallback);
        }
        let start = tok.span.byte_start();
        let src = self.input.at(start..start + tok.span.len());
        if !self.word_bytes_cannot_expand(src.as_bytes()) {
            return Ok(FastStep::Fallback);
        }
        let w = src.strip_prefix('\\').unwrap_or(src);
        if w == "end" {
            return Ok(FastStep::Break);
        }
        if w == "item" {
            return self.fast_item(name, items);
        }
        if w == "def" && self.extensions.contains(Extension::LatexMacros) && !self.global {
            return Ok(if self.fast_def()? {
                FastStep::Continue
            } else {
                FastStep::Fallback
            });
        }
        if self.flags.is_empty()
            && self.copies == 0
            && !known_words::is_maybe_known_word_for(w.as_bytes(), self.native_features)
        {
            return self.fast_list_word(tok, w);
        }
        Ok(FastStep::Fallback)
    }

    #[cfg_attr(weavon_dist, optimize(speed))]
    fn finish_fast_item(&mut self, name: &str) -> R<Vec<Block>> {
        let mut inlines = self.take_inlines();
        let read = self.inlines_into_trimmed(&mut inlines, Until::Paragraph);
        let trimmed = self.finish_inlines_trimmed(inlines);
        read?;
        self.skip_blank();
        let single_para = !self.finished
            && self.pending.is_empty()
            && self.skips.is_empty()
            && self.recorders.is_empty()
            && self.tokens.get(self.position).is_some_and(|next_tok| {
                next_tok.tag() == KindTag::Word
                    && next_tok.span.is_source()
                    && !next_tok.frozen
                    && {
                        let s = next_tok.span.byte_start();
                        let nsrc = self.input.at(s..s + next_tok.span.len());
                        self.word_bytes_cannot_expand(nsrc.as_bytes())
                            && match nsrc.strip_prefix('\\') {
                                Some("item") => true,
                                Some("end") => self.is_env_name_ahead(name),
                                _ => false,
                            }
                    }
            });
        if single_para {
            return Ok(if trimmed.is_empty() {
                Vec::new()
            } else {
                vec![Block::Para(trimmed)]
            });
        }
        let mut content = Vec::with_capacity(2);
        if !trimmed.is_empty() {
            content.push(Block::Para(trimmed));
        }
        self.blocks_into(&mut content, End::Item(name))?;
        Ok(content)
    }

    fn fast_item(&mut self, name: &str, items: &mut Vec<Vec<Block>>) -> R<FastStep> {
        let mut look = self.position + 1;
        while self
            .tokens
            .get(look)
            .is_some_and(|t| t.tag() == KindTag::Space)
        {
            look += 1;
        }
        if self
            .tokens
            .get(look)
            .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'<'))
        {
            return Ok(FastStep::Fallback);
        }
        let tokens = self.scan_window();
        while tokens.get(look).is_some_and(|t| is_option_space(t.tag())) {
            look += 1;
        }
        let has_plain_body = self.tokens.get(look).is_some_and(|t| {
            matches!(
                t.tag(),
                KindTag::TextRun | KindTag::Letters | KindTag::Tilde
            ) || (t.tag() == KindTag::Other && t.raw_payload() != u32::from(b'['))
        });
        if !has_plain_body {
            return Ok(FastStep::Fallback);
        }
        self.bumps += look - self.position;
        self.position = look;
        self.expansion_call = None;
        let content = self.finish_fast_item(name)?;
        items.push(content);
        Ok(FastStep::Continue)
    }

    #[inline(never)]
    fn can_fast_description(&self) -> R<bool> {
        let tokens = &self.tokens;
        let input = self.input;
        if !is_env_word(tokens, self.position, input, "begin", "description") {
            return Ok(false);
        }
        let mut pos = self.position + 4;
        while tokens.get(pos).is_some_and(|t| t.tag() == KindTag::Space) {
            pos += 1;
        }
        if tokens
            .get(pos)
            .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'['))
        {
            return Ok(false);
        }
        while tokens.get(pos).is_some_and(|tok| {
            matches!(
                tok.tag(),
                KindTag::Space | KindTag::Newline | KindTag::Comment
            ) || (tok.tag() == KindTag::Par && self.tok_text(tok) != "\\par")
        }) {
            pos += 1;
        }
        let starts_with_item = tokens.get(pos).is_some_and(|tok| {
            tok.tag() == KindTag::Word
                && tok.span.is_source()
                && !tok.frozen
                && input.at(tok.span.byte_start()..tok.span.byte_start() + tok.span.len())
                    == "\\item"
        });
        if !starts_with_item {
            return Ok(false);
        }
        let code_text = self.code_text > 0;
        let mut brace_depth = 0usize;
        let mut env_stack: Vec<&str> = Vec::new();
        let mut saw_item = false;
        let mut steps = 0usize;
        while let Some(&tok) = tokens.get(pos) {
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            if !tok.span.is_source() || tok.frozen || tok.is_group_word() {
                return Ok(false);
            }
            match tok.tag() {
                KindTag::Open => {
                    brace_depth += 1;
                    pos += 1;
                }
                KindTag::Close => {
                    if brace_depth == 0 {
                        return Ok(false);
                    }
                    brace_depth -= 1;
                    pos += 1;
                }
                KindTag::Dollar | KindTag::Verb | KindTag::InlineCode | KindTag::Verbatim => {
                    return Ok(false);
                }
                KindTag::Other if tok.raw_payload() == u32::from(b'[') => {
                    return Ok(false);
                }
                KindTag::Symbol => {
                    if self.can_expand(&tok) || matches!(tok.kind(), Kind::Symbol('(' | '[')) {
                        return Ok(false);
                    }
                    if matches!(
                        tok.kind(),
                        Kind::Symbol('\'' | '`' | '^' | '"' | '~' | '=' | '.')
                    ) {
                        let mut look = pos + 1;
                        while tokens.get(look).is_some_and(|t| {
                            matches!(
                                t.tag(),
                                KindTag::Space | KindTag::Newline | KindTag::Comment
                            )
                        }) {
                            look += 1;
                        }
                        if tokens.get(look).is_some_and(|t| t.tag() == KindTag::Word) {
                            return Ok(false);
                        }
                    }
                    pos += 1;
                }
                KindTag::Word => {
                    let s = tok.span.byte_start();
                    let src = input.at(s..s + tok.span.len());
                    if !self.word_bytes_cannot_expand(src.as_bytes()) {
                        return Ok(false);
                    }
                    let w = src.strip_prefix('\\').unwrap_or(src);
                    if is_fast_description_unsafe_word(w) {
                        return Ok(false);
                    }
                    if w == "begin" {
                        let Some(env_name) = source_env_arg_name(tokens, pos, input) else {
                            return Ok(false);
                        };
                        if env_name == "document" || env_stack.len() >= 16 {
                            return Ok(false);
                        }
                        env_stack.push(env_name);
                        pos += 4;
                        continue;
                    }
                    if w == "end" {
                        let Some(env_name) = source_env_arg_name(tokens, pos, input) else {
                            return Ok(false);
                        };
                        if env_stack.is_empty() {
                            return Ok(brace_depth == 0 && env_name == "description" && saw_item);
                        }
                        if env_stack.pop() != Some(env_name) {
                            return Ok(false);
                        }
                        pos += 4;
                        continue;
                    }
                    if w == "item" && env_stack.is_empty() && brace_depth == 0 {
                        let mut look = pos + 1;
                        let mut seen_nl = 0usize;
                        while let Some(t) = tokens.get(look) {
                            match t.tag() {
                                KindTag::Space | KindTag::Comment => look += 1,
                                KindTag::Newline if seen_nl == 0 => {
                                    seen_nl += 1;
                                    look += 1;
                                }
                                _ => break,
                            }
                        }
                        if !tokens.get(look).is_some_and(|t| {
                            t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'[')
                        }) {
                            return Ok(false);
                        }
                        let term_start = look + 1;
                        let end = tokens.len().min(term_start + MAX_FAST_SCAN_TOKENS);
                        let after_term = scan_plain_inlines_end(
                            tokens,
                            term_start..end,
                            u32::from(b']'),
                            code_text,
                        );
                        if !tokens.get(after_term).is_some_and(|t| {
                            t.tag() == KindTag::Other && t.raw_payload() == u32::from(b']')
                        }) {
                            return Ok(false);
                        }
                        saw_item = true;
                        pos = after_term + 1;
                        continue;
                    }
                    pos += 1;
                }
                _ => pos += 1,
            }
        }
        Ok(false)
    }

    fn fast_description(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        if self
            .source_position()
            .is_some_and(|at| self.div_rule.failed.get(at).is_some())
            || !self.can_fast_description()?
        {
            return Ok(false);
        }
        self.run_fast_list_group("description", blocks)
    }

    fn fast_description_inner(&mut self, blocks: &mut Vec<Block>) -> R<bool> {
        self.bump();
        self.skip_argument_tokens();
        self.skip_spaces();
        if self.peek_raw().is_some_and(|tok| tok.is_other('[')) {
            return Ok(false);
        }
        let in_list = std::mem::replace(&mut self.in_list, true);
        let outer = self.body.take();
        let result = self.fast_description_body();
        self.body = outer;
        self.in_list = in_list;
        match result {
            Ok(Some(defs)) => {
                if self.peek_raw().is_none() || !self.is_env_name_ahead("description") {
                    return Ok(false);
                }
                blocks.push(Block::DefinitionList(defs));
                self.end_environment();
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(err) => Err(err),
        }
    }

    fn fast_description_body(&mut self) -> R<Option<DefinitionItems>> {
        let mut defs: DefinitionItems = Vec::with_capacity(4);
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            while self.peek_raw().is_some_and(|tok| {
                matches!(
                    tok.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment
                ) || (tok.tag() == KindTag::Par
                    && (!defs.is_empty() || self.tok_text(tok) != "\\par"))
            }) {
                self.bump();
            }
            if self.finished
                || !self.pending.is_empty()
                || !self.skips.is_empty()
                || !self.recorders.is_empty()
            {
                return Ok(None);
            }
            let Some(&tok) = self.tokens.get(self.position) else {
                return Ok(None);
            };
            if tok.tag() != KindTag::Word || !tok.span.is_source() || tok.frozen {
                return Ok(None);
            }
            let s = tok.span.byte_start();
            let src = self.input.at(s..s + tok.span.len());
            if !self.word_bytes_cannot_expand(src.as_bytes()) {
                return Ok(None);
            }
            let w = src.strip_prefix('\\').unwrap_or(src);
            if w == "end" {
                return Ok((!defs.is_empty()).then_some(defs));
            }
            if w != "item" {
                return Ok(None);
            }
            let mut look = self.position + 1;
            while self.tokens.get(look).is_some_and(|t| {
                matches!(
                    t.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment
                )
            }) {
                look += 1;
            }
            if !self
                .tokens
                .get(look)
                .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b'['))
            {
                return Ok(None);
            }
            let term_start = look + 1;
            let mut term_buf = Inlines(Vec::with_capacity(4));
            let end = self.tokens.len().min(term_start + MAX_FAST_SCAN_TOKENS);
            let (after_term, term_extra) = scan_plain_inlines(
                &self.tokens,
                self.input,
                term_start..end,
                u32::from(b']'),
                self.code_text > 0,
                &mut term_buf,
            );
            if !self
                .tokens
                .get(after_term)
                .is_some_and(|t| t.tag() == KindTag::Other && t.raw_payload() == u32::from(b']'))
            {
                return Ok(None);
            }
            let term = term_buf.drain_trimmed_exact();
            let mut body_pos = after_term + 1;
            let window = self.scan_window();
            while window.get(body_pos).is_some_and(|t| {
                matches!(
                    t.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment
                )
            }) {
                body_pos += 1;
            }
            self.bumps += (body_pos - self.position) + term_extra;
            self.position = body_pos;
            self.expansion_call = None;
            let content = self.finish_fast_item("description")?;
            defs.push((term, vec![content]));
        }
    }

    fn fast_list_word(&mut self, tok: Tok, w: &str) -> R<FastStep> {
        let start = tok.span.byte_start();
        let mut scan = self.position + 1;
        if w.as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'@' || *b >= 0x80)
        {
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
        }
        if let Some(&next) = self.tokens.get(scan)
            && next.span.is_source()
            && next.tag() != KindTag::Open
            && raw_options_end(&self.tokens, scan, self.option_source(), &mut 0)? == Some(scan)
            && !may_start_raw_dimension(&self.tokens, scan, self.input, &self.pool, self.context)?
        {
            let suffix_end = if scan == self.position + 1 {
                start + tok.span.len()
            } else {
                let first_suffix = self.tokens.copy_at(self.position + 1);
                let last_suffix = self.tokens.copy_at(scan - 1);
                if first_suffix.span.is_source()
                    && last_suffix.span.is_source()
                    && first_suffix.span.byte_start() == start + tok.span.len()
                {
                    last_suffix.span.byte_start() + last_suffix.span.len()
                } else {
                    return Ok(FastStep::Fallback);
                }
            };
            let warn_native = self.native_features && !self.in_preamble && self.field.is_none();
            if self.context.records_info() || warn_native {
                let raw = text_from(self.input.at(start..suffix_end));
                if warn_native {
                    let (line, column) = self.offset_line_column(start);
                    let pos = SourcePos::new(self.source_name.clone(), line, column);
                    skipped_prose::warn_substantive_skipped_latex(&raw, &pos, self.context);
                }
                if self.context.records_info() {
                    let (line, column) = self.offset_line_column(next.span.byte_start());
                    let pos = SourcePos::new(self.source_name.clone(), line, column);
                    self.context.report(LogMessage::SkippedContent(raw, pos));
                }
            }
            self.bumps += scan - self.position;
            self.position = scan;
            self.expansion_call = None;
            return Ok(FastStep::Continue);
        }
        Ok(FastStep::Fallback)
    }
}

fn source_env_arg_name<'a>(tokens: &[Tok], pos: usize, input: &'a str) -> Option<&'a str> {
    let [open, letters, close] = tokens.get(pos + 1..pos + 4)? else {
        return None;
    };
    if open.tag() != KindTag::Open
        || open.span.len() != 1
        || letters.tag() != KindTag::Letters
        || !letters.span.is_source()
        || close.tag() != KindTag::Close
        || close.span.len() != 1
    {
        return None;
    }
    let s = letters.span.byte_start();
    Some(input.at(s..s + letters.span.len()))
}

fn is_fast_description_unsafe_word(w: &str) -> bool {
    is_definition(w)
        || is_meta_command(w)
        || w.starts_with("if")
        || weavon_ast::is_name!(
            w,
            "else"
                | "fi"
                | "or"
                | "input"
                | "include"
                | "expandableinput"
                | "subfile"
                | "endinput"
                | "usepackage"
                | "documentclass"
                | "catcode"
                | "csname"
                | "futurelet"
                | "long"
                | "protected"
                | "outer"
                | "settoggle"
                | "makeatletter"
                | "makeatother"
                | "verb"
                | "lstinline"
                | "mintinline"
                | "nocite"
                | "bibliography"
                | "addbibresource"
        )
}

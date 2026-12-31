use super::*;
use weavon_ast::slicing::EditExt as _;
use weavon_core::shared::is_haskell_alpha;
use weavon_core::shared::{IntoText, text_from};

fn visit_arc_slice(
    tokens: &mut Arc<[Tok]>,
    only_if_source_or_code: bool,
    visit: &mut dyn FnMut(&mut [Tok]) -> Result<(), SpanLimit>,
) -> Result<(), SpanLimit> {
    if !only_if_source_or_code
        || tokens
            .iter()
            .any(|tok| tok.span.is_source() || matches!(tok.kind(), Kind::InlineCode(_)))
    {
        let mut owned = tokens.to_vec();
        visit(&mut owned)?;
        *tokens = owned.into();
    }
    Ok(())
}

use super::xparse::SignatureExt;

mod delimited;

use delimited::DelimitedMatch;

fn visit_macro_tokens(
    m: &mut Macro,
    only_if_source_or_code: bool,
    visit: &mut dyn FnMut(&mut [Tok]) -> Result<(), SpanLimit>,
) -> Result<(), SpanLimit> {
    if let Some(default) = &mut m.default {
        visit(default)?;
    }
    if let Some(signature) = &mut m.signature {
        Arc::make_mut(signature).visit_tokens_mut(visit)?;
    }
    visit_arc_slice(&mut m.body, only_if_source_or_code, visit)?;
    if let Some(delimiters) = &mut m.delimiters {
        let delimiters = Arc::make_mut(delimiters);
        for chunk in &mut delimiters.chunks {
            visit(&mut chunk.tokens)?;
        }
    }
    Ok(())
}

fn visit_env_macro_tokens(
    e: &mut EnvironmentMacro,
    visit: &mut dyn FnMut(&mut [Tok]) -> Result<(), SpanLimit>,
) -> Result<(), SpanLimit> {
    if let Some(default) = &mut e.default {
        visit(default)?;
    }
    if let Some(signature) = &mut e.signature {
        Arc::make_mut(signature).visit_tokens_mut(visit)?;
    }
    visit(&mut e.begin)?;
    visit(&mut e.end)?;
    Ok(())
}

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// Gives the parser the macros of `state`.
    pub(crate) fn set_macro_state(&mut self, mut state: MacroState) -> R<()> {
        if state.is_empty() {
            return Ok(());
        }
        let (arena_delta, code_delta) = self.pool.merge_from(state.pool)?;
        if arena_delta != 0 || code_delta != 0 {
            let mut err = None;
            let mut remap = |tokens: &mut [Tok]| -> Result<(), SpanLimit> {
                for tok in tokens {
                    TextPool::remap_tok(tok, arena_delta, code_delta)?;
                }
                Ok(())
            };
            state.macros.for_each_mut(|m| {
                if err.is_none()
                    && let Err(e) = visit_macro_tokens(m, false, &mut remap)
                {
                    err = Some(e);
                }
            });
            state.environments.for_each_mut(|e| {
                if err.is_none()
                    && let Err(e) = visit_env_macro_tokens(e, &mut remap)
                {
                    err = Some(e);
                }
            });
            if let Some(e) = err {
                return Err(e.into());
            }
        }
        self.macros = state.macros;
        self.environments = state.environments;
        Ok(())
    }

    /// Takes the macros of the parser, with the definitions that it read.
    pub(crate) fn take_macro_state(&mut self) -> R<MacroState> {
        if self.macros.is_empty() && self.environments.is_empty() {
            return Ok(MacroState::default());
        }
        let p = &mut *self.0;
        let input = p.input;
        let pool = &mut p.pool;
        let mut err = None;
        let mut intern = |tokens: &mut [Tok]| -> Result<(), SpanLimit> {
            for tok in tokens {
                pool.intern_tok(input, tok)?;
            }
            Ok(())
        };
        p.macros.for_each_mut(|m| {
            if err.is_none()
                && let Err(e) = visit_macro_tokens(m, true, &mut intern)
            {
                err = Some(e);
            }
        });
        p.environments.for_each_mut(|e| {
            if err.is_none()
                && let Err(e) = visit_env_macro_tokens(e, &mut intern)
            {
                err = Some(e);
            }
        });
        if let Some(e) = err {
            return Err(e.into());
        }
        Ok(MacroState {
            macros: std::mem::take(&mut p.macros),
            environments: std::mem::take(&mut p.environments),
            pool: std::mem::take(&mut p.pool),
        })
    }

    /// The text of the whole input after macro expansion, as Pandoc expands
    /// the macros of TeX math in Markdown. The text keeps its spaces.
    pub(crate) fn expanded_input(&mut self) -> R<Text> {
        let mut text = Text::default();
        let mut word = false;
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            self.expand()?;
            let Some(tok) = self.bump() else {
                break;
            };
            let tok_text = self.tok_text(&tok);
            if word && tok_text.starts_with(is_haskell_alpha) {
                text.push(' ');
            }
            word = tok.tag() == KindTag::Word && tok_text.ends_with(is_haskell_alpha);
            text.push_str(tok_text);
        }
        Ok(text)
    }

    /// Expands a Markdown raw block and keeps its definitions in the output.
    pub(crate) fn expanded_raw_block(&mut self) -> R<Text> {
        let mut text = Text::default();
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            self.expand()?;
            if let Some(name) = self
                .peek_raw()
                .and_then(|tok| self.tok_word(tok))
                .filter(|word| is_definition(word))
                .map(str::to_owned)
            {
                let origin = self
                    .peek_raw()
                    .map_or(Origin::Pos(1, 1), |tok| self.tok_origin(tok));
                self.start_record();
                self.bump();
                let result = self.definition(&name, origin);
                text.push_str(&self.stop_record());
                result?;
            } else if let Some(tok) = self.bump() {
                text.push_str(self.tok_text(&tok));
            } else {
                return Ok(text);
            }
        }
    }

    /// The number of tokens that the parser consumed, a measure of its work.
    #[cfg(test)]
    pub(crate) fn steps(&self) -> usize {
        self.bumps + self.scanned.get()
    }

    pub(crate) fn field_inlines(&mut self, options: FieldOptions) -> R<Vec<Inline>> {
        self.field = Some(options);
        self.skip_spaces();
        while let Some(name) = self.as_ref().field_definition_name() {
            self.consume_field_definition(&name)?;
            self.skip_spaces();
        }
        let inlines = self.inlines(Until::Close)?;
        let result = self.finish_inlines_trimmed(inlines);
        if self.peek_raw().is_some() {
            return Err(self.unexpected());
        }
        Ok(result)
    }

    pub(super) fn expand_slow(&mut self) -> R<()> {
        let macros = self.extensions.contains(Extension::LatexMacros);
        let mut rounds = Rounds::default();
        let mut expanded_any = false;
        loop {
            if expanded_any {
                self.round(&mut rounds)?;
            }
            let Some(&tok) = self.peek_raw() else {
                return Ok(());
            };
            if tok.frozen {
                return Ok(());
            }
            let depth = self.next_depth();
            let mut symbol_buf = [0u8; 4];
            let name_cow: std::borrow::Cow<'a, str>;
            let name_str: &str = match tok.kind() {
                Kind::Word => {
                    name_cow = self.tok_word_cow(&tok).unwrap_or_default();
                    &name_cow
                }
                Kind::Symbol(c) if macros && !self.macros.is_empty() => {
                    let s = c.encode_utf8(&mut symbol_buf);
                    if self.macros.contains_key(s) {
                        s
                    } else {
                        return Ok(());
                    }
                }
                _ => return Ok(()),
            };
            match name_str {
                "bgroup" | "egroup" => {
                    self.expand_group_word(name_str == "bgroup");
                    return Ok(());
                }
                "csname" => {
                    if self.expand_csname(macros, depth)? {
                        expanded_any = true;
                        continue;
                    }
                    return Ok(());
                }
                "expandafter" => {
                    expanded_any = true;
                    self.bump();
                    self.skip_word_spaces();
                    if macros {
                        self.expand_after(depth)?;
                    }
                    continue;
                }
                _ if is_stream_noop(name_str) => {
                    expanded_any = true;
                    let is_xspace = name_str == "xspace";
                    self.bump();
                    self.skip_word_spaces();
                    if is_xspace
                        && self
                            .peek_raw()
                            .is_some_and(|tok| tok.kind() == Kind::Letters || self.expands(tok))
                    {
                        let space = self.synthetic(Kind::Space, " ")?;
                        self.push_tokens("xspace", depth, vec![space])?;
                    }
                    continue;
                }
                _ => {}
            }
            if let Some(value) = self.condition_value(name_str, macros) {
                let read =
                    self.unrecorded(|parser| Cold(parser).conditional(name_str, value, depth))?;
                if !read {
                    return Ok(());
                }
                expanded_any = true;
                continue;
            }
            if self.math_mode.is_some()
                && weavon_ast::is_name!(
                    name_str,
                    "newtoggle" | "toggletrue" | "togglefalse" | "iftoggle"
                )
            {
                let owned = name_str.to_owned();
                if self.toggle_command(&owned, depth)? {
                    expanded_any = true;
                    continue;
                }
            }
            if !macros {
                return Ok(());
            }
            if self.math_mode != Some(true) && (name_str == "newif" || !self.flags.is_empty()) {
                let owned = name_str.to_owned();
                if self.flag_command(&owned) {
                    expanded_any = true;
                    continue;
                }
            }
            if matches!(name_str, "begin" | "end") {
                if self.environments.is_empty() {
                    return Ok(());
                }
                let is_begin = name_str == "begin";
                if !self.expand_environment(is_begin)? {
                    return Ok(());
                }
                expanded_any = true;
                continue;
            }
            let Some(definition) = (!self.macros.is_empty())
                .then(|| self.macros.get(name_str).cloned())
                .flatten()
            else {
                if matches!(
                    name_str.as_bytes().first(),
                    Some(
                        b'I' | b'S' | b'B' | b'U' | b'E' | b'P' | b'i' | b'f' | b'd' | b's' | b'e'
                    )
                ) {
                    let owned = name_str.to_owned();
                    if self.expand_document_helper(&owned, depth)? {
                        expanded_any = true;
                        continue;
                    }
                }
                return Ok(());
            };
            expanded_any = true;
            let name = name_str.to_owned();
            if let Some(signature) = &definition.signature {
                self.expand_document_command(&name, depth, &definition, signature)?;
                continue;
            }
            if let Some(delimiters) = &definition.delimiters {
                let Some(DelimitedMatch {
                    arguments,
                    consumed,
                    carry,
                }) = self.delimited_arguments(delimiters)?
                else {
                    return Ok(());
                };
                let recorded = self.recorders.mark();
                let call = self.take_call_origin();
                let _token = self.bump();
                let mut ended_include = self.last_popped_included;
                for _ in 0..consumed {
                    self.bump();
                }
                if consumed > 0 {
                    ended_include = self.last_popped_included;
                }
                if let Some(tok) = carry {
                    self.pending.push(tok);
                }
                self.recorders.truncate(recorded);
                self.push_macro(&name, depth, &definition, &arguments, call, ended_include)?;
                continue;
            }
            let required = definition
                .parameters
                .saturating_sub(usize::from(definition.default.is_some()));
            if !self.arguments_ahead(required)
                || definition.default.is_some() && self.as_ref().open_option_after_word()
            {
                if self.late.get() {
                    return Err(Stop::Late);
                }
                return Ok(());
            }
            let recorded = self.recorders.mark();
            let call = self.take_call_origin();
            let token = self.bump();
            let mut ended_include = self.last_popped_included;
            if token.is_some_and(|tok| tok.tag() == KindTag::Word) {
                self.skip_word_spaces();
                ended_include |= self.last_popped_included;
            }
            let arguments =
                self.macro_arguments(definition.parameters, definition.default.clone(), true)?;
            if definition.parameters > 0 {
                ended_include = self.last_popped_included;
            }
            self.recorders.truncate(recorded);
            self.push_macro(&name, depth, &definition, &arguments, call, ended_include)?;
        }
    }

    fn expand_group_word(&mut self, is_bgroup: bool) {
        let before = self.bumps;
        let Some(mut token) = self.unrecorded(|parser| {
            let token = parser.bump();
            parser.skip_word_spaces();
            token
        }) else {
            return;
        };
        if self.bumps > before + 1 && token.span.is_source() {
            let start = token.span.byte_start();
            let end = start + token.span.len();
            let spaces = self.input[end..]
                .bytes()
                .take_while(|byte| matches!(byte, b' ' | b'\t'))
                .count();
            if let Ok(span) = TextSpan::try_source(start, token.span.len() + spaces) {
                token.span = span;
            }
        }
        token.set_group_word(is_bgroup);
        self.unread(vec![token]);
    }

    #[inline(never)]
    fn expand_csname(&mut self, macros: bool, depth: u32) -> R<bool> {
        let Some(name) = self.take_csname() else {
            return Ok(false);
        };
        let is_known = (macros && self.macros.contains_key(&name))
            || name.chars().all(is_haskell_alpha)
                && (!is_latex_unknown_command(&name, self.native_features)
                    || self.is_active_definition(&name));
        if is_known {
            let tok = self.synthetic(Kind::Word, &weavon_ast::join_text!("\\", name))?;
            self.push_tokens("csname", depth, vec![tok])?;
            return Ok(true);
        }
        let mut characters = name.chars();
        if let (Some(symbol), None) = (characters.next(), characters.next())
            && is_symbol_command(symbol)
        {
            self.skip_word_spaces();
            let tok = self.synthetic(Kind::Symbol(symbol), &weavon_ast::join_text!("\\", name))?;
            self.push_tokens("csname", depth, vec![tok])?;
            return Ok(true);
        }
        let raw = weavon_ast::join_text!("\\csname ", name, "\\endcsname");
        let mut tok = self.synthetic(Kind::Word, &raw)?;
        tok.frozen = true;
        self.unread(vec![tok]);
        Ok(false)
    }

    /// Takes `\csname name\endcsname` and returns the name. Like Pandoc, it
    /// takes a name of characters only. With a command, a group or a line end
    /// between the two words, it takes nothing, and the reader reads each word
    /// as a command and the tokens between them as text.
    fn take_csname(&mut self) -> Option<Text> {
        let mut look = self.ahead_from(1);
        while look.next_if(|tok| tok.tag() == KindTag::Space).is_some() {}
        let mut name = Text::default();
        for tok in look.take(MAX_FAST_SCAN_TOKENS) {
            match tok.kind() {
                Kind::Letters
                | Kind::Other(_)
                | Kind::Space
                | Kind::Dollar
                | Kind::Tab
                | Kind::Sup
                | Kind::Sub
                | Kind::Tilde => name.push_str(self.tok_text(tok)),
                Kind::Word if !name.is_empty() && self.is_word(tok, "endcsname") => {
                    while let Some(tok) = self.bump() {
                        if self.is_word(&tok, "endcsname") {
                            break;
                        }
                    }
                    return Some(name);
                }
                _ => return None,
            }
        }
        None
    }

    /// Expands the token after the next token, then puts the next token back.
    #[inline(never)]
    fn expand_after(&mut self, depth: u32) -> R<()> {
        let Some(mut next) = self.bump() else {
            return Ok(());
        };
        if self
            .peek_raw()
            .is_some_and(|tok| self.is_word(tok, "csname"))
            && let Some(name) = self.take_csname()
        {
            let word = self.synthetic(Kind::Word, &weavon_ast::join_text!("\\", name))?;
            return self.push_tokens("expandafter", depth, vec![next, word]);
        }
        let expands = self.peek_raw().is_some_and(|tok| {
            self.tok_word(tok).is_some_and(|name| {
                self.macros.get(name).is_some_and(|definition| {
                    definition.parameters == 0
                        && definition.signature.is_none()
                        && definition.delimiters.is_none()
                })
            })
        });
        if !expands {
            self.unread(vec![next]);
            return Ok(());
        }
        let Some(second) = self.bump() else {
            return Ok(());
        };
        self.skip_word_spaces();
        let mut expanded = self.expand_tokens(vec![second])?;
        if next.tag() == KindTag::Word
            && let Some(first) = expanded.first().copied()
            && first.kind() == Kind::Letters
            && self.tok_text(&first).chars().all(is_haskell_alpha)
        {
            let combined = weavon_ast::join_text!(self.tok_text(&next), self.tok_text(&first));
            next.span = self.pool.push_str(&combined)?;
            expanded.remove_at(0);
        }
        expanded.insert(0, next);
        self.push_tokens("expandafter", depth, expanded)
    }

    /// Puts the expansion of a call of the macro `name` into the input.
    /// A package holds LaTeX kernel code that the reader does not model.
    /// For example, `\def\tiny{\@setfontsize\tiny...}` gives `\tiny` to
    /// itself as an argument. Native mode gives no text for a call of a
    /// package macro whose body calls it again.
    pub(super) fn push_macro(
        &mut self,
        name: &str,
        depth: u32,
        definition: &Macro,
        arguments: &[Vec<Tok>],
        call: Option<(Tok, Origin, bool)>,
        ended_include: bool,
    ) -> R<()> {
        if self.native_features
            && definition.from_package
            && definition
                .body
                .iter()
                .any(|tok| self.tok_word(tok) == Some(name))
        {
            return Ok(());
        }
        let limit = self.expansion_limit();
        let (replacement, missing) = substitute(&definition.body, arguments, limit, self.context)?
            .ok_or_else(|| self.budget_spent(name))?;
        if let Some((call_tok, call_origin, with_note)) = call.as_ref().filter(|_| missing) {
            if replacement.is_empty() {
                return Err(self.macro_not_found(call_tok, *call_origin, false, *with_note));
            }
            let mut nesting = 0usize;
            for token in &replacement {
                match token.kind() {
                    Kind::Open => nesting += 1,
                    Kind::Close => nesting = nesting.saturating_sub(1),
                    _ => {}
                }
            }
            if nesting != 0 {
                let width = u32::try_from(self.tok_text(call_tok).chars().count()).unwrap_or(1);
                let (line, column) = self.resolve_origin(*call_origin);
                return Err(self.error_at_position(
                    line,
                    column + width.saturating_sub(1),
                    "unexpected end of input",
                ));
            }
        }
        if missing {
            self.pending.clear();
            self.pending_origins.clear();
            self.position = self.tokens.len();
            self.truncate_pending_tables(0);
        }
        let has_tokens = !replacement.is_empty();
        self.push_called(
            name,
            depth,
            replacement,
            call.map(|(_, origin, _)| origin),
            ended_include && !missing,
        )?;
        if has_tokens {
            self.expansion_call = call;
        }
        Ok(())
    }

    /// Puts the tokens of an expansion into the input. As in Pandoc, the
    /// tokens have the position of the call at `origin`.
    fn push_called(
        &mut self,
        name: &str,
        depth: u32,
        tokens: Vec<Tok>,
        origin: Option<Origin>,
        preserve_included: bool,
    ) -> R<()> {
        let has_tokens = !tokens.is_empty();
        let floor = self.pending.len();
        self.push_tokens(name, depth, tokens)?;
        if has_tokens && preserve_included {
            self.pending_origins.push((floor, Origin::Included));
        }
        if has_tokens && let Some(origin) = origin {
            self.pending_origins.push((floor, origin));
        }
        Ok(())
    }

    pub(super) fn expansion_limit(&self) -> usize {
        self.max_expanded
            .saturating_add(EXPANDED_PER_INPUT_TOKEN.saturating_mul(self.input_tokens))
            .saturating_sub(self.expanded)
    }

    /// Records that the macro expansions used their token budget, and
    /// returns the error of a macro loop, as Pandoc gives for an endless
    /// macro.
    pub(super) fn budget_spent(&self, name: &str) -> Stop {
        self.budget_spent.set(true);
        Stop::Loop(name.into_text())
    }

    fn push_expansion(
        &mut self,
        name: &str,
        depth: u32,
        body: &[Tok],
        arguments: &[Vec<Tok>],
    ) -> R<()> {
        let (replacement, _) = substitute(body, arguments, self.expansion_limit(), self.context)?
            .ok_or_else(|| self.budget_spent(name))?;
        self.push_tokens(name, depth, replacement)
    }

    /// Puts the tokens of an expansion into the input.
    #[inline(never)]
    pub(super) fn push_tokens(&mut self, name: &str, depth: u32, mut out: Vec<Tok>) -> R<()> {
        if depth + 1 > MAX_EXPANSION_DEPTH {
            // This stop is not a budget stop, so the flag follows the last stop.
            self.budget_spent.set(false);
            return Err(Stop::Loop(text_from(name)));
        }
        let cost = token_cost_checked(&out, self.context)?;
        if cost > self.expansion_limit() {
            return Err(self.budget_spent(name));
        }
        self.expanded += cost;
        let next_depth = (depth + 1) as u8;
        let input = self.input;
        let pool = &self.pool;
        for (i, tok) in out.iter_mut().enumerate() {
            if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                && self.context.check_deadline().is_err()
            {
                return Err(Stop::Late);
            }
            tok.depth = next_depth;
            if tok.tag() == KindTag::Word {
                if tok.is_word("bgroup", input, pool) {
                    tok.set_group_word(true);
                } else if tok.is_word("egroup", input, pool) {
                    tok.set_group_word(false);
                }
            }
        }
        self.pending.reserve(out.len());
        for (ci, chunk) in out.rchunks(DEADLINE_STEPS).enumerate() {
            if ci > 0 && self.context.check_deadline().is_err() {
                return Err(Stop::Late);
            }
            self.pending.extend(chunk.iter().rev().copied());
        }
        Ok(())
    }

    /// Expands the start or end of an environment that the input defines.
    /// Returns false when NAME is not such an environment.
    #[inline(never)]
    fn expand_environment(&mut self, begin: bool) -> R<bool> {
        let Some(name) = self.environment_name_ahead() else {
            return Ok(false);
        };
        let Some(definition) = self.environments.get(&name).cloned() else {
            return Ok(false);
        };
        let depth = self.next_depth();
        let call = self.take_call_origin();
        self.bump();
        self.argument_tokens();
        // Pandoc keeps the end code of an xparse environment in a macro that
        // the begin code defines.
        let end_macro = (definition.signature.is_some() && !self.native_features)
            .then(|| weavon_ast::join_text!("\\pandocxparseenvend", name));
        if !begin {
            if let Some(end_macro) = &end_macro {
                let end = vec![
                    self.synthetic(Kind::Word, end_macro)?,
                    self.group_word(false)?,
                ];
                self.push_called(&name, depth, end, call.map(|(_, origin, _)| origin), false)?;
            } else {
                self.push_expansion(&name, depth, &definition.end, &[])?;
            }
            return Ok(true);
        }
        let begin_origin = call.map(|(_, origin, _)| origin);
        let (arguments, body, end_origin) = if let Some(signature) = &definition.signature {
            let (arguments, body, closed) =
                self.document_environment_arguments(signature, &name)?;
            (arguments, body, closed.then_some(begin_origin).flatten())
        } else {
            let arguments =
                self.macro_arguments(definition.parameters, definition.default, false)?;
            let (body, end) = self.environment_body_and_end(&name)?;
            (arguments, body, end)
        };
        let closed = end_origin.is_some();
        let body_cost = token_cost_checked(&body, self.context)?;
        let limit = self
            .expansion_limit()
            .saturating_sub(body_cost)
            .saturating_sub(2);
        let (begin, _) = substitute(&definition.begin, &arguments, limit, self.context)?
            .ok_or_else(|| self.budget_spent(&name))?;
        if !self.native_features {
            // Pandoc puts the environment between a `\bgroup` and an
            // `\egroup`. The parser decides if they make a group. The begin
            // code has the position of the `\begin`, the end code has the
            // position of the `\end`, and the body keeps its own positions.
            let body_origin = self
                .pending_origins
                .last()
                .map_or(Origin::Included, |&(_, origin)| origin);
            let begin_cost = token_cost_checked(&begin, self.context)?;
            let rest = limit.saturating_sub(begin_cost);
            let (mut end, _) = substitute(&definition.end, &arguments, rest, self.context)?
                .ok_or_else(|| self.budget_spent(&name))?;
            let mut open = vec![self.group_word(true)?];
            if let Some(end_macro) = &end_macro {
                open.push(self.synthetic(Kind::Word, "\\def")?);
                open.push(self.synthetic(Kind::Word, end_macro)?);
                open.push(self.synthetic(Kind::Open, "{")?);
                open.append(&mut end);
                open.push(self.synthetic(Kind::Close, "}")?);
                end.push(self.synthetic(Kind::Word, end_macro)?);
            }
            if closed {
                end.push(self.group_word(false)?);
                self.push_called(&name, depth, end, end_origin, false)?;
            }
            let body_starts_with_space =
                body.first().is_some_and(|tok| tok.tag() == KindTag::Space);
            let begin_ends_with_word = begin
                .iter()
                .rev()
                .find(|tok| tok.tag() != KindTag::Space)
                .is_some_and(|tok| tok.tag() == KindTag::Word);
            self.push_called(&name, depth, body, Some(body_origin), false)?;
            open.extend(begin);
            if body_starts_with_space && begin_ends_with_word {
                open.push(self.synthetic(Kind::Comment, "")?);
            }
            self.push_called(&name, depth, open, begin_origin, false)?;
            return Ok(true);
        }
        let mut all = begin;
        all.extend(body);
        if closed {
            let all_cost = token_cost_checked(&all, self.context)?;
            let (end, _) = substitute(&definition.end, &arguments, limit - all_cost, self.context)?
                .ok_or_else(|| self.budget_spent(&name))?;
            all.extend(end);
        }
        let mut groups = 0usize;
        let mut declaration = false;
        for (i, token) in all.iter().enumerate() {
            if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                && self.context.check_deadline().is_err()
            {
                return Err(Stop::Late);
            }
            match token.kind() {
                Kind::Open => groups += 1,
                Kind::Close => groups = groups.saturating_sub(1),
                Kind::Word if groups == 0 && self.tok_word(token).is_some_and(is_declaration) => {
                    declaration = true;
                    break;
                }
                _ => {}
            }
        }
        let opens_with_line_end = self.block_start
            && all
                .iter()
                .find(|token| token.tag() != KindTag::Space)
                .is_some_and(|token| token.tag() == KindTag::Newline);
        if !declaration && !opens_with_line_end {
            let open = self.synthetic(Kind::Open, "{")?;
            let close = self.synthetic(Kind::Close, "}")?;
            all.insert(0, open);
            all.push(close);
        }
        self.push_tokens(&name, depth, all)?;
        Ok(true)
    }

    /// The `\bgroup ` or `\egroup ` that Pandoc puts around an environment.
    fn group_word(&mut self, open: bool) -> R<Tok> {
        let text = if open { "\\bgroup " } else { "\\egroup " };
        let mut token = self.synthetic(Kind::Word, text)?;
        token.set_group_word(open);
        Ok(token)
    }

    /// The tokens after macro expansion, read in a copy. Tokens without a
    /// defined macro stay as they are.
    pub(super) fn expand_tokens(&mut self, tokens: Vec<Tok>) -> R<Vec<Tok>> {
        if self.macros.is_empty() {
            return Ok(tokens);
        }
        let defined = |tok: &Tok| match tok.kind() {
            Kind::Word => self
                .tok_word(tok)
                .is_some_and(|name| self.macros.contains_key(name)),
            Kind::Symbol(c) => {
                let mut buf = [0u8; 4];
                self.macros.contains_key(c.encode_utf8(&mut buf))
            }
            _ => false,
        };
        let mut has_defined = false;
        for (i, tok) in tokens.iter().enumerate() {
            if i & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1
                && self.context.check_deadline().is_err()
            {
                return Err(Stop::Late);
            }
            if defined(tok) {
                has_defined = true;
                break;
            }
        }
        if !has_defined {
            return Ok(tokens);
        }
        self.with_tokens(tokens, |parser| {
            let mut out = Vec::new();
            let mut rounds = Rounds::default();
            while parser.peek_kind()?.is_some() {
                parser.round(&mut rounds)?;
                if let Some(tok) = parser.bump() {
                    out.push(tok);
                }
            }
            Ok(out)
        })
    }

    /// The text of a verbatim argument after macro expansion, as Pandoc
    /// reads a URL.
    pub(super) fn expand_text(&mut self, text: Text) -> R<Text> {
        if !text.contains('\\') || self.macros.is_empty() {
            return Ok(text);
        }
        let lhs = self.extensions.contains(Extension::LiterateHaskell);
        let tokens = self.tokenize(&text, lhs)?;
        let expanded = self.expand_tokens(tokens.clone())?;
        if expanded.len() == tokens.len()
            && expanded
                .iter()
                .zip(&tokens)
                .all(|(a, b)| self.tok_text(a) == self.tok_text(b))
        {
            return Ok(text);
        }
        self.tokens_text_checked(&expanded)
    }
}

/// True for the character of a control symbol that Pandoc knows, such as `\&`.
/// Pandoc does not know the command of another character in `\csname`.
fn is_symbol_command(c: char) -> bool {
    matches!(
        c,
        '"' | '$'
            | '&'
            | '\''
            | '('
            | ','
            | '-'
            | '.'
            | '/'
            | '='
            | '@'
            | '['
            | '^'
            | '_'
            | '`'
            | '|'
            | '~'
    )
}

/// The tokens of a macro body with its parameters replaced by arguments.
pub(super) fn token_cost_checked(tokens: &[Tok], context: &Context) -> R<usize> {
    let mut cost = 0usize;
    for (ci, chunk) in tokens.chunks(DEADLINE_STEPS).enumerate() {
        if ci > 0 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        for tok in chunk {
            cost += 1 + tok.span.len() / 64;
        }
    }
    Ok(cost)
}

pub(super) fn substitute(
    body: &[Tok],
    arguments: &[Vec<Tok>],
    mut limit: usize,
    context: &Context,
) -> R<Option<(Vec<Tok>, bool)>> {
    let mut tokens = body.iter().peekable();
    let mut out = Vec::new();
    let mut steps = 0usize;
    while let Some(tok) = tokens.next() {
        steps += 1;
        if steps & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        let replacement = if tok.kind() == Kind::Param(0)
            && tok.span.len() == 1
            && let Some(next) = tokens.next_if(|tok| matches!(tok.kind(), Kind::Param(_)))
        {
            std::slice::from_ref(next)
        } else if let Kind::Param(n @ 1..) = tok.kind() {
            let Some(argument) = arguments.get(usize::from(n) - 1) else {
                return Ok(Some((out, true)));
            };
            argument
        } else {
            std::slice::from_ref(tok)
        };
        let cost = if replacement.len() == 1 {
            1 + replacement[0].span.len() / 64
        } else {
            token_cost_checked(replacement, context)?
        };
        let Some(next_limit) = limit.checked_sub(cost) else {
            return Ok(None);
        };
        limit = next_limit;
        if replacement.len() <= DEADLINE_STEPS {
            out.extend_from_slice(replacement);
        } else {
            out.reserve(replacement.len());
            for (ci, chunk) in replacement.chunks(DEADLINE_STEPS).enumerate() {
                if ci > 0 && context.check_deadline().is_err() {
                    return Err(Stop::Late);
                }
                out.extend_from_slice(chunk);
            }
        }
    }
    Ok(Some((out, false)))
}

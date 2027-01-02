use super::*;
use weavon_ast::slicing::{EditExt as _, SliceExt as _};

mod errors;
mod line_cursor;
pub(crate) use line_cursor::has_more_than_n_newlines_checked;
pub use line_cursor::{advance_line_cursor, offset_line_column_in};
use line_cursor::{count_newlines_checked, count_utf8_chars_checked, line_starts};

/// The state of the guard of one parser loop: the consumed count at the
/// start of its last round.
#[derive(Default)]
pub struct Rounds(Option<usize>);

impl<'a, 'c> Parser<'a, 'c> {
    #[inline]
    pub fn tok_text(&self, tok: &Tok) -> &str {
        tok.text(self.input, &self.pool)
    }

    /// Returns the text of the first logical token represented by `tok`.
    /// For a coalesced `KindTag::TextRun` (`"foo bar"`), returns `"foo"`.
    #[inline]
    pub fn tok_first_text(&self, tok: &Tok) -> &str {
        let text = tok.text(self.input, &self.pool);
        if tok.tag() == KindTag::TextRun {
            text.split_once(' ').map_or(text, |(first, _)| first)
        } else {
            text
        }
    }

    #[inline(never)]
    pub fn tok_text_cow(&self, tok: &Tok) -> std::borrow::Cow<'a, str> {
        if tok.span.is_source() {
            let start = tok.span.byte_start();
            std::borrow::Cow::Borrowed(self.input.at(start..start + tok.span.len()))
        } else {
            std::borrow::Cow::Owned(tok.text(self.input, &self.pool).to_owned())
        }
    }

    #[inline]
    pub fn tok_word(&self, tok: &Tok) -> Option<&str> {
        tok.word(self.input, &self.pool)
    }

    #[inline(never)]
    pub fn tok_word_cow(&self, tok: &Tok) -> Option<std::borrow::Cow<'a, str>> {
        if tok.tag() != KindTag::Word {
            return None;
        }
        if tok.span.is_source() {
            let start = tok.span.byte_start();
            let text = self.input.at(start..start + tok.span.len());
            Some(std::borrow::Cow::Borrowed(
                text.strip_prefix('\\').unwrap_or(text),
            ))
        } else {
            let text = tok.text(self.input, &self.pool);
            Some(std::borrow::Cow::Owned(
                text.strip_prefix('\\').unwrap_or(text).to_owned(),
            ))
        }
    }

    #[inline]
    pub fn is_word(&self, tok: &Tok, name: &str) -> bool {
        tok.is_word(name, self.input, &self.pool)
    }

    #[inline]
    pub fn verb_body(&self, tok: &Tok) -> &str {
        tok.verb_body(self.input, &self.pool)
    }

    pub fn tokens_text(&self, tokens: &[Tok]) -> Text {
        tokens_text_in(tokens, self.input, &self.pool)
    }

    pub fn tokens_text_checked(&self, tokens: &[Tok]) -> R<Text> {
        tokens_text_in_checked(tokens, self.input, &self.pool, self.context)
    }

    pub fn line_offsets(&self) -> &[usize] {
        self.line_offsets
            .get_or_init(|| line_starts(self.input, self.context).0)
    }

    pub fn line_offsets_checked(&self) -> R<&[usize]> {
        if self.late.get() || self.context.check_deadline().is_err() {
            self.late.set(true);
            return Err(Stop::Late);
        }
        if let Some(offsets) = self.line_offsets.get() {
            return Ok(offsets);
        }
        let (built, ok) = line_starts(self.input, self.context);
        if !ok {
            self.late.set(true);
            return Err(Stop::Late);
        }
        Ok(self.line_offsets.get_or_init(|| built))
    }

    pub(crate) fn input_line_count_checked(&self) -> R<usize> {
        if self.late.get() || self.context.check_deadline().is_err() {
            self.late.set(true);
            return Err(Stop::Late);
        }
        let trailing = usize::from(self.input.ends_with('\n'));
        if let Some(offsets) = self.line_offsets.get() {
            return Ok(offsets.len() - trailing);
        }
        let Some(newlines) = count_newlines_checked(self.input.as_bytes(), self.context) else {
            self.late.set(true);
            return Err(Stop::Late);
        };
        Ok(1 + newlines - trailing)
    }

    /// Computes the 1-based `(line, column)` of a byte offset in `self.input`.
    pub fn offset_line_column(&self, offset: usize) -> (u32, u32) {
        offset_line_column_in(
            self.input,
            &self.line_cursor,
            &self.line_offsets,
            &self.utf8_checkpoints,
            &self.last_line_idx,
            offset,
            self.context,
        )
    }

    /// Resolves a deferred `Origin` to a 1-based `(line, column)`.
    pub fn resolve_origin(&self, origin: Origin) -> (u32, u32) {
        match origin {
            Origin::Pos(line, col) => (line, col),
            Origin::Token(tok) if tok.span.is_source() => {
                self.offset_line_column(tok.span.byte_start())
            }
            Origin::Token(tok) => self
                .pool
                .included_position(tok.span)
                .map_or((0, 0), |(_, line, column)| (line, column)),
            Origin::Included => (0, 0),
        }
    }

    /// The name of the file of an origin. This is an included file or the input.
    pub fn origin_name(&self, origin: Origin) -> &str {
        match origin {
            Origin::Token(tok) => self
                .pool
                .included_position(tok.span)
                .map_or(&self.source_name, |(name, _, _)| name),
            Origin::Pos(..) | Origin::Included => &self.source_name,
        }
    }

    /// The position of an origin with the name of its file.
    pub fn origin_pos(&self, origin: Origin) -> SourcePos {
        let (line, column) = self.resolve_origin(origin);
        SourcePos::new(self.origin_name(origin), line, column)
    }

    /// The position of `tok` with the name of its file.
    pub fn tok_source_pos(&self, tok: &Tok) -> SourcePos {
        self.origin_pos(self.tok_origin(tok))
    }

    /// Returns the deferred source origin of `tok` without scanning line offsets.
    pub fn tok_origin(&self, tok: &Tok) -> Origin {
        if tok.depth > 0 {
            if let Some(&(_, origin)) = self.pending_origins.last() {
                if matches!(origin, Origin::Included) {
                    return Origin::Token(*tok);
                }
                return origin;
            }
            if let Some(origin) = self.last_origin {
                return origin;
            }
        }
        if tok.span.is_source() || self.pool.is_included(tok.span) {
            return Origin::Token(*tok);
        }
        if let Some(&(_, origin)) = self.pending_origins.last() {
            return origin;
        }
        if let Some(origin) = self.last_origin {
            return origin;
        }
        Origin::Pos(0, 0)
    }

    /// Computes the 1-based `(line, column)` of `tok` on demand.
    pub fn tok_position(&self, tok: &Tok) -> (u32, u32) {
        self.resolve_origin(self.tok_origin(tok))
    }

    /// Takes the active macro expansion call or builds one from the next token.
    pub fn take_call_origin(&mut self) -> Option<(Tok, Origin, bool)> {
        let origin = self.expansion_call.take();
        origin.or_else(|| {
            let after_nc =
                self.pending.is_empty() && self.after_newcommand_at == Some(self.position);
            self.peek_raw()
                .copied()
                .map(|tok| (tok, self.tok_origin(&tok), after_nc))
        })
    }

    #[inline]
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn peek_raw(&self) -> Option<&Tok> {
        if self.finished {
            return None;
        }
        if let Some(tok) = self.pending.last() {
            return Some(tok);
        }
        self.tokens.get(self.raw_position())
    }

    #[inline(never)]
    pub fn truncate_pending_tables(&mut self, len: usize) {
        self.fi_profile.sums.truncate(len);
        self.closes.truncate_pending(len);
        self.pending_next_block.get_mut().1.truncate(len);
    }

    #[cold]
    #[inline(never)]
    pub fn included_depth(&self) -> usize {
        self.pending_origins
            .iter()
            .filter(|&&(_, origin)| matches!(origin, Origin::Included))
            .count()
    }

    #[inline(never)]
    fn pop_pending(&mut self) -> Option<Tok> {
        let tok = self.pending.pop()?;
        self.truncate_pending_tables(self.pending.len());
        self.last_origin = self.pending_origins.last().map(|&(_, pos)| pos);
        while self
            .pending_origins
            .last()
            .is_some_and(|&(floor, _)| self.pending.len() <= floor)
        {
            self.pending_origins.pop();
        }
        Some(tok)
    }

    #[inline]
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn bump(&mut self) -> Option<Tok> {
        if self.finished {
            return None;
        }
        let tok = if !self.pending.is_empty() {
            self.pop_pending()?
        } else {
            self.last_origin = None;
            let pos = self.raw_position();
            let tok = *self.tokens.get(pos)?;
            self.position = pos + 1;
            if tok.tag() == KindTag::TextRun {
                self.expand_text_run_tail(tok)
            } else {
                tok
            }
        };
        self.expansion_call = None;
        self.last_depth = tok.depth;
        self.bumps += 1;
        if self.must_stop_at(self.bumps) {
            self.finished = true;
        }
        self.record_source_end(tok);
        if !self.recorders.is_empty() {
            self.record_bumped_tok(tok);
        }
        Some(tok)
    }

    #[cold]
    #[inline(never)]
    fn record_bumped_tok(&mut self, tok: Tok) {
        let text = tok.text(self.input, &self.pool);
        self.recorders.push_token(text);
    }

    #[inline]
    pub fn record_source_end(&mut self, tok: Tok) {
        if self.spans.is_some() && tok.depth == 0 && tok.span.is_source() {
            self.source_end = tok.span.byte_start() + tok.span.len();
        }
    }

    /// Splits a compact `KindTag::TextRun` token into its first `Letters` token
    /// and pushes the remaining `Space`/`Letters` tokens onto `self.pending`.
    #[cold]
    #[inline(never)]
    fn expand_text_run_tail(&mut self, tok: Tok) -> Tok {
        let bytes = tok.text(self.input, &self.pool).as_bytes();
        let mut end = bytes.len();
        let mut i = end;
        while i > 0 {
            i -= 1;
            if bytes[i] == b' ' {
                self.pending.push(Tok::from_raw(
                    KindTag::Letters,
                    0,
                    tok.span.slice(i + 1, end - (i + 1)),
                ));
                self.pending
                    .push(Tok::from_raw(KindTag::Space, 0, tok.span.slice(i, 1)));
                end = i;
            }
        }
        Tok::from_raw(KindTag::Letters, 0, tok.span.slice(0, end))
    }

    /// The tokens before the position stay in place, so that a position that
    /// the parser saved is still correct.
    #[inline]
    pub fn split_text_runs(&mut self) {
        if self.position < self.text_runs_end {
            self.split_text_runs_slow();
        }
    }

    fn forget_jumps_past_the_cut(&mut self) {
        self.skips = Default::default();
        self.branches = Default::default();
    }

    #[cold]
    #[inline(never)]
    fn split_text_runs_slow(&mut self) {
        let from = self.position;
        self.text_runs_end = from;
        let rest = self.tokens.split_from(from.min(self.tokens.len()));
        let moves = !self.skips.is_empty() || !self.branches.is_empty();
        let mut indexes = Vec::new();
        for (index, tok) in rest.into_iter().enumerate() {
            if self.must_stop_at(index) {
                self.forget_jumps_past_the_cut();
                break;
            }
            if moves {
                indexes.push(self.tokens.len());
            }
            if tok.tag() != KindTag::TextRun {
                self.tokens.push(tok);
                continue;
            }
            let bytes = tok.text(self.input, &self.pool).as_bytes();
            let mut start = 0usize;
            for (i, &b) in bytes.iter().enumerate() {
                if b == b' ' {
                    self.tokens.push(Tok::from_raw(
                        KindTag::Letters,
                        0,
                        tok.span.slice(start, i - start),
                    ));
                    self.tokens
                        .push(Tok::from_raw(KindTag::Space, 0, tok.span.slice(i, 1)));
                    start = i + 1;
                }
            }
            self.tokens.push(Tok::from_raw(
                KindTag::Letters,
                0,
                tok.span.slice(start, bytes.len() - start),
            ));
        }
        let end = self.tokens.len();
        let moved = |index: usize| match index.checked_sub(from) {
            Some(offset) => indexes.get(offset).copied().unwrap_or(end),
            None => index,
        };
        self.skips.move_indexes(moved);
        for (start, mut branch) in self.branches.split_off(0) {
            branch.parent = branch.parent.map(moved);
            branch.end = moved(branch.end);
            self.branches.insert(moved(start), branch);
        }
        self.group_ends = std::cell::OnceCell::new();
        self.group_depths = std::cell::OnceCell::new();
        self.closes.truncate(0);
        self.truncate_pending_tables(0);
        self.next_block_tokens = std::cell::OnceCell::new();
        self.environment_marks = std::cell::OnceCell::new();
        self.conditionals = std::cell::OnceCell::new();
        self.failed_arguments = None;
        self.failed_unknown_block_end = 0;
        self.failed_delimiters.clear();
    }

    /// Puts consumed tokens back into the input: the first one is next.
    pub fn unread(&mut self, tokens: Vec<Tok>) {
        self.unread += tokens.len();
        self.pending.extend(tokens.into_iter().rev());
    }

    /// The guard of each parser loop that calls other rules. Call it at the
    /// start of each round. It stops the parser when the last round of the
    /// loop consumed no token, or when all rounds together pass the step
    /// budget, so that no loop can run without an end. It also stops the
    /// parser after the deadline or a cancel of the context.
    #[inline(never)]
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn round(&mut self, rounds: &mut Rounds) -> R<()> {
        let consumed = self.bumps - self.unread;
        if rounds.0 == Some(consumed) {
            return Err(self.stuck("made no progress"));
        }
        rounds.0 = Some(consumed);
        self.rounds += 1;
        let budget = ROUNDS_PER_TOKEN * (self.input_tokens + self.expanded)
            + BASE_ROUNDS
            + self.repeated_cell_bytes;
        if self.rounds > budget {
            return Err(self.stuck("used its step budget"));
        }
        if self.late.get() || self.rounds % DEADLINE_ROUNDS == 1 && self.is_late() {
            return Err(Stop::Late);
        }
        Ok(())
    }

    /// True when a loop must end because the deadline passed. The loop must pass
    /// each value of `step`, because most values make no check. Its result has
    /// no meaning after a stop, and the next [`Parser::round`] gives the error.
    #[inline]
    pub fn must_stop_at(&self, step: usize) -> bool {
        step % DEADLINE_STEPS == DEADLINE_STEPS - 1 && self.is_late()
    }

    #[cold]
    #[inline(never)]
    pub fn is_late(&self) -> bool {
        self.late.set(self.context.check_deadline().is_err());
        self.late.get()
    }

    #[inline]
    pub fn scan_window(&self) -> &[Tok] {
        let end = self.position + MAX_FAST_SCAN_TOKENS;
        self.tokens.at(..end.min(self.tokens.len()))
    }

    #[inline]
    pub(super) fn scan_token(&self, index: usize) -> Option<&Tok> {
        if self.must_stop_at(index) {
            return None;
        }
        self.tokens.get(index)
    }

    /// The input tokens and their indexes, up to the deadline.
    pub fn scan_tokens(&self) -> impl Iterator<Item = (usize, &Tok)> {
        let tokens = self.tokens.iter().enumerate();
        tokens.take_while(|&(index, _)| !self.must_stop_at(index))
    }

    #[inline]
    pub(super) fn count_scan(&self) -> bool {
        let scanned = self.scanned.get() + 1;
        self.scanned.set(scanned);
        self.must_stop_at(scanned)
    }

    /// Runs `count` rounds of one loop that consumes nothing.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn rounds_of_one_loop(&mut self, count: usize) -> R<()> {
        let mut rounds = Rounds::default();
        (0..count).try_for_each(|_| self.round(&mut rounds))
    }

    /// Runs `count` loops of one round each.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn loops_of_one_round(&mut self, count: usize) -> R<()> {
        (0..count).try_for_each(|_| self.round(&mut Rounds::default()))
    }

    pub fn stuck(&self, what: &str) -> Stop {
        let SourcePos { line, column, .. } = self.position_of_next();
        Stop::Stuck(format!("the latex reader {what} at line {line}, column {column}").into())
    }

    pub fn synthetic(&mut self, kind: Kind, text: &str) -> R<Tok> {
        let span = self.pool.push_str(text)?;
        Ok(Tok::new(kind, span))
    }

    /// Marks the body of the innermost environment as committed when a
    /// rule that reads it starts the next element after a consumed token.
    #[inline]
    pub fn mark_body_progress(&mut self) {
        if let Some(body) = &mut self.body
            && !body.committed
            && body.depth == self.depth
            && body.bumps != self.bumps
        {
            body.committed = true;
        }
    }

    /// The start of the next token in the source, or `None` for a token of a
    /// macro.
    pub fn source_position(&self) -> Option<usize> {
        self.peek_raw()
            .filter(|tok| tok.depth == 0)
            .map(|tok| tok.span.raw_start() as usize)
    }

    /// Marks the body of the innermost environment as committed at the start
    /// of a rule that Pandoc does not read again when it fails: an accent, a
    /// definition and an inline listing. Their failure stops the document.
    /// The rule of a command runs one level deeper than the body.
    pub fn commit_body(&mut self) {
        if let Some(body) = &mut self.body
            && self.depth <= body.depth + 1
        {
            body.committed = true;
        }
    }

    /// The expansion depth of the next token. Pandoc reads the chosen branch
    /// of a conditional as an expansion, as it reads the body of a macro. A
    /// branch of the input stays in place, so its depth is in `branches`.
    pub fn next_depth(&self) -> u32 {
        match self.pending.last() {
            Some(tok) => u32::from(tok.depth),
            None => self
                .branch_at(self.raw_position())
                .map_or(0, |(_, b)| b.depth),
        }
    }

    pub fn insert_branch(&mut self, start: usize, mut branch: Branch) {
        if start >= branch.end {
            return;
        }
        if let Some(&outer) = self.branches.get(start)
            && outer.end > branch.end
        {
            self.branches.insert(branch.end, outer);
            branch.parent = outer.parent;
        }
        self.branches.insert(start, branch);
    }

    /// The innermost chosen branch that holds the input token at `at`.
    pub fn branch_at(&self, at: usize) -> Option<(usize, Branch)> {
        let mut found = self.branches.last_to(at);
        while let Some(&(start, branch)) = found {
            if at < branch.end {
                return Some((start, branch));
            }
            found = branch.parent.and_then(|parent| {
                self.branches
                    .last_to(parent)
                    .filter(|found| found.0 == parent)
            });
        }
        None
    }

    pub fn environment_marks(&self) -> &EnvironmentMarks {
        self.environment_marks
            .get_or_init(|| (self.cold.match_environments)(self))
    }

    /// The position of the next input token after the jumps of `skips`.
    #[inline]
    pub fn raw_position(&self) -> usize {
        if self.skips.is_empty() {
            return self.position;
        }
        self.live_position(self.position)
    }

    /// Runs a nested rule in a TeX group.
    pub fn group<T>(&mut self, run: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        self.scope(|parser| parser.nested(run))
    }

    /// Runs a rule in a TeX group: the local definitions of the rule end
    /// with it.
    pub fn scope<T>(&mut self, run: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let level = self.group_level;
        self.group_level += 1;
        let result = run(self);
        self.end_scope(level);
        result
    }

    /// Not inline, because the program has a copy of `scope` for each rule.
    #[inline(never)]
    fn end_scope(&mut self, level: u32) {
        self.group_level = level;
        if !self.environments.has_saved_above(level)
            && !self.macros.has_saved_above(level)
            && !self.flags.has_saved_above(level)
            && !self.toggles.has_saved_above(level)
        {
            return;
        }
        if self.environments.has_saved_above(level) {
            self.environments.end_groups(level);
            self.next_block_tokens.take();
            self.pending_next_block.get_mut().1.clear();
        }
        let before = self.conditional_state();
        let words = &mut self.changed_words;
        let is_word =
            |body: &Macro| self.macros_open && body.is_conditional_word(self.input, &self.pool);
        self.macros.end_groups_with(level, |name, ended, old| {
            if is_word(ended) != old.is_some_and(is_word) {
                words.push(name.clone());
            }
        });
        let flags_end = self.flags.end_groups_with(level, |name, _, old| {
            if old.is_none() {
                words.push(flag_word(name));
            }
        });
        self.flag_changes += usize::from(flags_end);
        self.forget_flags_since(before);
        self.toggles.end_groups(level);
    }

    /// Runs a rule at the start of a group as if it came before the group,
    /// so that its local definitions stay after the group ends.
    pub fn before_group<T>(&mut self, run: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let level = self.group_level;
        self.group_level = level.saturating_sub(1);
        let result = run(self);
        self.group_level = level;
        result
    }

    pub fn nested<T>(&mut self, run: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        if self.depth >= self.max_depth {
            return Err(Stop::TooDeep);
        }
        self.depth += 1;
        let result = run(self);
        self.depth -= 1;
        result
    }

    pub fn may_copy(&self, size: usize) -> bool {
        self.copied + size <= COPIES_PER_TOKEN * (self.input_tokens + self.expanded) + BASE_COPIES
    }

    #[cold]
    #[inline(never)]
    pub fn unclosed_env(&self, name: &str) -> R<()> {
        self.ends_inside(&weavon_ast::join_text!(
            "unexpected end of input\nexpecting \\end{",
            name,
            "}"
        ))
    }

    #[cold]
    #[inline(never)]
    pub fn raw_unclosed_env(&self, name: &str) -> R<()> {
        self.ends_inside(&weavon_ast::join_text!(
            "unexpected end of input\nexpecting \\end{",
            name,
            "} or \\begin{",
            name,
            "}"
        ))
    }

    /// Runs a rule on a token list instead of the input.
    pub fn with_tokens<T>(
        &mut self,
        tokens: Vec<Tok>,
        run: impl FnOnce(&mut Self) -> R<T>,
    ) -> R<T> {
        let saved = self.enter_copy(tokens)?;
        let result = run(self);
        self.exit_copy(saved);
        result
    }

    #[inline(never)]
    fn enter_copy(&mut self, tokens: Vec<Tok>) -> R<SavedStream> {
        let size = tokens.len();
        if !self.may_copy(size) || self.depth >= self.max_depth {
            return Err(Stop::TooDeep);
        }
        self.copied += size;
        self.depth += 1;
        self.copies += 1;
        Ok(SavedStream {
            size,
            tokens: std::mem::replace(&mut self.tokens, tokens),
            text_runs_end: std::mem::take(&mut self.text_runs_end),
            position: std::mem::replace(&mut self.position, 0),
            pending: std::mem::take(&mut self.pending),
            origins: std::mem::take(&mut self.pending_origins),
            last_origin: self.last_origin.take(),
            last_word_origin: self.last_word_origin.take(),
            expansion_call: self.expansion_call.take(),
            profile: std::mem::take(&mut self.fi_profile),
            finished: std::mem::replace(&mut self.finished, false),
            conditionals: std::mem::take(&mut self.conditionals),
            skips: std::mem::take(&mut self.skips),
            branches: std::mem::take(&mut self.branches),
            marks: std::mem::take(&mut self.environment_marks),
            groups: std::mem::take(&mut self.group_ends),
            depths: std::mem::take(&mut self.group_depths),
            closes: std::mem::take(&mut self.closes),
            state: self.conditional_state(),
            block_tokens: std::mem::take(&mut self.next_block_tokens),
            pending_block_tokens: std::mem::take(&mut self.pending_next_block),
            failed: self.failed_arguments.take(),
            failed_unknown_block_end: std::mem::replace(&mut self.failed_unknown_block_end, 0),
            delimiters: std::mem::take(&mut self.failed_delimiters),
        })
    }

    #[inline(never)]
    fn exit_copy(&mut self, saved: SavedStream) {
        self.copies -= 1;
        self.depth -= 1;
        self.copied -= saved.size;
        self.conditionals = saved.conditionals;
        self.skips = saved.skips;
        self.branches = saved.branches;
        self.environment_marks = saved.marks;
        self.group_ends = saved.groups;
        self.group_depths = saved.depths;
        self.closes = saved.closes;
        self.next_block_tokens = saved.block_tokens;
        self.pending_next_block = saved.pending_block_tokens;
        self.failed_arguments = saved.failed;
        self.failed_unknown_block_end = saved.failed_unknown_block_end;
        self.failed_delimiters = saved.delimiters;
        self.tokens = saved.tokens;
        self.text_runs_end = saved.text_runs_end;
        self.position = saved.position;
        self.pending = saved.pending;
        self.pending_origins = saved.origins;
        self.last_origin = saved.last_origin;
        self.last_word_origin = saved.last_word_origin;
        self.expansion_call = saved.expansion_call;
        self.fi_profile = saved.profile;
        self.finished = saved.finished;
        self.forget_flags_since(saved.state);
    }

    /// The position of the next token, or the end of the input.
    pub fn position_of_next(&self) -> SourcePos {
        match self.peek_raw() {
            Some(tok) => self.tok_source_pos(tok),
            None => self.tokens.last().map_or_else(
                || SourcePos::new(self.source_name.clone(), 1, 1),
                |tok| self.position_after(tok),
            ),
        }
    }

    /// The position after the last character of `tok`. As in Pandoc, a line
    /// end is one column of its own line, so a token that ends with a line
    /// end ends on that line.
    pub fn position_after(&self, tok: &Tok) -> SourcePos {
        let mut pos = self.tok_source_pos(tok);
        let text = self.tok_text(tok);
        let lines = text.strip_suffix('\n').unwrap_or(text);
        let mut last_line = text;
        if let Some(last) = lines.rfind('\n') {
            let ends = if lines.len() <= BYTES_PER_DEADLINE_CHECK {
                lines.bytes().filter(|&byte| byte == b'\n').count()
            } else {
                let Some(count) = count_newlines_checked(lines.as_bytes(), self.context) else {
                    self.late.set(true);
                    return pos;
                };
                count
            };
            pos.line = pos.line.saturating_add(ends as u32);
            pos.column = 1;
            last_line = text.at(last + 1..);
        }
        let cols = if last_line.len() <= BYTES_PER_DEADLINE_CHECK {
            u32::try_from(last_line.chars().count()).unwrap_or(u32::MAX)
        } else {
            count_utf8_chars_checked(last_line.as_bytes(), self.context)
        };
        pos.column = pos.column.saturating_add(cols);
        pos
    }
}

struct SavedStream {
    size: usize,
    tokens: Vec<Tok>,
    text_runs_end: usize,
    position: usize,
    pending: Vec<Tok>,
    origins: Vec<(usize, Origin)>,
    last_origin: Option<Origin>,
    last_word_origin: Option<Origin>,
    expansion_call: Option<(Tok, Origin, bool)>,
    profile: FiProfile,
    finished: bool,
    conditionals: std::cell::OnceCell<std::cell::RefCell<ConditionalMarks>>,
    skips: Skips,
    branches: ByIndex<Branch>,
    marks: std::cell::OnceCell<EnvironmentMarks>,
    groups: std::cell::OnceCell<GroupEnds>,
    depths: std::cell::OnceCell<GroupDepths>,
    closes: ClosesTables,
    state: ConditionalState,
    block_tokens: std::cell::OnceCell<(Vec<u32>, bool)>,
    pending_block_tokens: std::cell::RefCell<(usize, Vec<u32>)>,
    failed: Option<(usize, usize, usize)>,
    failed_unknown_block_end: usize,
    delimiters: Vec<Option<RangeInclusive<usize>>>,
}

/// The `\begin{NAME}` and the `\end{NAME}` tokens of the input.
#[derive(Default)]
pub struct EnvironmentMarks {
    /// True at the index of each `\begin` that has an `\end`.
    closed: Vec<bool>,
    /// The index in `named` of each name.
    names: HashMap<Text, usize>,
    named: Vec<NamedMarks>,
}

/// The token indexes of one name, in the order of the input.
#[derive(Default)]
struct NamedMarks {
    open_begins: Vec<usize>,
    ends: Vec<usize>,
}

impl EnvironmentMarks {
    pub fn with_len(len: usize) -> Self {
        Self {
            closed: vec![false; len],
            ..Self::default()
        }
    }

    pub fn record(&mut self, name: Text, begins: bool, index: usize) {
        let id = match self.names.get(&name) {
            Some(&id) => id,
            None => {
                self.names.insert(name, self.named.len());
                self.named.push(NamedMarks::default());
                self.named.len() - 1
            }
        };
        let Some(named) = self.named.get_mut(id) else {
            return;
        };
        if begins {
            named.open_begins.push(index);
            return;
        }
        let begin = named.open_begins.pop();
        if let Some(closed) = begin.and_then(|begin| self.closed.get_mut(begin)) {
            *closed = true;
        }
        named.ends.push(index);
    }

    /// The first `\end{NAME}` from `index` on.
    pub fn next_end(&self, name: &str, index: usize) -> Option<usize> {
        let ends = &self.named.get(*self.names.get(name)?)?.ends;
        ends.get(ends.partition_point(|&end| end < index)).copied()
    }

    /// True when the token at `index` is a `\begin` that has an `\end`.
    pub fn is_closed_begin(&self, index: usize) -> bool {
        self.closed.get(index) == Some(&true)
    }
}

pub fn after_document(tokens: &[Tok], input: &str, pool: &TextPool) -> Option<usize> {
    let first = tokens.iter().position(|tok| tok.tag() != KindTag::Space)?;
    match tokens.get(first..first + 3)? {
        [open, name, close]
            if open.tag() == KindTag::Open
                && name.text(input, pool) == "document"
                && close.tag() == KindTag::Close =>
        {
            Some(first + 3)
        }
        _ => None,
    }
}

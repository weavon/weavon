use super::*;
use weavon_ast::slicing::{EditExt as _, SliceExt as _};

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

    #[inline]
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

    #[inline]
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
    pub fn peek_raw(&self) -> Option<&Tok> {
        if self.finished {
            return None;
        }
        if let Some(tok) = self.pending.last() {
            return Some(tok);
        }
        self.tokens.get(self.raw_position())
    }

    #[inline]
    pub fn truncate_pending_tables(&mut self, len: usize) {
        self.fi_profile.sums.truncate(len);
        self.closes.truncate_pending(len);
    }

    #[inline]
    pub fn bump(&mut self) -> Option<Tok> {
        if self.finished {
            return None;
        }
        let tok = match self.pending.pop() {
            Some(tok) => {
                self.truncate_pending_tables(self.pending.len());
                self.last_origin = self.pending_origins.last().map(|&(_, pos)| pos);
                while self
                    .pending_origins
                    .last()
                    .is_some_and(|&(floor, _)| self.pending.len() <= floor)
                {
                    self.pending_origins.pop();
                }
                tok
            }
            None => {
                self.last_origin = None;
                let pos = self.raw_position();
                let tok = *self.tokens.get(pos)?;
                self.position = pos + 1;
                if tok.tag() == KindTag::TextRun {
                    self.expand_text_run_tail(tok)
                } else {
                    tok
                }
            }
        };
        self.expansion_call = None;
        self.last_depth = tok.depth;
        self.bumps += 1;
        if self.must_stop_at(self.bumps) {
            self.finished = true;
        }
        if self.spans.is_some() && tok.depth == 0 && tok.span.is_source() {
            self.source_end = tok.span.byte_start() + tok.span.len();
        }
        if !self.recorders.is_empty() {
            let text = tok.text(self.input, &self.pool);
            self.recorders.push_token(text);
        }
        Some(tok)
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
    #[inline]
    pub fn round(&mut self, rounds: &mut Rounds) -> R<()> {
        let consumed = self.bumps - self.unread;
        if rounds.0 == Some(consumed) {
            return Err(self.stuck("made no progress"));
        }
        rounds.0 = Some(consumed);
        self.rounds += 1;
        let budget = ROUNDS_PER_TOKEN * (self.input_tokens + self.expanded) + BASE_ROUNDS;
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
        self.environments.end_groups(level);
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
        self.failed_arguments = saved.failed;
        self.failed_unknown_block_end = saved.failed_unknown_block_end;
        self.failed_delimiters = saved.delimiters;
        self.tokens = saved.tokens;
        self.text_runs_end = saved.text_runs_end;
        self.position = saved.position;
        self.pending = saved.pending;
        self.pending_origins = saved.origins;
        self.last_origin = saved.last_origin;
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
            let ends = lines.bytes().filter(|&byte| byte == b'\n').count();
            pos.line = pos.line.saturating_add(ends as u32);
            pos.column = 1;
            last_line = text.at(last + 1..);
        }
        pos.column = pos.column.saturating_add(last_line.chars().count() as u32);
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
    block_tokens: std::cell::OnceCell<Vec<u32>>,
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

const UTF8_CHECKPOINT_SHIFT: u32 = 12;
const UTF8_CHECKPOINT_STRIDE: usize = 1 << UTF8_CHECKPOINT_SHIFT;

#[inline]
fn count_utf8_chars(bytes: &[u8]) -> usize {
    const HI: u64 = 0x8080_8080_8080_8080;
    let (chunks, remainder) = bytes.as_chunks::<8>();
    let mut cont = 0usize;
    for chunk in chunks {
        let w = u64::from_ne_bytes(*chunk);
        cont += (w & (!w << 1) & HI).count_ones() as usize;
    }
    for &b in remainder {
        cont += usize::from((b & 0xC0) == 0x80);
    }
    bytes.len() - cont
}

#[cold]
#[inline(never)]
fn count_utf8_chars_checked(bytes: &[u8], context: &Context) -> u32 {
    let mut total = 0usize;
    for (ci, chunk) in bytes.chunks(BYTES_PER_DEADLINE_CHECK).enumerate() {
        if ci > 0 && context.check_deadline().is_err() {
            break;
        }
        total = total.saturating_add(count_utf8_chars(chunk));
    }
    u32::try_from(total).unwrap_or(u32::MAX)
}

#[cold]
#[inline(never)]
fn build_utf8_checkpoints(bytes: &[u8], context: &Context) -> Option<Vec<usize>> {
    let mut checkpoints = Vec::with_capacity(bytes.len() / UTF8_CHECKPOINT_STRIDE + 1);
    let mut total = 0usize;
    checkpoints.push(0);
    for (idx, chunk) in bytes.chunks(UTF8_CHECKPOINT_STRIDE).enumerate() {
        if idx > 0 && idx & 3 == 0 && context.check_deadline().is_err() {
            return None;
        }
        total = total.saturating_add(count_utf8_chars(chunk));
        if chunk.len() == UTF8_CHECKPOINT_STRIDE {
            checkpoints.push(total);
        }
    }
    Some(checkpoints)
}

#[inline]
fn utf8_prefix_chars(checkpoints: &[usize], bytes: &[u8], offset: usize) -> usize {
    let block = offset >> UTF8_CHECKPOINT_SHIFT;
    let block_start = block << UTF8_CHECKPOINT_SHIFT;
    checkpoints.get(block).copied().unwrap_or(0) + count_utf8_chars(&bytes[block_start..offset])
}

#[inline]
#[allow(
    clippy::too_many_arguments,
    reason = "internal incremental cursor borrowing parser caches"
)]
pub fn advance_line_cursor(
    input: &str,
    cursor: &mut (usize, u32, usize, u32),
    line_offsets: &std::cell::OnceCell<Vec<usize>>,
    utf8_checkpoints: &std::cell::OnceCell<Vec<usize>>,
    last_line_idx: &std::cell::Cell<usize>,
    offset: usize,
    context: &Context,
) -> (u32, u32) {
    let (cur_off, line, line_start, col) = cursor;
    let clamped = offset.min(input.len());
    if clamped >= *cur_off && clamped - *cur_off <= 16_384 {
        const MASK7F: u64 = 0x7F7F_7F7F_7F7F_7F7F;
        const HI: u64 = 0x8080_8080_8080_8080;
        const NL: u64 = 0x0A0A_0A0A_0A0A_0A0A;
        let slice = &input.as_bytes()[*cur_off..clamped];
        let mut nl_count = 0u32;
        let mut last_nl = 0usize;
        let mut has_nl = false;
        let mut non_ascii = 0u64;
        let (chunks, remainder) = slice.as_chunks::<8>();
        let mut base = 0usize;
        for chunk in chunks {
            let word = u64::from_ne_bytes(*chunk);
            non_ascii |= word & HI;
            let x = word ^ NL;
            let mask = !(((x & MASK7F) + MASK7F) | x) & HI;
            if mask != 0 {
                nl_count = nl_count.saturating_add(mask.count_ones());
                #[cfg(target_endian = "little")]
                let last_in_word = 7 - (mask.leading_zeros() as usize >> 3);
                #[cfg(target_endian = "big")]
                let last_in_word = 7 - (mask.trailing_zeros() as usize >> 3);
                last_nl = base + last_in_word;
                has_nl = true;
            }
            base += 8;
        }
        for (j, &b) in remainder.iter().enumerate() {
            non_ascii |= u64::from(b & 0x80);
            if b == b'\n' {
                nl_count = nl_count.saturating_add(1);
                last_nl = base + j;
                has_nl = true;
            }
        }
        if has_nl {
            *line = line.saturating_add(nl_count);
            *line_start = *cur_off + last_nl + 1;
            let tail = &input.as_bytes()[*line_start..clamped];
            let c = if non_ascii == 0 {
                tail.len()
            } else {
                count_utf8_chars(tail)
            };
            *col = u32::try_from(c).unwrap_or(u32::MAX);
        } else {
            let delta = if non_ascii == 0 {
                slice.len()
            } else {
                count_utf8_chars(slice)
            };
            *col = col.saturating_add(u32::try_from(delta).unwrap_or(u32::MAX));
        }
        *cur_off = clamped;
        return (*line, col.saturating_add(1));
    }
    if clamped < *cur_off
        && clamped >= *line_start
        && *cur_off - clamped <= 16_384
        && *col < u32::MAX
    {
        let delta = count_utf8_chars(&input.as_bytes()[clamped..*cur_off]);
        *col = col.saturating_sub(u32::try_from(delta).unwrap_or(u32::MAX));
        *cur_off = clamped;
        return (*line, col.saturating_add(1));
    }
    offset_line_column_slow(
        input,
        cursor,
        line_offsets,
        utf8_checkpoints,
        last_line_idx,
        clamped,
        context,
    )
}

#[cold]
#[inline(never)]
fn line_starts(input: &str, context: &Context) -> (Vec<usize>, bool) {
    let mut starts = vec![0];
    let bytes = input.as_bytes();
    let mut base = 0usize;
    while base < bytes.len() {
        if base > 0 && context.check_deadline().is_err() {
            return (starts, false);
        }
        let end = bytes.len().min(base + BYTES_PER_DEADLINE_CHECK);
        for (rel, &b) in bytes[base..end].iter().enumerate() {
            if b == b'\n' {
                if starts.len() & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
                    return (starts, false);
                }
                starts.push(base + rel + 1);
            }
        }
        base = end;
    }
    (starts, true)
}

#[cold]
#[inline(never)]
#[allow(
    clippy::too_many_arguments,
    reason = "internal slow path borrowing parser line and UTF-8 caches"
)]
fn offset_line_column_slow(
    input: &str,
    cursor: &mut (usize, u32, usize, u32),
    line_offsets: &std::cell::OnceCell<Vec<usize>>,
    utf8_checkpoints: &std::cell::OnceCell<Vec<usize>>,
    last_line_idx: &std::cell::Cell<usize>,
    clamped: usize,
    context: &Context,
) -> (u32, u32) {
    let (cur_off, line, line_start, col) = cursor;
    let offsets = if let Some(cached) = line_offsets.get() {
        cached
    } else {
        let (built, ok) = line_starts(input, context);
        if !ok {
            return (*line, 1);
        }
        line_offsets.get_or_init(|| built)
    };
    let cached = last_line_idx.get();
    let line_idx = if let Some(&start) = offsets.get(cached)
        && clamped >= start
    {
        if offsets.get(cached + 1).is_none_or(|&next| clamped < next) {
            cached
        } else if offsets.get(cached + 2).is_none_or(|&next2| clamped < next2) {
            cached + 1
        } else {
            offsets
                .partition_point(|&start| start <= clamped)
                .saturating_sub(1)
        }
    } else {
        offsets
            .partition_point(|&start| start <= clamped)
            .saturating_sub(1)
    };
    last_line_idx.set(line_idx);
    let new_line_start = offsets.get(line_idx).copied().unwrap_or(0);
    let bytes = input.as_bytes();
    if new_line_start == *line_start && clamped >= *cur_off && clamped - *cur_off <= 65_536 {
        let delta = count_utf8_chars_checked(&bytes[*cur_off..clamped], context);
        *col = col.saturating_add(delta);
    } else if new_line_start == *line_start
        && clamped < *cur_off
        && *col < u32::MAX
        && *cur_off - clamped <= clamped - new_line_start
        && *cur_off - clamped <= 65_536
    {
        let delta = count_utf8_chars_checked(&bytes[clamped..*cur_off], context);
        *col = col.saturating_sub(delta);
    } else if clamped - new_line_start <= 16_384 {
        *col = count_utf8_chars_checked(&bytes[new_line_start..clamped], context);
    } else if let Some(checkpoints) = utf8_checkpoints.get().or_else(|| {
        let built = build_utf8_checkpoints(bytes, context)?;
        Some(utf8_checkpoints.get_or_init(|| built))
    }) {
        let c = utf8_prefix_chars(checkpoints, bytes, clamped)
            .saturating_sub(utf8_prefix_chars(checkpoints, bytes, new_line_start));
        *col = u32::try_from(c).unwrap_or(u32::MAX);
    } else {
        *col = count_utf8_chars_checked(&bytes[new_line_start..clamped], context);
    }
    *line_start = new_line_start;
    *line = u32::try_from(line_idx + 1).unwrap_or(u32::MAX);
    *cur_off = clamped;
    (*line, col.saturating_add(1))
}

#[inline]
#[allow(
    clippy::too_many_arguments,
    reason = "internal cursor entrypoint borrowing parser caches"
)]
pub fn offset_line_column_in(
    input: &str,
    line_cursor: &std::cell::Cell<(usize, u32, usize, u32)>,
    line_offsets: &std::cell::OnceCell<Vec<usize>>,
    utf8_checkpoints: &std::cell::OnceCell<Vec<usize>>,
    last_line_idx: &std::cell::Cell<usize>,
    offset: usize,
    context: &Context,
) -> (u32, u32) {
    let mut cursor = line_cursor.get();
    let res = advance_line_cursor(
        input,
        &mut cursor,
        line_offsets,
        utf8_checkpoints,
        last_line_idx,
        offset,
        context,
    );
    line_cursor.set(cursor);
    res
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, OnceCell};
    use std::time::{Duration, Instant};

    #[test]
    fn line_cursor_backward_and_random_jumps_on_long_non_ascii_line_are_exact_and_fast() {
        let unit = "é日本語😀";
        let unit_bytes = unit.len();
        let unit_chars = unit.chars().count();
        let reps = 30_000;
        let input = unit.repeat(reps);
        assert!(input.len() > 300_000);

        let line_cursor = Cell::new((0usize, 1u32, 0usize, 0u32));
        let line_offsets = OnceCell::new();
        let utf8_checkpoints = OnceCell::new();
        let last_line_idx = Cell::new(0usize);
        let context = Context::pure();

        let start = Instant::now();
        // Alternating small backward jumps and wide ping-pong jumps across the 360 KB line.
        for i in (1..=4_000).rev() {
            let hi = (reps - 1 - (i % 50)) * unit_bytes;
            let lo = hi - 3 * unit_bytes;
            let (l1, c1) = offset_line_column_in(
                &input,
                &line_cursor,
                &line_offsets,
                &utf8_checkpoints,
                &last_line_idx,
                hi,
                &context,
            );
            assert_eq!((l1, c1), (1, ((hi / unit_bytes) * unit_chars + 1) as u32));
            let (l2, c2) = offset_line_column_in(
                &input,
                &line_cursor,
                &line_offsets,
                &utf8_checkpoints,
                &last_line_idx,
                lo,
                &context,
            );
            assert_eq!((l2, c2), (1, ((lo / unit_bytes) * unit_chars + 1) as u32));
            if i % 4 == 0 {
                let far = (i % 30) * unit_bytes;
                let (l3, c3) = offset_line_column_in(
                    &input,
                    &line_cursor,
                    &line_offsets,
                    &utf8_checkpoints,
                    &last_line_idx,
                    far,
                    &context,
                );
                assert_eq!((l3, c3), (1, ((far / unit_bytes) * unit_chars + 1) as u32));
            }
        }
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(250),
            "expected linear backward jumps on 360 KB non-ASCII line, took {elapsed:?}"
        );
    }
}

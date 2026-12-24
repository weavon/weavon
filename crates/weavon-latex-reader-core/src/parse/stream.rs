use std::num::NonZeroU32;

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

    pub fn line_offsets(&self) -> &[usize] {
        self.line_offsets
            .get_or_init(|| line_starts(self.input, &|line| self.must_stop_at(line)))
    }

    /// Computes the 1-based `(line, column)` of a byte offset in `self.input`.
    pub fn offset_line_column(&self, offset: usize) -> (u32, u32) {
        offset_line_column_in(
            self.input,
            self.input_is_ascii,
            &self.line_cursor,
            &self.line_offsets,
            &self.last_line_idx,
            offset,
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

    #[cold]
    #[inline(never)]
    fn split_text_runs_slow(&mut self) {
        let from = self.position;
        self.text_runs_end = from;
        let rest = self.tokens.split_from(from.min(self.tokens.len()));
        let moves = !self.skips.is_empty() || !self.branches.is_empty();
        let mut indexes = Vec::new();
        for tok in rest {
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
        self.failed_delimiters.clear();
    }

    /// Puts consumed tokens back into the input: the first one is next.
    pub fn unread(&mut self, tokens: Vec<Tok>) {
        self.unread += tokens.len();
        self.pending.extend(tokens.into_iter().rev());
    }

    /// The guard of each parser loop that calls other rules: call it at the
    /// start of each round. It stops the parser when the last round of the
    /// loop consumed no token, or when all rounds together pass the step
    /// budget, so that no loop can run without an end.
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

    /// `step` must increase by one in each pass of the loop, or the check can be
    /// missed. After a stop, the result of the loop has no meaning, and the next
    /// [`Parser::round`] stops the parser.
    #[inline]
    pub fn must_stop_at(&self, step: usize) -> bool {
        step % DEADLINE_STEPS == DEADLINE_STEPS - 1 && self.is_late()
    }

    #[cold]
    #[inline(never)]
    fn is_late(&self) -> bool {
        self.late.set(self.context.check_deadline().is_err());
        self.late.get()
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

    fn match_environments(&self) -> EnvironmentMarks {
        let mut marks = EnvironmentMarks {
            closed: vec![false; self.tokens.len()],
            ..EnvironmentMarks::default()
        };
        for (index, tok) in self.tokens.iter().enumerate() {
            if self.must_stop_at(index) {
                break;
            }
            let begins = self.is_word(tok, "begin");
            if !begins && !self.is_word(tok, "end") {
                continue;
            }
            let after = self.tokens.at(index + 1..).iter().take(64);
            let Some(name) = name_in(after, self.input, &self.pool) else {
                continue;
            };
            let id = match marks.names.get(&name) {
                Some(&id) => id,
                None => {
                    marks.names.insert(name, marks.named.len());
                    marks.named.push(NamedMarks::default());
                    marks.named.len() - 1
                }
            };
            let Some(named) = marks.named.get_mut(id) else {
                continue;
            };
            if begins {
                named.open_begins.push(index);
                continue;
            }
            let begin = named.open_begins.pop();
            if let Some(closed) = begin.and_then(|begin| marks.closed.get_mut(begin)) {
                *closed = true;
            }
            named.ends.push(index);
        }
        marks
    }

    pub fn environment_marks(&self) -> &EnvironmentMarks {
        self.environment_marks
            .get_or_init(|| self.match_environments())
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

    /// Runs a rule on a token list instead of the input.
    pub fn with_tokens<T>(
        &mut self,
        tokens: Vec<Tok>,
        run: impl FnOnce(&mut Self) -> R<T>,
    ) -> R<T> {
        let size = tokens.len();
        if !self.may_copy(size) {
            return Err(Stop::TooDeep);
        }
        self.copied += size;
        let result = self.with_copy(tokens, run);
        self.copied -= size;
        result
    }

    fn with_copy<T>(&mut self, tokens: Vec<Tok>, run: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        self.nested(|parser| {
            let saved_tokens = std::mem::replace(&mut parser.tokens, tokens);
            let saved_text_runs_end = std::mem::take(&mut parser.text_runs_end);
            let saved_position = std::mem::replace(&mut parser.position, 0);
            let saved_pending = std::mem::take(&mut parser.pending);
            let saved_origins = std::mem::take(&mut parser.pending_origins);
            let saved_last_origin = parser.last_origin.take();
            let saved_expansion_call = parser.expansion_call.take();
            let saved_profile = std::mem::take(&mut parser.fi_profile);
            let saved_finished = std::mem::replace(&mut parser.finished, false);
            let saved_conditionals = std::mem::take(&mut parser.conditionals);
            let saved_skips = std::mem::take(&mut parser.skips);
            let saved_branches = std::mem::take(&mut parser.branches);
            let saved_marks = std::mem::take(&mut parser.environment_marks);
            let saved_groups = std::mem::take(&mut parser.group_ends);
            let saved_depths = std::mem::take(&mut parser.group_depths);
            let saved_closes = std::mem::take(&mut parser.closes);
            let saved_state = parser.conditional_state();
            let saved_block_tokens = std::mem::take(&mut parser.next_block_tokens);
            let saved_failed = parser.failed_arguments.take();
            let saved_delimiters = std::mem::take(&mut parser.failed_delimiters);
            parser.copies += 1;
            let result = run(parser);
            parser.copies -= 1;
            parser.conditionals = saved_conditionals;
            parser.skips = saved_skips;
            parser.branches = saved_branches;
            parser.environment_marks = saved_marks;
            parser.group_ends = saved_groups;
            parser.group_depths = saved_depths;
            parser.closes = saved_closes;
            parser.next_block_tokens = saved_block_tokens;
            parser.failed_arguments = saved_failed;
            parser.failed_delimiters = saved_delimiters;
            parser.tokens = saved_tokens;
            parser.text_runs_end = saved_text_runs_end;
            parser.position = saved_position;
            parser.pending = saved_pending;
            parser.pending_origins = saved_origins;
            parser.last_origin = saved_last_origin;
            parser.expansion_call = saved_expansion_call;
            parser.fi_profile = saved_profile;
            parser.finished = saved_finished;
            parser.forget_flags_since(saved_state);
            result
        })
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

/// The group depth before each input token, in one pass. With it, a scan
/// for the close of open groups is one lookup. See
/// [`Parser::group_word_unclosed_in_input`].
pub struct GroupDepths {
    /// The depth before each token, and after the last token.
    before: Vec<i64>,
    /// The smallest depth from each token on.
    least_from: Vec<i64>,
    /// The position of each open, in order.
    opens: Vec<usize>,
}

impl GroupDepths {
    /// Counts the opens and the closes of `tokens` as `kind` gives them.
    pub fn new(tokens: &[Tok], kind: impl Fn(&Tok) -> Kind) -> Self {
        let mut before = Vec::with_capacity(tokens.len() + 1);
        let mut opens = Vec::new();
        let mut depth = 0i64;
        for (at, tok) in tokens.iter().enumerate() {
            before.push(depth);
            match kind(tok) {
                Kind::Open => {
                    depth += 1;
                    opens.push(at);
                }
                Kind::Close => depth -= 1,
                _ => {}
            }
        }
        before.push(depth);
        let mut least_from = before.clone();
        for least in least_from.iter_mut().rev() {
            depth = depth.min(*least);
            *least = depth;
        }
        Self {
            before,
            least_from,
            opens,
        }
    }

    /// True when the tokens from `position` close `nesting` open groups. A
    /// close with no open group is not counted, so with `nesting` zero the
    /// count starts after the next open.
    pub fn closes(&self, position: usize, nesting: usize) -> bool {
        let (position, nesting) = if nesting == 0 {
            let next = self.opens.partition_point(|&open| open < position);
            match self.opens.get(next) {
                Some(&open) => (open + 1, 1),
                None => return false,
            }
        } else {
            (position, nesting)
        };
        let (Some(depth), Some(least)) = (self.before.get(position), self.least_from.get(position))
        else {
            return false;
        };
        *least <= depth - i64::try_from(nesting).unwrap_or(i64::MAX)
    }
}

pub struct GroupEnds(Vec<Option<NonZeroU32>>);

impl GroupEnds {
    pub fn of(&self, open: usize) -> Option<usize> {
        let end = *self.0.get(open)?;
        end.map(|end| end.get() as usize)
    }
}

/// The position of the `}` of each `{` of the input, in one pass.
pub fn match_groups(tokens: &[Tok]) -> GroupEnds {
    let mut open = Vec::new();
    let mut ends = vec![None; tokens.len()];
    for (index, tok) in tokens.iter().enumerate() {
        match tok.tag() {
            KindTag::Open => open.push(index),
            KindTag::Close => {
                if let Some(end) = open.pop().and_then(|start| ends.get_mut(start)) {
                    *end = NonZeroU32::new(index as u32);
                }
            }
            _ => {}
        }
    }
    GroupEnds(ends)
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

#[inline]
pub fn advance_line_cursor(
    input: &str,
    input_is_ascii: bool,
    cursor: &mut (usize, u32, usize),
    line_offsets: &std::cell::OnceCell<Vec<usize>>,
    last_line_idx: &std::cell::Cell<usize>,
    offset: usize,
) -> (u32, u32) {
    let (cur_off, line, line_start) = cursor;
    let clamped = offset.min(input.len());
    if clamped >= *cur_off && clamped - *cur_off <= 16_384 {
        const MASK7F: u64 = 0x7F7F_7F7F_7F7F_7F7F;
        const HI: u64 = 0x8080_8080_8080_8080;
        const NL: u64 = 0x0A0A_0A0A_0A0A_0A0A;
        let slice = &input.as_bytes()[*cur_off..clamped];
        let mut nl_count = 0u32;
        let mut last_nl = 0usize;
        let mut has_nl = false;
        let (chunks, remainder) = slice.as_chunks::<8>();
        let mut base = 0usize;
        for chunk in chunks {
            let word = u64::from_ne_bytes(*chunk);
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
            if b == b'\n' {
                nl_count = nl_count.saturating_add(1);
                last_nl = base + j;
                has_nl = true;
            }
        }
        if has_nl {
            *line = line.saturating_add(nl_count);
            *line_start = *cur_off + last_nl + 1;
        }
        *cur_off = clamped;
        let col = if input_is_ascii {
            clamped - *line_start
        } else {
            input
                .get(*line_start..clamped)
                .map_or(0, |s| s.chars().count())
        };
        return (*line, u32::try_from(col + 1).unwrap_or(u32::MAX));
    }
    offset_line_column_slow(
        input,
        input_is_ascii,
        cursor,
        line_offsets,
        last_line_idx,
        clamped,
    )
}

#[inline(never)]
fn line_starts(input: &str, must_stop_at: &dyn Fn(usize) -> bool) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, _) in input.match_indices('\n') {
        if must_stop_at(starts.len()) {
            break;
        }
        starts.push(index + 1);
    }
    starts
}

#[cold]
#[inline(never)]
fn offset_line_column_slow(
    input: &str,
    input_is_ascii: bool,
    cursor: &mut (usize, u32, usize),
    line_offsets: &std::cell::OnceCell<Vec<usize>>,
    last_line_idx: &std::cell::Cell<usize>,
    clamped: usize,
) -> (u32, u32) {
    let (cur_off, line, line_start) = cursor;
    let offsets = line_offsets.get_or_init(|| line_starts(input, &|_| false));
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
    *line_start = offsets.get(line_idx).copied().unwrap_or(0);
    *line = u32::try_from(line_idx + 1).unwrap_or(u32::MAX);
    *cur_off = clamped;
    let col = if input_is_ascii {
        clamped.saturating_sub(*line_start)
    } else {
        input
            .get(*line_start..clamped)
            .map_or(0, |s| s.chars().count())
    };
    (*line, u32::try_from(col + 1).unwrap_or(u32::MAX))
}

#[inline]
pub fn offset_line_column_in(
    input: &str,
    input_is_ascii: bool,
    line_cursor: &std::cell::Cell<(usize, u32, usize)>,
    line_offsets: &std::cell::OnceCell<Vec<usize>>,
    last_line_idx: &std::cell::Cell<usize>,
    offset: usize,
) -> (u32, u32) {
    let mut cursor = line_cursor.get();
    let res = advance_line_cursor(
        input,
        input_is_ascii,
        &mut cursor,
        line_offsets,
        last_line_idx,
        offset,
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
    use crate::tokens::tokenize;

    /// The forward scan that [`GroupDepths::closes`] answers with one
    /// lookup.
    fn scan_closes(tokens: &[Tok], position: usize, mut nesting: usize) -> bool {
        for tok in &tokens[position..] {
            match tok.kind() {
                Kind::Open => nesting += 1,
                Kind::Close if nesting == 1 => return true,
                Kind::Close => nesting = nesting.saturating_sub(1),
                _ => {}
            }
        }
        false
    }

    /// At each position and for each count of open groups, the depths give
    /// the answer of the forward scan.
    #[test]
    fn group_depths_give_the_answer_of_the_scan() {
        const PARTS: [&str; 6] = ["{", "}", "a", "\\begingroup ", "\\endgroup ", "\n\n"];
        let mut state = 12_345u64;
        let mut next = |bound: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap_or(0) % bound
        };
        for _ in 0..2_000 {
            let input: String = (0..next(24)).map(|_| PARTS[next(PARTS.len())]).collect();
            let mut pool = TextPool::default();
            let tokens = tokenize(&input, &mut pool, false, &Context::pure())
                .expect("tokens")
                .tokens;
            let depths = GroupDepths::new(&tokens, Tok::kind);
            for position in 0..=tokens.len() {
                for nesting in 0..4 {
                    assert_eq!(
                        depths.closes(position, nesting),
                        scan_closes(&tokens, position, nesting),
                        "{input:?} at {position} with {nesting} open"
                    );
                }
            }
        }
    }
}

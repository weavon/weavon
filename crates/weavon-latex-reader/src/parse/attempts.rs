//! Attempts that restore the input when they fail, and the search for the end
//! of math in an expansion.

use super::*;

/// The longest pending macro expansion that an environment with a
/// fallback copies, so that the copies stay linear in the input.
const MAX_SNAPSHOT_PENDING: usize = 4096;

/// The parser state before a rule with a fallback, such as an environment
/// or an attempt to read raw blocks.
#[derive(Clone)]
pub(super) struct Snapshot {
    pub(super) position: usize,
    bumps: usize,
    pub(super) pending: Vec<Tok>,
    pub(super) pending_origins: Vec<(usize, Origin)>,
    pub(super) last_origin: Option<Origin>,
    last_popped_included: bool,
    pub(super) recorders: RecordMark,
    pub(super) quote_kinds: usize,
    numbers: NumberMark,
    /// The source span key of the `\begin`; `None` for a token of a
    /// macro expansion. Copies of tokens keep the source spans.
    pub(super) source_position: Option<usize>,
}

impl Cold<'_, '_, '_> {
    /// The state that a failed environment must give back, or `None` when
    /// it is too large to copy (a long macro expansion is pending).
    pub(super) fn snapshot(&self) -> Option<Snapshot> {
        if self.pending.len() > MAX_SNAPSHOT_PENDING {
            return None;
        }
        Some(Snapshot {
            position: self.position,
            bumps: self.bumps,
            pending: self.pending.clone(),
            pending_origins: self.pending_origins.clone(),
            last_origin: self.last_origin,
            last_popped_included: self.last_popped_included,
            recorders: self.recorders.mark(),
            quote_kinds: self.quote_kinds.len(),
            numbers: self.number_mark(),
            source_position: self.source_position(),
        })
    }

    pub(super) fn restore(&mut self, snapshot: Snapshot) {
        self.position = snapshot.position;
        self.pending = snapshot.pending;
        self.pending_origins = snapshot.pending_origins;
        self.last_origin = snapshot.last_origin;
        self.last_popped_included = snapshot.last_popped_included;
        self.expansion_call = None;
        self.truncate_pending_tables(0);
        self.math_failed = false;
        self.forget_conditionals_since(snapshot.bumps);
        self.recorders.truncate(snapshot.recorders);
        self.quote_kinds.truncate(snapshot.quote_kinds);
        self.restore_numbers(snapshot.numbers);
    }

    /// The last rule of the chain. With `raw_tex`, it keeps the source text of
    /// the environment. Otherwise it skips the environment. For a table without
    /// a literal `\end`, macros expand first, because this reader fails on a
    /// table that ends in a macro, and Pandoc does not.
    pub(super) fn raw_fallback(&mut self, name: &str, blocks: &mut Vec<Block>) -> R<()> {
        if self.raw_tex() {
            return self.raw_environment(name, blocks);
        }
        if self.native_features {
            return self.skip_raw_environment(name, RawEnd::Own);
        }
        let is_table = self.classify_environment(name).kind == EnvironmentKind::Tabular;
        if is_table
            && !(self.pending.is_empty() && self.begin_is_closed())
            && let Some(snapshot) = self.snapshot()
        {
            match self.skip_raw_environment(name, RawEnd::Own) {
                Err(Stop::Unexpected(_)) => self.restore(snapshot),
                result => return result,
            }
        }
        self.skip_raw_environment(name, RawEnd::First)
    }

    /// True when a `$` outside each group ends the math that starts at the
    /// next token, with its macros expanded. Also true when the expansion that
    /// comes next is too long for a snapshot, and false when the search uses its
    /// budget. Restores the input.
    pub(super) fn math_ends_in_expansion(&mut self) -> R<bool> {
        let Some(snapshot) = self.snapshot() else {
            return Ok(true);
        };
        let expanded = self.expanded;
        let rounds = self.rounds;
        let source_end = self.source_end;
        self.context.hold_messages();
        let ends = self.scope(|parser| Cold(parser).expanded_math_ends());
        self.speculative_rounds += self.rounds - rounds + self.expanded - expanded;
        self.rounds = rounds;
        self.context.release_messages();
        self.restore(snapshot);
        self.expanded = expanded;
        self.source_end = source_end;
        match ends {
            Err(Stop::Unexpected(_) | Stop::Stuck(_)) => Ok(false),
            ends => ends,
        }
    }

    /// Passes over a macro that gives only text, so that a long text costs
    /// nothing. False for each other token.
    fn pass_plain_macro(&mut self) -> bool {
        let is_plain = self.extensions.contains(Extension::LatexMacros)
            && self.next_depth() < MAX_EXPANSION_DEPTH
            && self
                .peek_raw()
                .filter(|tok| !tok.frozen)
                .and_then(|tok| self.tok_word(tok))
                .filter(|name| !self.reads_before_macros(name))
                .and_then(|name| self.macros.get(name))
                .is_some_and(Macro::gives_plain_text);
        if is_plain {
            self.bump();
            self.skip_word_spaces();
        }
        is_plain
    }

    /// True for a word that [`Cold::expand_slow`] reads before it looks for a
    /// macro.
    fn reads_before_macros(&self, name: &str) -> bool {
        matches!(name, "begin" | "end" | "bgroup" | "egroup" | "expandafter")
            || name.starts_with("if")
            || is_stream_noop(name)
    }

    fn expanded_math_ends(&mut self) -> R<bool> {
        let mut groups = 0usize;
        let start = self.rounds + self.expanded;
        let budget = SPECULATIVE_ROUNDS_PER_TOKEN * self.input_tokens + BASE_SPECULATIVE_ROUNDS;
        let mut rounds = Rounds::default();
        loop {
            self.round(&mut rounds)?;
            if self.speculative_rounds + self.rounds + self.expanded - start > budget {
                return Ok(false);
            }
            if self.pass_plain_macro() {
                continue;
            }
            self.expand()?;
            let read_groups = self.count_math_scan();
            match self.peek_raw().map(|tok| tok.literal_kind()) {
                None => return Ok(false),
                Some(Kind::Dollar) if groups == 0 => return Ok(true),
                Some(Kind::Close) if groups == 0 => return Ok(false),
                Some(Kind::Close) => groups -= 1,
                Some(Kind::Open) if read_groups => groups += 1,
                Some(Kind::Open) => {
                    let Some(close) = self.group_close(self.next_place()) else {
                        return Ok(false);
                    };
                    self.pass_over(close);
                    continue;
                }
                Some(_) => {}
            }
            self.bump();
        }
    }
}

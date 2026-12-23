use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;

impl<'a, 'c> Cold<'_, 'a, 'c> {
    /// `\newif\ifNAME`, `\NAMEtrue` and `\NAMEfalse`. Returns false for
    /// other words.
    #[inline]
    pub(super) fn flag_command(&mut self, name: &str) -> bool {
        if name == "newif" {
            let flag = self
                .ahead_from(1)
                .find(|tok| tok.tag() != KindTag::Space)
                .and_then(|tok| self.tok_word(tok))
                .and_then(|word| word.strip_prefix("if"))
                .map(Text::from);
            let Some(flag) = flag else {
                return false;
            };
            self.bump();
            self.skip_word_spaces();
            self.bump();
            self.skip_word_spaces();
            self.define_flag(flag, false, false);
            return true;
        }
        if self.flags.is_empty() {
            return false;
        }
        match self.flag_setting(name) {
            Some((flag, value)) if self.flags.contains_key(flag) => {
                let global = std::mem::take(&mut self.global);
                self.define_flag(text_from(flag), value, global);
                self.bump();
                self.skip_word_spaces();
                true
            }
            _ => false,
        }
    }

    #[inline]
    pub(super) fn toggle_command(&mut self, name: &str, depth: u32) -> R<bool> {
        let arguments = weavon_ast::match_name! { name,
            "newtoggle" | "toggletrue" | "togglefalse" => 1,
            "iftoggle" => 3,
            _ => return Ok(false),
        };
        self.as_ref().check_argument_slow(name, 1)?;
        if !self.arguments_ahead(arguments) {
            return Ok(false);
        }
        self.bump();
        self.star();
        let flag = self.argument_source_text();
        let level = self.group_level;
        weavon_ast::match_name! { name,
            "newtoggle" => self.toggles.define(flag, false, level, false),
            "toggletrue" | "togglefalse" => {
                if self.toggles.contains_key(&flag) {
                    self.toggles
                        .define(flag, name == "toggletrue", level, false);
                } else {
                    let pos = self.position_of_next();
                    self.context.report(LogMessage::UndefinedToggle(flag, pos));
                }
            },
            _ => {
                let yes = self.argument_tokens().unwrap_or_default();
                let no = self.argument_tokens().unwrap_or_default();
                match self.toggles.get(&flag) {
                    Some(true) => self.push_tokens(name, depth, yes)?,
                    Some(false) => self.push_tokens(name, depth, no)?,
                    None => {
                        let pos = self.position_of_next();
                        self.context.report(LogMessage::UndefinedToggle(flag, pos));
                    }
                }
            }
        }
        Ok(true)
    }

    /// The flag and the value of `\NAMEtrue` or `\NAMEfalse`.
    fn flag_setting<'n>(&self, name: &'n str) -> Option<(&'n str, bool)> {
        if let Some(flag) = name.strip_suffix("true") {
            Some((flag, true))
        } else if let Some(flag) = name.strip_suffix("false") {
            Some((flag, false))
        } else {
            None
        }
    }

    pub(super) fn flag_assignment(&self, name: &str) -> Option<(bool, bool)> {
        let (flag, value) = self.flag_setting(name)?;
        Some((*self.flags.get(flag)?, value))
    }

    /// Replaces the conditional at the next token with the branch that
    /// `value` selects. Returns false, and consumes nothing, when the
    /// conditional has no `\fi`: Pandoc then reads its words as unknown.
    /// The branch counts as an expansion, as in Pandoc: a branch deeper than
    /// `MAX_EXPANSION_DEPTH` stops with the loop error of NAME.
    pub(super) fn conditional(&mut self, name: &str, value: bool, depth: u32) -> R<bool> {
        if self.pending.is_empty() {
            return self.conditional_in_input(name, value, depth);
        }
        if !self.fi_in_pending() {
            return self.conditional_into_input(name, value, depth);
        }
        let Some((else_at, fi_at)) = self.branches_ahead() else {
            return Ok(false);
        };
        self.check_branch_depth(name, depth)?;
        let origin = self.pending_origins.last().map(|&(_, pos)| pos);
        self.bump();
        let mut chosen = Vec::new();
        let mut after_word = true;
        for offset in 1..fi_at {
            let Some(tok) = self.bump() else {
                break;
            };
            let in_true = else_at.is_none_or(|at| offset < at);
            let in_false = else_at.is_some_and(|at| offset > at);
            let skipped = after_word && tok.tag() == KindTag::Space;
            after_word = Some(offset) == else_at || skipped;
            if !skipped && ((value && in_true) || (!value && in_false)) {
                let mut next = tok;
                next.depth = (depth + 1) as u16;
                chosen.push(next);
            }
        }
        self.bump();
        self.skip_word_spaces();
        if !chosen.is_empty()
            && let Some(pos) = origin
        {
            let pending_len = self.pending.len();
            self.pending_origins.push((pending_len, pos));
        }
        self.unread(chosen);
        Ok(true)
    }

    /// A conditional of an expansion whose `\fi` is in the input, as for a
    /// macro with the body `\iftrue`. The rest of the expansion and the
    /// input up to `\else` or `\fi` are the first branch. Returns false,
    /// and consumes nothing, for a form that this rule does not read: a
    /// conditional word in the rest of the expansion, or no `\fi`.
    fn conditional_into_input(&mut self, name: &str, value: bool, depth: u32) -> R<bool> {
        let rest = self.pending.len().saturating_sub(1);
        if self.pending.at(..rest).iter().any(|tok| {
            self.tok_word(tok)
                .is_some_and(|word| word == "fi" || word == "else" || self.starts_conditional(word))
        }) {
            return Ok(false);
        }
        let Some((else_at, fi_at)) = self.input_branches_after(self.raw_position()) else {
            return Ok(false);
        };
        self.check_branch_depth(name, depth)?;
        self.bump();
        let mut after_fi = fi_at + 1;
        while self
            .tokens
            .get(after_fi)
            .is_some_and(|tok| tok.tag() == KindTag::Space)
        {
            after_fi += 1;
        }
        let parent = self.branch_at(fi_at).map(|(start, _)| start);
        let depth = depth + 1;
        if value {
            for tok in self.pending.at_mut(..rest) {
                tok.depth = depth as u16;
            }
            self.truncate_pending_tables(0);
            let start = self.raw_position();
            let stop = else_at.unwrap_or(fi_at);
            if start < stop {
                self.branches.insert(
                    start,
                    Branch {
                        end: stop,
                        depth,
                        parent,
                    },
                );
            }
            self.skip_input(stop, after_fi);
            self.skip_word_spaces();
        } else {
            for _ in 0..rest {
                self.bump();
            }
            match else_at {
                Some(else_at) => {
                    self.position = else_at + 1;
                    if else_at + 1 < fi_at {
                        self.branches.insert(
                            else_at + 1,
                            Branch {
                                end: fi_at,
                                depth,
                                parent,
                            },
                        );
                    }
                    self.skip_input(fi_at, after_fi);
                }
                None => self.position = after_fi,
            }
            self.skip_word_spaces();
        }
        Ok(true)
    }

    /// The first `\else` and the `\fi` in the input from `from` that close
    /// a conditional which starts before `from`. A conditional of the input
    /// in between is passed over with its own `\fi`.
    fn input_branches_after(&self, from: usize) -> Option<(Option<usize>, usize)> {
        let parser = self.as_ref();
        let conditionals = parser.conditional_marks();
        let mut else_at = None;
        let mut at = from;
        let mut scanned = 0usize;
        let found = loop {
            at = self.live_position(at);
            let Some(tok) = self.tokens.get(at) else {
                break None;
            };
            scanned += 1;
            if matches!(
                tok.kind(),
                Kind::Verb { .. } | Kind::Verbatim | Kind::InlineCode(_)
            ) {
                break None;
            }
            if let Some((_, fi)) = conditionals.branches.get(&at) {
                at = fi.index + 1;
                continue;
            }
            match tok.word(self.input, &self.pool) {
                Some("fi") => break Some((else_at, at)),
                Some("else") if else_at.is_none() => else_at = Some(at),
                Some(word) if self.starts_conditional(word) => break None,
                _ => {}
            }
            at += 1;
        };
        self.scanned.set(self.scanned.get() + scanned);
        found
    }

    fn check_branch_depth(&mut self, name: &str, depth: u32) -> R<()> {
        if depth + 1 > MAX_EXPANSION_DEPTH {
            self.budget_spent.set(false);
            return Err(Stop::Loop(text_from(name)));
        }
        Ok(())
    }

    pub(super) fn read_conditional(&mut self) -> bool {
        let Some(name) = self
            .peek_raw()
            .and_then(|tok| self.tok_word(tok))
            .map(Text::from)
        else {
            return false;
        };
        let depth = self.next_depth();
        self.as_ref()
            .evaluated_condition(&name)
            .is_some_and(|value| {
                self.unrecorded(|parser| Cold(parser).conditional(&name, value, depth))
                    .unwrap_or(false)
            })
    }

    /// A conditional of the input itself: the branches stay in place, and a
    /// jump in `skips` passes over the branch that is not chosen. So nested
    /// conditionals copy no tokens.
    fn conditional_in_input(&mut self, name: &str, value: bool, depth: u32) -> R<bool> {
        let at = self.raw_position();
        let parser = self.as_ref();
        let conditionals = parser.conditional_marks();
        let Some(&(else_mark, fi_mark)) = conditionals.branches.get(&at) else {
            return Ok(false);
        };
        let mut after_fi = fi_mark.index + 1;
        if fi_mark.verb_tail.is_none() {
            while self
                .tokens
                .get(after_fi)
                .is_some_and(|tok| tok.tag() == KindTag::Space)
            {
                after_fi += 1;
            }
            self.mark_conditional_break(fi_mark.index);
        }
        self.check_branch_depth(name, depth)?;
        self.mark_conditional_break(at);
        if let Some(else_mark) = else_mark
            && else_mark.verb_tail.is_none()
        {
            self.mark_conditional_break(else_mark.index);
        }
        self.bump();
        let parent = self.branch_at(at).map(|(start, _)| start);
        let mut branch = |start: usize, end: usize| {
            if start < end {
                let depth = depth + 1;
                self.branches.insert(start, Branch { end, depth, parent });
            }
        };
        match (value, else_mark) {
            (true, _) => {
                let stop_at = else_mark.unwrap_or(fi_mark);
                branch(at + 1, stop_at.index);
                self.skip_input(stop_at.index, after_fi);
            }
            (false, Some(else_mark)) => {
                branch(else_mark.index + 1, fi_mark.index);
                self.position = else_mark.index + 1;
                if let Some(tail_off) = else_mark.verb_tail {
                    self.push_verb_tail(else_mark.index, tail_off)?;
                }
                self.skip_input(fi_mark.index, after_fi);
            }
            (false, None) => {
                self.position = after_fi;
                if let Some(tail_off) = fi_mark.verb_tail {
                    self.push_verb_tail(fi_mark.index, tail_off)?;
                }
            }
        }
        self.skip_word_spaces();
        Ok(true)
    }

    fn push_verb_tail(&mut self, index: usize, tail_off: usize) -> R<()> {
        let Some(&tok) = self.tokens.get(index) else {
            return Ok(());
        };
        let tail = self
            .tok_text(&tok)
            .get(tail_off..)
            .unwrap_or("")
            .trim_start_matches([' ', '\t'])
            .to_owned();
        if !tail.is_empty() {
            let lhs = self.extensions.contains(Extension::LiterateHaskell);
            let rest = tokenize_into_arena(&tail, &mut self.pool, lhs)?;
            self.unread(rest);
        }
        Ok(())
    }

    fn mark_conditional_break(&mut self, at: usize) {
        if self.tokens.get(at).is_none() {
            return;
        }
        let previous = self
            .tokens
            .at(..at)
            .iter()
            .rev()
            .find(|token| token.tag() != KindTag::Space);
        if let Some(prev) = previous {
            let ends_line = match prev.kind() {
                Kind::Newline => true,
                Kind::Par | Kind::Verbatim => self.tok_text(prev).contains('\n'),
                _ => false,
            };
            if !ends_line {
                return;
            }
        }
        if let Some(next) = self.tokens[at + 1..]
            .iter_mut()
            .find(|token| token.tag() != KindTag::Space)
            && next.tag() == KindTag::Newline
        {
            next.set_kind(Kind::Par);
        }
    }

    /// The offsets of the `\else` and the `\fi` of the conditional at the
    /// next token, counted from it, inside the expanded tokens.
    fn branches_ahead(&self) -> Option<(Option<usize>, usize)> {
        let mut nesting = 0usize;
        let mut else_at = None;
        let expanded = self.pending.len();
        for (offset, tok) in self.ahead().enumerate().take(expanded).skip(1) {
            let Some(word) = self.tok_word(tok) else {
                continue;
            };
            match word {
                "fi" if nesting == 0 => return Some((else_at, offset)),
                "fi" => nesting -= 1,
                "else" if nesting == 0 && else_at.is_none() => else_at = Some(offset),
                _ if self.starts_conditional(word) => nesting += 1,
                _ => {}
            }
        }
        None
    }

    /// False when no `\fi` in `pending` closes the conditional on its top.
    /// It updates the profile of the tokens pushed since the last call, so
    /// that repeated conditionals without `\fi` take linear time.
    fn fi_in_pending(&mut self) -> bool {
        let mut profile = std::mem::take(&mut self.fi_profile);
        let p = &*self.0;
        let weight = |tok: &Tok| match p.tok_word(tok) {
            Some("fi") => 1,
            Some(word) if p.starts_conditional(word) => -1,
            _ => 0,
        };
        if plain_scans() {
            let below = p.pending.len().saturating_sub(1);
            let mut count = 0;
            return p.pending[..below].iter().rev().any(|tok| {
                count += weight(tok);
                count > 0
            });
        }
        for index in profile.len()..p.pending.len() {
            let entry = match index
                .checked_sub(1)
                .and_then(|below| Some((profile.get(below)?, p.pending.get(below)?)))
            {
                Some((&(count, minimum), tok)) => {
                    let count = count + weight(tok);
                    (count, minimum.min(count))
                }
                None => (0, 0),
            };
            profile.push(entry);
        }
        self.fi_profile = profile;
        let Some(top) = self.pending.len().checked_sub(1) else {
            return false;
        };
        match (
            top.checked_sub(1)
                .and_then(|below| self.fi_profile.get(below)),
            self.fi_profile.get(top),
        ) {
            (Some(&(_, minimum)), Some(&(count, _))) => minimum < count,
            _ => false,
        }
    }
}

fn match_conditionals(parser: &Parser) -> ConditionalMarks {
    let (tokens, input, pool) = (&parser.tokens, parser.input, &parser.pool);
    let mut open: Vec<(usize, Option<CondMark>)> = Vec::new();
    let mut matches = HashMap::new();
    let mut in_verb_comment = false;
    let mut names_a_flag = false;
    for (index, tok) in tokens.iter().enumerate() {
        if in_verb_comment {
            if matches!(tok.tag(), KindTag::Newline | KindTag::Par) {
                in_verb_comment = false;
            }
            continue;
        }
        if !open.is_empty()
            && let Kind::Verb { trim_start, .. } = tok.kind()
            && trim_start > 0
        {
            let text = tok.text(input, pool);
            let bytes = text.as_bytes();
            let mut i = 0usize;
            while i < bytes.len() {
                match bytes[i] {
                    b'%' => {
                        in_verb_comment = true;
                        break;
                    }
                    b'\\' => {
                        i += 1;
                        let start = i;
                        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                            i += 1;
                        }
                        if i == start {
                            if i < bytes.len() {
                                i += text.at(i..).chars().next().map_or(1, char::len_utf8);
                            }
                            continue;
                        }
                        let word = text.at(start..i);
                        match word {
                            "fi" => {
                                if let Some((cond_start, else_at)) = open.pop()
                                    && cond_start != usize::MAX
                                {
                                    matches.insert(
                                        cond_start,
                                        (
                                            else_at,
                                            CondMark {
                                                index,
                                                verb_tail: Some(i),
                                            },
                                        ),
                                    );
                                }
                            }
                            "else" => {
                                if let Some((_, else_at @ None)) = open.last_mut() {
                                    *else_at = Some(CondMark {
                                        index,
                                        verb_tail: Some(i),
                                    });
                                }
                            }
                            _ if parser.starts_conditional(word) => {
                                open.push((usize::MAX, None));
                            }
                            _ => {}
                        }
                    }
                    _ => i += 1,
                }
            }
            continue;
        }
        let Some(word) = tok.word(input, pool) else {
            names_a_flag &= tok.tag() == KindTag::Space;
            continue;
        };
        if std::mem::take(&mut names_a_flag) {
            continue;
        }
        match word {
            "newif" => names_a_flag = index < parser.position,
            "fi" => {
                if let Some((start, else_at)) = open.pop()
                    && start != usize::MAX
                {
                    matches.insert(
                        start,
                        (
                            else_at,
                            CondMark {
                                index,
                                verb_tail: None,
                            },
                        ),
                    );
                }
            }
            "else" => {
                if let Some((_, else_at @ None)) = open.last_mut() {
                    *else_at = Some(CondMark {
                        index,
                        verb_tail: None,
                    });
                }
            }
            _ if parser.starts_conditional(word) => open.push((index, None)),
            _ => {}
        }
    }
    let starts = matches
        .iter()
        .flat_map(|(&start, &(else_mark, fi_mark))| {
            [else_mark, Some(fi_mark)]
                .into_iter()
                .flatten()
                .map(move |mark: CondMark| (mark.index, start))
        })
        .collect();
    ConditionalMarks {
        branches: matches,
        starts,
    }
}

impl<'a, 'c> ColdRef<'_, 'a, 'c> {
    fn conditional_marks(&self) -> &ConditionalMarks {
        self.0.conditionals.get_or_init(|| {
            self.scanned.set(self.scanned.get() + self.tokens.len());
            match_conditionals(self)
        })
    }

    pub(super) fn evaluated_condition(&self, name: &str) -> Option<bool> {
        self.condition_value(name, self.extensions.contains(Extension::LatexMacros))
    }

    pub(super) fn after_conditional_word(&self, index: usize) -> Option<usize> {
        let marks = self.conditional_marks();
        let start = marks.starts.get(&index).copied().unwrap_or(index);
        let &(else_mark, fi_mark) = marks.branches.get(&start)?;
        if fi_mark.verb_tail.is_some() || else_mark.is_some_and(|mark| mark.verb_tail.is_some()) {
            return None;
        }
        let name = self.tok_word(self.tokens.get(start)?)?;
        if !matches!(name, "iftrue" | "iffalse") {
            if !self.may_rescan() {
                return None;
            }
            self.closes.note_flag(self.tokens.len() - index);
        }
        let value = self.evaluated_condition(name)?;
        let last = match (start == index, value) {
            (true, true) => index,
            (true, false) => else_mark.unwrap_or(fi_mark).index,
            (false, _) => fi_mark.index,
        };
        Some(last + 1)
    }

    /// The value of a TeX conditional: `\iftrue`, `\iffalse`, and with
    /// `latex_macros` a conditional of `\newif`. Other `\if` words are not
    /// conditionals for Pandoc.
    #[inline]
    pub(super) fn condition_value(&self, name: &str, macros: bool) -> Option<bool> {
        if !name.starts_with("if") {
            return None;
        }
        match name {
            "iftrue" => Some(true),
            "iffalse" => Some(false),
            "ifmmode" => self.math_mode,
            _ if macros && !self.flags.is_empty() => name
                .strip_prefix("if")
                .and_then(|flag| self.flags.get(flag).copied()),
            _ => None,
        }
    }
}

use std::cell::Ref;

use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::ucd::general_category_15_1;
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
        let rest = self.rest_of_pending();
        if let Some(open) = rest.open() {
            return if rest.divides_outer() {
                Ok(false)
            } else {
                self.conditional_into_input(name, value, depth, open)
            };
        }
        self.check_branch_depth(name, depth)?;
        let Some((else_at, fi_at)) = self.branches_ahead() else {
            return Ok(false);
        };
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
                next.depth = (depth + 1) as u8;
                chosen.push(next);
            }
        }
        self.bump();
        self.skip_word_spaces();
        let next = self.raw_position();
        match self.pending.last_mut() {
            Some(next) => next.follows_branch = true,
            None => self.mark_branch_end(next),
        }
        if !chosen.is_empty()
            && let Some(pos) = origin
        {
            let pending_len = self.pending.len();
            self.pending_origins.push((pending_len, pos));
        }
        self.unread(chosen);
        Ok(true)
    }

    fn conditional_into_input(
        &mut self,
        name: &str,
        value: bool,
        depth: u32,
        open_in_pending: usize,
    ) -> R<bool> {
        let parser = self.as_ref();
        let at = self.raw_position();
        let found = parser.branches_after(&parser.conditional_marks(), at, open_in_pending + 1);
        let Some((else_mark, fi_mark)) = found else {
            return Ok(false);
        };
        let ends_in_verb = else_mark.and(fi_mark.verb_tail).is_some()
            || else_mark.unwrap_or(fi_mark).verb_tail.is_some();
        if value && ends_in_verb {
            return Ok(false);
        }
        self.check_branch_depth(name, depth)?;
        self.bump();
        if value {
            for tok in &mut self.pending {
                tok.depth = (depth + 1) as u8;
            }
            self.truncate_pending_tables(0);
        } else {
            while !self.pending.is_empty() && self.bump().is_some() {}
        }
        let parent = self.branch_at(fi_mark.index).map(|(start, _)| start);
        self.enter_input_branch(value, depth, parent, (else_mark, fi_mark))?;
        Ok(true)
    }

    fn check_branch_depth(&mut self, name: &str, depth: u32) -> R<()> {
        if depth + 1 > MAX_EXPANSION_DEPTH {
            self.budget_spent.set(false);
            return Err(Stop::Loop(text_from(name)));
        }
        Ok(())
    }

    fn expand_opening_macros(&mut self) -> R<()> {
        while let Some(&tok) = self.peek_raw()
            && self.macro_opens(&tok).is_some()
        {
            let Some(name) = self.tok_word(&tok).map(Text::from) else {
                break;
            };
            let Some(definition) = self.macros.get(&name).cloned() else {
                break;
            };
            let depth = self.next_depth();
            let call = self.take_call_origin();
            self.bump();
            self.skip_word_spaces();
            self.push_macro(&name, depth, &definition, &[], call)?;
        }
        Ok(())
    }

    /// Reads the conditional at the next token, or the macro that opens one.
    /// Returns false when it consumes nothing.
    pub(super) fn read_conditional(&mut self) -> bool {
        if self
            .peek_raw()
            .is_some_and(|tok| self.macro_opens(tok).is_some())
        {
            return self
                .unrecorded(|parser| Cold(parser).expand_opening_macros())
                .is_ok();
        }
        let Some(name) = self
            .peek_raw()
            .and_then(|tok| self.tok_word(tok))
            .map(Text::from)
        else {
            return false;
        };
        let depth = self.next_depth();
        if depth >= MAX_EXPANSION_DEPTH {
            return false;
        }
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
        let branches = parser.branches_of(&parser.conditional_marks(), at);
        let Some((else_mark, fi_mark)) = branches else {
            return Ok(false);
        };
        self.check_branch_depth(name, depth)?;
        self.mark_conditional_break(at);
        self.bump();
        let parent = self.branch_at(at).map(|(start, _)| start);
        self.enter_input_branch(value, depth, parent, (else_mark, fi_mark))?;
        Ok(true)
    }

    fn enter_input_branch(
        &mut self,
        value: bool,
        depth: u32,
        parent: Option<usize>,
        (else_mark, fi_mark): (Option<CondMark>, CondMark),
    ) -> R<()> {
        for mark in else_mark.iter().chain([&fi_mark]) {
            if mark.verb_tail.is_none() {
                self.mark_conditional_break(mark.index);
            }
        }
        let mut after_fi = fi_mark.index + 1;
        if fi_mark.verb_tail.is_none() {
            while self
                .tokens
                .get(after_fi)
                .is_some_and(|tok| tok.tag() == KindTag::Space)
            {
                after_fi += 1;
            }
        }
        let depth = depth + 1;
        match (value, else_mark) {
            (true, _) => {
                let end = else_mark.unwrap_or(fi_mark).index;
                let start = self.raw_position();
                self.insert_branch(start, Branch { end, depth, parent });
                self.skip_input(end, after_fi);
            }
            (false, Some(else_mark)) => {
                let (start, end) = (else_mark.index + 1, fi_mark.index);
                self.position = start;
                self.insert_branch(start, Branch { end, depth, parent });
                if let Some(tail_off) = else_mark.verb_tail {
                    self.push_verb_tail(else_mark.index, tail_off)?;
                }
                self.skip_input(end, after_fi);
            }
            (false, None) => {
                self.position = after_fi;
                if let Some(tail_off) = fi_mark.verb_tail {
                    self.push_verb_tail(fi_mark.index, tail_off)?;
                }
            }
        }
        self.skip_word_spaces();
        Ok(())
    }

    fn push_verb_tail(&mut self, index: usize, tail_off: usize) -> R<()> {
        let Some(&tok) = self.tokens.get(index) else {
            return Ok(());
        };
        let text = self.tok_text(&tok);
        let tail = text.get(tail_off..).unwrap_or("");
        let tail = tail.trim_start_matches([' ', '\t']).to_owned();
        let tail_at = text.len() - tail.len();
        if !tail.is_empty() {
            let rest = self.tokenize_in_place(&tail, tok.span, tail_at)?;
            self.expanded += rest.len();
            self.pending.extend(rest.into_iter().rev());
        }
        Ok(())
    }

    /// The tokens of `text`, with the positions of `text` at `offset` in `span`.
    fn tokenize_in_place(&mut self, text: &str, span: TextSpan, offset: usize) -> R<Vec<Tok>> {
        let lhs = self.extensions.contains(Extension::LiterateHaskell);
        let arena_end = self.pool.push_str("")?.byte_start();
        let mut tokens = self.tokenize(text, lhs)?;
        for tok in &mut tokens {
            let at = offset + tok.span.byte_start() - arena_end;
            tok.span = span.slice(at, tok.span.len());
        }
        Ok(tokens)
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

    fn rest_of_pending(&mut self) -> Nesting {
        let FiProfile {
            sums: mut profile,
            changes_read,
        } = std::mem::take(&mut self.fi_profile);
        let changes = self.changed_words.len();
        if plain_scans() || changes_read != changes && self.may_do_flag_work(profile.len()) {
            profile.clear();
        }
        let below = |profile: &[Nesting]| profile.last().copied().unwrap_or(Nesting::EMPTY);
        for index in profile.len()..self.pending.len() {
            if self.must_stop_at(index) {
                break;
            }
            let role = match index.checked_sub(1).and_then(|at| self.pending.get(at)) {
                Some(tok) => self.conditional_role(tok),
                None => Role::None,
            };
            profile.push(Nesting::of(role).then(below(&profile)));
        }
        let rest = below(&profile);
        self.fi_profile = FiProfile {
            sums: profile,
            changes_read: changes,
        };
        rest
    }

    fn conditional_role(&self, tok: &Tok) -> Role {
        match self.tok_word(tok) {
            Some("fi") => Role::Ends,
            Some("else") => Role::Divides,
            Some(word) if self.starts_conditional(word) => Role::Starts,
            _ => Role::None,
        }
    }
}

struct WordScan<'p, 'a, 'c> {
    parser: &'p Parser<'a, 'c>,
    marks: ConditionalMarks,
    open: usize,
}

impl WordScan<'_, '_, '_> {
    fn add(&mut self, mark: CondMark, word: &str, newif: Option<usize>) {
        match word {
            "fi" => {
                self.open = self.open.saturating_sub(1);
                self.marks.push(mark, Role::Ends);
            }
            "else" => self.marks.push(mark, Role::Divides),
            _ => {
                let starts = self.parser.starts_conditional(word);
                self.open += usize::from(starts);
                let name = word.strip_prefix("if");
                if name.is_some_and(is_tex_conditional) {
                    self.marks.push(mark, Role::Starts);
                } else if name.is_some() || self.marks.has_all_words {
                    self.marks.push_use(mark, word, starts, newif);
                }
            }
        }
    }

    /// Adds the words in the text of a `\verb` token. Returns true when a `%`
    /// hides the rest of the line.
    fn add_verb(&mut self, index: usize, text: &str) -> bool {
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while let Some(&byte) = bytes.get(i) {
            i += 1;
            match byte {
                b'%' => return true,
                b'\\' => {
                    let letters = text.at(i..).chars();
                    let letters = letters.take_while(|&c| general_category_15_1(c).is_letter());
                    let len: usize = letters.map(char::len_utf8).sum();
                    if len == 0 {
                        i += text.at(i..).chars().next().map_or(0, char::len_utf8);
                        continue;
                    }
                    let mark = CondMark {
                        index,
                        verb_tail: Some(i + len),
                    };
                    self.add(mark, text.at(i..i + len), None);
                    i += len;
                }
                _ => {}
            }
        }
        false
    }
}

fn match_conditionals(parser: &Parser) -> ConditionalMarks {
    let (input, pool) = (parser.input, &parser.pool);
    let has_all_words = parser.macros_open;
    let counts = |(_, tok): &(usize, &Tok)| {
        has_all_words && tok.tag() == KindTag::Word || parser.conditional_word(tok).is_some()
    };
    let words = parser.scan_tokens().filter(counts).count();
    if parser.late.get() {
        return ConditionalMarks::default();
    }
    let mut marks = ConditionalMarks::with_capacity(words);
    marks.changes_read = parser.changed_words.len();
    marks.has_all_words = has_all_words;
    let mut scan = WordScan {
        parser,
        marks,
        open: 0,
    };
    let mut in_verb_comment = false;
    let mut newif = None;
    for (index, tok) in parser.scan_tokens() {
        if in_verb_comment {
            in_verb_comment = !matches!(tok.tag(), KindTag::Newline | KindTag::Par);
            continue;
        }
        if let Kind::Verb { trim_start, .. } = tok.kind()
            && trim_start > 0
        {
            scan.marks.depends_on_open = true;
            if scan.open > 0 {
                in_verb_comment = scan.add_verb(index, tok.text(input, pool));
                continue;
            }
        }
        let Some(word) = tok.word(input, pool) else {
            newif = newif.filter(|_| tok.tag() == KindTag::Space);
            continue;
        };
        let newif_before = newif.take();
        if newif_before.is_some_and(|newif| newif < parser.position) {
            continue;
        }
        if word == "newif" {
            newif = Some(index);
            continue;
        }
        let mark = CondMark {
            index,
            verb_tail: None,
        };
        scan.add(mark, word, newif_before);
    }
    if !parser.late.get() && scan.marks.finish_with_check(&mut || !parser.is_late()) {
        scan.marks
    } else {
        ConditionalMarks::default()
    }
}

impl<'a, 'c> ColdRef<'_, 'a, 'c> {
    pub(super) fn read_changed_words(&self) {
        let Some(marks) = self.conditionals.get() else {
            return;
        };
        let mut marks = marks.borrow_mut();
        let words = self.changed_words.at(marks.changes_read..);
        let size = self.tokens.len();
        let is_old = self.macros_open && !marks.has_all_words
            || marks.depends_on_open && words.iter().any(|word| marks.uses_word(word));
        if is_old && self.may_do_flag_work(size) {
            *marks = self.match_conditionals();
            self.forget_evaluated_closes(size);
            return;
        }
        marks.changes_read = self.changed_words.len();
        let mut last = None;
        for word in words {
            let starts = self.starts_conditional(word);
            let changes = marks.count_changes(word, starts);
            if changes > 0 && self.may_do_flag_work(changes) {
                last = last.max(marks.set_word(word, starts, self.position));
            }
        }
        if let Some(last) = last {
            self.forget_evaluated_closes(last);
        }
    }

    fn match_conditionals(&self) -> ConditionalMarks {
        self.scanned.set(self.scanned.get() + self.tokens.len());
        match_conditionals(self)
    }

    fn conditional_marks(&self) -> Ref<'_, ConditionalMarks> {
        self.0.read_changed_words();
        let marks = self
            .0
            .conditionals
            .get_or_init(|| self.match_conditionals().into());
        marks.borrow()
    }

    pub(super) fn evaluated_condition(&self, name: &str) -> Option<bool> {
        self.condition_value(name, self.extensions.contains(Extension::LatexMacros))
    }

    pub(super) fn after_conditional_word(&self, index: usize) -> Option<usize> {
        let marks = self.conditional_marks();
        let start = marks.start_of(index).unwrap_or(index);
        let is_consumed = start < self.position;
        if is_consumed {
            return None;
        }
        let (else_mark, fi_mark) = self.branches_of(&marks, start)?;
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

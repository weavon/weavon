use super::rule_index::rule_index;
use super::{
    Attempt, HighlightError, MAX_RULE_ATTEMPTS, MAX_RULE_DEPTH, Piece, Tokenizer, err_rule_depth,
    err_too_many_attempts, is_space_byte,
};
use crate::regex;
use crate::syntax::{
    Context, ContextName, FirstCharIndex, INDEXED_RULES, KeywordGroup, KeywordList, Matcher, Rule,
};
use crate::token::TokenType;

enum LeafAttempt {
    Failed,
    Matched(Option<Piece>),
    NeedsFullAttempt,
}

impl<'s, 'l> Tokenizer<'s, 'l> {
    #[inline]
    pub(super) fn cached_stop_mask(&mut self, context: &'s Context) -> Option<u128> {
        if let Some(cached) = self.stack.last().and_then(|f| f.stop_mask) {
            return cached;
        }
        let key = std::ptr::from_ref(context);
        let no_captures = self.stack.last().is_none_or(|f| f.captures.is_empty());
        if self.max_depth >= 4
            && no_captures
            && let Some(&(_, entry)) = self.stop_masks.iter().find(|&&(k, _)| k == key)
        {
            let mask = entry.map(|(m, _)| m);
            if let Some(top) = self.stack.last_mut() {
                top.stop_mask = Some(mask);
            }
            return mask;
        }
        let mut used_capture = false;
        let mut rule_budget = 0usize;
        let mask = self.stop_mask_for(context, 0, &mut rule_budget, &mut used_capture);
        if let Some(top) = self.stack.last_mut() {
            top.stop_mask = Some(mask);
        }
        if !used_capture && self.max_depth >= 4 && self.stop_masks.len() < 32 {
            self.stop_masks.push((key, mask.map(|m| (m, rule_budget))));
        }
        mask
    }

    /// Returns a 128-bit mask of all ASCII bytes that could start any rule in
    /// `context` (recursively resolving plain `IncludeRules` and dynamic `%N`
    /// `StringDetect` captures), or `None` if the context cannot be summarized.
    #[inline(never)]
    fn stop_mask_for(
        &mut self,
        context: &'s Context,
        depth: usize,
        rule_budget: &mut usize,
        used_capture: &mut bool,
    ) -> Option<u128> {
        if depth > 3 || depth >= MAX_RULE_DEPTH.min(self.max_depth) {
            return None;
        }
        *rule_budget += context.rules.len();
        if *rule_budget > MAX_RULE_ATTEMPTS {
            return None;
        }
        let index = self
            .index_of(context)
            .filter(|index| index.rest.is_none())?;
        let mut mask = index.static_mask;
        let mut deferred = index.deferred_rules;
        while deferred != 0 {
            let i = deferred.trailing_zeros() as usize;
            deferred &= deferred - 1;
            let rule = &context.rules[i];
            match &rule.matcher {
                Matcher::StringDetect(s) => {
                    *used_capture = true;
                    let digit = usize::from(s.as_bytes()[1] - b'0');
                    if let Some(cap) = self.get_capture(digit) {
                        let &first = cap.as_bytes().first()?;
                        if first >= 128 {
                            return None;
                        }
                        mask |= 1u128 << first;
                    }
                }
                Matcher::IncludeRules(target) => {
                    let sub = self.target(target)?;
                    let sub_key = std::ptr::from_ref(sub);
                    if self.max_depth >= 4
                        && let Some(&(_, Some((sub_mask, sub_rules)))) =
                            self.stop_masks.iter().find(|&&(k, _)| k == sub_key)
                    {
                        *rule_budget += sub_rules;
                        if *rule_budget > MAX_RULE_ATTEMPTS {
                            return None;
                        }
                        mask |= sub_mask;
                        continue;
                    }
                    let mut sub_budget = 0usize;
                    let mut sub_used_cap = false;
                    let sub_mask =
                        self.stop_mask_for(sub, depth + 1, &mut sub_budget, &mut sub_used_cap)?;
                    *rule_budget += sub_budget;
                    if *rule_budget > MAX_RULE_ATTEMPTS {
                        return None;
                    }
                    if sub_used_cap {
                        *used_capture = true;
                    } else if self.max_depth >= 4
                        && self.stop_masks.len() < 32
                        && !self.stop_masks.iter().any(|&(k, _)| k == sub_key)
                    {
                        self.stop_masks
                            .push((sub_key, Some((sub_mask, sub_budget))));
                    }
                    mask |= sub_mask;
                }
                _ => return None,
            }
        }
        Some(mask)
    }

    /// Tries the rules of `context` in order and gives the result of the
    /// first rule that matches. The index of the context leaves out the
    /// rules that [`Tokenizer::cannot_match`] rejects for the next
    /// character; they count as attempts all the same.
    pub(super) fn try_rules(&mut self, context: &'s Context) -> Attempt<Option<Piece>> {
        let Some(mut index) = self.index_of(context) else {
            for rule in &context.rules {
                if let Some(result) = self.try_rule(rule)? {
                    return Ok(Some(result));
                }
            }
            return Ok(None);
        };
        let mut rules = context.rules.as_slice();
        while let (Some(rest), Some((part, others))) =
            (&index.rest, rules.split_at_checked(INDEXED_RULES))
        {
            if let Some(result) = self.try_rules_indexed(part, index)? {
                return Ok(Some(result));
            }
            (index, rules) = (rest, others);
        }
        self.try_rules_indexed(rules, index)
    }

    #[inline(always)]
    fn index_of(&self, context: &'s Context) -> Option<&'s FirstCharIndex> {
        let compile = self.hooks.compile;
        let registry = self.registry;
        let index = context
            .index
            .0
            .get_or_init(|| rule_index(&context.syntax, &context.rules, compile, registry))
            .as_deref()?;
        if index.used_embedded_cross_masks && !registry.uses_embedded_cross_masks() {
            return None;
        }
        Some(index)
    }

    fn try_rules_indexed(
        &mut self,
        rules: &'s [Rule],
        index: &'s FirstCharIndex,
    ) -> Attempt<Option<Piece>> {
        let bytes = self.line.as_bytes();
        let next_byte = bytes.get(self.cursor.byte_pos).copied();
        let mut candidates = match next_byte {
            None => 0,
            Some(b) if b < 128 => index.ascii[usize::from(b)],
            Some(_) => index.other,
        };
        let limit = MAX_RULE_DEPTH.min(self.max_depth);
        if self.rule_depth < limit {
            if self.first_nonspace != Some(self.cursor.char_column) {
                candidates &= !index.first_non_space_mask;
            }
            let next_byte2 = next_byte.and_then(|_| bytes.get(self.cursor.byte_pos + 1).copied());
            let mut next = 0;
            while candidates != 0 {
                let i = candidates.trailing_zeros() as usize;
                candidates &= candidates - 1;
                let gi = index.kw_group_of[i];
                if gi != u8::MAX
                    && let Some(group) = index.kw_groups[usize::from(gi)].get_or_promote(rules)
                {
                    let end_rule = usize::from(group.start_rule) + usize::from(group.len);
                    if let Some(found) = self.try_keyword_group(group, next)? {
                        return Ok(Some(found));
                    }
                    let skipped = end_rule - next;
                    self.charge(skipped);
                    self.attempts += skipped;
                    if self.attempts > MAX_RULE_ATTEMPTS {
                        return Err(err_too_many_attempts());
                    }
                    if end_rule >= 64 {
                        candidates = 0;
                    } else {
                        candidates &= !((1u64 << end_rule) - 1);
                    }
                    next = end_rule;
                    continue;
                }
                if (index.second_filter_mask >> i) & 1 != 0
                    && !index.second_filter[i].allows(next_byte2)
                {
                    continue;
                }
                let skipped = i - next;
                if skipped > 0 {
                    self.charge(skipped);
                    self.attempts += skipped;
                    if self.attempts > MAX_RULE_ATTEMPTS {
                        return Err(err_too_many_attempts());
                    }
                }
                next = i + 1;
                let rule = &rules[i];
                if (index.plain_leaf_mask >> i) & 1 != 0 {
                    match self.try_plain_leaf(rule, next_byte, limit)? {
                        LeafAttempt::Failed => continue,
                        LeafAttempt::Matched(token) => return Ok(Some(token)),
                        LeafAttempt::NeedsFullAttempt => {}
                    }
                }
                if let Some(result) = self.try_rule_with(rule, true)? {
                    return Ok(Some(result));
                }
            }
            let tail = rules.len() - next;
            if tail > 0 {
                self.charge(tail);
                self.attempts += tail;
                if self.attempts > MAX_RULE_ATTEMPTS {
                    return Err(err_too_many_attempts());
                }
            }
            return Ok(None);
        }
        let mut next = 0;
        while candidates != 0 {
            let i = candidates.trailing_zeros() as usize;
            candidates &= candidates - 1;
            self.skip_rules(i - next)?;
            next = i + 1;
            if let Some(rule) = rules.get(i)
                && let Some(result) = self.try_rule(rule)?
            {
                return Ok(Some(result));
            }
        }
        self.skip_rules(rules.len() - next)?;
        Ok(None)
    }

    #[inline(always)]
    fn try_keyword_group(&mut self, group: &KeywordGroup, next: usize) -> Attempt<Option<Piece>> {
        let prev_ok = match u8::try_from(self.cursor.prev_char) {
            Ok(b) if b < 128 => (group.delims_ascii >> b) & 1 == 1,
            _ => false,
        };
        if !prev_ok {
            return Ok(None);
        }
        let pos = self.cursor.byte_pos;
        let rest = self.rest();
        let word_len = match self.word_end {
            Some((at, set, len)) if at == pos && set == group.delims_ascii => len,
            _ => {
                let bytes = rest.as_bytes();
                let ascii = group.delims_ascii;
                let mut w = 0;
                while w < bytes.len() {
                    let b = bytes[w];
                    if b < 128 && (ascii >> b) & 1 == 1 {
                        break;
                    }
                    w += 1;
                }
                self.word_end = Some((pos, ascii, w));
                w
            }
        };
        self.charge(word_len);
        if word_len > 0
            && let Some(word) = rest.get(..word_len)
            && let Some((tt, rel)) = group.lookup(word)
        {
            let hit = usize::from(group.start_rule) + usize::from(rel);
            let attempts = hit - next + 1;
            self.charge(attempts);
            self.attempts += attempts;
            if self.attempts > MAX_RULE_ATTEMPTS {
                return Err(err_too_many_attempts());
            }
            if !self.captures.is_empty() {
                self.captures.clear();
            }
            let span = if word.is_ascii() {
                self.take_ascii(word_len)
            } else {
                self.take_bytes(word_len)
            };
            return Ok(Some(span.and_then(|(s, e)| (s != e).then_some((tt, s, e)))));
        }
        Ok(None)
    }

    #[inline(always)]
    fn try_plain_leaf(
        &mut self,
        rule: &'s Rule,
        next_byte: Option<u8>,
        limit: usize,
    ) -> Result<LeafAttempt, HighlightError> {
        match &rule.matcher {
            Matcher::IncludeRules(target) => {
                self.attempts += 1;
                self.charge(1);
                if self.attempts > MAX_RULE_ATTEMPTS {
                    return Err(err_too_many_attempts());
                }
                if self.including.is_empty()
                    && !rule.include_attribute
                    && self.rule_depth + 1 < limit
                    && let Some(sub) = self.target(target)
                    && let Some(sub_index) = self.index_of(sub).filter(|sub| sub.rest.is_none())
                {
                    if let Some(b) = next_byte
                        && b < 128
                        && sub_index.ascii[usize::from(b)] == 0
                        && self.attempts.saturating_add(sub.rules.len()) <= MAX_RULE_ATTEMPTS
                    {
                        self.charge(sub.rules.len());
                        self.attempts += sub.rules.len();
                        return Ok(LeafAttempt::Failed);
                    }
                    if !sub_index.has_includes {
                        self.rule_depth += 1;
                        let res = self.try_rules_indexed(&sub.rules, sub_index);
                        self.rule_depth -= 1;
                        if let Some(token) = res? {
                            if !self.captures.is_empty() {
                                self.captures.clear();
                            }
                            return Ok(LeafAttempt::Matched(token));
                        }
                        return Ok(LeafAttempt::Failed);
                    }
                }
                self.rule_depth += 1;
                let include_attr = rule.include_attribute.then_some(rule.attribute);
                let res = self.include_rules(include_attr, target);
                self.rule_depth -= 1;
                if let Some(result) = res? {
                    return Ok(LeafAttempt::Matched(result));
                }
                return Ok(LeafAttempt::Failed);
            }
            Matcher::AnyChar(_) | Matcher::DetectChar(_) if next_byte.is_some_and(|b| b < 128) => {
                self.attempts += 1;
                self.charge(1);
                if self.attempts > MAX_RULE_ATTEMPTS {
                    return Err(err_too_many_attempts());
                }
                if !self.captures.is_empty() {
                    self.captures.clear();
                }
                let span = self.take_ascii(1);
                return Ok(LeafAttempt::Matched(
                    span.map(|(s, e)| (rule.attribute, s, e)),
                ));
            }
            Matcher::Detect2Chars(d, e)
                if next_byte.is_some_and(|b| b < 128) && d.is_ascii() && e.is_ascii() =>
            {
                self.attempts += 1;
                self.charge(1);
                if self.attempts > MAX_RULE_ATTEMPTS {
                    return Err(err_too_many_attempts());
                }
                if !self.captures.is_empty() {
                    self.captures.clear();
                }
                let span = self.take_ascii(2);
                return Ok(LeafAttempt::Matched(
                    span.map(|(s, e)| (rule.attribute, s, e)),
                ));
            }
            Matcher::StringDetect(s) if rule.case_sensitive => {
                self.attempts += 1;
                self.charge(1);
                if self.attempts > MAX_RULE_ATTEMPTS {
                    return Err(err_too_many_attempts());
                }
                if self.rest().starts_with(s.as_str()) {
                    if !self.captures.is_empty() {
                        self.captures.clear();
                    }
                    let span = if s.is_ascii() {
                        self.take_ascii(s.len())
                    } else {
                        self.take_bytes(s.len())
                    };
                    return Ok(LeafAttempt::Matched(span.and_then(|(st, en)| {
                        (st != en).then_some((rule.attribute, st, en))
                    })));
                }
                return Ok(LeafAttempt::Failed);
            }
            Matcher::RegExpr(re) if !re.source.starts_with("\\b") && self.regex_budget > 0 => {
                #[cfg(any(test, feature = "test-hooks"))]
                let can_fast = self.compare_engines.is_none();
                #[cfg(not(any(test, feature = "test-hooks")))]
                let can_fast = true;
                if can_fast
                    && let Some(compiled) = re.compiled_get()
                    && let Some(fast) = compiled.fast.as_ref()
                    && fast.is_direct()
                {
                    self.attempts += 1;
                    self.charge(1);
                    if self.attempts > MAX_RULE_ATTEMPTS {
                        return Err(err_too_many_attempts());
                    }
                    let rest = self.rest();
                    if !compiled.prefix_allows(rest) {
                        return Ok(LeafAttempt::Failed);
                    }
                    let budget = self.regex_budget;
                    let limit = regex::Limit::new(budget, self.memory.deadline);
                    if let Some(res) = fast.run_direct_no_captures(rest, limit) {
                        let (found, steps) = match res {
                            Ok(pair) => pair,
                            Err(bail) => (None, bail.steps.min(budget)),
                        };
                        self.regex_budget = self.regex_budget.saturating_sub(steps);
                        self.spend(steps)?;
                        #[cfg(any(test, feature = "test-hooks"))]
                        {
                            self.regex_steps += steps;
                            let e = self
                                .regex_profile
                                .entry(re.source.as_str())
                                .or_insert((0, 0));
                            e.0 += steps;
                            e.1 += 1;
                        }
                        self.charge(steps);
                        if let Some(len) = found {
                            if !self.captures.is_empty() {
                                self.captures.clear();
                            }
                            let span = self.take_bytes(len);
                            return Ok(LeafAttempt::Matched(span.and_then(|(st, en)| {
                                (st != en).then_some((rule.attribute, st, en))
                            })));
                        }
                        return Ok(LeafAttempt::Failed);
                    }
                }
            }
            _ => {}
        }
        Ok(LeafAttempt::NeedsFullAttempt)
    }

    /// The attempts of `n` rules that the index leaves out, with the checks
    /// that [`Tokenizer::try_rule`] makes before it rejects each one.
    fn skip_rules(&mut self, n: usize) -> Result<(), HighlightError> {
        if n == 0 {
            return Ok(());
        }
        self.charge(n);
        self.attempts += 1;
        if self.attempts > MAX_RULE_ATTEMPTS {
            return Err(err_too_many_attempts());
        }
        let limit = MAX_RULE_DEPTH.min(self.max_depth);
        if self.rule_depth >= limit {
            return Err(err_rule_depth(limit));
        }
        self.attempts += n - 1;
        if self.attempts > MAX_RULE_ATTEMPTS {
            return Err(err_too_many_attempts());
        }
        Ok(())
    }

    /// `tryRule`. A failure restores the line state.
    fn try_rule(&mut self, rule: &'s Rule) -> Attempt<Option<Piece>> {
        self.try_rule_with(rule, false)
    }

    #[inline(never)]
    fn try_rule_with(&mut self, rule: &'s Rule, indexed: bool) -> Attempt<Option<Piece>> {
        self.attempts += 1;
        self.charge(1);
        if self.attempts > MAX_RULE_ATTEMPTS {
            return Err(err_too_many_attempts());
        }
        let limit = MAX_RULE_DEPTH.min(self.max_depth);
        if self.rule_depth >= limit {
            return Err(err_rule_depth(limit));
        }
        let mut precompiled: Option<&'s regex::Compiled> = None;
        if indexed {
            if rule.column.is_some_and(|n| n != self.cursor.char_column)
                || rule.first_non_space && self.first_nonspace != Some(self.cursor.char_column)
            {
                return Ok(None);
            }
            match &rule.matcher {
                Matcher::Keyword(attr, KeywordList::Resolved(_))
                    if !attr.delims.contains(self.cursor.prev_char) =>
                {
                    return Ok(None);
                }
                Matcher::Int | Matcher::HlCOct | Matcher::HlCHex | Matcher::Float
                    if !rule.word_delimiters.contains(self.cursor.prev_char) =>
                {
                    return Ok(None);
                }
                Matcher::LineContinue(c)
                    if self.line.len() - self.cursor.byte_pos != c.len_utf8() =>
                {
                    return Ok(None);
                }
                Matcher::RegExpr(re) if !rule.dynamic => {
                    if re.source.starts_with("\\b")
                        && let Some(d) = self.next_char()
                        && regex::is_word_char(self.cursor.prev_char) == regex::is_word_char(d)
                    {
                        return Ok(None);
                    }
                    if let Ok(compiled) = re.compiled_with(self.hooks.compile) {
                        if !compiled.prefix_allows(self.rest()) {
                            return Ok(None);
                        }
                        precompiled = Some(compiled);
                    }
                }
                _ => {}
            }
        } else if self.cannot_match(rule) {
            return Ok(None);
        }
        self.rule_depth += 1;
        let result = if self.captures.is_empty() {
            let saved_cursor = self.cursor;
            let saved_cont = self.line_continuation;
            let res = self.try_rule_inner(rule, precompiled);
            if matches!(res, Ok(None)) {
                self.cursor = saved_cursor;
                self.line_continuation = saved_cont;
                if !self.captures.is_empty() {
                    self.captures.clear();
                }
            }
            res
        } else {
            let before = self.snapshot();
            let res = self.try_rule_inner(rule, precompiled);
            if matches!(res, Ok(None)) {
                self.restore(before);
            }
            res
        };
        self.rule_depth -= 1;
        result
    }

    /// True when `rule` fails at the cursor for a reason that a test of the
    /// position and the next character shows. The full attempt then gives
    /// the same failure, after a snapshot and a restore.
    #[inline(never)]
    fn cannot_match(&self, rule: &Rule) -> bool {
        let Some(first) = self.next_char() else {
            return true;
        };
        if rule.column.is_some_and(|n| n != self.cursor.char_column)
            || rule.first_non_space && self.first_nonspace != Some(self.cursor.char_column)
        {
            return true;
        }
        let pos = self.cursor.byte_pos;
        let byte = self.line.as_bytes().get(pos).copied().unwrap_or(0);
        let prev_delim = || rule.word_delimiters.contains(self.cursor.prev_char);
        // In a dynamic rule, a digit of `DetectChar` stands for a capture.
        let literal = |c: char| !(rule.dynamic && c.is_ascii_digit());
        match &rule.matcher {
            Matcher::DetectChar(c) | Matcher::Detect2Chars(c, _) => literal(*c) && first != *c,
            Matcher::AnyChar(set) => !set.contains(first),
            Matcher::StringDetect(s) => {
                !rule.dynamic && rule.case_sensitive && s.as_bytes().first() != Some(&byte)
            }
            Matcher::WordDetect(s) => rule.case_sensitive && s.as_bytes().first() != Some(&byte),
            Matcher::RegExpr(re) => match re.compiled_with(self.hooks.compile) {
                Ok(compiled) => !rule.dynamic && !compiled.can_start_with(first),
                Err(_) => false,
            },
            Matcher::Keyword(attr, KeywordList::Resolved(_)) => {
                !attr.delims.contains(self.cursor.prev_char) || attr.delims.contains(first)
            }
            Matcher::Int | Matcher::HlCOct | Matcher::HlCHex => {
                !byte.is_ascii_digit() || !prev_delim()
            }
            Matcher::Float => !(byte.is_ascii_digit() || byte == b'.') || !prev_delim(),
            Matcher::HlCStringChar => byte != b'\\',
            Matcher::HlCChar => byte != b'\'',
            Matcher::DetectSpaces => !is_space_byte(byte),
            Matcher::DetectIdentifier => !(byte.is_ascii_alphabetic() || byte == b'_'),
            Matcher::LineContinue(c) => self.line.len() - pos != c.len_utf8() || first != *c,
            Matcher::RangeDetect(c, _) => first != *c,
            Matcher::Keyword(_, KeywordList::Unresolved(_)) | Matcher::IncludeRules(_) => false,
        }
    }

    #[inline(never)]
    fn try_rule_inner(
        &mut self,
        rule: &'s Rule,
        precompiled: Option<&'s regex::Compiled>,
    ) -> Attempt<Option<Piece>> {
        if self.cursor.byte_pos >= self.line.len() {
            return Ok(None);
        }
        let cursor = self.cursor;
        if !self.captures.is_empty() {
            self.captures.clear();
        }
        let attr = rule.attribute;
        let token = match &rule.matcher {
            Matcher::IncludeRules(target) => {
                let include_attr = rule.include_attribute.then_some(attr);
                match self.include_rules(include_attr, target)? {
                    Some(t) => t,
                    None => return Ok(None),
                }
            }
            matcher => match self.match_text(rule, matcher, precompiled)? {
                Some((start, end)) => (start != end).then_some((attr, start, end)),
                None => return Ok(None),
            },
        };
        let mut child_token = None;
        for child in &rule.children {
            if let Some(t) = self.try_rule(child)? {
                child_token = t;
                break;
            }
        }
        let token = match token {
            None => None,
            Some(_) if rule.lookahead => {
                self.cursor = cursor;
                None
            }
            Some((tt, start, mut end)) => {
                // The child matched at the end of the text of the rule.
                if let Some((_, child_start, child_end)) = child_token {
                    debug_assert_eq!(child_start, end);
                    end = child_end;
                }
                Some((tt, start, end))
            }
        };
        self.switch(&rule.context_switch)?;
        self.add_captures();
        Ok(Some(token))
    }

    #[inline(never)]
    fn include_rules(
        &mut self,
        include_attr: Option<TokenType>,
        target: &'s ContextName,
    ) -> Attempt<Option<Piece>> {
        if let Some((sub_mask, sub_other)) = self.registry.cross_include_mask(&target.0, &target.1)
        {
            let can_match = match self.line.as_bytes().get(self.cursor.byte_pos) {
                None => false,
                Some(&b) if b < 128 => (sub_mask >> b) & 1 != 0,
                Some(_) => sub_other,
            };
            if !can_match {
                return Ok(None);
            }
        }
        let Some(context) = self.target(target) else {
            let (syn, name) = target;
            let current = self.top_context()?;
            return Err(format!(
                "IncludeRules in {} requires undefined context {name}##{syn}",
                current.syntax
            )
            .into());
        };
        // An include of a context whose rules are being tried at this
        // position can only repeat the same attempts.
        if self.including.iter().any(|c| std::ptr::eq(*c, context)) {
            return Ok(None);
        }
        let limit = MAX_RULE_DEPTH.min(self.max_depth);
        if self.rule_depth < limit
            && self.attempts.saturating_add(context.rules.len()) <= MAX_RULE_ATTEMPTS
            && let Some(index) = self.index_of(context)
            && index.rest.is_none()
        {
            let candidates = match self.line.as_bytes().get(self.cursor.byte_pos) {
                None => 0,
                Some(&b) if b < 128 => index.ascii[usize::from(b)],
                Some(_) => index.other,
            };
            if candidates == 0 {
                self.charge(context.rules.len());
                self.attempts += context.rules.len();
                return Ok(None);
            }
        }
        self.including.push(context);
        let found = self.try_rules(context);
        self.including.pop();
        let Some(token) = found? else {
            return Ok(None);
        };
        self.captures.clear();
        Ok(Some(match (token, include_attr) {
            (Some((TokenType::Normal, start, end)), Some(a)) => Some((a, start, end)),
            (t, _) => t,
        }))
    }
}

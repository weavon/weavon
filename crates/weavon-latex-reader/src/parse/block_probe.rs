use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::is_haskell_alpha;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArgBlockProbe {
    Inline,
    Block,
    HasInclude,
}

/// What the group of a box such as `\scalebox` holds.
#[derive(Clone, Copy, Default)]
pub(super) struct BoxContent {
    /// The group has a block, or a macro or a file that can hold one.
    pub(super) may_hold_block: bool,
    pub(super) has_blank_line: bool,
}

/// True for a length command that is the width of a line. Pandoc reads a
/// `\rule` of such a width as a line between two blocks.
fn is_line_width(name: &str) -> bool {
    matches!(name, "textwidth" | "linewidth" | "columnwidth" | "hsize")
}

/// True when the TeX source `text` has a length command that
/// [`is_line_width`] accepts, outside a comment. In `\\linewidth` and
/// `^^\linewidth`, the last backslash is a part of the character before it.
pub(crate) fn text_holds_line_width(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let rest = chars.as_str();
                let end = rest.find(|c: char| !is_haskell_alpha(c));
                let (name, rest) = rest.split_at(end.unwrap_or(rest.len()));
                if is_line_width(name) {
                    return true;
                }
                chars = rest.chars();
                if name.is_empty() {
                    chars.next();
                }
            }
            '^' if chars.as_str().starts_with('^') => {
                chars.nth(1);
            }
            '%' => {
                chars.find(|&c| c == '\n');
            }
            _ => {}
        }
    }
    false
}

/// The number of groups after a box command such as `\scalebox`.
fn box_groups(name: &str) -> Option<usize> {
    match name {
        "resizebox" => Some(3),
        "scalebox" | "rotatebox" | "adjustbox" => Some(2),
        _ => None,
    }
}

#[inline]
fn next_block_at(next_blocks: &[u32], base: usize) -> usize {
    next_blocks
        .get(base)
        .copied()
        .and_then(|value| value.checked_sub(1))
        .map_or(usize::MAX, |value| value as usize)
}

const PENDING_BLOCK_SPECIAL: u32 = 1 << 31;

impl<'a, 'c> ColdRef<'_, 'a, 'c> {
    #[inline(never)]
    fn cached_next_block_tokens(&self) -> &(Vec<u32>, bool) {
        self.next_block_tokens
            .get_or_init(|| self.next_block_tokens())
    }

    pub(super) fn group_mode(&self) -> GroupMode {
        let is_group_word = self.peek_raw().is_some_and(Tok::is_group_word);
        if is_group_word
            && self.group_word_unclosed_in_input()
            && self.group_close_in_expansion().is_some()
        {
            return GroupMode::Inline;
        }
        if !self.finished && self.skips.is_empty() && !plain_scans() {
            if self.pending.is_empty() {
                let base = self.position;
                if self
                    .tokens
                    .get(base)
                    .is_some_and(|tok| tok.tag() == KindTag::Open)
                {
                    if !is_group_word
                        && self.next_block_tokens.get().is_none()
                        && self.group_ends.get().is_none()
                        && let Some(answer) = self.fast_group_mode(base)
                    {
                        return answer;
                    }
                    let (next_blocks, _) = self.cached_next_block_tokens();
                    if self.late.get() {
                        return GroupMode::Inline;
                    }
                    let next_block = next_block_at(next_blocks, base);
                    let ends = self.group_ends();
                    if self.late.get() {
                        return GroupMode::Inline;
                    }
                    return match ends.entry(base) {
                        Some((end, unmatched_end)) => {
                            if next_block < end || (!self.native_features && unmatched_end) {
                                GroupMode::Block
                            } else {
                                GroupMode::Inline
                            }
                        }
                        None if self.native_features => {
                            if next_block != usize::MAX {
                                GroupMode::Block
                            } else {
                                GroupMode::Inline
                            }
                        }
                        None if !is_group_word => {
                            if self.group_close_in_expansion().is_some() {
                                GroupMode::Inline
                            } else if next_block != usize::MAX {
                                GroupMode::Block
                            } else {
                                GroupMode::UnclosedNoBlock
                            }
                        }
                        None => {
                            if next_block != usize::MAX {
                                GroupMode::Block
                            } else {
                                GroupMode::Inline
                            }
                        }
                    };
                }
            } else if !is_group_word
                && self
                    .peek_raw()
                    .is_some_and(|tok| tok.tag() == KindTag::Open)
                && let Some(mode) = self.pending_group_mode()
            {
                return mode;
            }
        }
        self.tokens_group_mode(self.ahead(), is_group_word)
    }

    #[cold]
    #[inline(never)]
    fn pending_group_mode(&self) -> Option<GroupMode> {
        if self.pending_next_block.borrow().1.is_empty()
            && let Some(mode) = self.tokens_group_mode_bounded(self.ahead(), false, 64)
        {
            return Some(mode);
        }
        let pos = self.raw_position();
        let inputs = self.tokens.len();
        let (next_blocks, _) = self.cached_next_block_tokens();
        if self.late.get() {
            return Some(GroupMode::Inline);
        }
        let base_idx = next_block_at(next_blocks, pos);
        let base = if base_idx == usize::MAX {
            0u32
        } else {
            u32::try_from(inputs - base_idx).unwrap_or(0)
        };
        if !self.native_features
            && (base == 0
                || self.tokens.at(pos..base_idx.min(inputs)).iter().any(|tok| {
                    tok.is_group_word()
                        || (tok.tag() == KindTag::Word && self.is_word(tok, "egroup"))
                }))
        {
            return None;
        }
        let entry = {
            let mut cache = self.pending_next_block.borrow_mut();
            if cache.0 != pos {
                cache.0 = pos;
                cache.1.clear();
            }
            let target_len = self.pending.len();
            let cur_len = cache.1.len();
            cache.1.reserve(target_len.saturating_sub(cur_len));
            for idx in cur_len..target_len {
                if idx & (DEADLINE_STEPS - 1) == DEADLINE_STEPS - 1 && self.is_late() {
                    return Some(GroupMode::Inline);
                }
                let prev = if idx == 0 { base } else { cache.1[idx - 1] };
                let tok = self.pending.at(idx);
                let at = inputs + idx + 1;
                let mut special = prev & PENDING_BLOCK_SPECIAL;
                if tok.is_group_word()
                    || (!self.native_features
                        && tok.tag() == KindTag::Word
                        && self.tok_word(tok).is_some_and(|w| {
                            matches!(w, "bgroup" | "egroup" | "begin" | "end")
                                || box_groups(w).is_some()
                        }))
                {
                    special = PENDING_BLOCK_SPECIAL;
                }
                let mut next_block = prev & !PENDING_BLOCK_SPECIAL;
                if special == 0 {
                    if self.native_features
                        && tok.tag() == KindTag::Word
                        && self.is_word(tok, "end")
                    {
                        next_block = 0;
                    } else {
                        let mut rest = self.ahead();
                        rest.place = self.place_after(at);
                        if self.is_block_token(tok, rest) {
                            next_block = u32::try_from(at).unwrap_or(0);
                        }
                    }
                }
                cache.1.push(next_block | special);
            }
            *cache.1.last()?
        };
        if entry & PENDING_BLOCK_SPECIAL != 0 {
            return None;
        }
        let close_place = self
            .closes_at(self.place_after(self.next_place()), Conditionals::Source)
            .brace
            .map_or(0, std::num::NonZeroU32::get);
        if self.late.get() {
            return Some(GroupMode::Inline);
        }
        if !self.native_features && close_place > 0 && close_place <= inputs as u32 {
            return None;
        }
        Some(if entry > close_place {
            GroupMode::Block
        } else {
            GroupMode::Inline
        })
    }

    pub(super) fn inline_cmd_holds_block(&self, name: &str) -> bool {
        self.probe_inline_cmd_block(name) == ArgBlockProbe::Block
    }

    pub(super) fn probe_inline_cmd_block(&self, name: &str) -> ArgBlockProbe {
        if self.field.is_some() {
            return ArgBlockProbe::Inline;
        }
        if name == "rule" {
            return if self.rule_is_block(self.ahead_from(1)) {
                ArgBlockProbe::Block
            } else {
                ArgBlockProbe::Inline
            };
        }
        if name == "centerline" && self.native_features {
            return ArgBlockProbe::Block;
        }
        if self.raw_tex() {
            return ArgBlockProbe::Inline;
        }
        let mut skip = 1usize;
        let mut tokens = self.ahead_from(1);
        if let Some(len) = self.overlay_len(1, true) {
            skip += len;
            tokens.nth(len - 1);
        }
        while tokens.next_if(|tok| tok.tag() == KindTag::Space).is_some() {
            skip += 1;
        }
        if tokens.next_if(|tok| tok.is_other('*')).is_some() {
            skip += 1;
        }
        if name == "centerline" {
            loop {
                let (gap, _) = skip_option_gap(&mut tokens, usize::MAX);
                skip += gap;
                if tokens.next_if(|tok| tok.is_other('[')).is_some() {
                    let Some(end) = self.option_end_of(&tokens) else {
                        return ArgBlockProbe::Inline;
                    };
                    tokens.nth(end);
                    skip += end + 2;
                } else {
                    break;
                }
            }
        }
        while tokens
            .next_if(|tok| {
                matches!(
                    tok.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment | KindTag::Par
                )
            })
            .is_some()
        {
            skip += 1;
        }
        self.probe_argument_block_at(skip)
    }

    pub(super) fn argument_holds_block_at(&self, skip: usize) -> bool {
        self.probe_argument_block_at(skip) == ArgBlockProbe::Block
    }

    pub(super) fn probe_argument_block_at(&self, mut skip: usize) -> ArgBlockProbe {
        let mut tokens = self.ahead_from(skip);
        while tokens
            .next_if(|tok| {
                matches!(
                    tok.tag(),
                    KindTag::Space | KindTag::Newline | KindTag::Comment
                )
            })
            .is_some()
        {
            skip += 1;
        }
        if !tokens.peek().is_some_and(|tok| tok.tag() == KindTag::Open) {
            return ArgBlockProbe::Inline;
        }
        if !self.finished && self.pending.is_empty() && self.skips.is_empty() && !plain_scans() {
            let base = self.position + skip;
            if self
                .tokens
                .get(base)
                .is_some_and(|tok| tok.tag() == KindTag::Open)
            {
                if self.next_block_tokens.get().is_none()
                    && self.group_ends.get().is_none()
                    && let Some(answer) = self.fast_arg_holds_block(base)
                {
                    return answer;
                }
                let (next_blocks, has_dynamic) = self.cached_next_block_tokens();
                if self.late.get() {
                    return ArgBlockProbe::Inline;
                }
                if !*has_dynamic {
                    let next_block = next_block_at(next_blocks, base);
                    let holds = match self.group_ends().of(base) {
                        Some(end) => next_block < end,
                        None => next_block != usize::MAX,
                    };
                    return if holds {
                        ArgBlockProbe::Block
                    } else {
                        ArgBlockProbe::Inline
                    };
                }
            }
        }
        let after_open = self.ahead_from(skip + 1);
        let mut chosen = self.chosen(&after_open, usize::MAX, Conditionals::Evaluated);
        let mut nesting = 1usize;
        let mut saw_include = false;
        let mut steps = 0usize;
        while let Some((_, tok)) = chosen.next() {
            steps += 1;
            if steps & (DEADLINE_STEPS - 1) == 0 && self.is_late() {
                return ArgBlockProbe::Inline;
            }
            if let Some(len) = self.box_len(tok, chosen.clone().map(|(_, tok)| tok)) {
                chosen.nth(len - 1);
                continue;
            }
            match self.group_kind(tok) {
                Kind::Open => nesting += 1,
                Kind::Close => {
                    nesting -= 1;
                    if nesting == 0 {
                        return if saw_include {
                            ArgBlockProbe::HasInclude
                        } else {
                            ArgBlockProbe::Inline
                        };
                    }
                }
                _ if self.is_block_token(tok, chosen.clone().map(|(_, t)| t)) => {
                    return ArgBlockProbe::Block;
                }
                Kind::Word if matches!(self.tok_word(tok), Some("input" | "expandableinput")) => {
                    saw_include = true;
                }
                _ => {}
            }
        }
        if saw_include {
            ArgBlockProbe::HasInclude
        } else {
            ArgBlockProbe::Inline
        }
    }

    fn fast_arg_holds_block(&self, base: usize) -> Option<ArgBlockProbe> {
        const LOCAL_LIMIT: usize = 64;
        let total_budget = (self.tokens.len() / 2).max(4096);
        let used = self.group_block_scans.get();
        if used >= total_budget {
            return None;
        }
        let tokens = &self.tokens;
        let end = tokens.len().min(base + 1 + LOCAL_LIMIT);
        let mut nesting = 1usize;
        let mut saw_include = false;
        let mut pos = base + 1;
        while pos < end {
            let tok = tokens[pos];
            if tok.is_group_word() {
                self.group_block_scans.set(used + (pos - base));
                return None;
            }
            match tok.tag() {
                KindTag::Open => nesting += 1,
                KindTag::Close => {
                    nesting -= 1;
                    if nesting == 0 {
                        self.group_block_scans.set(used + (pos - base));
                        return Some(if saw_include {
                            ArgBlockProbe::HasInclude
                        } else {
                            ArgBlockProbe::Inline
                        });
                    }
                }
                KindTag::Par if tok.span.len() > 1 || self.tok_text(&tok) != "\n" => {
                    self.group_block_scans.set(used + (pos - base));
                    return Some(ArgBlockProbe::Block);
                }
                KindTag::Word => {
                    if let Some(word) = self.tok_word(&tok) {
                        if self.conditional_word(&tok).is_some()
                            || (!self.native_features
                                && (matches!(word, "bgroup" | "egroup")
                                    || box_groups(word).is_some()))
                        {
                            self.group_block_scans.set(used + (pos - base));
                            return None;
                        }
                        if matches!(word, "input" | "expandableinput") {
                            saw_include = true;
                        } else if word == "begin" {
                            let is_block = if let Some([open, letters, close]) =
                                tokens.get(pos + 1..pos + 4)
                                && open.tag() == KindTag::Open
                                && letters.tag() == KindTag::Letters
                                && letters.span.is_source()
                                && close.tag() == KindTag::Close
                            {
                                let s = letters.span.byte_start();
                                !self.is_non_block_environment(
                                    self.input.at(s..s + letters.span.len()),
                                )
                            } else {
                                name_in(
                                    tokens.get(pos + 1..).unwrap_or_default().iter().take(64),
                                    self.input,
                                    &self.pool,
                                )
                                .is_some_and(|env| !self.is_non_block_environment(&env))
                            };
                            if is_block {
                                self.group_block_scans.set(used + (pos - base));
                                return Some(ArgBlockProbe::Block);
                            }
                        } else if self.word_starts_block(word, tokens.at(pos + 1..).iter()) {
                            self.group_block_scans.set(used + (pos - base));
                            return Some(ArgBlockProbe::Block);
                        }
                    }
                }
                _ => {}
            }
            pos += 1;
        }
        self.group_block_scans.set(used + (pos - base));
        None
    }

    fn fast_group_mode(&self, base: usize) -> Option<GroupMode> {
        const LOCAL_LIMIT: usize = 64;
        let total_budget = (self.tokens.len() / 2).max(4096);
        let used = self.group_block_scans.get();
        if used >= total_budget {
            return None;
        }
        let tokens = &self.tokens;
        if tokens.get(base).is_none_or(Tok::is_group_word) {
            return None;
        }
        let end = tokens.len().min(base + 1 + LOCAL_LIMIT);
        let mut nesting = 1usize;
        let mut env_depth = 0usize;
        let mut pos = base + 1;
        while pos < end {
            let tok = tokens[pos];
            if tok.is_group_word() {
                self.group_block_scans.set(used + (pos - base));
                return None;
            }
            match tok.tag() {
                KindTag::Open => nesting += 1,
                KindTag::Close => {
                    nesting -= 1;
                    if nesting == 0 {
                        self.group_block_scans.set(used + (pos - base));
                        return Some(GroupMode::Inline);
                    }
                }
                KindTag::Par if tok.span.len() > 1 || self.tok_text(&tok) != "\n" => {
                    self.group_block_scans.set(used + (pos - base));
                    return Some(GroupMode::Block);
                }
                KindTag::Word => {
                    if let Some(word) = self.tok_word(&tok) {
                        if !self.native_features
                            && (matches!(word, "bgroup" | "egroup") || box_groups(word).is_some())
                        {
                            self.group_block_scans.set(used + (pos - base));
                            return None;
                        }
                        if word == "end" {
                            if self.native_features {
                                self.group_block_scans.set(used + (pos - base));
                                return None;
                            }
                            if env_depth == 0 {
                                self.group_block_scans.set(used + (pos - base));
                                return Some(GroupMode::Block);
                            }
                            env_depth -= 1;
                        } else if word == "begin" {
                            let is_block = if let Some([open, letters, close]) =
                                tokens.get(pos + 1..pos + 4)
                                && open.tag() == KindTag::Open
                                && letters.tag() == KindTag::Letters
                                && letters.span.is_source()
                                && close.tag() == KindTag::Close
                            {
                                let s = letters.span.byte_start();
                                !self.is_non_block_environment(
                                    self.input.at(s..s + letters.span.len()),
                                )
                            } else {
                                name_in(
                                    tokens.get(pos + 1..).unwrap_or_default().iter().take(64),
                                    self.input,
                                    &self.pool,
                                )
                                .is_some_and(|env| !self.is_non_block_environment(&env))
                            };
                            if is_block {
                                self.group_block_scans.set(used + (pos - base));
                                return Some(GroupMode::Block);
                            }
                            env_depth += 1;
                        } else if self.word_starts_block(word, tokens.at(pos + 1..).iter()) {
                            self.group_block_scans.set(used + (pos - base));
                            return Some(GroupMode::Block);
                        }
                    }
                }
                _ => {}
            }
            pos += 1;
        }
        self.group_block_scans.set(used + (pos - base));
        if pos == tokens.len() && !self.native_features && self.macros.is_empty() {
            return Some(GroupMode::UnclosedNoBlock);
        }
        None
    }

    /// For each input token, `index + 1` of the first token at or after it
    /// that is a block for [`Self::group_mode`], or `0` when none follows,
    /// plus whether any conditional or include command appears in the input.
    /// Entries after the last block token stay zero and are not written.
    fn next_block_tokens(&self) -> (Vec<u32>, bool) {
        if self.late.get() || self.is_late() {
            return (Vec::new(), false);
        }
        let mut next = vec![0u32; self.tokens.len()];
        let mut after = 0u32;
        let mut at = next.len();
        let mut has_conditionals = false;
        for part in self.tokens.rchunks(DEADLINE_STEPS) {
            if self.is_late() {
                break;
            }
            for tok in part.iter().rev() {
                at -= 1;
                if tok.tag() == KindTag::Word
                    && (self.conditional_word(tok).is_some()
                        || matches!(self.tok_word(tok), Some("input" | "expandableinput")))
                {
                    has_conditionals = true;
                }
                if self.native_features && tok.tag() == KindTag::Word && self.is_word(tok, "end") {
                    after = 0;
                } else if let Some(end) = self.box_end(at) {
                    after = next.get(end).copied().unwrap_or(0);
                } else if self
                    .is_block_token(tok, self.tokens.get(at + 1..).unwrap_or_default().iter())
                {
                    after = u32::try_from(at + 1).unwrap_or(0);
                }
                if after != 0 {
                    *next.at_mut(at) = after;
                }
            }
        }
        (next, has_conditionals)
    }

    /// The number of the tokens in REST that are the arguments of the box TOK.
    /// Compat mode does not look for a block in them, because Pandoc drops a
    /// box with a block from a paragraph.
    fn box_len<'t>(&self, tok: &Tok, rest: impl Iterator<Item = &'t Tok>) -> Option<usize> {
        if self.native_features {
            return None;
        }
        let mut groups = box_groups(self.tok_word(tok)?)?;
        let mut nesting = 0usize;
        let mut in_option = false;
        for (index, tok) in rest.enumerate() {
            match tok.literal_tag() {
                KindTag::Open => nesting += 1,
                KindTag::Close => {
                    nesting = nesting.checked_sub(1)?;
                    groups -= usize::from(nesting == 0 && !in_option);
                    if groups == 0 {
                        return Some(index + 1);
                    }
                }
                _ if nesting > 0 => {}
                _ if tok.is_other('[') => in_option = true,
                _ if tok.is_other(']') => in_option = false,
                KindTag::Space | KindTag::Newline | KindTag::Comment => {}
                _ if in_option || tok.is_other('*') => {}
                _ => return None,
            }
        }
        None
    }

    /// The index after the arguments of the box at the index AT of the input.
    /// Unlike [`Self::box_len`], it does not read the groups.
    fn box_end(&self, at: usize) -> Option<usize> {
        if self.native_features {
            return None;
        }
        let groups = box_groups(self.tok_word(self.tokens.get(at)?)?)?;
        let mut end = at + 1;
        for _ in 0..groups {
            end += self
                .tokens
                .get(end..)?
                .iter()
                .take(MAX_OPTION_TOKENS)
                .position(|tok| tok.tag() == KindTag::Open)?;
            end = self.group_ends().of(end)? + 1;
        }
        Some(end)
    }

    fn is_non_block_environment(&self, name: &str) -> bool {
        if is_inline_environment(name) {
            return true;
        }
        self.environments.get(name).is_some_and(|def| {
            !def.begin.iter().enumerate().any(|(i, tok)| {
                self.is_direct_block_token(tok, def.begin.get(i + 1..).unwrap_or_default().iter())
            }) && !def.end.iter().enumerate().any(|(i, tok)| {
                self.is_direct_block_token(tok, def.end.get(i + 1..).unwrap_or_default().iter())
            })
        })
    }

    /// True when the command `name`, which is not `\begin`, starts a block.
    /// REST are the tokens after it.
    fn word_starts_block<'t>(&self, name: &str, rest: impl Iterator<Item = &'t Tok>) -> bool {
        match name {
            "rule" => self.rule_is_block(rest),
            "centerline" => self.native_features,
            _ => is_latex_block_only(name),
        }
    }

    /// True when a `\rule` is a block, so that it ends the paragraph. REST
    /// are the tokens after the command. Pandoc reads a rule as a block when
    /// its width is a line width, such as `0.5\textwidth`, or when the width
    /// is not in braces. It reads any other rule as an empty inline. Native
    /// mode keeps each rule as a block, because the document loses the line
    /// otherwise.
    fn rule_is_block<'t>(&self, rest: impl Iterator<Item = &'t Tok>) -> bool {
        if self.native_features {
            return true;
        }
        let mut rest = rest.take(MAX_OPTION_TOKENS);
        while let Some(tok) = rest.next() {
            match tok.kind() {
                Kind::Space | Kind::Newline | Kind::Par | Kind::Comment | Kind::Other('*') => {}
                Kind::Other(open @ ('[' | '<')) => {
                    let close = if open == '[' { ']' } else { '>' };
                    if !rest.any(|tok| tok.is_other(close)) {
                        return true;
                    }
                }
                Kind::Open => {
                    let mut nesting = 1usize;
                    let mut steps = MAX_OPTION_TOKENS;
                    let mut carets = 0usize;
                    return rest
                        .take_while(|tok| {
                            match tok.tag() {
                                KindTag::Open => nesting += 1,
                                KindTag::Close => nesting -= 1,
                                _ => {}
                            }
                            nesting > 0
                        })
                        .any(|tok| {
                            // In `^^\linewidth`, the backslash is a character.
                            let is_character = carets == 2;
                            carets = if tok.tag() == KindTag::Sup {
                                carets + 1
                            } else {
                                0
                            };
                            !is_character && self.holds_line_width(tok, &mut steps)
                        });
                }
                _ => return true,
            }
        }
        true
    }

    /// True when TOK is a length such as `\textwidth`, or a macro, a URL or
    /// verbatim text that holds one. STEPS bounds the tokens that the search
    /// reads.
    fn holds_line_width(&self, tok: &Tok, steps: &mut usize) -> bool {
        *steps = steps.saturating_sub(1);
        if tok.tag() == KindTag::Verb {
            return self.tok_text(tok).split('%').any(text_holds_line_width);
        }
        self.tok_word(tok).is_some_and(|name| {
            is_line_width(name)
                || self.macros.get(name).is_some_and(|definition| {
                    (definition.body.iter().take(*steps))
                        .any(|tok| self.holds_line_width(tok, steps))
                })
        })
    }

    fn is_direct_block_token<'t>(&self, tok: &Tok, rest: impl Iterator<Item = &'t Tok>) -> bool {
        match tok.kind() {
            Kind::Par => tok.span.len() > 1 || self.tok_text(tok) != "\n",
            Kind::Word => self.tok_word(tok).is_some_and(|name| {
                if name == "begin" {
                    name_in(rest.take(64), self.input, &self.pool)
                        .is_some_and(|name| !is_inline_environment(&name))
                } else {
                    self.word_starts_block(name, rest)
                }
            }),
            _ => false,
        }
    }

    /// True when TOK is a paragraph break or starts a block. REST are the
    /// tokens after it.
    fn is_block_token<'t>(&self, tok: &Tok, rest: impl Iterator<Item = &'t Tok>) -> bool {
        match tok.kind() {
            Kind::Par => tok.span.len() > 1 || self.tok_text(tok) != "\n",
            Kind::Word => self.tok_word(tok).is_some_and(|name| {
                if name == "begin" {
                    name_in(rest.take(64), self.input, &self.pool)
                        .is_some_and(|name| !self.is_non_block_environment(&name))
                } else {
                    self.word_starts_block(name, rest)
                }
            }),
            _ => false,
        }
    }

    fn tokens_group_mode(&self, tokens: Ahead<'_, 'a, 'c>, is_group_word: bool) -> GroupMode {
        self.tokens_group_mode_bounded(tokens, is_group_word, usize::MAX)
            .unwrap_or(GroupMode::Inline)
    }

    #[inline(never)]
    fn tokens_group_mode_bounded(
        &self,
        mut tokens: Ahead<'_, 'a, 'c>,
        is_group_word: bool,
        limit: usize,
    ) -> Option<GroupMode> {
        let mut nesting = 0usize;
        let mut env_depth = 0usize;
        let mut seen = 0usize;
        while let Some(tok) = tokens.next() {
            if seen >= limit {
                return None;
            }
            seen += 1;
            if let Some(len) = self.box_len(tok, tokens.clone()) {
                tokens.nth(len - 1);
                continue;
            }
            match self.group_kind(tok) {
                Kind::Open => nesting += 1,
                Kind::Close => {
                    nesting = nesting.saturating_sub(1);
                    if nesting == 0 {
                        return Some(GroupMode::Inline);
                    }
                }
                _ if self.is_block_token(tok, tokens.clone()) => return Some(GroupMode::Block),
                Kind::Word => match self.tok_word(tok) {
                    Some("begin") => env_depth += 1,
                    Some("end") if self.native_features => return Some(GroupMode::Inline),
                    Some("end") if env_depth == 0 => return Some(GroupMode::Block),
                    Some("end") => env_depth -= 1,
                    _ => {}
                },
                _ => {}
            }
        }
        Some(
            if !is_group_word && !self.native_features && self.group_close_in_expansion().is_none()
            {
                GroupMode::UnclosedNoBlock
            } else {
                GroupMode::Inline
            },
        )
    }

    /// True for a blank line, and false for a `\par`.
    pub(super) fn is_blank_line(&self, tok: &Tok) -> bool {
        tok.tag() == KindTag::Par && !self.tok_text(tok).starts_with('\\')
    }

    /// Looks at the group of the box at the cursor. It passes over the boxes
    /// in the group, because each one keeps or drops its own content.
    pub(super) fn box_content(&self) -> BoxContent {
        let mut content = BoxContent::default();
        let mut tokens = self.ahead();
        if !tokens.peek().is_some_and(|tok| tok.tag() == KindTag::Open) {
            return content;
        }
        let mut nesting = 0usize;
        loop {
            let index = self.tokens.len().checked_sub(tokens.place);
            let Some(tok) = tokens.next() else {
                return content;
            };
            match tok.kind() {
                Kind::Open => nesting += 1,
                Kind::Close => nesting = nesting.saturating_sub(1),
                Kind::Par if self.is_blank_line(tok) => content.has_blank_line = true,
                Kind::Par => content.may_hold_block = true,
                Kind::Word
                    if self.tok_word(tok).is_some_and(|name| {
                        matches!(name, "input" | "expandableinput" | "csname")
                            || self.macros.contains_key(name)
                    }) || self.is_block_token(tok, tokens.clone()) =>
                {
                    content.may_hold_block = true;
                }
                Kind::Word => {
                    if let Some(end) = index.and_then(|index| self.box_end(index)) {
                        tokens.place = self.tokens.len() - (end - 1);
                        tokens.next();
                    }
                }
                _ => {}
            }
            if nesting == 0 {
                return content;
            }
        }
    }

    pub(super) fn color_holds_block(&self) -> bool {
        let mut tokens = self.ahead_from(1);
        skip_option_gap(&mut tokens, usize::MAX);
        while tokens.next_if(|tok| tok.is_other('[')).is_some() {
            let Some(end) = self.option_end_of(&tokens) else {
                return false;
            };
            tokens.nth(end);
            skip_option_gap(&mut tokens, usize::MAX);
        }
        if tokens.peek().is_none_or(|tok| tok.tag() != KindTag::Open) {
            return false;
        }
        read_token_group(&mut tokens, |_| {});
        skip_option_gap(&mut tokens, usize::MAX);
        tokens.peek().is_some_and(|tok| tok.tag() == KindTag::Open)
            && self.tokens_group_mode(tokens, false) == GroupMode::Block
    }
}

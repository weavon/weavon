use super::*;
use weavon_ast::slicing::EditExt as _;
use weavon_core::shared::text_from;

/// Removes the closing hashes of an ATX heading and the spaces before them.
#[inline]
pub fn strip_closing_hashes(text: &str) -> &str {
    trim_end_unescaped_space(trim_end_unescaped_byte(text, b'#'))
}

/// Tells whether `s` is a line of `=` or of `-` with only spaces after it.
#[inline]
pub fn is_setext_underline(s: &str) -> bool {
    let bytes = Parser::trim_end_space(s).as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    (first == b'=' || first == b'-') && bytes.iter().all(|&b| b == first)
}

impl Parser {
    pub fn atx<'a>(&self, s: &'a str) -> Option<(i64, &'a str)> {
        let bytes = s.as_bytes();
        if bytes.first() != Some(&b'#') {
            return None;
        }
        let mut level = 1;
        while level < bytes.len() && bytes[level] == b'#' {
            level += 1;
        }
        let t = trim_end_unescaped_space(s);
        let rest = t.get(level..)?;
        if self.ext(Extension::SpaceInAtxHeader) && !rest.is_empty() && !rest.starts_with(' ') {
            return None;
        }
        Some((
            i64::try_from(level).unwrap_or(1),
            Self::trim_start_space(rest),
        ))
    }

    pub fn token_rules(&self, comment_over_blank: bool) -> TokenRules {
        TokenRules::from_extensions(self.exts, comment_over_blank)
    }

    pub fn header(
        &mut self,
        all: &[Ln],
        at: usize,
        fences: &mut FenceMemo,
        out: &mut Vec<Block>,
    ) -> Option<usize> {
        let lines = all.get(at..)?;
        let first = lines.first()?;
        let (level, content, used, atx) = if let Some((level, content)) = self.atx(first.t()) {
            // A block tag in the text makes the line a paragraph.
            if (first.has_lt() || first.has_bslash())
                && (self.cold.inline_block_tag)(self, content, 0).is_some()
            {
                return None;
            }
            // A code span that opens in the heading and closes on a later
            // line of the same block holds those lines too.
            let extra = if first.has_token_start() {
                fences
                    .tokens
                    .reach(all, at, self.token_rules(true), self.cold)
                    - at
            } else {
                0
            };
            if extra == 0 {
                (level, Cow::Borrowed(content), 1, true)
            } else {
                let mut text = content.to_string();
                for line in lines.get(1..=extra).unwrap_or(&[]) {
                    text.push('\n');
                    text.push_str(line.t().trim_start_matches(SPACE));
                }
                let trimmed_len = text.trim_end_matches(SPACE).len();
                text.truncate_at(trimmed_len);
                (level, Cow::Owned(text), 1 + extra, true)
            }
        } else {
            if self.no_final_newline && at + 2 == all.len() {
                return None;
            }
            let next = lines.get(1)?;
            let level = match is_setext_underline(next.t()).then(|| next.t().chars().next()) {
                Some(Some('=')) => 1,
                Some(_) => 2,
                None => return None,
            };
            if first.indent() >= 4 {
                return None;
            }
            let content = trim_end_unescaped_space(Self::trim_start_space(first.t()));
            if (first.has_lt() || first.has_bslash())
                && (self.cold.inline_block_tag)(self, content, 0).is_some()
            {
                return None;
            }
            (level, Cow::Borrowed(content), 2, false)
        };
        let (text, attr, label) = self.header_attr(&content, atx);
        let text = if atx {
            strip_closing_hashes(&text)
        } else {
            text.as_ref()
        };
        let mut j = used;
        while lines.get(j).is_some_and(|l| l.is_blank()) {
            j += 1;
        }
        let next_line = match lines.get(j) {
            Some(line) => line.n,
            None => self.last_line(),
        };
        let src_base = first.src.as_ptr() as usize;
        let text_ptr = text.as_ptr() as usize;
        let raw_text =
            if text_ptr >= src_base && text_ptr + text.len() <= src_base + first.src.len() {
                let start = text_ptr - src_base;
                HeaderRaw::Shared(Arc::clone(&first.src), start, start + text.len())
            } else {
                HeaderRaw::Owned(text_from(text))
            };
        if self.has_spans {
            (self.cold.span_expect_slice)(self, text);
        }
        let may_block_eager = used > 1 || (first.flags() & LN_HAS_EAGER_BLOCKER) != 0;
        let may_be_plain = used > 1 || !attr.is_empty() || !first.has_plain_bail();
        let inlines = self.resolve_or_defer_text(text, None, may_block_eager, may_be_plain);
        let has_lbracket = if used == 1 {
            first.has_lbracket()
        } else {
            text.as_bytes().contains(&b'[')
        };
        let precomputed_id = if attr.id.is_empty()
            && self.ext(Extension::AutoIdentifiers)
            && !has_lbracket
            && !inlines.iter().any(|x| matches!(x, Inline::RawInline(..)))
        {
            let mut id_buf = std::mem::take(&mut self.id_buf);
            let id = if ascii_auto_identifier_into(&inlines, self.exts, &mut id_buf) {
                text_from(&id_buf)
            } else {
                auto_identifier(&inlines, self.exts)
            };
            self.id_buf = id_buf;
            Some(id)
        } else {
            None
        };
        let (first_byte, name_len) = if label.is_none() {
            let trimmed = text.trim_start();
            match (
                trimmed.as_bytes().first(),
                u32::try_from(trimmed.len()).ok(),
            ) {
                (Some(&b), Some(len)) if b.is_ascii() && b != 0 => (b.to_ascii_lowercase(), len),
                _ => (0, 0),
            }
        } else {
            (0, 0)
        };
        let pending_idx = self.pending_base + self.pending.headers.len();
        self.pending.headers.push(PendingHeader {
            level,
            line: next_line,
            raw_text,
            label,
            precomputed_id,
            name_len,
            first_byte,
            has_lbracket,
        });
        let encoded_level = -(i64::try_from(pending_idx).unwrap_or(0) + 1);
        out.push(Block::header(encoded_level, attr, inlines));
        Some(used)
    }

    /// Tells whether an inline construct at the end of `before` takes the
    /// attributes that follow it: a code span, a bracketed span, or a link
    /// or an image.
    fn inline_takes_attr(&self, before: &str) -> bool {
        (before.ends_with('`') && self.ext(Extension::InlineCodeAttributes))
            || (before.ends_with(']')
                && (self.ext(Extension::BracketedSpans) || self.ext(Extension::LinkAttributes)))
            || (before.ends_with(')')
                && before.contains("](")
                && self.ext(Extension::LinkAttributes))
    }

    /// Splits the attributes from the text of a heading. An attribute
    /// block must end the text before closing hashes; an identifier of
    /// `mmd_header_identifiers` must end it after them.
    fn header_attr<'a>(&self, content: &'a str, atx: bool) -> (Cow<'a, str>, Attr, Option<Text>) {
        if self.ext(Extension::HeaderAttributes)
            && content.ends_with('}')
            && let Some(open) = content.rfind('{')
            && !self.inline_takes_attr(content.get(..open).unwrap_or(""))
            && let Some(attr) = self.parse_attr(content.get(open..).unwrap_or(""))
        {
            let text = trim_end_unescaped_space(content.get(..open).unwrap_or(""));
            return (Cow::Borrowed(text), attr, None);
        }
        if self.ext(Extension::MmdHeaderIdentifiers) {
            return (self.cold.mmd_header_attr)(self, content, atx);
        }
        (Cow::Borrowed(content), Attr::default(), None)
    }

    /// Gives a heading its identifier and restores its true level from its [`PendingHeader`].
    pub fn finish_header(&mut self, level: &mut i64, attr: &mut Attr, inlines: &[Inline]) {
        if *level >= 0 {
            return;
        }
        let Ok(idx) = usize::try_from(-(*level) - 1) else {
            return;
        };
        let Some(pending) = self.defs.pending_header(idx) else {
            // Only the parser of the document gives identifiers.
            self.doubt();
            return;
        };
        *level = pending.level;
        let line = pending.line;
        if attr.id.is_empty() {
            if let Some(base) = pending.precomputed_id.as_deref() {
                attr.id = self.idset.unique(base);
            } else if self.ext(Extension::AutoIdentifiers) {
                let has_bracket = pending.has_lbracket && pending.raw_text.as_str().contains('[');
                let mut id_buf = std::mem::take(&mut self.id_buf);
                if has_bracket {
                    let raw = pending.raw_text.as_str().to_string();
                    let first = self.first_pass_inlines(&raw);
                    if ascii_auto_identifier_into(&first, self.exts, &mut id_buf) {
                        attr.id = self.idset.unique(&id_buf);
                    } else {
                        let base = auto_identifier(&first, self.exts);
                        attr.id = self.idset.unique(&base);
                    }
                } else if ascii_auto_identifier_into(inlines, self.exts, &mut id_buf) {
                    attr.id = self.idset.unique(&id_buf);
                } else {
                    let base = auto_identifier(inlines, self.exts);
                    attr.id = self.idset.unique(&base);
                }
                self.id_buf = id_buf;
            }
        } else if !self.idset.register(&attr.id) {
            let pos = self.pos(line);
            self.warn(LogMessage::DuplicateIdentifier(attr.id.clone(), pos));
        }
        if self.ext(Extension::ImplicitHeaderReferences) {
            self.defs.add_header_ref(idx, &attr.id);
        }
    }

    pub fn assign_meta_header_ids(&mut self, value: &mut MetaValue) {
        match value {
            MetaValue::MetaBlocks(xs) => self.assign_header_ids(xs),
            MetaValue::MetaList(xs) => xs.iter_mut().for_each(|x| self.assign_meta_header_ids(x)),
            MetaValue::MetaMap(map) => map
                .values_mut()
                .for_each(|x| self.assign_meta_header_ids(x)),
            _ => {}
        }
    }

    /// Returns `false` when the document has no heading.
    fn reserve_header_ids(&mut self) -> bool {
        let count = self.defs.header_count();
        if count > 16 {
            if self.idset.is_empty() {
                self.idset.reserve(count);
            }
            if self.ext(Extension::ImplicitHeaderReferences) {
                self.defs.reserve_header_ids(count);
            }
        }
        count > 0
    }

    pub fn assign_header_ids(&mut self, blocks: &mut [Block]) {
        if self.reserve_header_ids() {
            self.assign_header_ids_inner(blocks);
        }
    }

    pub fn assign_top_header_ids(&mut self, blocks: &mut [Block], indices: &[usize]) {
        if !self.reserve_header_ids() {
            return;
        }
        for &idx in indices {
            if let Some(block) = blocks.get_mut(idx..idx + 1) {
                self.assign_header_ids_inner(block);
            }
        }
    }

    fn assign_header_ids_inner(&mut self, blocks: &mut [Block]) {
        for block in blocks.iter_mut() {
            match block {
                // The identifiers come before the inline phase, so that a
                // link can name a later heading. The inlines are read again
                // in document order, which numbers their notes and citations.
                Block::Header(b) => {
                    let (level, attr, inlines) = &mut **b;
                    if *level < 0 {
                        self.finished_headers += 1;
                        if attr.id.is_empty()
                            && let Ok(idx) = usize::try_from(-(*level) - 1)
                            && let Some((pending_level, id)) =
                                self.defs.pending_header(idx).and_then(|pending| {
                                    let base = pending.precomputed_id.as_deref()?;
                                    Some((pending.level, self.idset.unique(base)))
                                })
                        {
                            *level = pending_level;
                            attr.id = id;
                            if self.ext(Extension::ImplicitHeaderReferences) {
                                self.defs.add_header_ref(idx, &attr.id);
                            }
                            continue;
                        }
                        let has_raw = inlines.iter().any(|x| matches!(x, Inline::RawInline(..)));
                        if has_raw {
                            let resolved =
                                self.without_effects(|p| p.resolve_inlines(inlines.clone()));
                            self.finish_header(level, attr, &resolved);
                        } else {
                            self.finish_header(level, attr, inlines);
                        }
                    }
                }
                Block::BlockQuote(xs) => self.assign_header_ids_inner(xs),
                Block::Div(b) => {
                    let (_, xs) = &mut **b;
                    self.assign_header_ids_inner(xs)
                }
                Block::BulletList(items) => {
                    for item in items {
                        self.assign_header_ids_inner(item);
                    }
                }
                Block::OrderedList(b) => {
                    let (_, items) = &mut **b;
                    for item in items {
                        self.assign_header_ids_inner(item);
                    }
                }
                Block::DefinitionList(items) => {
                    for (_, defs) in items {
                        for def in defs {
                            self.assign_header_ids_inner(def);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

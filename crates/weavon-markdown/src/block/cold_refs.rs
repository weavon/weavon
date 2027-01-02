//! Cold reference, footnote definition, MultiMarkdown attribute, implicit
//! figure, log sorting, and final document cleanup routines.

use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Caption, Pandoc, Target};
use weavon_core::SourcePos;
use weavon_core::shared::{IntoText, PushCold as _, text_from};
use weavon_core::shared::{is_haskell_alpha, is_haskell_alphanum};
use weavon_markdown_core::labels::Labels;

impl Cold<'_> {
    pub(super) fn reference(&mut self, lines: &[Ln]) -> Option<usize> {
        let first = lines.first()?;
        if first.indent() > 3 {
            return None;
        }
        let s = Parser::trim_start_space(first.t());
        if !s.starts_with('[') {
            return None;
        }
        let owned_joined: String;
        let (label, rest, mut used): (&str, &str, usize) = match bracket_label(s) {
            Some((label, rest)) => (label, rest, 1),
            None => {
                let next = lines.get(1).filter(|l| !l.is_blank())?;
                owned_joined = format!("{s}\n{}", next.t());
                let (label, rest) = bracket_label(&owned_joined)?;
                if !label.contains('\n') {
                    return None;
                }
                (label, rest, 2)
            }
        };
        if self.ext(Extension::Footnotes)
            && label
                .strip_prefix('^')
                .is_some_and(|key| !key.is_empty() && !key.contains(char::is_whitespace))
        {
            return None;
        }
        if self.ext(Extension::Citations) && label.contains('@') {
            let budgets = self.budgets();
            let citation = self.is_citation_label(label);
            if rest.starts_with(':') || self.budgets() != budgets {
                self.doubt();
            }
            if citation {
                return None;
            }
        }
        let rest = rest.strip_prefix(':')?;
        let text: &str = if blank(rest) {
            if let Some(next) = lines.get(used).filter(|l| !l.is_blank()) {
                used += 1;
                next.t()
            } else {
                rest
            }
        } else {
            rest
        };
        let mut t = Parser::trim_space(text);
        if t.starts_with('[') || t.starts_with('\u{a0}') || t.ends_with('\u{a0}') {
            return None;
        }
        let mut pairs = None;
        if self.ext(Extension::MmdLinkAttributes)
            && let Some(start) = mmd_pairs_start(t)
        {
            let (found, more) = mmd_pairs(t.get(start..)?, lines.get(used..).unwrap_or(&[]))?;
            pairs = Some(found);
            used += more;
            t = Parser::trim_end_space(t.get(..start)?);
        }
        let (url_str, after_raw) = self.reference_destination(t)?;
        let mut after: &str = Parser::trim_space(after_raw);
        if after.is_empty()
            && let Some(next) = lines.get(used)
            && !next.is_blank()
        {
            let nt = Parser::trim_space(next.t());
            if nt.starts_with(['"', '\'', '(']) && title_of_cow(nt).is_some_and(|(_, r)| blank(r)) {
                after = nt;
                used += 1;
            }
        }
        let (title, mut after): (Cow<'_, str>, &str) = match title_of_cow(after) {
            Some((title, rest)) => (title, Parser::trim_space(rest)),
            None => (Cow::Borrowed(""), after),
        };
        if pairs.is_none()
            && after.is_empty()
            && self.ext(Extension::MmdLinkAttributes)
            && let Some(next) = lines.get(used).filter(|l| !l.is_blank())
            && mmd_key(next.t().trim_start_matches(SPACE)).is_some()
        {
            let (found, more) = mmd_pairs("", lines.get(used..).unwrap_or(&[]))?;
            pairs = Some(found);
            used += more;
        }
        if pairs.is_none()
            && after.is_empty()
            && self.ext(Extension::LinkAttributes)
            && let Some(next) = lines.get(used).filter(|l| !l.is_blank())
            && let nt = next.t().trim_matches(SPACE)
            && nt.starts_with('{')
            && let Some((_, len)) = self.attr_prefix(nt)
        {
            if len != nt.len() {
                return None;
            }
            after = nt;
            used += 1;
        }
        let attr = if let Some(pairs) = pairs {
            if !after.is_empty() {
                return None;
            }
            mmd_attr(pairs)
        } else if after.is_empty() {
            Attr::default()
        } else if self.ext(Extension::LinkAttributes) && after.starts_with('{') {
            self.parse_attr(after)?
        } else {
            return None;
        };
        let key = normalize_key(label);
        let target = self.reference_target(url_str, title);
        self.define(
            text_from(label),
            first.n,
            Definition::Reference(key, target, attr),
        );
        Some(used)
    }

    fn reference_destination<'t>(&self, t: &'t str) -> Option<(&'t str, &'t str)> {
        let has_attributes = self.ext(Extension::LinkAttributes);
        let attr_only = has_attributes && t.starts_with('{') && self.parse_attr(t).is_some();
        if attr_only || title_of_cow(t).is_some_and(|(_, rest)| blank(rest)) {
            return Some(("", t));
        }
        if let Some(inner) = t.strip_prefix('<')
            && let Some(close) = inner.find('>')
        {
            return Some((inner.get(..close)?, inner.get(close + 1..)?));
        }
        let trimmed_t = Parser::trim_end_space(t);
        let last_b = trimmed_t.as_bytes().last().copied().unwrap_or(0);
        let t_bytes = t.as_bytes();
        let mut end = t.len();
        for (i, &b) in t_bytes.iter().enumerate() {
            if i == 0 || !matches!(b, b'"' | b'\'' | b'(' | b'{') {
                continue;
            }
            let pairs_ok = last_b == b'}'
                || match b {
                    b'"' => last_b == b'"',
                    b'\'' => last_b == b'\'',
                    b'(' => last_b == b')',
                    _ => false,
                };
            if !pairs_ok {
                continue;
            }
            let prev_ws = if t_bytes.copy_at(i - 1) < 0x80 {
                t_bytes[i - 1] == b' ' || (0x09..=0x0D).contains(&t_bytes[i - 1])
            } else {
                t.get(..i).is_some_and(|b| b.ends_with(char::is_whitespace))
            };
            if !prev_ws {
                continue;
            }
            let tail = t.get(i..).unwrap_or("");
            if title_of_cow(tail).is_some_and(|(_, r)| {
                let r = r.trim_matches(SPACE);
                r.is_empty() || r.starts_with('{')
            }) || (has_attributes
                && b == b'{'
                && self.parse_attr(tail.trim_matches(SPACE)).is_some())
            {
                end = i;
                break;
            }
        }
        let destination = t.get(..end)?.trim_end_matches(SPACE);
        if self.has_inner_title(t, end) {
            return None;
        }
        Some((destination, t.get(end..)?))
    }

    fn reference_target(&self, url_str: &str, title: Cow<'_, str>) -> Target {
        let url_fast = url_str.as_bytes().iter().all(|&b| {
            b > b' '
                && b < 0x7F
                && !matches!(
                    b,
                    b'\\'
                        | b'&'
                        | b'<'
                        | b'>'
                        | b'|'
                        | b'"'
                        | b'{'
                        | b'}'
                        | b'['
                        | b']'
                        | b'^'
                        | b'`'
                )
        });
        let url = if url_fast {
            text_from(url_str)
        } else {
            let unescaped_url = crate::inline::unescape_cow(url_str);
            let decoded_url = crate::inline::decode_entities_cow(&unescaped_url);
            escape_uri(&decoded_url)
        };
        let url = if self.ext(Extension::RebaseRelativePaths) {
            rebase_target(url, self.source_directory())
        } else {
            url
        };
        let title = if title.as_bytes().contains(&b'&') {
            crate::inline::decode_entities_cow(&title)
        } else {
            title
        };
        Target::new(url, title.as_ref())
    }

    fn has_inner_title(&self, text: &str, end: usize) -> bool {
        let bytes = text.as_bytes();
        let before_end = &bytes[..end.min(bytes.len())];
        let has_in_prefix = before_end
            .iter()
            .any(|&b| matches!(b, b'"' | b'\'' | b'(' | b'{'));
        if !has_in_prefix {
            let Some(&open) = bytes.get(end) else {
                return false;
            };
            let close = match open {
                b'"' => b'"',
                b'\'' => b'\'',
                b'(' => b')',
                b'{' => b'}',
                _ => return false,
            };
            if end == 0 {
                return false;
            }
            let prev_ws = if bytes[end - 1] < 0x80 {
                bytes[end - 1] == b' ' || (0x09..=0x0D).contains(&bytes[end - 1])
            } else {
                text.get(..end)
                    .is_some_and(|b| b.ends_with(char::is_whitespace))
            };
            if !prev_ws {
                return false;
            }
            let Some(rel) = bytes[end + 1..].iter().position(|&b| b == close) else {
                return false;
            };
            let group_end = end + 1 + rel + 1;
            let after = text.get(group_end..).unwrap_or("");
            return after.starts_with(char::is_whitespace)
                && !after.trim_matches(SPACE).is_empty()
                && !after.trim_start_matches(SPACE).starts_with('{')
                && (open != b'{'
                    || self
                        .parse_attr(text.get(end..group_end).unwrap_or(""))
                        .is_some());
        }
        let mut searches: [Option<(usize, Option<usize>)>; 4] = [None; 4];
        let limit = end.saturating_add(1).min(bytes.len());
        for (i, &open) in bytes[..limit].iter().enumerate() {
            let (close, slot) = match open {
                b'"' => (b'"', 0),
                b'\'' => (b'\'', 1),
                b'(' => (b')', 2),
                b'{' => (b'}', 3),
                _ => continue,
            };
            if i == 0 {
                continue;
            }
            let prev_ws = if bytes.copy_at(i - 1) < 0x80 {
                bytes[i - 1] == b' ' || (0x09..=0x0D).contains(&bytes[i - 1])
            } else {
                text.get(..i)
                    .is_some_and(|b| b.ends_with(char::is_whitespace))
            };
            if !prev_ws {
                continue;
            }
            let from = i + 1;
            let found = match searches[slot] {
                Some((start, found)) if from >= start && found.is_none_or(|k| k >= from) => found,
                _ => {
                    let found = bytes
                        .get(from..)
                        .and_then(|rest| rest.iter().position(|&b| b == close))
                        .map(|k| from + k);
                    searches[slot] = Some((from, found));
                    found
                }
            };
            let Some(k) = found else {
                continue;
            };
            let group_end = k + 1;
            let after = text.get(group_end..).unwrap_or("");
            if after.starts_with(char::is_whitespace)
                && !after.trim_matches(SPACE).is_empty()
                && !after.trim_start_matches(SPACE).starts_with('{')
                && (open != b'{'
                    || self
                        .parse_attr(text.get(i..group_end).unwrap_or(""))
                        .is_some())
            {
                return true;
            }
        }
        false
    }

    pub(super) fn note_definition(&mut self, lines: &[Ln]) -> Result<Option<usize>> {
        if !self.ext(Extension::Footnotes) {
            return Ok(None);
        }
        let Some(first) = lines.first() else {
            return Ok(None);
        };
        if first.indent() > 3 {
            return Ok(None);
        }
        let s = first.t().trim_start_matches(SPACE);
        let Some((label, rest)) = bracket_label(s) else {
            return Ok(None);
        };
        let Some(key) = label.strip_prefix('^') else {
            return Ok(None);
        };
        let Some(rest) = rest.strip_prefix(':') else {
            return Ok(None);
        };
        if key.is_empty() || key.contains(char::is_whitespace) {
            return Ok(None);
        }
        let first_text = rest.strip_prefix("    ").unwrap_or(rest);
        let mut inner = self.take_ln_buf();
        inner.push(first.tail(first_text, first.n));
        let mut j = 1;
        let mut prev_blank = false;
        while let Some(line) = lines.get(j) {
            crate::step(1);
            if line.is_blank() {
                inner.push(line.as_empty());
                prev_blank = true;
                j += 1;
                continue;
            }
            if line.indent() >= 4 {
                inner.push(line.dedent(4));
                prev_blank = false;
                j += 1;
                continue;
            }
            if prev_blank {
                break;
            }
            if bracket_label(line.t().trim_start_matches(SPACE))
                .is_some_and(|(l, r)| l.starts_with('^') && r.starts_with(':'))
            {
                break;
            }
            inner.push(line.clone());
            j += 1;
        }
        let bytes = inner.iter().fold(0u64, |sum, line| {
            sum.saturating_add(line.t().len() as u64 + 1)
        });
        let single_content_line = !inner.is_empty() && inner[1..].iter().all(|l| l.is_blank());
        let note_body = if single_content_line
            && !inner[0].is_blank()
            && inner[0].indent() < 4
            && !self.ext(Extension::LiterateHaskell)
            && {
                let t = inner[0].t();
                let trimmed = t.trim_start_matches(SPACE);
                let b0 = trimmed.as_bytes().first().copied().unwrap_or(0);
                b0.is_ascii_alphabetic()
                    && !t.contains('|')
                    && self.marker(t, None).is_none()
                    && self.can_parse_eagerly(trimmed)
            } {
            let trimmed = inner[0].t().trim_start_matches(SPACE);
            let src_base = inner[0].src.as_ptr() as usize;
            let t_ptr = trimmed.as_ptr() as usize;
            if t_ptr >= src_base && t_ptr + trimmed.len() <= src_base + inner[0].src.len() {
                let start = t_ptr - src_base;
                let end = start + trimmed.len();
                let src = Arc::clone(&inner[0].src);
                self.put_ln_buf(inner);
                NoteBody::PlainLine(src, start, end)
            } else {
                let saved = std::mem::replace(&mut self.in_list, false);
                let blocks = self.blocks_open(&inner, true);
                self.in_list = saved;
                self.put_ln_buf(inner);
                NoteBody::Blocks(blocks?)
            }
        } else {
            let saved = std::mem::replace(&mut self.in_list, false);
            let blocks = self.blocks_open(&inner, true);
            self.in_list = saved;
            self.put_ln_buf(inner);
            NoteBody::Blocks(blocks?)
        };
        self.define(text_from(key), first.n, Definition::Note(note_body, bytes));
        Ok(Some(j))
    }

    pub(super) fn sort_log(&mut self) {
        if self.note_pos.is_empty() && self.log.is_empty() {
            return;
        }
        let mut unused: Vec<(Text, SourcePos)> = Vec::new();
        let mut known = Labels::default();
        known.reserve(self.used_notes.len());
        for key in std::mem::take(&mut self.used_notes) {
            known.insert(key, ());
        }
        for (key, pos) in self.note_pos.iter().rev() {
            if !known.contains(key) {
                known.insert(key.clone(), ());
                unused.push((key.clone(), pos.clone()));
            }
        }
        if unused.is_empty() && self.log.is_empty() {
            return;
        }
        unused.reverse();
        let mut messages: Vec<LogMessage> = unused
            .into_iter()
            .map(|(key, pos)| LogMessage::NoteDefinedButNotUsed(key, pos))
            .collect();
        let mut others: Vec<LogMessage> = Vec::new();
        for message in self.log.drain(..) {
            if let LogMessage::DuplicateNoteReference(..) = message {
                messages.push(message);
            } else {
                others.push(message);
            }
        }
        others.extend(messages);
        self.log = others;
    }

    pub(super) fn finish_cold(&mut self, doc: &mut Pandoc) {
        if self.kept_html {
            let html = || Format::new("html");
            weavon_ast::walk::walk_inlines_mut(doc, |x| {
                if let Inline::RawInline(b) = x
                    && b.0.as_str() == crate::inline::KEPT_HTML
                {
                    b.0 = html();
                }
            });
            weavon_ast::walk::walk_blocks_mut(doc, |x| {
                if let Block::RawBlock(b) = x
                    && b.0.as_str() == crate::inline::KEPT_HTML
                {
                    b.0 = html();
                }
            });
        }
        if self.ext(Extension::XBlockRefs) {
            crate::native::anchor_block_refs(doc);
        }
        if self.has_escaped_period && self.ext(Extension::Smart) {
            let mark = weavon_ast::join_text!(crate::inline::ESCAPED_PERIOD, ".");
            weavon_ast::walk::walk_inlines_mut(doc, |x| {
                if let Inline::Str(s) = x
                    && s.contains(crate::inline::ESCAPED_PERIOD)
                    && s.contains(&mark)
                {
                    *s = Text::new(s.replace(&mark, "."));
                }
            });
        }
    }
}

pub(super) fn mmd_header_attr<'a>(
    p: &Parser,
    content: &'a str,
    atx: bool,
) -> (Cow<'a, str>, Attr, Option<Text>) {
    let mmd = if atx {
        strip_closing_hashes(content)
    } else {
        content
    };
    if let Some((before, label)) = mmd_label(mmd)
        && !label_joins_link(p, before)
    {
        let id: Text = label
            .chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect();
        let attr = Attr::new(id, vec![], vec![]);
        return (
            Cow::Borrowed(before.trim_end_matches(SPACE)),
            attr,
            Some(text_from(label)),
        );
    }
    (Cow::Borrowed(content), Attr::default(), None)
}

fn label_joins_link(p: &Parser, before: &str) -> bool {
    before.ends_with(']')
        || before
            .strip_suffix('!')
            .is_some_and(|text| text.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 0)
        || (p.ext(Extension::SpacedReferenceLinks) && before.trim_end_matches(SPACE).ends_with(']'))
}

pub(super) fn implicit_figure(p: &Parser, xs: &[Inline]) -> Option<Block> {
    let [Inline::Image(b)] = xs else {
        return None;
    };
    let (attr, alt, target) = &**b;
    if !p.ext(Extension::ImplicitFigures) || alt.is_empty() {
        return None;
    }
    if p.ext(Extension::XEmbeds) && attr.has_class("obsidian-embed") {
        return None;
    }
    let mut image_attr = attr.clone();
    let id = std::mem::take(&mut image_attr.id);
    let first = |key: &str| {
        image_attr
            .attributes
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };
    let description = first("alt").map_or_else(|| alt.clone(), |text| words(&text));
    let placement = first("latex-placement").map(|v| ("latex-placement".into(), v));
    image_attr
        .attributes
        .retain(|(k, _)| k != "alt" && k != "latex-placement");
    Some(Block::figure(
        Attr::new(id, vec![], placement.into_iter().collect()),
        Caption {
            short: None,
            long: vec![Block::Plain(alt.clone())],
        },
        vec![Block::Plain(vec![Inline::image(
            image_attr,
            description,
            target.clone(),
        )])],
    ))
}

fn words(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (k, word) in text.split(SPACE).enumerate() {
        if k > 0 && out.last() != Some(&Inline::Space) {
            out.push(Inline::Space);
        }
        if !word.is_empty() {
            out.push(Inline::Str(word.into_text()));
        }
    }
    out
}

#[cfg_attr(weavon_dist, optimize(speed))]
fn bracket_label(s: &str) -> Option<(&str, &str)> {
    let inner = s.strip_prefix('[')?;
    let bytes = inner.as_bytes();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if i < bytes.len() {
                    i += inner.at(i..).chars().next().map_or(1, char::len_utf8);
                }
            }
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' if depth == 0 => return Some((&inner[..i], inner.at(i + 1..))),
            b']' => {
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn title_of_cow(s: &str) -> Option<(Cow<'_, str>, &str)> {
    let close = match *s.as_bytes().first()? {
        b'"' => b'"',
        b'\'' => b'\'',
        b'(' => b')',
        _ => return None,
    };
    let inner = s.at(1..);
    let ib = inner.as_bytes();
    let mut last = None;
    let mut i = 0usize;
    while i < ib.len() {
        let b = ib[i];
        if b == b'\\' {
            i += 1;
            if i < ib.len() {
                i += inner.at(i..).chars().next().map_or(1, char::len_utf8);
            }
            continue;
        }
        if b == close {
            let after = inner.at(i + 1..);
            if blank(after) || after.trim_start_matches(SPACE).starts_with('{') {
                last = Some(i);
            }
        }
        i += 1;
    }
    let end = last?;
    let title = crate::inline::unescape_cow(inner.at(..end));
    Some((title, inner.at(end + 1..)))
}

fn mmd_key(s: &str) -> Option<usize> {
    if !s.starts_with(is_haskell_alpha) {
        return None;
    }
    let len = s
        .find(|c: char| !(is_haskell_alphanum(c) || matches!(c, '-' | '_' | ':' | '.')))
        .unwrap_or(s.len());
    s.get(len..)?.starts_with('=').then_some(len)
}

fn mmd_pairs_start(t: &str) -> Option<usize> {
    let mut skip_to = 0;
    for (i, c) in t.char_indices() {
        if i == 0 || i < skip_to || !t.get(..i).is_some_and(|b| b.ends_with(SPACE)) {
            continue;
        }
        let rest = t.get(i..)?;
        if matches!(c, '"' | '\'' | '(')
            && let Some((_, after)) = title_of_cow(rest)
            && (after.is_empty() || after.starts_with(SPACE))
        {
            skip_to = t.len() - after.len();
        } else if mmd_key(rest).is_some() {
            return Some(i);
        }
    }
    None
}

fn mmd_pairs(first: &str, next: &[Ln]) -> Option<(Vec<(Text, Text)>, usize)> {
    let mut pairs = Vec::new();
    let mut line = first;
    let mut used = 0;
    let mut pos = 0;
    loop {
        crate::step(1);
        pos = line.len() - line.get(pos..)?.trim_start_matches(SPACE).len();
        if pos == line.len() {
            match next.get(used) {
                Some(l) if !l.is_blank() && mmd_key(l.t().trim_start_matches(SPACE)).is_some() => {
                    line = l.t();
                    pos = 0;
                    used += 1;
                    continue;
                }
                _ => return Some((pairs, used)),
            }
        }
        let rest = line.get(pos..)?;
        let key_len = mmd_key(rest)?;
        let key = rest.get(..key_len)?;
        pos += key_len + 1;
        let rest = line.get(pos..)?;
        let value = match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let mut value = Text::default();
                let mut part = rest.get(1..)?;
                loop {
                    crate::step(part.len());
                    if let Some(end) = part.find(quote) {
                        value.push_str_cold(part.get(..end)?);
                        pos = line.len() - part.len() + end + 1;
                        break;
                    }
                    value.push_str_cold(part);
                    value.push_cold(' ');
                    let l = next.get(used).filter(|l| !l.is_blank())?;
                    line = l.t();
                    part = line;
                    used += 1;
                }
                if !line.get(pos..)?.is_empty() && !line.get(pos..)?.starts_with(SPACE) {
                    return None;
                }
                value
            }
            _ => {
                let len = rest.find(SPACE).unwrap_or(rest.len());
                pos += len;
                text_from(rest.get(..len)?)
            }
        };
        pairs.push((text_from(key), value));
    }
}

fn mmd_attr(pairs: Vec<(Text, Text)>) -> Attr {
    let mut attr = Attr::default();
    for (key, value) in pairs {
        match key.as_str() {
            "id" => attr.id = value,
            "class" => attr
                .classes
                .extend(value.split(SPACE).filter(|w| !w.is_empty()).map(Text::from)),
            _ => attr.attributes.push((key, value)),
        }
    }
    attr
}

fn mmd_label(s: &str) -> Option<(&str, &str)> {
    let body = s.trim_end_matches(SPACE).strip_suffix(']')?;
    let mut opens = Vec::new();
    let mut escaped = false;
    for (i, b) in body.bytes().enumerate() {
        crate::step(1);
        if escaped {
            escaped = false;
            continue;
        }
        match b {
            b'\\' => escaped = true,
            b'[' => opens.push(i),
            b']' => {
                opens.pop();
            }
            _ => {}
        }
    }
    let open = *opens.last().filter(|_| !escaped)?;
    Some((body.get(..open)?, body.get(open + 1..)?))
}

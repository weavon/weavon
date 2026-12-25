//! Cold angle-bracket, native-span, bracketed-span, bracket-table, and
//! autolink/email scanners compiled at `opt-level = "z"`.

use super::*;
use crate::block::{Parser, escape_uri_cow};
use std::ops::Range;

impl<'a, 's> ColdInl<'_, 'a, 's> {
    fn tag_window_end(&mut self, from: usize) -> usize {
        let end = if self.s.starts_with_at(from + 1, "!--") {
            self.find_pattern("-->", from + 4)
                .map_or(from + 4, |k| k + 3)
        } else if self.s.byte(from + 1) == Some(b'?') {
            self.find(Find::Char('>'), from + 2)
                .map_or(from + 2, |k| k + 1)
        } else {
            let bytes = self.s.bytes();
            let hi = self.s.hi;
            let limit = (from + 1 + 256).min(hi);
            let mut k = from + 1;
            while k < limit {
                match bytes[k] {
                    b'>' => return (k + 1).min(hi),
                    b'<' => return k.min(hi),
                    b'"' | b'\'' => break,
                    _ => k += 1,
                }
            }
            if k == hi {
                return hi;
            }
            loop {
                let gt = self.find(Find::Char('>'), k).unwrap_or(self.s.len());
                let lt = self.find(Find::Char('<'), k).unwrap_or(self.s.len());
                let dq = self.find(Find::Char('"'), k).unwrap_or(self.s.len());
                let sq = self.find(Find::Char('\''), k).unwrap_or(self.s.len());
                let quote = dq.min(sq);
                if quote < gt && quote < lt {
                    let mark = if quote == dq { '"' } else { '\'' };
                    match self.find(Find::Char(mark), quote + 1) {
                        Some(close) => k = close + 1,
                        None => break if gt < lt { gt + 1 } else { lt },
                    }
                    continue;
                }
                break if gt < lt { gt + 1 } else { lt };
            }
        };
        end.min(self.s.len())
    }

    fn span_close(&mut self, open: usize) -> Option<usize> {
        if self.ix.tables.borrow().spans.is_none() {
            let spans = self.widened(|inl| inl.span_tags(0, |_, _| false));
            self.ix.tables.borrow_mut().spans = Some(spans);
        }
        let close = self.ix.tables.borrow().spans.as_ref()?.get(&open).copied();
        #[cfg(test)]
        crate::check_cache(&close, || {
            let mut plain = None;
            self.widened(|inl| {
                inl.span_tags(open, |o, c| {
                    if o == open {
                        plain = Some(c);
                    }
                    o == open
                })
            });
            plain
        });
        close.filter(|c| *c < self.s.hi)
    }

    fn span_tags(
        &mut self,
        from: usize,
        mut done: impl FnMut(usize, usize) -> bool,
    ) -> FastHashMap<usize, usize> {
        let mut matches = FastHashMap::default();
        let mut stack: Vec<usize> = Vec::new();
        let text = self.slice(self.s.lo, self.s.hi);
        let lines: Vec<crate::block::Ln> = text
            .split('\n')
            .map(|t| crate::block::Ln::new(t, 0))
            .collect();
        let mut offsets = Vec::with_capacity(lines.len());
        let mut offset = 0;
        for line in &lines {
            offsets.push(offset);
            offset += line.t().len() + 1;
        }
        let view = crate::tokens::View {
            lines: &lines,
            at: 0,
        };
        let rules = crate::tokens::TokenRules::from_extensions(self.p.exts, true);
        let mut tokens = crate::tokens::TokenIndex::default();
        let mut k = from;
        let mut j = 0;
        while let Some(b) = self.s.byte(k) {
            crate::step(1);
            let byte = k - self.s.lo;
            while offsets.get(j + 1).is_some_and(|start| *start <= byte) {
                j += 1;
            }
            let here = (j, byte - offsets.copy_at(j));
            let to_pos = |(line, at): (usize, usize)| self.s.lo + offsets.copy_at(line) + at;
            if let Some(end) = tokens.end(view, here, rules) {
                k = to_pos(end);
                continue;
            }
            match b {
                b'\\' => k = self.s.next_pos(k + 1),
                b'<' => {
                    let Some(end) = tokens.tag_end(view, here) else {
                        k += 1;
                        continue;
                    };
                    let end_byte = offsets.copy_at(end.0) + end.1;
                    let tag = text.get(byte..end_byte).unwrap_or("");
                    let lower = tag.to_ascii_lowercase();
                    if names_tag(&lower, "</span") {
                        if let Some(o) = stack.pop() {
                            matches.insert(o, k);
                            if done(o, k) {
                                break;
                            }
                        }
                    } else if names_tag(&lower, "<span") && !tag.ends_with("/>") {
                        stack.push(k);
                    }
                    k = to_pos(end);
                }
                _ => k = self.s.next_pos(k),
            }
        }
        matches
    }

    pub(crate) fn fill_brackets(&mut self) {
        self.widened(|inl| inl.fill_brackets_inner());
    }

    fn fill_brackets_inner(&mut self) {
        const BRACKET_SCAN: [bool; 256] = {
            let mut t = [false; 256];
            t[b'\\' as usize] = true;
            t[b'`' as usize] = true;
            t[b'<' as usize] = true;
            t[b'$' as usize] = true;
            t[b'[' as usize] = true;
            t[b']' as usize] = true;
            t
        };
        let mut matches = {
            let mut tables = self.ix.tables.borrow_mut();
            let mut buf = std::mem::take(&mut tables.brackets);
            buf.clear();
            buf.resize(self.s.len(), u32::MAX);
            buf
        };
        let mut stack = {
            let mut tables = self.ix.tables.borrow_mut();
            let mut s = std::mem::take(&mut tables.pair_stack);
            s.clear();
            s
        };
        let bytes = self.s.bytes();
        let hi = self.s.hi;
        let mut k = 0;
        while k < hi {
            while k < hi && !BRACKET_SCAN[usize::from(bytes.copy_at(k))] {
                k += 1;
            }
            if k >= hi {
                break;
            }
            match bytes[k] {
                b'\\' => {
                    k = self.s.next_pos(k + 1);
                    continue;
                }
                b'`' => {
                    let mut n = 0;
                    while k + n < hi && bytes[k + n] == b'`' {
                        n += 1;
                    }
                    k = (1..=n)
                        .rev()
                        .find_map(|size| self.code_closer(k + n - 1, size).map(|end| end + size))
                        .unwrap_or(k + n);
                    continue;
                }
                b'<' => {
                    let end = self.tag_window_end(k);
                    let slice = self.slice(k, end);
                    if let Some(advance) = (self.p.cold.html_tag_len)(slice)
                        .or_else(|| autolink_len(slice, self.p.cold.html_tag_len))
                    {
                        k += advance;
                        continue;
                    }
                }
                b'$' if self.ext(Extension::TexMathDollars) => {
                    if let Some(span) = self.math_span(k) {
                        k = span.end;
                        continue;
                    }
                }
                b'[' => stack.push(k),
                b']' => {
                    if let Some(open) = stack.pop()
                        && let Some(slot) = matches.get_mut(open)
                    {
                        *slot = u32::try_from(k).unwrap_or(u32::MAX);
                    }
                }
                _ => {}
            }
            k += 1;
        }
        let mut tables = self.ix.tables.borrow_mut();
        tables.brackets = matches;
        tables.pair_stack = stack;
        tables.brackets_ready = true;
    }

    pub(crate) fn bracketed_span(&mut self, mut attr: Attr, range: Range<usize>) -> Inline {
        let limit = self.p.max_depth.saturating_sub(self.depth) + 1;
        let mut wrappers = Vec::new();
        attr.classes.retain(|class| {
            let wrap = weavon_ast::match_name! { class.as_str(),
                "smallcaps" => Inline::SmallCaps as fn(Vec<Inline>) -> Inline,
                "underline" | "ul" => Inline::Underline,
                _ => return true,
            };
            if wrappers.len() == limit {
                return true;
            }
            wrappers.push(wrap);
            false
        });
        let keep_span = attr != Attr::default();
        let extra_depth = (wrappers.len() + usize::from(keep_span)).saturating_sub(1);
        self.depth += extra_depth;
        let depth = self.depth;
        if self.p.stop_if_too_deep(depth) {
            wrappers.clear();
        }
        let inner = self.sub_window(range, false, Window::Content);
        self.depth -= extra_depth;
        let Some(first) = wrappers.first().copied() else {
            return make_span(attr, inner);
        };
        let inner = wrappers[1..]
            .iter()
            .rev()
            .fold(inner, |content, wrap| vec![wrap(content)]);
        let inline = first(inner);
        if keep_span {
            Inline::span(attr, vec![inline])
        } else {
            inline
        }
    }

    pub(crate) fn angle(&mut self, out: &mut Vec<Inline>) -> bool {
        let win_end = self.tag_window_end(self.i);
        let rest = self.slice(self.i, win_end);
        if let Some((len, email)) = autolink_info(rest, self.p.cold.html_tag_len) {
            let Some(raw) = rest.get(..len) else {
                return false;
            };
            self.i += len;
            if self.in_link {
                out.push(Inline::Str(text_from(raw)));
                return true;
            }
            let Some(body) = raw.get(1..len - 1) else {
                return false;
            };
            let inner = if body.as_bytes().contains(&b'&') {
                text_from(decode_entities_cow(body).as_ref())
            } else {
                Text::new(body)
            };
            let (class, url) = if !email {
                ("uri", text_from(escape_uri_cow(&inner).as_ref()))
            } else {
                let esc = escape_uri_cow(&inner);
                let mut u = Text::with_capacity(7 + esc.len());
                u.push_str("mailto:");
                u.push_str(&esc);
                ("email", u)
            };
            let mut attr = Attr::new("", vec![class.into_text()], vec![]);
            if let Some(extra) = self.trailing_attr(Extension::LinkAttributes) {
                attr = extra;
            }
            out.push(Inline::link(
                attr,
                vec![Inline::Str(inner)],
                Target::new(url, ""),
            ));
            return true;
        }
        if !self.ext(Extension::RawHtml) && !self.ext(Extension::NativeSpans) {
            return false;
        }
        if self.window != Window::Text && (self.p.cold.ends_inline_text)(self.p, rest) {
            self.s.hi = self.i;
            self.p.block_tag_cuts += 1;
            return true;
        }
        let Some(len) = (self.p.cold.html_tag_len)(rest) else {
            return false;
        };
        let Some(tag_slice) = rest.get(..len) else {
            return false;
        };
        if self.ext(Extension::NativeSpans)
            && names_tag(&tag_slice.to_ascii_lowercase(), "<span")
            && !tag_slice.ends_with("/>")
        {
            let tag_end = self.i + len;
            if let Some(close) = self.span_close(self.i) {
                let close_end = self
                    .find(Find::Char('>'), close)
                    .map_or(self.s.len(), |k| k + 1);
                let counts =
                    |p: &Parser| (p.emphasis_failures, p.block_tag_cuts, p.crossing_closers);
                let failures = counts(self.p);
                let content = self.sub_window(tag_end..close, false, Window::Element);
                if counts(self.p) == failures {
                    let attr = (self.p.cold.html_attr)(tag_slice);
                    self.i = close_end;
                    out.push(make_span(attr, content));
                    return true;
                }
            }
        }
        if !self.ext(Extension::RawHtml) {
            return false;
        }
        self.i += len;
        out.push(Inline::raw_inline(
            Format::new("html"),
            text_from(tag_slice),
        ));
        true
    }
}

fn names_tag(lower: &str, start: &str) -> bool {
    lower.strip_prefix(start).is_some_and(|rest| {
        rest.chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || matches!(c, '/' | '>'))
    })
}

fn make_span(attr: Attr, inner: Vec<Inline>) -> Inline {
    if attr.id.is_empty() && attr.attributes.is_empty() {
        match attr.classes.as_slice() {
            [c] if c == "underline" || c == "ul" => return Inline::Underline(inner),
            [c] if c == "smallcaps" => return Inline::SmallCaps(inner),
            _ => {}
        }
    }
    if attr.id.is_empty()
        && attr.classes.is_empty()
        && let [(k, v)] = attr.attributes.as_slice()
        && k == "style"
        && v.replace(' ', "").trim_end_matches(';') == "font-variant:small-caps"
    {
        return Inline::SmallCaps(inner);
    }
    Inline::span(attr, inner)
}

pub(crate) fn bare_email_len(s: &str) -> Option<usize> {
    let at = s.find(|c: char| !(c.is_alphanumeric() || "._%+-".contains(c)))?;
    if at == 0 || s.as_bytes().get(at) != Some(&b'@') {
        return None;
    }
    let domain_part = s.get(at + 1..)?;
    let end = domain_part
        .find(|c: char| !(c.is_alphanumeric() || c == '.' || c == '-'))
        .unwrap_or(domain_part.len());
    let domain = domain_part.get(..end)?.trim_end_matches(['.', '-']);
    if !domain.contains('.') || domain.starts_with('.') {
        return None;
    }
    Some(at + 1 + domain.len())
}

fn is_email(s: &str) -> bool {
    let Some((user, domain)) = s.split_once('@') else {
        return false;
    };
    !user.is_empty()
        && !domain.is_empty()
        && !user.contains(':')
        && user
            .chars()
            .all(|c| c.is_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c))
        && domain
            .chars()
            .all(|c| c.is_alphanumeric() || c == '.' || c == '-')
}

fn is_ascii_unicode_whitespace(b: u8) -> bool {
    b == b' ' || (0x09..=0x0D).contains(&b)
}

fn autolink_info(s: &str, html_tag_len: fn(&str) -> Option<usize>) -> Option<(usize, bool)> {
    let inner = s.strip_prefix('<')?;
    let bytes = inner.as_bytes();
    let mut end = None;
    let mut has_at = false;
    let mut has_amp = false;
    let mut colon = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if b == b'>' {
                end = Some(i);
                break;
            }
            if b == b'<' || is_ascii_unicode_whitespace(b) {
                return None;
            }
            if b == b'@' {
                has_at = true;
            } else if b == b'&' {
                has_amp = true;
            } else if b == b':' && colon.is_none() {
                colon = Some(i);
            }
            i += 1;
        } else {
            let ch = inner.at(i..).chars().next()?;
            if ch.is_whitespace() {
                return None;
            }
            i += ch.len_utf8();
        }
    }
    let end = end?;
    let body = &inner[..end];
    if has_at {
        let email = if has_amp {
            is_email(&decode_entities(body))
        } else {
            is_email(body)
        };
        if email {
            return Some((end + 2, true));
        }
    } else if has_amp && is_email(&decode_entities(body)) {
        return Some((end + 2, true));
    }
    let colon = colon?;
    let scheme = body.at(..colon);
    let known_scheme = scheme.eq_ignore_ascii_case("https")
        || scheme.eq_ignore_ascii_case("http")
        || scheme.eq_ignore_ascii_case("mailto")
        || scheme.eq_ignore_ascii_case("ftp")
        || scheme.eq_ignore_ascii_case("file")
        || scheme.eq_ignore_ascii_case("data")
        || scheme.eq_ignore_ascii_case("irc")
        || scheme.eq_ignore_ascii_case("tel")
        || scheme.eq_ignore_ascii_case("doi")
        || scheme.eq_ignore_ascii_case("urn");
    if scheme.len() < 2
        || !scheme.as_bytes()[0].is_ascii_alphabetic()
        || !scheme
            .as_bytes()
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
        || body.len() == colon + 1
        || (!known_scheme && html_tag_len(s).is_some())
    {
        return None;
    }
    Some((end + 2, false))
}

fn autolink_len(s: &str, html_tag_len: fn(&str) -> Option<usize>) -> Option<usize> {
    autolink_info(s, html_tag_len).map(|(len, _)| len)
}

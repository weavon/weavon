use super::*;
use weavon_core::FormatId;
use weavon_core::options::Abbreviations;
use weavon_core::shared::PushCold as _;

/// Lookup table of ASCII bytes that end a plain `str_run`.
/// Non-ASCII bytes (`>= 0x80`) are always `false`, so scanning raw bytes never
/// stops inside a multi-byte UTF-8 sequence.
pub(super) const SPECIAL_BYTE: [bool; 256] = {
    let mut table = [false; 256];
    let special = b" \t\n\\*_`[]!^~<$&@\"'-.=:;";
    let mut i = 0;
    while i < special.len() {
        table[special[i] as usize] = true;
        i += 1;
    }
    table
};

impl Inl<'_, '_> {
    pub fn str_run(&mut self, out: &mut Vec<Inline>) {
        let start = self.i;
        // A bare URI can start at each letter or digit after another character.
        let uris = self.ext(Extension::AutolinkBareUris);
        let critic = self.ext(Extension::XCriticmarkup);
        let bytes = self.s.bytes();
        let hi = self.s.hi;
        let mut i = self.s.next_pos(start);
        if !uris {
            if critic {
                while i < hi {
                    let b = bytes[i];
                    if SPECIAL_BYTE[usize::from(b)] || b == b'{' {
                        break;
                    }
                    i += 1;
                }
            } else {
                while i < hi && !SPECIAL_BYTE[usize::from(bytes[i])] {
                    i += 1;
                }
            }
        } else {
            let mut prev_alnum = is_alnum(self.s.char_before(i));
            while i < hi {
                let b = bytes[i];
                if b < 0x80 {
                    if SPECIAL_BYTE[usize::from(b)] || (critic && b == b'{') {
                        break;
                    }
                    let cur_alnum = b.is_ascii_alphanumeric();
                    if cur_alnum && !prev_alnum {
                        break;
                    }
                    prev_alnum = cur_alnum;
                    i += 1;
                } else {
                    let Some(c) = self.s.char_at(i) else {
                        break;
                    };
                    let cur_alnum = c.is_alphanumeric();
                    if cur_alnum && !prev_alnum {
                        break;
                    }
                    prev_alnum = cur_alnum;
                    i += c.len_utf8();
                }
            }
        }
        self.i = i;
        let slice = self.s.all.get(start..i).unwrap_or("");
        // For a bracket, `out` is the shared buffer. A merge would move the
        // start of the bracket out of the quotation, strikeout or mark around it.
        if !slice.starts_with(['[', '!'])
            && let Some(Inline::Str(prev)) = out.last_mut()
        {
            prev.push_str(slice);
        } else {
            out.push(Inline::Str(Text::new(slice)));
        }
    }

    pub fn whitespace(&mut self, out: &mut Vec<Inline>) {
        let start = self.i;
        let bytes = self.s.bytes();
        let hi = self.s.hi;
        while self.i < hi && matches!(bytes[self.i], b' ' | b'\t') {
            self.i += 1;
        }
        if self.cur_byte() == Some(b'\n') {
            if self.i - start >= 2 && self.text_at(self.i + 1) {
                self.i += 1;
                self.skip_spaces();
                return out.push(Inline::LineBreak);
            }
            return self.newline(out);
        }
        if self.i >= hi
            && self.i - start >= 2
            && self.p.trailing_space_break
            && self.window == Window::Text
        {
            return out.push(Inline::LineBreak);
        }
        out.push(Inline::Space);
    }

    /// Tells whether text follows at `k`, so that a line break before `k`
    /// is not at the end. A window in brackets or in a native span ends
    /// before its closer, so text always follows it.
    fn text_at(&self, k: usize) -> bool {
        k < self.s.len() || self.window != Window::Text
    }

    fn skip_spaces(&mut self) {
        let bytes = self.s.bytes();
        let hi = self.s.hi;
        while self.i < hi && matches!(bytes[self.i], b' ' | b'\t') {
            self.i += 1;
        }
    }

    pub fn newline(&mut self, out: &mut Vec<Inline>) {
        let before = self.prev();
        self.i += 1;
        self.skip_spaces();
        // A soft break at the end of a bracket is dropped; a native span
        // ends before its closing tag, so it keeps the break.
        if self.i >= self.s.len() && self.window != Window::Element {
            return;
        }
        if self.ext(Extension::HardLineBreaks) {
            return out.push(Inline::LineBreak);
        }
        if self.ext(Extension::IgnoreLineBreaks) {
            return;
        }
        if self.ext(Extension::EastAsianLineBreaks)
            && before.is_some_and(is_east_asian)
            && self.cur().is_some_and(is_east_asian)
        {
            return out.push(Inline::raw_inline(Format::new(NOTHING), Text::default()));
        }
        out.push(Inline::SoftBreak);
    }

    pub fn escapable(&self, c: char) -> bool {
        if self.ext(Extension::AllSymbolsEscapable) {
            !c.is_alphanumeric() && !c.is_whitespace() || c == ' '
        } else {
            "\\`*_{}[]()>#+-.!".contains(c)
                || (self.ext(Extension::AngleBracketsEscapable) && (c == '<' || c == '>'))
        }
    }

    pub fn escape(&mut self, out: &mut Vec<Inline>) {
        let next = self.peek(1);
        if self.ext(Extension::TexMathDoubleBackslash)
            && next == Some('\\')
            && matches!(self.s.byte(self.i + 2), Some(b'(' | b'['))
            && (self.p.cold.inline_backslash_math)(self, 2, out)
        {
            return;
        }
        if self.ext(Extension::TexMathSingleBackslash)
            && matches!(next, Some('(' | '['))
            && (self.p.cold.inline_backslash_math)(self, 1, out)
        {
            return;
        }
        match next {
            None if self.ext(Extension::EscapedLineBreaks)
                && !(self.p.no_trailing_newline && self.window == Window::Text) =>
            {
                self.i += 1;
                out.push(Inline::LineBreak);
            }
            Some('\n') if self.ext(Extension::EscapedLineBreaks) && self.text_at(self.i + 2) => {
                self.i += 2;
                self.skip_spaces();
                out.push(Inline::LineBreak);
            }
            Some(' ') if self.ext(Extension::AllSymbolsEscapable) => {
                self.i += 2;
                out.push(Inline::Str("\u{a0}".into()));
            }
            Some('.') if self.ext(Extension::Smart) => {
                self.i += 2;
                self.p.has_escaped_period = true;
                let mut t = Text::default();
                t.push_cold(ESCAPED_PERIOD);
                t.push_cold('.');
                out.push(Inline::Str(t));
            }
            Some(c) if self.escapable(c) => {
                self.i += 1 + c.len_utf8();
                let mut t = Text::default();
                t.push_cold(c);
                out.push(Inline::Str(t));
            }
            Some(c) if c.is_alphabetic() && self.ext(Extension::RawTex) => {
                if (self.p.cold.inline_raw_tex)(self, out) {
                    return;
                }
                self.i += 1;
                out.push(Inline::Str("\\".into()));
            }
            _ => {
                self.i += 1;
                out.push(Inline::Str("\\".into()));
            }
        }
    }

    /// Reads the math span that starts with the `$` at the cursor and
    /// pushes its `Math` inline. Returns false when no math span starts there.
    pub fn dollar_math(&mut self, out: &mut Vec<Inline>) -> bool {
        let Some(span) = self.math_span(self.i) else {
            return false;
        };
        self.i = span.end;
        let body_str = self.slice(span.body.start, span.body.end);
        let kind = if span.display {
            MathType::DisplayMath
        } else {
            MathType::InlineMath
        };
        let trimmed = trim_math(body_str);
        let body = if self.p.has_macros
            && self.ext(Extension::LatexMacros)
            && trimmed.as_bytes().contains(&b'\\')
        {
            (self.p.cold.expand_math)(self.p, &trimmed)
        } else {
            Text::new(trimmed.as_ref())
        };
        out.push(Inline::Math(kind, body));
        true
    }

    /// Finds the math span that starts with the `$` at `at` in the window:
    /// A display span with content, or an inline span with no space after
    /// the opener, no space before the closer (outside a TeX comment), no
    /// digit after it and no blank line in it. The inline parse and the
    /// bracket index use this check, so that they agree. The finds and the
    /// comment ends are cached, so the scans of one text take linear time.
    pub fn math_span(&mut self, at: usize) -> Option<MathSpan> {
        if self.s.byte(at + 1) == Some(b'$') {
            let start = at + 2;
            let k = self.find(Find::DoubleDollar, start)?;
            if start == k {
                return None;
            }
            return Some(MathSpan {
                display: true,
                body: start..k,
                end: k + 2,
            });
        }
        if self.s.char_at(at + 1).is_none_or(char::is_whitespace) {
            return None;
        }
        let start = at + 1;
        let MathEnd {
            dollar: k,
            after_comment,
        } = match self.near_math_end(start) {
            Some(end) => end,
            None => {
                let end = self.widened(|inl| inl.inline_math_end(start))?;
                if end.dollar >= self.s.hi
                    || self
                        .find(Find::BlankLine, start)
                        .is_some_and(|b| b < end.dollar)
                {
                    return None;
                }
                end
            }
        };
        let before = self.s.char_before(k);
        let prev_is_backslash = before.is_some_and(|ch| {
            k.checked_sub(ch.len_utf8() + 1)
                .and_then(|j| self.s.byte(j))
                == Some(b'\\')
        });
        if k == start
            || (!after_comment && before.is_some_and(char::is_whitespace) && !prev_is_backslash)
            || self.s.byte(k + 1).is_some_and(|b| b.is_ascii_digit())
        {
            return None;
        }
        Some(MathSpan {
            display: false,
            body: start..k,
            end: k + 1,
        })
    }

    /// Finds the end of a short formula on one line with no TeX comment,
    /// without the tables.
    fn near_math_end(&self, start: usize) -> Option<MathEnd> {
        let mut groups = 0usize;
        let mut at = start;
        let text = self.s.bytes().get(..self.s.hi.min(start + 256))?;
        while let Some(&byte) = text.get(at) {
            match byte {
                b'$' if groups == 0 => {
                    crate::step(at - start + 1);
                    return Some(MathEnd {
                        dollar: at,
                        after_comment: false,
                    });
                }
                b'%' | b'\n' => return None,
                b'\\' if self.s.byte(at + 1) == Some(b'\n') => return None,
                b'\\' => at += 1,
                // Without this limit, each `$` of `${${${` reads the ones after it.
                b'{' if groups == 8 => return None,
                b'{' => groups += 1,
                b'}' => groups = groups.saturating_sub(1),
                _ => {}
            }
            at += 1;
        }
        None
    }

    fn ensure_math_boundaries(&self, tables: &Rc<TablesCell>) {
        if tables.borrow().math_boundaries_ready {
            return;
        }
        let bytes = self.s.bytes();
        let hi = self.s.hi;
        let mut t = tables.borrow_mut();
        t.next_math_boundary.clear();
        t.next_math_boundary.resize(hi, u32::MAX);
        let mut k = 0usize;
        let mut backslashes = 0usize;
        while k < hi {
            match bytes[k] {
                b'\\' => backslashes += 1,
                b'$' | b'%' | b'{' => {
                    if (backslashes & 1) == 0
                        && let Ok(pos) = u32::try_from(k)
                    {
                        t.next_math_boundary[k] = pos;
                    }
                    backslashes = 0;
                }
                _ => backslashes = 0,
            }
            k += 1;
        }
        let mut next = u32::MAX;
        for slot in t.next_math_boundary.iter_mut().rev() {
            if *slot != u32::MAX {
                next = *slot;
            } else {
                *slot = next;
            }
        }
        crate::step(hi.saturating_mul(2));
        t.math_boundaries_ready = true;
    }

    fn next_math_boundary(&mut self, tables: &Rc<TablesCell>, from: usize) -> Option<usize> {
        let ready = tables.borrow().math_boundaries_ready;
        if ready {
            crate::step(1);
            let t = tables.borrow();
            let pos = *t.next_math_boundary.get(from)?;
            return (pos != u32::MAX).then_some(pos as usize);
        }
        self.find_in_buffer(Find::MathBoundary, from)
    }

    fn inline_math_end(&mut self, mut from: usize) -> Option<MathEnd> {
        let tables = Rc::clone(&self.ix.tables);
        let mut memo_points = Vec::new();
        let mut after_comment = false;
        let end = loop {
            let Some(at) = self.next_math_boundary(&tables, from) else {
                break None;
            };
            if self.s.byte(at) == Some(b'$') {
                break Some(MathEnd {
                    dollar: at,
                    after_comment: after_comment && at == from,
                });
            }
            if let Some(&end) = tables.borrow().math_comments.get(&at) {
                break end;
            }
            self.ensure_math_boundaries(&tables);
            memo_points.push(at);
            if self.s.byte(at) == Some(b'{') {
                let Some(end) = self.math_group_end(at) else {
                    break None;
                };
                after_comment = false;
                from = end + 1;
                continue;
            }
            let Some(newline) = self.find_in_buffer(Find::Char('\n'), at + 1) else {
                break None;
            };
            after_comment = true;
            from = newline + 1;
        };
        if !memo_points.is_empty() {
            tables
                .borrow_mut()
                .math_comments
                .extend(memo_points.into_iter().map(|at| (at, end)));
        }
        end
    }

    /// Finds the matching brace without rescanning nested groups.
    fn math_group_end(&mut self, start: usize) -> Option<usize> {
        let tables = Rc::clone(&self.ix.tables);
        if let Some(result) = tables.borrow().math_braces.get(&start) {
            return *result;
        }
        let mut opens = vec![start];
        let mut from = start + 1;
        while let Some(at) = self.find_in_buffer(Find::MathBrace, from) {
            from = at + 1;
            match self.s.byte(at) {
                Some(b'{') => opens.push(at),
                Some(b'}') => {
                    if let Some(open) = opens.pop() {
                        tables.borrow_mut().math_braces.insert(open, Some(at));
                    }
                    if opens.is_empty() {
                        return Some(at);
                    }
                }
                Some(b'%') => {
                    let Some(newline) = self.find_in_buffer(Find::Char('\n'), from) else {
                        break;
                    };
                    from = newline + 1;
                }
                _ => {}
            }
        }
        tables
            .borrow_mut()
            .math_braces
            .extend(opens.into_iter().map(|open| (open, None)));
        None
    }
}

/// Trims outer ASCII whitespace of a Markdown math span while keeping one
/// leading or trailing newline when outer whitespace held one, and keeping a
/// trailing space after a final `\` when no trailing newline follows.
pub fn trim_math(s: &str) -> Cow<'_, str> {
    let bytes = s.as_bytes();
    let is_ws = |b: u8| matches!(b, b' ' | b'\t' | b'\n');
    let first_ws = bytes.first().is_some_and(|&b| is_ws(b));
    let last_special = bytes.last().is_some_and(|&b| is_ws(b) || b == b'\\');
    if !first_ws && !last_special {
        return Cow::Borrowed(s);
    }
    let Some(start) = bytes.iter().position(|&b| !is_ws(b)) else {
        return if bytes.contains(&b'\n') {
            Cow::Borrowed("\n")
        } else {
            Cow::Borrowed("")
        };
    };
    let end = bytes
        .iter()
        .rposition(|&b| !is_ws(b))
        .map_or(start, |i| i + 1);
    let lead_nl = bytes.get(..start).is_some_and(|b| b.contains(&b'\n'));
    let trail_nl = bytes.get(end..).is_some_and(|b| b.contains(&b'\n'));
    let core = s.get(start..end).unwrap_or("");
    let trail_space = !trail_nl && core.ends_with('\\');
    if !lead_nl && !trail_nl && !trail_space {
        return Cow::Borrowed(core);
    }
    if !trail_space
        && start == usize::from(lead_nl)
        && end + usize::from(trail_nl) == bytes.len()
        && (!lead_nl || bytes.first() == Some(&b'\n'))
        && (!trail_nl || bytes.last() == Some(&b'\n'))
    {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(
        usize::from(lead_nl) + core.len() + usize::from(trail_nl || trail_space),
    );
    if lead_nl {
        out.push('\n');
    }
    out.push_str(core);
    if trail_nl {
        out.push('\n');
    } else if trail_space {
        out.push(' ');
    }
    Cow::Owned(out)
}

pub fn raw_content(raw: &str) -> Vec<Inline> {
    let bytes = raw.as_bytes();
    if !bytes.iter().any(|&b| matches!(b, b' ' | b'\n')) {
        return if raw.is_empty() {
            Vec::new()
        } else {
            vec![Inline::Str(Text::new(raw))]
        };
    }
    // Fast count of tokens (words + separators).
    let mut tokens = 0usize;
    let mut i = 0usize;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\n') {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && !matches!(bytes[i], b' ' | b'\n') {
            i += 1;
        }
        tokens += 1;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\n') {
            i += 1;
        }
        if i < bytes.len() {
            tokens += 1;
        }
    }
    let mut out = Vec::with_capacity(tokens);
    let mut i = 0usize;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\n') {
        i += 1;
    }
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && !matches!(bytes[i], b' ' | b'\n') {
            i += 1;
        }
        out.push(Inline::Str(Text::new(&raw[start..i])));
        let mut has_nl = false;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\n') {
            if bytes[i] == b'\n' {
                has_nl = true;
            }
            i += 1;
        }
        if i < bytes.len() {
            out.push(if has_nl {
                Inline::SoftBreak
            } else {
                Inline::Space
            });
        }
    }
    out
}

pub fn trim_inlines(mut xs: Vec<Inline>) -> Vec<Inline> {
    while matches!(xs.first(), Some(Inline::Space | Inline::SoftBreak)) {
        xs.remove(0);
    }
    while matches!(xs.last(), Some(Inline::Space | Inline::SoftBreak)) {
        xs.pop();
    }
    xs
}

fn is_east_asian(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11FF | 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x2FFFF)
}

/// Decodes the HTML character reference at the start of `s` and returns its text and byte length.
pub fn entity_at(s: &str) -> Option<(Text, usize)> {
    let rest = s.strip_prefix('&')?;
    let semi = rest.find(';')?;
    let name = rest.get(..semi)?;
    let text = if let Some(num) = name.strip_prefix('#') {
        let (digits, hex) = match num.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, true),
            None => (num, false),
        };
        let mut t = Text::default();
        t.push(weavon_core::shared::numeric_entity(digits, hex)?);
        t
    } else {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        let mut key = Text::with_capacity(name.len() + 1);
        key.push_str(name);
        key.push(';');
        Text::new(weavon_core::shared::named_entity(&key)?)
    };
    Some((text, semi + 2))
}

/// Decodes HTML character references in `s`, borrowing when no `&` appears.
pub fn decode_entities_cow(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('&') {
        return std::borrow::Cow::Borrowed(s);
    }
    std::borrow::Cow::Owned(decode_entities(s).into_string())
}

/// Decodes the HTML character references in a string.
pub fn decode_entities(s: &str) -> Text {
    if !s.contains('&') {
        return Text::new(s);
    }
    let mut out = Text::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(rest.get(..pos).unwrap_or(""));
        let tail = rest.get(pos..).unwrap_or("");
        if let Some((text, byte_len)) = entity_at(tail) {
            out.push_str(&text);
            rest = tail.get(byte_len..).unwrap_or("");
        } else {
            out.push('&');
            rest = tail.get(1..).unwrap_or("");
        }
    }
    out.push_str(rest);
    out
}

/// Removes backslashes before escaped ASCII punctuation, borrowing when no `\` appears.
pub fn unescape_cow(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('\\') {
        return std::borrow::Cow::Borrowed(s);
    }
    std::borrow::Cow::Owned(unescape(s).into_string())
}

/// Removes the backslash before each escaped ASCII punctuation character.
#[cfg_attr(
    not(any(test, feature = "test-hooks")),
    expect(
        unreachable_pub,
        reason = "only the `test-hooks` feature re-exports this function"
    )
)]
pub fn unescape(s: &str) -> Text {
    if !s.contains('\\') {
        return Text::new(s);
    }
    let mut out = Text::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&next) = chars.peek()
            && next.is_ascii_punctuation()
        {
            out.push_cold(next);
            chars.next();
            continue;
        }
        out.push_cold(c);
    }
    out
}

/// Merges adjacent `Str` inlines and white space, and removes white space at the ends.
pub fn normalize(xs: Vec<Inline>) -> Vec<Inline> {
    let mut out = join_white_space(xs);
    let lead = out
        .iter()
        .take_while(|x| matches!(x, Inline::Space | Inline::SoftBreak))
        .count();
    out.drain(..lead);
    while matches!(out.last(), Some(Inline::Space | Inline::SoftBreak)) {
        out.pop();
    }
    out
}

/// Merges adjacent `Str` inlines and runs of white space, as `normalize`
/// does, without trimming the ends. The merge works in place.
pub(super) fn join_white_space(mut xs: Vec<Inline>) -> Vec<Inline> {
    join_in_place(&mut xs, None);
    // The document keeps the list, so it gives back the capacity that the
    // parse and the merge left empty. A shrink in place of a small list can
    // keep its block of memory, so a small list is a copy.
    if xs.capacity() > xs.len() {
        if xs.len() > 512 {
            xs.shrink_to_fit();
        } else {
            let mut exact = Vec::with_capacity(xs.len());
            exact.extend(xs);
            return exact;
        }
    }
    xs
}

/// Returns a non-zero merge class for inline variants that Pandoc's `Inlines`
/// monoid merges when adjacent.
#[inline]
pub(crate) fn inline_merge_kind(item: &Inline) -> u8 {
    match item {
        Inline::Str(_) => 1,
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => 2,
        Inline::Emph(_) => 3,
        Inline::Strong(_) => 4,
        Inline::Underline(_) => 5,
        Inline::Strikeout(_) => 6,
        Inline::Superscript(_) => 7,
        Inline::Subscript(_) => 8,
        _ => 0,
    }
}

/// Merges adjacent `Str` inlines, runs of white space, and adjacent matching
/// formatting wrappers (`Emph`, `Strong`, `Underline`, `Strikeout`,
/// `Superscript`, `Subscript`) in place. Returns `true` when merging two `Str`
/// items could have formed a new abbreviation ending.
pub(super) fn join_in_place(xs: &mut Vec<Inline>, ends: Option<&AbbreviationEnds>) -> bool {
    crate::step(xs.len());
    // Fast scan: if no empty `Str`, no adjacent `Str`s, no adjacent
    // whitespace items, and no adjacent matching formatting wrappers exist,
    // nothing needs merging.
    let mut needs_work = false;
    let mut prev_kind = 0u8;
    for item in xs.iter() {
        let kind = inline_merge_kind(item);
        if (kind == 1 && matches!(item, Inline::Str(s) if s.is_empty()))
            || (kind != 0 && kind == prev_kind)
        {
            needs_work = true;
            break;
        }
        prev_kind = kind;
    }
    if !needs_work {
        return false;
    }
    let mut joined_str_abbrev = false;
    // `dedup_by` gives each element with the last element that it keeps.
    xs.dedup_by(|next, last| {
        let merged = merge_adjacent(last, next);
        if merged
            && let Some(ends) = ends
            && let Inline::Str(a) = last
            && (!ends.is_only_dot()
                || (a.as_bytes().last() == Some(&b'.') && ends.contains(abbrev_tail(a))))
        {
            joined_str_abbrev = true;
        }
        merged
    });
    // Only the first element can be an empty `Str`, because `dedup_by`
    // keeps the first element. A `Str` after it merges into it.
    if matches!(xs.first(), Some(Inline::Str(a)) if a.is_empty()) {
        xs.remove(0);
    }
    joined_str_abbrev
}

fn merge_adjacent(last: &mut Inline, next: &mut Inline) -> bool {
    match (last, next) {
        (Inline::Str(a), Inline::Str(b)) => {
            a.push_str(b);
            true
        }
        (Inline::Emph(a), Inline::Emph(b))
        | (Inline::Strong(a), Inline::Strong(b))
        | (Inline::Underline(a), Inline::Underline(b))
        | (Inline::Strikeout(a), Inline::Strikeout(b))
        | (Inline::Superscript(a), Inline::Superscript(b))
        | (Inline::Subscript(a), Inline::Subscript(b)) => {
            a.append(b);
            true
        }
        (last @ Inline::Space, x @ (Inline::SoftBreak | Inline::LineBreak))
        | (last @ Inline::SoftBreak, x @ Inline::LineBreak) => {
            std::mem::swap(last, x);
            true
        }
        (Inline::Space, Inline::Space)
        | (Inline::SoftBreak | Inline::LineBreak, Inline::Space)
        | (Inline::SoftBreak | Inline::LineBreak, Inline::SoftBreak) => true,
        (_, Inline::Str(b)) => b.is_empty(),
        _ => false,
    }
}

/// Tells whether the text of a raw HTML element is one comment. Only such
/// an element goes away with `--strip-comments` (oracle: the comment in
/// `<pre><!-- c --></pre>` stays).
pub fn is_one_comment(text: &str) -> bool {
    text.trim_matches(SPACE)
        .strip_prefix("<!--")
        .and_then(|rest| rest.find("-->").map(|end| end + 3 == rest.len()))
        .unwrap_or(false)
}

/// Tells whether a block is a raw HTML element that is one comment.
pub fn is_comment_block(block: &Block) -> bool {
    matches!(block, Block::RawBlock(b) if b.0.as_str() == FormatId::Html && is_one_comment(&b.1))
}

/// Removes each raw HTML element that is one comment from `xs` and from the
/// inline lists in it (`--strip-comments`). The white space around a removed
/// comment joins: a line break takes a soft break and a space, and a soft
/// break takes a space (oracle: `a <!-- c --> b`, `baz<!-- bim -->boop`).
/// The blocks of a note are stripped when the note is read.
pub(super) fn drain_merged(xs: &mut Vec<Inline>, mark: usize) -> Vec<Inline> {
    if xs.len() == mark + 1
        && let Some(item) = xs.pop()
    {
        return match item {
            Inline::Str(ref s) if s.is_empty() => Vec::new(),
            other => vec![other],
        };
    }
    let mut write = mark;
    let mut read = mark;
    while read < xs.len() {
        if matches!(&xs[read], Inline::Str(b) if b.is_empty()) {
            read += 1;
            continue;
        }
        if write > mark {
            let (head, tail) = xs.split_at_mut(read);
            if merge_adjacent(&mut head[write - 1], &mut tail[0]) {
                read += 1;
                continue;
            }
        }
        if write != read {
            xs.swap(write, read);
        }
        write += 1;
        read += 1;
    }
    xs.truncate(write);
    let len = write - mark;
    let mut out = Vec::with_capacity(len);
    if mark == 0 {
        out.append(xs);
    } else {
        out.extend(xs.drain(mark..));
    }
    out
}

/// Merges adjacent `Str` inlines, white space, and matching formatting
/// wrappers, without trimming the ends.
pub fn merge(mut xs: Vec<Inline>) -> Vec<Inline> {
    join_in_place(&mut xs, None);
    xs
}

/// Returns the trailing abbreviation candidate word of `s` (alphanumeric or `.`).
#[inline]
pub fn abbrev_tail(s: &str) -> &str {
    if s.is_ascii() {
        let bytes = s.as_bytes();
        let mut start = bytes.len();
        while start > 0 {
            let b = bytes[start - 1];
            if b.is_ascii_alphanumeric() || b == b'.' {
                start -= 1;
            } else {
                break;
            }
        }
        s.get(start..).unwrap_or(s)
    } else {
        s.rsplit(|c: char| !c.is_alphanumeric() && c != '.')
            .next()
            .unwrap_or(s)
    }
}

/// The last characters of the abbreviations and a filter for their words, so
/// that most words need no lookup.
pub struct AbbreviationEnds {
    ends: Vec<char>,
    ascii: [bool; 128],
    first_ascii: [bool; 128],
    bloom: [u64; 16],
    max_len: usize,
    all: Abbreviations,
    /// The empty text is an abbreviation.
    empty: bool,
    /// True when `b'.'` is the sole ending character of all abbreviations.
    pub only_dot: bool,
}

#[inline]
fn abbrev_bloom_hash(bytes: &[u8]) -> u64 {
    let mut h = (bytes.len() as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    for &b in bytes {
        h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    h ^ (h >> 32)
}

impl AbbreviationEnds {
    pub fn new(abbreviations: &Abbreviations) -> Self {
        let mut result = AbbreviationEnds {
            ends: Vec::new(),
            ascii: [false; 128],
            first_ascii: [false; 128],
            bloom: [0u64; 16],
            max_len: 0,
            all: abbreviations.clone(),
            empty: false,
            only_dot: false,
        };
        for abbreviation in abbreviations.iter() {
            if abbreviation.len() > result.max_len {
                result.max_len = abbreviation.len();
            }
            if let Some(&first) = abbreviation.as_bytes().first()
                && first < 128
            {
                result.first_ascii[usize::from(first)] = true;
            }
            let h = abbrev_bloom_hash(abbreviation.as_bytes());
            let b1 = (h as usize) & 1023;
            let b2 = ((h >> 10) as usize) & 1023;
            result.bloom[b1 >> 6] |= 1u64 << (b1 & 63);
            result.bloom[b2 >> 6] |= 1u64 << (b2 & 63);
            match abbreviation.chars().next_back() {
                Some(c) if c.is_ascii() => result.ascii[c as usize] = true,
                Some(c) => result.ends.push(c),
                None => result.empty = true,
            }
        }
        weavon_ast::SortCold::sort_cold(result.ends.as_mut_slice());
        result.ends.dedup();
        result.only_dot = !result.empty
            && result.ends.is_empty()
            && result
                .ascii
                .iter()
                .enumerate()
                .all(|(i, &v)| v == (i == usize::from(b'.')));
        result
    }

    #[inline(always)]
    pub fn is_only_dot(&self) -> bool {
        self.only_dot
    }

    #[inline]
    pub fn may_end_ascii(&self, b: u8) -> bool {
        if b.is_ascii_alphanumeric() || b == b'.' {
            self.ascii[usize::from(b)]
        } else {
            self.empty
        }
    }

    #[inline]
    pub fn has_empty(&self) -> bool {
        self.empty
    }

    #[inline]
    pub fn contains(&self, word: &str) -> bool {
        if word.len() > self.max_len {
            return false;
        }
        let bytes = word.as_bytes();
        if let Some(&first) = bytes.first()
            && first < 128
            && !self.first_ascii[usize::from(first)]
        {
            return false;
        }
        let h = abbrev_bloom_hash(bytes);
        let b1 = (h as usize) & 1023;
        let b2 = ((h >> 10) as usize) & 1023;
        if (self.bloom[b1 >> 6] & (1u64 << (b1 & 63))) == 0
            || (self.bloom[b2 >> 6] & (1u64 << (b2 & 63))) == 0
        {
            return false;
        }
        self.all.contains(word)
    }

    /// Tells whether the last word of `s`, as `join_abbreviations` takes it,
    /// can be an abbreviation. The word is empty when `s` ends with another
    /// character than a letter, a digit or a period.
    #[inline]
    pub fn may_end(&self, s: &str) -> bool {
        let Some(&last) = s.as_bytes().last() else {
            return self.empty;
        };
        if last < 128 {
            self.may_end_ascii(last)
        } else {
            match s.chars().next_back() {
                Some(c) if c.is_alphanumeric() => self.ends.contains(&c),
                _ => self.empty,
            }
        }
    }
}

#[cfg(test)]
mod trim_math_tests {
    use super::trim_math;
    use std::borrow::Cow;

    #[test]
    fn normalizes_outer_whitespace_and_trailing_backslash() {
        for (input, expected) in [
            ("x+y", "x+y"),
            (" x+y ", "x+y"),
            ("\tx+y\t", "x+y"),
            ("\nx+y\n", "\nx+y\n"),
            (" \n  x+y  \n ", "\nx+y\n"),
            ("\n x", "\nx"),
            ("x \n ", "x\n"),
            (" \n ", "\n"),
            ("  ", ""),
            ("a\\\\", "a\\\\ "),
            ("a\\\\  ", "a\\\\ "),
            ("a\\\\ \n", "a\\\\\n"),
            ("a\\ ", "a\\ "),
            ("a\\ \n", "a\\\n"),
            ("\u{a0}x\u{a0}", "\u{a0}x\u{a0}"),
        ] {
            assert_eq!(trim_math(input).as_ref(), expected, "{input:?}");
        }
        assert!(matches!(trim_math("x+y"), Cow::Borrowed("x+y")));
        assert!(matches!(trim_math(" x+y "), Cow::Borrowed("x+y")));
        assert!(matches!(trim_math("\nx+y\n"), Cow::Borrowed("\nx+y\n")));
    }
}

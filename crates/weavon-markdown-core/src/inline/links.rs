use super::*;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;

mod citations;

pub use citations::CiteGroup;

/// The source ranges of a link target in parentheses.
struct LinkTarget {
    url: Range<usize>,
    /// The URL is in `<` and `>`.
    angled: bool,
    title: Option<Range<usize>>,
    end: usize,
}

/// The longest text in parentheses that a direct scan reads.
const SHORT_TARGET: usize = 128;

impl Inl<'_, '_> {
    /// Returns the `)` that matches the `(` at `open`. One pass with a stack
    /// matches all parentheses of the text; escaped ones do not count.
    pub fn paren_close(&mut self, open: usize) -> Option<usize> {
        if !self.ix.tables.borrow().parens_ready {
            // Fast bounded scan for common short parenthesized destinations
            // before allocating and filling the full `parens` table.
            if self.s.byte(open) == Some(b'(') && !self.escaped(open) {
                let bytes = self.s.bytes();
                let hi = self.s.hi;
                let limit = (open + 1 + SHORT_TARGET).min(hi);
                let mut k = open + 1;
                let mut depth = 0usize;
                let mut clean = true;
                while k < limit {
                    match bytes.copy_at(k) {
                        b'\\' => {
                            clean = false;
                            break;
                        }
                        b'(' => depth += 1,
                        b')' => {
                            if depth == 0 {
                                return Some(k);
                            }
                            depth -= 1;
                        }
                        _ => {}
                    }
                    k += 1;
                }
                if clean && limit == hi {
                    return None;
                }
            }
            self.widened(Self::fill_paren_matches);
        }
        let close = *self.ix.tables.borrow().parens.get(open)?;
        self.inside(close)
    }

    fn fill_paren_matches(&mut self) {
        let mut tables = self.ix.tables.borrow_mut();
        let Tables {
            parens, pair_stack, ..
        } = &mut *tables;
        parens.clear();
        parens.resize(self.s.len(), u32::MAX);
        pair_stack.clear();
        let bytes = self.s.bytes();
        let hi = self.s.hi;
        let mut k = 0;
        while k < hi {
            crate::step(1);
            match bytes.copy_at(k) {
                b'\\' => {
                    k = self.s.next_pos(k + 1);
                    continue;
                }
                b'(' => pair_stack.push(k),
                b')' => {
                    if let Some(o) = pair_stack.pop()
                        && let Some(slot) = parens.get_mut(o)
                    {
                        *slot = u32::try_from(k).unwrap_or(u32::MAX);
                    }
                }
                _ => {}
            }
            k += 1;
        }
        tables.parens_ready = true;
    }

    /// Returns `true` when an odd number of backslashes comes before `k`.
    pub fn escaped(&self, k: usize) -> bool {
        let mut n = 0;
        while k > n && self.s.byte(k - n - 1) == Some(b'\\') {
            n += 1;
        }
        n % 2 == 1
    }

    /// Parses the window `range` as the text of a bracket that is no link,
    /// and appends it to `out` with the brackets around it. A list for each
    /// bracket would copy the text of nested brackets at each level.
    pub fn bracket_text(&mut self, range: Range<usize>, out: &mut Vec<Inline>) {
        out.push(Inline::Str("[".into()));
        let window = self.window(range);
        let ix = self.shared_index();
        let mut inner = Inl::new(&mut *self.p, window, ix, false, self.depth);
        inner.window = Window::Content;
        *out = inner.seq_into_tracked(std::mem::take(out)).0;
        inner.recycle_buffers();
        out.push(Inline::Str("]".into()));
    }

    /// After `![` that makes no image, parses the label at `open` once
    /// more only for its note numbers: each citation group, inline note and
    /// note reference in it takes one, as in Pandoc (oracle: `Wow![@a]` and
    /// `![^[n]]` give a later citation the note number 2 and 3). The parse
    /// copies no note and defines no macro, and a budget of the reader keeps
    /// the time linear.
    pub fn count_label_notes(&mut self, open: usize) {
        if !self.ext(Extension::Citations) {
            return;
        }
        let Some(close) = self.matching_bracket(open) else {
            return;
        };
        let has_at_or_caret = if close - open <= 128 {
            self.slice(open + 1, close)
                .as_bytes()
                .iter()
                .any(|&b| b == b'@' || b == b'^')
        } else {
            let before_close = |found: Option<usize>| found.is_some_and(|at| at < close);
            before_close(self.find(Find::Char('@'), open + 1))
                || before_close(self.find(Find::Char('^'), open + 1))
        };
        if !has_at_or_caret {
            return;
        }
        if close - open > self.p.label_budget {
            self.p.doubt();
            return;
        }
        self.p.label_budget -= close - open;
        let window = self.window(open + 1..close);
        let ix = self.shared_index();
        let depth = self.depth;
        let note_number = self.p.count_only(|p| {
            let mut inner = Inl::new(p, window, ix, false, depth);
            inner.window = Window::Content;
            let _ = inner.seq();
            let n = inner.p.note_number;
            inner.recycle_buffers();
            n
        });
        self.p.note_number = note_number;
    }

    pub fn note(&mut self, blocks: Vec<Block>) -> Inline {
        self.p.note_number += 1;
        // Oracle probes: an inline note in the text of a referenced note
        // takes no number (`[^1] [@c]` with `[^1]: n ^[m]` gives 2).
        let number = self.p.note_number;
        let saved_depth = self.p.depth;
        self.p.depth = self.depth;
        let saved = std::mem::replace(&mut self.p.in_note, true);
        let blocks = self.p.resolve_blocks(blocks);
        self.p.in_note = saved;
        self.p.depth = saved_depth;
        self.p.note_number = number;
        Inline::Note(blocks)
    }

    fn make_link(
        &mut self,
        image: bool,
        label: Range<usize>,
        target: Target,
        attr: Attr,
    ) -> Inline {
        if image {
            let alt = self.sub_window(label, false, Window::Label);
            Inline::image(attr, alt, target)
        } else {
            let text = self.sub_window(label, true, Window::Label);
            Inline::link(attr, text, target)
        }
    }

    pub fn inline_link(
        &mut self,
        image: bool,
        open: usize,
        close: usize,
        out: &mut Vec<Inline>,
    ) -> bool {
        if self.in_link && !image {
            return false;
        }
        let Some(target) = self.link_target(close) else {
            return false;
        };
        self.i = target.end;
        let raw = self.slice(target.url.start, target.url.end);
        let raw_trimmed = if !target.angled {
            let bytes = raw.as_bytes();
            let mut end = bytes.len();
            while end > 0 && matches!(bytes[end - 1], b' ' | b'\t' | b'\n' | b'\r') {
                end -= 1;
            }
            if end < bytes.len() && (end == 0 || bytes[end - 1] != b'\\') {
                raw.at(..end)
            } else {
                raw
            }
        } else {
            raw
        };
        let url = if raw_trimmed.bytes().any(is_special_in_url) {
            let spaced = if target.angled {
                Cow::Borrowed(raw_trimmed)
            } else {
                Cow::Owned(single_spaces(raw_trimmed))
            };
            let spaced = if spaced.contains(['\n', '\u{a0}']) {
                Cow::Owned(spaced.replace(['\n', '\u{a0}'], " "))
            } else {
                spaced
            };
            let unescaped = unescape_cow(&spaced);
            text_from(escape_uri_cow(&decode_entities_cow(&unescaped)).as_ref())
        } else {
            Text::new(raw_trimmed)
        };
        let title = target
            .title
            .map(|title| link_title(self.slice(title.start, title.end)))
            .unwrap_or_default();
        let attr = self
            .trailing_attr(Extension::LinkAttributes)
            .unwrap_or_default();
        let target = Target::new(self.p.rebase_inline_target(url), title);
        // In Pandoc, the text of an inline link does not advance the note
        // number and does not mark a note as used.
        let note_number = self.p.note_number;
        let used_notes = self.p.used_notes.len();
        let link = self.make_link(image, open + 1..close, target, attr);
        if !image {
            self.p.note_number = note_number;
            self.p.used_notes.truncate(used_notes);
        }
        out.push(link);
        true
    }

    pub fn reference_link(
        &mut self,
        image: bool,
        open: usize,
        close: usize,
        out: &mut Vec<Inline>,
    ) -> bool {
        if self.in_link && !image {
            return false;
        }
        let mut key_range = open + 1..close;
        let mut explicit = false;
        let mut k = close + 1;
        if let Some((start, end)) = self.second_label(close) {
            if end > start + 1 {
                key_range = start + 1..end;
            }
            explicit = true;
            k = end + 1;
        }
        if !explicit && !self.ext(Extension::ShortcutReferenceLinks) {
            return false;
        }
        // Single-pass length + ASCII normalization check (avoids double scan
        // and prevents nested brackets from copying oversized labels).
        let known = self.p.known();
        let slice = self.s.slice(key_range.clone()).unwrap_or("");
        let bytes = slice.as_bytes();
        if let Some(&first) = bytes.first()
            && first > b' '
            && first < 128
            && !known.may_have_ref_starting_ascii(first.to_ascii_lowercase())
        {
            return false;
        }
        let longest = known.longest_key;
        let mut already_normal =
            !bytes.is_empty() && bytes[0] > b' ' && bytes[bytes.len() - 1] > b' ';
        let mut non_ws = 0usize;
        let mut prev_space = false;
        let mut saw_non_ascii = false;
        for &b in bytes {
            crate::step(1);
            if b >= 0x80 {
                saw_non_ascii = true;
                already_normal = false;
                break;
            }
            if b > b' ' {
                non_ws += 1;
                if non_ws > longest {
                    return false;
                }
                if b.is_ascii_uppercase() {
                    already_normal = false;
                }
                prev_space = false;
            } else if b == b' ' {
                if prev_space {
                    already_normal = false;
                }
                prev_space = true;
            } else {
                already_normal = false;
                if !is_ascii_unicode_whitespace(b) {
                    non_ws += 1;
                    if non_ws > longest {
                        return false;
                    }
                }
                prev_space = false;
            }
        }
        if saw_non_ascii && !self.may_be_key(key_range.clone()) {
            return false;
        }
        crate::step(bytes.len());
        let mut key_buf = if already_normal {
            None
        } else {
            let mut key = std::mem::take(&mut self.p.scratch);
            crate::block::normalize_key_into(slice, &mut key);
            Some(key)
        };
        let key_str = match &key_buf {
            Some(key) => key.as_str(),
            None => slice,
        };
        let found = if let Some((target, attr)) = self.p.known().refs.get(key_str) {
            let attr_opt = (!attr.is_empty()).then(|| attr.clone());
            Some((target.clone(), attr_opt))
        } else {
            self.p
                .known()
                .header_ref(key_str)
                .map(|target| (target.clone(), None))
        };
        let Some((target, attr)) = found else {
            if let Some(key) = key_buf.take() {
                self.p.scratch = key;
            }
            return false;
        };
        let mut bytes = target.url.len().saturating_add(target.title.len()) as u64;
        if let Some(attr) = &attr {
            bytes = bytes.saturating_add(attr.id.len() as u64);
            for class in &attr.classes {
                bytes = bytes.saturating_add(class.len() as u64);
            }
            for (ak, av) in &attr.attributes {
                bytes = bytes
                    .saturating_add(ak.len() as u64)
                    .saturating_add(av.len() as u64);
            }
        }
        let mut attr = attr.unwrap_or_default();
        if let Some(key) = key_buf {
            self.p.scratch = key;
        }
        if !self.p.charge_expansion(bytes) {
            self.i = k;
            return true;
        }
        self.i = k;
        if let Some(mut local) = self.trailing_attr(Extension::LinkAttributes) {
            if !local.id.is_empty() {
                attr.id = local.id;
            }
            local.classes.append(&mut attr.classes);
            attr.classes = local.classes;
            attr.attributes
                .retain(|(key, _)| !local.attributes.iter().any(|(other, _)| key == other));
            attr.attributes.append(&mut local.attributes);
        }
        let link = self.make_link(image, open + 1..close, target, attr);
        out.push(link);
        true
    }

    /// Tells whether the text of `range` can name a known reference: a key
    /// has at least as many characters as the label has outside white space.
    fn may_be_key(&self, range: Range<usize>) -> bool {
        let longest = self.p.known().longest_key;
        let mut count = 0;
        for c in self.s.slice(range).unwrap_or("").chars() {
            crate::step(1);
            if !c.is_whitespace() {
                count += 1;
                if count > longest {
                    return false;
                }
            }
        }
        true
    }

    /// Returns the brackets of the label of a reference link after the
    /// text that ends at `close`: `[text][label]`, or with spaced reference
    /// links `[text] [label]` and one line break at most.
    pub fn second_label(&mut self, close: usize) -> Option<(usize, usize)> {
        let mut k = close + 1;
        if self.ext(Extension::SpacedReferenceLinks) {
            let mut j = k;
            let mut newlines = 0;
            while matches!(self.s.byte(j), Some(b' ' | b'\n')) {
                if self.s.byte(j) == Some(b'\n') {
                    newlines += 1;
                }
                j += 1;
            }
            if newlines <= 1 && self.s.byte(j) == Some(b'[') && j > k {
                k = j;
            }
        }
        if self.s.byte(k) != Some(b'[') {
            return None;
        }
        let end = if !self.ix.tables.borrow().brackets_ready
            && let Some(c) = self.fast_simple_bracket_close(k)
        {
            c
        } else {
            self.matching_bracket(k)?
        };
        Some((k, end))
    }
}

impl Inl<'_, '_> {
    /// Finds the target of a link after its text, which ends at `close`. The
    /// tables of the text keep each long search, so that many brackets before
    /// one target stay linear.
    fn link_target(&mut self, close: usize) -> Option<LinkTarget> {
        if !self.p.can_read() {
            return None;
        }
        let open = close + 1;
        let mut start = open + 1;
        let paren = if self.s.byte(start) == Some(b'<') {
            None
        } else {
            Some(self.paren_close(open)?)
        };
        while let Some(c) = self.s.char_at(start).filter(|c| c.is_whitespace()) {
            start += c.len_utf8();
        }
        let angled = self.s.byte(start) == Some(b'<');
        let (url, next) = if angled {
            start += 1;
            let end = self.find(Find::Char('>'), start)?;
            if self
                .find(Find::Char('\n'), start)
                .is_some_and(|line| line < end)
            {
                return None;
            }
            (start..end, self.find(Find::NotSpace, end + 1)?)
        } else {
            let paren = paren?;
            let stop = if paren - close <= SHORT_TARGET {
                self.scan_find(Find::UrlStop, start + 1, paren)
            } else {
                self.find(Find::UrlStop, start + 1)
            };
            let stop = stop.map_or(paren, |stop| stop.min(paren));
            (start..stop, stop)
        };
        let (title, end) = match self.s.byte(next)? {
            b')' => (None, next),
            quote @ (b'"' | b'\'') => {
                let start = next + 1;
                let end = if let Some(p) = paren
                    && p - close <= SHORT_TARGET
                    && let Some(found) = self.scan_find(Find::TitleEnd(quote), start, p)
                {
                    found
                } else {
                    self.find(Find::TitleEnd(quote), start)?
                };
                let mut close_paren = end + 1;
                while matches!(self.s.byte(close_paren), Some(b' ' | b'\n')) {
                    close_paren += 1;
                }
                if self.s.byte(close_paren) != Some(b')') {
                    return None;
                }
                let is_space = |c: Option<char>| c.is_some_and(char::is_whitespace);
                if end > start
                    && (is_space(self.s.char_at(start))
                        || self.s.byte(end - 1) != Some(b'\n') && is_space(self.s.char_before(end)))
                {
                    return None;
                }
                (Some(start..end), close_paren)
            }
            _ => return None,
        };
        Some(LinkTarget {
            url,
            angled,
            title,
            end: end + 1,
        })
    }

    /// Tells whether the bracket at `close` belongs to a link, a reference
    /// link or a bracketed span, also when the reference has no definition.
    pub fn bracket_continues(&mut self, close: usize) -> bool {
        match self.s.byte(close + 1) {
            Some(b'(') => self.link_target(close).is_some(),
            Some(b'{') if self.ext(Extension::BracketedSpans) => self.attrs_at(close + 1).is_some(),
            Some(b'[') => self.second_label(close).is_some_and(|(open, _)| {
                self.s.byte(open + 1) != Some(b'^') || !self.ext(Extension::Footnotes)
            }),
            _ => false,
        }
    }
}

/// Tells whether a URL with this byte can differ from its source text.
fn is_special_in_url(b: u8) -> bool {
    b <= b' ' || b >= 0x7F || b"\\&<>|\"{}[]^`".contains(&b)
}

/// Replaces each run of white space in a URL with one space. White space
/// after a backslash stays, and white space at the end goes.
#[cold]
#[inline(never)]
fn single_spaces(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    let mut spaced = false;
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            spaced = true;
            continue;
        }
        if std::mem::take(&mut spaced) {
            out.push(' ');
        }
        out.push(c);
        if c == '\\' {
            out.extend(chars.next());
        }
    }
    out
}

fn link_title(raw: &str) -> Text {
    if !raw
        .bytes()
        .any(|b| matches!(b, b'\\' | b'\n' | b'&') || b >= 0x80)
    {
        return Text::new(raw);
    }
    let lines = title_lines(&raw.replace('\u{a0}', " "));
    text_from(&decode_entities_cow(&unescape_cow(&lines)))
}

pub fn bare_email_len(s: &str) -> Option<usize> {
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

pub fn is_email(s: &str) -> bool {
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

/// Joins the lines of a link title: a line break and the spaces around it
/// are one space.
fn title_lines(raw: &str) -> String {
    let mut parts = raw.split('\n');
    let mut out = parts.next().unwrap_or("").to_string();
    for part in parts {
        out.truncate_at(out.trim_end_matches(SPACE).len());
        let part = part.trim_start_matches(SPACE);
        if !part.is_empty() {
            out.push(' ');
            out.push_str(part);
        }
    }
    out
}

/// Matches `char::is_whitespace` for ASCII bytes (including U+000B vertical tab).
#[inline]
fn is_ascii_unicode_whitespace(b: u8) -> bool {
    b == b' ' || (0x09..=0x0D).contains(&b)
}

/// Returns `(byte_len, is_email)` for an automatic link `<...>` at the start of `s`.
pub(super) fn autolink_info(
    s: &str,
    html_tag_len: fn(&str) -> Option<usize>,
) -> Option<(usize, bool)> {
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

/// Returns the byte length of an automatic link `<...>` at the start of `s`.
pub fn autolink_len(s: &str, html_tag_len: fn(&str) -> Option<usize>) -> Option<usize> {
    autolink_info(s, html_tag_len).map(|(len, _)| len)
}

use weavon_ast::{Attr, Format, Inline, Target, Text};
use weavon_core::shared::{IntoText, text_from};

use super::emphasis::{Delim, delim_spec};
use super::links::{CharClass, classify};
use super::tape::{Event, Gap, Piece, offset};
use super::{Parser, is_word_char};
use crate::scan::{
    is_ascii_punct, scan_email_autolink, scan_entity, scan_html_tag, scan_uri_autolink,
};
use weavon_commonmark_cold::cold_helpers::{
    format_dashes, scan_emoji_at, scan_math_span, scan_raw_attribute,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    Plain,
    Space,
    LineEnd,
    OtherSpace,
    Ellipsis,
    Dashes,
    BeforeLink,
    Markup,
}

const HIGH: u64 = 0x8080_8080_8080_8080;

#[inline]
fn non_letter_bits(bytes: u64) -> u64 {
    const LOWER: u64 = 0x2020_2020_2020_2020;
    const FROM_A: u64 = 0x1f1f_1f1f_1f1f_1f1f;
    const AFTER_Z: u64 = 0x0505_0505_0505_0505;
    let low = (bytes | LOWER) & !HIGH;
    (!(low + FROM_A) | (low + AFTER_Z) | bytes) & HIGH
}

fn may_start_link(s: &[u8], pos: usize) -> bool {
    matches!(s.get(pos..pos + 3), Some(b"www" | b"htt" | b"ftp"))
}

pub(super) fn may_have_email(s: &[u8]) -> bool {
    let part = |b: u8| b.is_ascii_alphanumeric() || b >= 0x80 || matches!(b, b'-' | b'_');
    s.windows(3)
        .any(|w| w[1] == b'@' && (part(w[0]) || matches!(w[0], b'.' | b'+')) && part(w[2]))
}

impl<'a, 'e> Parser<'a, 'e> {
    pub(super) fn scan(&mut self) {
        if self.positions.is_some() || self.may_have_emails {
            self.scan_tokens();
        } else {
            self.scan_words();
        }
        self.token_start = self.pos;
        if self.text_start < self.pos {
            self.push_text(self.text_start, self.pos);
        }
    }

    fn scan_words(&mut self) {
        while self.pos < self.s.len() {
            if self.may_have_links && may_start_link(self.s, self.pos) {
                self.token_start = self.pos;
                if self.parse_bare_autolink() {
                    self.text_start = self.pos;
                    continue;
                }
            }
            if self.scan_to_markup() {
                self.token_start = self.pos;
                if self.parse_one(self.peek()) {
                    self.text_start = self.pos;
                } else if self.pos == self.token_start {
                    self.pos += 1;
                }
            }
        }
    }

    fn scan_to_markup(&mut self) -> bool {
        let s = self.s;
        let class = &self.env.config.class;
        let no_links = if self.may_have_links { 0 } else { HIGH };
        let mut word = self.text_start;
        let mut pos = self.pos;
        while pos < s.len() {
            crate::steps::add(8);
            let mut chunk = [b'a'; 8];
            match s.get(pos..).and_then(|rest| rest.first_chunk::<8>()) {
                Some(bytes) => chunk = *bytes,
                None => {
                    let rest = s.get(pos..).unwrap_or(&[]);
                    chunk[..rest.len()].copy_from_slice(rest);
                }
            }
            let bytes = u64::from_le_bytes(chunk);
            let inside_text = bytes & (bytes >> 8 | no_links) & HIGH;
            let mut stops = non_letter_bits(bytes) & !inside_text;
            while stops != 0 {
                let bit = stops.trailing_zeros() & 0x38;
                let byte = (bytes >> bit) as u8;
                let at = pos + (bit >> 3) as usize;
                stops &= stops - 1;
                let gap = match class[usize::from(byte)] {
                    Class::Plain => continue,
                    Class::Space if word < at => Gap::Space,
                    Class::Space
                        if matches!(
                            self.tape.events.last(),
                            Some(Event::Word {
                                gap: Gap::Space,
                                ..
                            })
                        ) =>
                    {
                        Gap::None
                    }
                    Class::LineEnd if word < at => Gap::SoftBreak,
                    Class::BeforeLink if !may_start_link(s, at + 1) => continue,
                    Class::BeforeLink => {
                        self.text_start = word;
                        self.pos = at + 1;
                        return false;
                    }
                    Class::Ellipsis
                        if s.get(at + 1) != Some(&b'.') || s.get(at + 2) != Some(&b'.') =>
                    {
                        continue;
                    }
                    Class::Dashes if s.get(at + 1) != Some(&b'-') => continue,
                    _ => {
                        self.text_start = word;
                        self.pos = at;
                        return true;
                    }
                };
                if gap != Gap::None {
                    self.tape.events.push(Event::Word {
                        gap,
                        start: offset(word),
                        end: offset(at),
                    });
                }
                word = at + 1;
                if self.may_have_links && may_start_link(s, word) {
                    self.text_start = word;
                    self.pos = word;
                    return false;
                }
            }
            pos += 8;
        }
        self.text_start = word;
        self.pos = s.len();
        false
    }

    /// An address can start at each word and at some other characters.
    fn scan_tokens(&mut self) {
        while self.pos < self.s.len() {
            crate::steps::add(1);
            self.token_start = self.pos;
            if self.parse_one(self.peek()) {
                self.text_start = self.pos;
                continue;
            }
            if self.pos == self.token_start {
                self.pos += self.char_at(self.pos).map_or(1, char::len_utf8);
            }
            let word = self.char_at(self.token_start).is_some_and(is_word_char);
            while self.pos < self.s.len()
                && !self.is_special(self.pos)
                && (self.positions.is_none()
                    || word && self.char_at(self.pos).is_some_and(is_word_char))
            {
                crate::steps::add(1);
                self.pos += self.char_at(self.pos).map_or(1, char::len_utf8);
            }
            if self.positions.is_some() {
                self.push_text(self.token_start, self.pos);
                self.text_start = self.pos;
            }
        }
    }

    fn is_special(&self, pos: usize) -> bool {
        match self.config().class[usize::from(self.byte(pos))] {
            Class::Plain | Class::BeforeLink => {
                self.may_have_links && {
                    let here = self.char_at(pos);
                    matches!(here, Some('.' | '-' | '+'))
                        || (here.is_some_and(is_word_char)
                            && !self.char_before(pos).is_some_and(is_word_char))
                }
            }
            _ => true,
        }
    }

    pub(super) fn flush(&mut self) {
        self.only_words = false;
        if self.text_start < self.token_start {
            self.push_text(self.text_start, self.token_start);
        }
        self.text_start = self.token_start;
    }

    pub(super) fn push_text(&mut self, start: usize, end: usize) {
        self.tape.events.push(Event::Word {
            gap: Gap::None,
            start: offset(start),
            end: offset(end),
        });
    }

    pub(super) fn push(&mut self, event: Event) {
        self.flush();
        self.tape.events.push(event);
    }

    fn push_made(&mut self, piece: Piece, depth: usize) {
        self.flush();
        self.tape
            .push_made(piece, depth, self.token_start..self.pos);
    }

    pub(super) fn push_inline(&mut self, inline: Inline) {
        self.push_made(Piece::One(inline), 1);
    }

    fn push_symbols(&mut self, symbols: Text) {
        if self.positions.is_some() {
            self.push_made(Piece::Text(symbols), 0);
            return;
        }
        for c in symbols.chars() {
            self.push(Event::Char(c));
        }
    }

    fn parse_one(&mut self, byte: u8) -> bool {
        match byte {
            b' ' | b'\n' | b'\t' | b'\r' => {
                self.white_space();
                true
            }
            b'\\' => self.parse_backslash(),
            b'`' => self.parse_backticks(),
            b'[' => self.parse_open_bracket(),
            b']' => self.close_bracket(),
            b'!' => {
                let wiki = self.config().wiki_after || self.config().wiki_before;
                if self.byte(self.pos + 1) != b'['
                    || (wiki && self.byte(self.pos + 2) == b'[')
                    || (self.config().footnotes && self.note_label_at(self.pos + 1).is_some())
                {
                    return false;
                }
                self.pos += 2;
                self.push_bracket(true);
                true
            }
            b'<' => self.parse_lt(),
            b'&' => {
                let Some((end, text)) = scan_entity(self.s, self.pos) else {
                    return false;
                };
                self.pos = end;
                self.push_made(Piece::Text(Text::from(text)), 0);
                true
            }
            b'_' if self.may_have_links && self.parse_bare_autolink() => true,
            b'*' | b'_' | b'~' | b'^' | b'\'' | b'"' => self.parse_delims(byte),
            b'.' if self.config().smart => {
                if self.s.get(self.pos..self.pos + 3) != Some(b"...") {
                    return false;
                }
                self.pos += 3;
                self.push_symbols("\u{2026}".into());
                true
            }
            b'-' if self.config().smart => self.parse_dashes(),
            b'$' => self.parse_math(),
            b':' if self.config().emoji && self.parse_emoji() => true,
            b'{' if self.config().attributes => {
                let Some((end, pairs)) = crate::attrs::parse_attributes(self.text, self.pos) else {
                    return false;
                };
                self.pos = end;
                self.flush();
                self.split_last_token();
                if !self.tape.events.is_empty() {
                    self.tape
                        .events
                        .push(Event::Attrs(offset(self.tape.attrs.len())));
                    self.tape.attrs.push(pairs);
                }
                true
            }
            _ => self.may_have_links && self.parse_bare_autolink(),
        }
    }

    /// Takes back the white space that `scan_to_markup` read with the last word.
    fn take_back_gap(&mut self) {
        if let Some(Event::Word { gap, end, .. }) = self.tape.events.last_mut()
            && *gap != Gap::None
        {
            *gap = Gap::None;
            self.pos = *end as usize;
        }
    }

    fn white_space(&mut self) {
        self.flush();
        self.take_back_gap();
        loop {
            let start = self.pos;
            let mut line_end = false;
            match self.peek() {
                b'\n' => {
                    self.pos += 1;
                    line_end = true;
                }
                b' ' | b'\t' if self.peek() == b' ' || self.positions.is_some() => {
                    while self.peek() == b' ' || self.positions.is_some() && self.peek() == b'\t' {
                        self.pos += 1;
                    }
                    if self.peek() == b'\n' {
                        self.pos += 1;
                        line_end = true;
                    }
                }
                b'\t' => self.pos += 1,
                b'\r' => {
                    self.pos += 1;
                    self.token_start = start;
                    self.text_start = start;
                    self.push_made(Piece::Text("\r".into()), 0);
                    continue;
                }
                _ => return,
            }
            self.token_start = start;
            self.text_start = start;
            if line_end && (self.pos - start > 2 || self.config().hard_line_breaks) {
                self.push_inline(Inline::LineBreak);
                continue;
            }
            self.push(Event::Gap {
                gap: if line_end { Gap::SoftBreak } else { Gap::Space },
                start: offset(start),
                end: offset(self.pos),
            });
        }
    }

    /// Splits the last token of the text into its own event, so that attributes apply to
    /// it only.
    fn split_last_token(&mut self) {
        let text = self.text;
        if self.positions.is_some() {
            return;
        }
        let Some(Event::Word { gap, start, end }) = self.tape.events.last_mut() else {
            return;
        };
        if *gap != Gap::None {
            let gap = std::mem::replace(gap, Gap::None);
            self.tape.events.push(Event::Gap {
                gap,
                start: 0,
                end: 0,
            });
            return;
        }
        let word = text.get(*start as usize..*end as usize).unwrap_or("");
        let kept = match word.chars().next_back() {
            Some(last) if is_word_char(last) => word.trim_end_matches(is_word_char).len(),
            Some(last) => word.len() - last.len_utf8(),
            None => 0,
        };
        if kept > 0 {
            let split = *start as usize + kept;
            let token_end = *end as usize;
            *end = offset(split);
            self.push_text(split, token_end);
        }
    }

    fn parse_backslash(&mut self) -> bool {
        let next = self.byte(self.pos + 1);
        if next == b'\n' {
            self.pos += 2;
            self.push_inline(Inline::LineBreak);
        } else if is_ascii_punct(next) {
            self.pos += 2;
            let mut s = Text::default();
            s.push(next as char);
            self.push_inline(Inline::Str(s));
        } else {
            return false;
        }
        true
    }

    fn backtick_closer(&mut self, len: usize, after: usize) -> Option<usize> {
        if self.backtick_runs.is_none() {
            // Fast bounded scan for common short code spans before allocating
            // and sorting the full paragraph backtick-run index.
            let s = self.s;
            let limit = (after + 128).min(s.len());
            let mut k = after;
            while k < limit {
                let Some(rel) = s[k..limit].iter().position(|&b| b == b'`') else {
                    crate::steps::add((limit - k) as u64);
                    break;
                };
                let start = k + rel;
                let mut end = start + 1;
                while end < s.len() && s[end] == b'`' {
                    end += 1;
                }
                crate::steps::add((end - k) as u64);
                if end - start == len {
                    return Some(start);
                }
                k = end;
            }
            if limit == s.len() {
                return None;
            }
            // The runs as (length, start), sorted: the runs of one length are
            // next to each other, in source order.
            let mut runs: Vec<(usize, usize)> = Vec::new();
            let mut p = 0;
            while p < self.s.len() {
                let Some(rel) = self.s[p..].iter().position(|&b| b == b'`') else {
                    crate::steps::add((self.s.len() - p) as u64);
                    break;
                };
                let start = p + rel;
                let mut end = start + 1;
                while end < self.s.len() && self.s[end] == b'`' {
                    end += 1;
                }
                crate::steps::add((end - p) as u64);
                runs.push((end - start, start));
                p = end;
            }
            weavon_ast::SortCold::sort_cold(runs.as_mut_slice());
            self.backtick_runs = Some(runs);
        }
        let runs = self.backtick_runs.as_ref()?;
        let index = runs.partition_point(|&run| run < (len, after));
        runs.get(index)
            .filter(|&&(run_len, _)| run_len == len)
            .map(|&(_, start)| start)
    }

    fn parse_backticks(&mut self) -> bool {
        let start = self.pos;
        while self.peek() == b'`' {
            self.pos += 1;
        }
        let len = self.pos - start;
        let Some(close) = self.backtick_closer(len, self.pos) else {
            if self.config().attributes {
                // Attributes take the whole run.
                let ticks = text_from(self.slice(start, self.pos));
                self.push_made(Piece::Text(ticks), 0);
                return true;
            }
            return false;
        };
        let raw = self.slice(self.pos, close);
        self.pos = close + len;
        if self.config().raw_attribute
            && let Some((end, format)) = scan_raw_attribute(self.text, self.pos)
        {
            self.pos = end;
            let raw = self.config().raw_text(&format, raw);
            self.push_inline(Inline::raw_inline(Format::new(format), raw));
            return true;
        }
        self.push_inline(Inline::code(Attr::default(), normalize_code(raw)));
        true
    }

    fn parse_lt(&mut self) -> bool {
        let start = self.pos;
        if let Some(end) = scan_uri_autolink(self.s, start + 1) {
            let url = self.slice(start + 1, end);
            let url_text = text_from(url);
            let target = Target::new(url_text.clone(), "");
            self.pos = end + 1;
            self.push_inline(Inline::link(
                Attr::default(),
                vec![Inline::Str(url_text)],
                target,
            ));
            return true;
        }
        if let Some(end) = scan_email_autolink(self.s, start + 1) {
            let email = self.slice(start + 1, end);
            let email_text = text_from(email);
            let mut url = Text::with_capacity(7 + email.len());
            url.push_str("mailto:");
            url.push_str(email);
            self.pos = end + 1;
            self.push_inline(Inline::link(
                Attr::default(),
                vec![Inline::Str(email_text)],
                Target::new(url, ""),
            ));
            return true;
        }
        if let Some(end) = scan_html_tag(self.s, start, &mut self.memo) {
            let raw = self.config().raw_text("html", self.slice(start, end));
            self.pos = end;
            self.push_inline(Inline::raw_inline(Format::new("html"), raw));
            return true;
        }
        false
    }

    fn parse_delims(&mut self, ch: u8) -> bool {
        let Some(spec) = delim_spec(self.config(), ch) else {
            return false;
        };
        let start = self.pos;
        while self.peek() == ch {
            self.pos += 1;
        }
        let count = self.pos - start;
        let before = classify(self.char_before(start));
        let after = classify(self.char_at(self.pos));
        let preceded_ws = before == CharClass::Space;
        let followed_ws = after == CharClass::Space;
        let preceded_punct = !spec.ignore_punct && before == CharClass::Symbol;
        let followed_punct = !spec.ignore_punct && !followed_ws && after != CharClass::Word;
        let left = !followed_ws && (!followed_punct || preceded_ws || preceded_punct);
        let right = !preceded_ws && (!preceded_punct || followed_ws || followed_punct);
        let can_open = left
            && (spec.intraword || !right || preceded_punct)
            && !(ch == b'\'' && self.bracket_end == Some(start));
        let can_close = right && (spec.intraword || !left || followed_punct);
        if !can_open && !can_close && !self.config().attributes && self.positions.is_none() {
            // The run is text, and no attributes can take it as a whole.
            if char::from(ch) == spec.unmatched {
                return false;
            }
            self.push_symbols(std::iter::repeat_n(spec.unmatched, count).collect());
            return true;
        }
        self.push(Event::Delim(offset(self.tape.delims.len())));
        self.tape.delims.push(Delim {
            ch,
            count,
            orig: count,
            can_open,
            can_close,
            spec,
            at: self.tape.events.len() - 1,
            start,
        });
        true
    }

    fn parse_dashes(&mut self) -> bool {
        let start = self.pos;
        while self.peek() == b'-' {
            self.pos += 1;
        }
        let n = self.pos - start;
        if n < 2 {
            self.pos = start;
            return false;
        }
        self.push_symbols(format_dashes(n).into());
        true
    }

    fn parse_math(&mut self) -> bool {
        if !self.config().math_dollars {
            return false;
        }
        let Some((end, kind, content)) =
            scan_math_span(self.text, self.pos, self.config().math_gfm)
        else {
            return false;
        };
        self.pos = end;
        self.push_inline(Inline::Math(kind, content));
        true
    }

    fn parse_emoji(&mut self) -> bool {
        let Some((end, alias, emoji)) = scan_emoji_at(self.text, self.pos) else {
            return false;
        };
        self.pos = end;
        self.push_inline(Inline::span(
            Attr::new(
                "",
                vec!["emoji".into()],
                vec![("data-emoji".into(), alias.into_text())],
            ),
            crate::builder::text(emoji),
        ));
        true
    }
}

/// Normalizes the content of a code span: line endings become spaces, and one
/// space is removed from each end when both ends have one.
fn normalize_code(raw: &str) -> weavon_ast::Text {
    if !raw.contains(['\n', '\r']) {
        let trimmed = if raw.len() >= 2
            && raw.starts_with(' ')
            && raw.ends_with(' ')
            && !raw.bytes().all(|b| b == b' ')
        {
            raw.get(1..raw.len() - 1).unwrap_or("")
        } else {
            raw
        };
        return text_from(trimmed);
    }
    let mut text = weavon_ast::Text::default();
    for c in raw.chars() {
        text.push(if c == '\n' || c == '\r' { ' ' } else { c });
    }
    if text.len() >= 2
        && text.starts_with(' ')
        && text.ends_with(' ')
        && !text.bytes().all(|b| b == b' ')
    {
        text_from(text.get(1..text.len() - 1).unwrap_or(""))
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_commonmark_cold::cold_helpers::strip_math_ticks;

    #[test]
    fn math_ticks() {
        assert_eq!(strip_math_ticks("``".into()), "``");
        assert_eq!(strip_math_ticks("``a`b``".into()), "a`b");
        assert_eq!(strip_math_ticks("` `".into()), " ");
        assert_eq!(strip_math_ticks("`a".into()), "`a");
    }

    #[test]
    fn code_normalization() {
        assert_eq!(normalize_code(" a "), "a");
        assert_eq!(normalize_code("  "), "  ");
        assert_eq!(normalize_code("a\nb"), "a b");
        assert_eq!(normalize_code(" a"), " a");
    }
}

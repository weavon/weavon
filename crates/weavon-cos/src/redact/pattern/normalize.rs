use crate::gather::Gather as _;
use std::collections::VecDeque;

use weavon_core::shared::{combining_class, is_nfc_quick, nfc};

use super::Pattern;
use crate::hyphen::should_dehyphenate_line_break;
use crate::redact::markup::MARKUP_DIVIDER;

const MAX_NFC_CLUSTER: usize = 64;

pub(super) enum Mapped {
    One(char),
    Many(&'static str),
}

pub(super) fn is_ignorable_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}'
    )
}

pub(super) fn is_ignored(c: char) -> bool {
    c.is_whitespace() || c == MARKUP_DIVIDER || is_ignorable_format(c)
}

fn map_shadow_equivalent(c: char) -> Option<Mapped> {
    match c {
        '\u{FB00}' => Some(Mapped::Many("ff")),
        '\u{FB01}' => Some(Mapped::Many("fi")),
        '\u{FB02}' => Some(Mapped::Many("fl")),
        '\u{FB03}' => Some(Mapped::Many("ffi")),
        '\u{FB04}' => Some(Mapped::Many("ffl")),
        '\u{FB05}' | '\u{FB06}' => Some(Mapped::Many("st")),
        '\u{0132}' => Some(Mapped::Many("IJ")),
        '\u{0133}' => Some(Mapped::Many("ij")),
        '\u{2018}' | '\u{2019}' | '\u{201B}' | '\u{02BC}' => Some(Mapped::One('\'')),
        '\u{201C}' | '\u{201D}' => Some(Mapped::One('"')),
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2212}' => Some(Mapped::One('-')),
        _ => None,
    }
}

pub(super) fn map_equivalent(c: char) -> Mapped {
    if let Some(mapped) = map_shadow_equivalent(c) {
        return mapped;
    }
    match c {
        '\u{FF01}'..='\u{FF5E}' => Mapped::One(char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c)),
        _ => Mapped::One(c),
    }
}

pub(super) fn push_case_folded(
    c: char,
    ignore_case: bool,
    out: &mut dyn FnMut(char) -> bool,
) -> bool {
    if !ignore_case {
        return out(c);
    }
    match c {
        '\0'..='\x7F' => out(c.to_ascii_lowercase()),
        '\u{00DF}' | '\u{1E9E}' => out('s') || out('s'),
        '\u{017F}' => out('s'),
        '\u{03C2}' => out('\u{03C3}'),
        '\u{00B5}' => out('\u{03BC}'),
        _ => c.to_lowercase().any(out),
    }
}

pub(super) fn language_escape_len(chars: &[(char, usize)], at: usize) -> Option<usize> {
    if chars.get(at).map(|&(c, _)| c) != Some('\u{001B}') {
        return None;
    }
    let mut len = 0;
    while len < 4 {
        match chars.get(at + 1 + len) {
            Some(&(c, _)) if c.is_ascii_alphabetic() => len += 1,
            _ => break,
        }
    }
    (len >= 2 && chars.get(at + 1 + len).map(|&(c, _)| c) == Some('\u{001B}')).then_some(len + 2)
}

fn line_break_after_hyphen(chars: &[(char, usize)], at: usize) -> Option<usize> {
    if !matches!(chars.get(at).map(|&(c, _)| c), Some('-' | '\u{2010}')) {
        return None;
    }
    let mut next = at + 1;
    while let Some(&(c, _)) = chars.get(next) {
        if matches!(c, ' ' | '\t') || is_ignorable_format(c) || c == MARKUP_DIVIDER {
            next += 1;
            continue;
        }
        if matches!(c, '\r' | '\n') {
            next += 1;
            if c == '\r' && chars.get(next).map(|&(ch, _)| ch) == Some('\n') {
                next += 1;
            }
            while let Some(&(ws, _)) = chars.get(next) {
                if matches!(ws, ' ' | '\t') || is_ignorable_format(ws) || ws == MARKUP_DIVIDER {
                    next += 1;
                } else {
                    break;
                }
            }
            return Some(next);
        }
        return None;
    }
    None
}

fn stem_before(chars: &[(char, usize)], at: usize) -> String {
    let mut rev = Vec::new();
    let mut i = at;
    while i > 0 && rev.len() < 64 {
        i -= 1;
        let c = chars[i].0;
        if is_ignorable_format(c) || c == MARKUP_DIVIDER {
            continue;
        }
        if c.is_whitespace() {
            break;
        }
        rev.push(c);
    }
    rev.into_iter().rev().collect()
}

fn word_from(chars: &[(char, usize)], start: usize) -> String {
    let mut word = String::new();
    let mut i = start;
    while let Some(&(c, _)) = chars.get(i) {
        if let Some(skip_len) = language_escape_len(chars, i) {
            i += skip_len;
            continue;
        }
        i += 1;
        if is_ignorable_format(c) || c == MARKUP_DIVIDER {
            continue;
        }
        if c.is_whitespace() || word.len() >= 64 {
            break;
        }
        word.push(c);
    }
    word
}

pub(super) fn is_text_line_end_hyphen(chars: &[(char, usize)], at: usize) -> bool {
    let Some(after_start) = line_break_after_hyphen(chars, at) else {
        return false;
    };
    let stem = stem_before(chars, at);
    let after = word_from(chars, after_start);
    should_dehyphenate_line_break(&stem, &after)
}

pub(super) fn push_folded(text: &str, ignore_case: bool, out: &mut Vec<char>) {
    let raw: Vec<(char, usize)> = text.chars().map(|c| (c, 0)).gather();
    let mut stage1 = String::with_capacity(text.len());
    let mut i = 0;
    while i < raw.len() {
        if let Some(skip_len) = language_escape_len(&raw, i) {
            i += skip_len;
            continue;
        }
        let c = raw[i].0;
        i += 1;
        if is_ignored(c) {
            continue;
        }
        match map_equivalent(c) {
            Mapped::One(mc) => stage1.push(mc),
            Mapped::Many(s) => stage1.push_str(s),
        }
    }
    let composed = nfc(&stage1);
    for c in composed.chars() {
        push_case_folded(c, ignore_case, &mut |fc| {
            out.push(fc);
            false
        });
    }
}

#[inline(never)]
pub(crate) fn canonical_shadow(text: &str) -> Vec<String> {
    let chars: Vec<(char, usize)> = text.chars().map(|c| (c, 0)).gather();
    let mut out = Vec::new();
    let mut run = String::new();
    let mut token = String::new();
    let mut token_changed = false;
    let flush =
        |out: &mut Vec<String>, run: &mut String, token: &mut String, changed: &mut bool| {
            if *changed && !token.is_empty() {
                if !run.is_empty() {
                    run.push(' ');
                }
                run.push_str(token);
            } else if !token.is_empty() && !run.is_empty() {
                out.push(std::mem::take(run));
            }
            token.clear();
            *changed = false;
        };
    let mut i = 0;
    while i < chars.len() {
        if let Some(skip_len) = language_escape_len(&chars, i) {
            i += skip_len;
            token_changed = true;
            continue;
        }
        let c = chars[i].0;
        if matches!(c, '\u{00AD}' | '\u{2060}') {
            i += 1;
            token_changed = true;
            continue;
        }
        if let Some(after_start) = line_break_after_hyphen(&chars, i)
            && should_dehyphenate_line_break(&token, &word_from(&chars, after_start))
        {
            i = after_start;
            token_changed = true;
            continue;
        }
        i += 1;
        if c.is_whitespace() {
            flush(&mut out, &mut run, &mut token, &mut token_changed);
            continue;
        }
        match map_shadow_equivalent(c) {
            Some(Mapped::One(mc)) => {
                token.push(mc);
                token_changed = true;
            }
            Some(Mapped::Many(s)) => {
                token.push_str(s);
                token_changed = true;
            }
            None => token.push(c),
        }
    }
    flush(&mut out, &mut run, &mut token, &mut token_changed);
    if !run.is_empty() {
        out.push(run);
    }
    out
}

struct PendingBreak {
    hyphen: char,
    stem: String,
    after: String,
}

struct CharMatcher<'p> {
    pattern: &'p Pattern,
    window: VecDeque<char>,
    dehyphen: Option<VecDeque<char>>,
    recent_word: String,
    pending_hyphen: Option<(char, String, bool)>,
    pending_break: Option<PendingBreak>,
    pending_starter: Option<char>,
    cluster: String,
    esc_len: usize,
    esc_buf: [char; 6],
    matched: bool,
}

fn push_window(window: &mut VecDeque<char>, pattern: &Pattern, c: char) -> bool {
    let len = pattern.chars.len();
    if window.len() == len {
        window.pop_front();
    }
    window.push_back(c);
    pattern.chars.last() == Some(&c) && window.iter().eq(&pattern.chars)
}

impl<'p> CharMatcher<'p> {
    #[inline(never)]
    fn new(pattern: &'p Pattern) -> Self {
        Self {
            pattern,
            window: VecDeque::with_capacity(pattern.chars.len()),
            dehyphen: None,
            recent_word: String::new(),
            pending_hyphen: None,
            pending_break: None,
            pending_starter: None,
            cluster: String::new(),
            esc_len: 0,
            esc_buf: ['\0'; 6],
            matched: false,
        }
    }

    fn push_recent(&mut self, c: char) {
        if self.recent_word.len() < 64 {
            self.recent_word.push(c);
        }
    }

    fn resolve_break(&mut self, pb: PendingBreak) -> bool {
        if should_dehyphenate_line_break(&pb.stem, &pb.after) {
            self.flush_nfc();
            if self.matched {
                return true;
            }
            if self.dehyphen.is_none() {
                self.dehyphen = Some(self.window.clone());
            }
            if push_case_folded(pb.hyphen, self.pattern.ignore_case, &mut |fc| {
                push_window(&mut self.window, self.pattern, fc)
            }) {
                self.matched = true;
                return true;
            }
        } else if self.feed_char(pb.hyphen) {
            return true;
        }
        self.recent_word.clear();
        for ch in pb.after.chars() {
            self.push_recent(ch);
            if self.feed_char(ch) {
                return true;
            }
        }
        self.matched
    }

    fn feed(&mut self, c: char) -> bool {
        if self.matched {
            return true;
        }
        if self.esc_len > 0 {
            if c == '\u{001B}' && (3..=5).contains(&self.esc_len) {
                self.esc_len = 0;
                return false;
            }
            if c.is_ascii_alphabetic() && self.esc_len < 5 {
                self.esc_buf[self.esc_len] = c;
                self.esc_len += 1;
                return false;
            }
            let buf = self.esc_buf;
            let len = self.esc_len;
            self.esc_len = 0;
            for &ch in &buf[..len] {
                if self.feed_unescaped(ch) {
                    return true;
                }
            }
            if c == '\u{001B}' {
                self.esc_buf[0] = c;
                self.esc_len = 1;
                return false;
            }
        } else if c == '\u{001B}' {
            self.esc_buf[0] = c;
            self.esc_len = 1;
            return false;
        }
        self.feed_unescaped(c)
    }

    fn feed_unescaped(&mut self, c: char) -> bool {
        if is_ignorable_format(c) || c == MARKUP_DIVIDER {
            return false;
        }
        if let Some(mut pb) = self.pending_break.take() {
            if pb.after.is_empty() && matches!(c, ' ' | '\t') {
                self.pending_break = Some(pb);
                return false;
            }
            if (c.is_alphabetic() || combining_class(c) != 0) && pb.after.len() < 48 {
                pb.after.push(c);
                self.pending_break = Some(pb);
                return false;
            }
            if self.resolve_break(pb) {
                return true;
            }
        }
        if let Some((h, stem, saw_space)) = self.pending_hyphen.take() {
            if matches!(c, ' ' | '\t') {
                self.pending_hyphen = Some((h, stem, true));
                return false;
            }
            if matches!(c, '\r' | '\n') {
                self.pending_break = Some(PendingBreak {
                    hyphen: h,
                    stem,
                    after: String::new(),
                });
                return false;
            }
            if self.feed_char(h) {
                return true;
            }
            if saw_space {
                self.recent_word.clear();
            } else {
                self.push_recent(h);
            }
        }
        if matches!(c, '-' | '\u{2010}') {
            let stem = self.recent_word.clone();
            self.pending_hyphen = Some(('-', stem, false));
            return false;
        }
        if c.is_whitespace() {
            self.recent_word.clear();
            return false;
        }
        self.push_recent(c);
        self.feed_char(c)
    }

    fn feed_char(&mut self, c: char) -> bool {
        match map_equivalent(c) {
            Mapped::One(mc) => self.feed_nfc(mc),
            Mapped::Many(s) => {
                for mc in s.chars() {
                    if self.feed_nfc(mc) {
                        return true;
                    }
                }
                false
            }
        }
    }

    fn feed_nfc(&mut self, c: char) -> bool {
        let continues = !c.is_ascii()
            && (combining_class(c) != 0
                || matches!(c, '\u{1161}'..='\u{1175}' | '\u{11A8}'..='\u{11C2}'));
        if continues {
            if let Some(starter) = self.pending_starter.take() {
                self.cluster.push(starter);
            }
            if self.cluster.len() < MAX_NFC_CLUSTER * 4 {
                self.cluster.push(c);
            } else {
                self.flush_nfc();
                self.emit_char(c);
            }
            return self.matched;
        }
        self.flush_nfc();
        if self.matched {
            return true;
        }
        if c.is_ascii() {
            self.pending_starter = Some(c);
        } else {
            let mut buf = [0u8; 4];
            if is_nfc_quick(c.encode_utf8(&mut buf)) {
                self.pending_starter = Some(c);
            } else {
                self.cluster.push(c);
            }
        }
        false
    }

    fn flush_nfc(&mut self) {
        if !self.cluster.is_empty() {
            let cluster = std::mem::take(&mut self.cluster);
            for nc in nfc(&cluster).chars() {
                self.emit_char(nc);
                if self.matched {
                    return;
                }
            }
        } else if let Some(starter) = self.pending_starter.take() {
            self.emit_char(starter);
        }
    }

    fn emit_char(&mut self, c: char) {
        if self.matched {
            return;
        }
        let pattern = self.pattern;
        let window = &mut self.window;
        let dehyphen = &mut self.dehyphen;
        let hit = push_case_folded(c, pattern.ignore_case, &mut |fc| {
            let w_hit = push_window(window, pattern, fc);
            let d_hit = dehyphen
                .as_mut()
                .is_some_and(|w| push_window(w, pattern, fc));
            w_hit || d_hit
        });
        if hit {
            self.matched = true;
        }
    }

    fn finish(&mut self) -> bool {
        if self.matched {
            return true;
        }
        if self.esc_len > 0 {
            let buf = self.esc_buf;
            let len = self.esc_len;
            self.esc_len = 0;
            for &ch in &buf[..len] {
                if self.feed_unescaped(ch) {
                    return true;
                }
            }
        }
        if let Some(pb) = self.pending_break.take()
            && self.resolve_break(pb)
        {
            return true;
        }
        if let Some((h, _, _)) = self.pending_hyphen.take()
            && self.feed_char(h)
        {
            return true;
        }
        self.flush_nfc();
        self.matched
    }
}

/// Matches `chars` with a window of the pattern length, so a long stream
/// needs no copy of its text.
#[inline(never)]
pub(super) fn holds_chars(pattern: &Pattern, chars: &mut dyn Iterator<Item = char>) -> bool {
    let mut matcher = CharMatcher::new(pattern);
    for c in chars {
        if matcher.feed(c) {
            return true;
        }
    }
    matcher.finish()
}

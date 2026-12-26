use std::collections::VecDeque;
use std::ops::Range;

use weavon_core::shared::{combining_class, is_nfc_quick, nfc, nfc_with_spans};

use super::markup::{self, MARKUP_DIVIDER};
use crate::object::Name;
use crate::syntax::hex_digit;
use crate::text;

const MAX_NFC_CLUSTER: usize = 64;
const MAX_DECODE_PASSES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pattern {
    chars: Vec<char>,
    ignore_case: bool,
    spaced: bool,
}

impl Pattern {
    pub(crate) fn new(text: &str, ignore_case: bool) -> Option<Pattern> {
        let mut chars = Vec::new();
        push_folded(text, ignore_case, &mut chars);
        let spaced = text.trim().contains(char::is_whitespace);
        (!chars.is_empty()).then_some(Pattern {
            chars,
            ignore_case,
            spaced,
        })
    }
}

fn is_ignorable_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}'
    )
}

fn is_ignored(c: char) -> bool {
    c.is_whitespace() || c == MARKUP_DIVIDER || is_ignorable_format(c)
}

enum Mapped {
    One(char),
    Many(&'static str),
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
        '\u{00DF}' => Some(Mapped::Many("ss")),
        '\u{1E9E}' => Some(Mapped::Many("SS")),
        '\u{2018}' | '\u{2019}' | '\u{201B}' | '\u{02BC}' => Some(Mapped::One('\'')),
        '\u{201C}' | '\u{201D}' => Some(Mapped::One('"')),
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2212}' => Some(Mapped::One('-')),
        _ => None,
    }
}

fn map_equivalent(c: char) -> Mapped {
    if let Some(mapped) = map_shadow_equivalent(c) {
        return mapped;
    }
    match c {
        '\u{FF01}'..='\u{FF5E}' => Mapped::One(char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c)),
        _ => Mapped::One(c),
    }
}

fn push_case_folded(c: char, ignore_case: bool, mut out: impl FnMut(char) -> bool) -> bool {
    if !ignore_case {
        return out(c);
    }
    match c {
        '\u{017F}' => out('s'),
        '\u{03C2}' => out('\u{03C3}'),
        '\u{00B5}' => out('\u{03BC}'),
        _ => c.to_lowercase().any(out),
    }
}

fn language_escape_len(chars: &[(char, usize)], at: usize) -> Option<usize> {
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

fn is_text_line_end_hyphen(chars: &[(char, usize)], at: usize) -> bool {
    if !matches!(chars.get(at).map(|&(c, _)| c), Some('-' | '\u{2010}')) {
        return false;
    }
    let mut next = at + 1;
    while let Some(&(c, _)) = chars.get(next) {
        if matches!(c, ' ' | '\t') || is_ignorable_format(c) || c == MARKUP_DIVIDER {
            next += 1;
            continue;
        }
        return matches!(c, '\r' | '\n');
    }
    false
}

fn push_folded(text: &str, ignore_case: bool, out: &mut Vec<char>) {
    let raw: Vec<(char, usize)> = text.chars().map(|c| (c, 0)).collect();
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
        push_case_folded(c, ignore_case, |fc| {
            out.push(fc);
            false
        });
    }
}

/// Produces normalized tokens from `text` for Unicode forms that downstream
/// plain-text matchers do not fold on their own (soft hyphen, word joiner,
/// PDF language escapes, line-end hyphens, Latin ligatures, curly quotes,
/// Unicode hyphens/en-dashes, sharp S). Emits only tokens that actually change
/// so unchanged neighboring tokens are never double-counted.
pub(crate) fn canonical_shadow(text: &str) -> Option<String> {
    let chars: Vec<(char, usize)> = text.chars().map(|c| (c, 0)).collect();
    let mut out = String::new();
    let mut token = String::new();
    let mut token_changed = false;
    let flush = |out: &mut String, token: &mut String, changed: &mut bool| {
        if *changed && !token.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(token);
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
        if matches!(c, '-' | '\u{2010}') {
            let mut j = i + 1;
            while let Some(&(ws, _)) = chars.get(j) {
                if matches!(ws, ' ' | '\t') {
                    j += 1;
                } else {
                    break;
                }
            }
            if let Some(&(nl, _)) = chars.get(j)
                && matches!(nl, '\r' | '\n')
            {
                j += 1;
                if nl == '\r' && chars.get(j).map(|&(c, _)| c) == Some('\n') {
                    j += 1;
                }
                i = j;
                token_changed = true;
                continue;
            }
        }
        i += 1;
        if c.is_whitespace() {
            flush(&mut out, &mut token, &mut token_changed);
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
    flush(&mut out, &mut token, &mut token_changed);
    (!out.is_empty()).then_some(out)
}

#[inline(never)]
pub(crate) fn find(patterns: &[Pattern], units: &[&str]) -> Vec<Range<usize>> {
    let mut found = find_with_skip(patterns, units, None, false);
    let has_newline = units.iter().any(|u| u.contains(['\n', '\r']));
    let has_hyphen = has_newline && units.iter().any(|u| u.contains(['-', '\u{2010}']));
    if has_hyphen {
        found.extend(find_with_skip(patterns, units, None, true));
    }
    found
}

#[inline(never)]
pub(crate) fn find_skipping(
    patterns: &[Pattern],
    units: &[&str],
    skip: &[bool],
) -> Vec<Range<usize>> {
    find_with_skip(patterns, units, Some(skip), false)
}

fn find_with_skip(
    patterns: &[Pattern],
    units: &[&str],
    skip: Option<&[bool]>,
    dehyphen_newlines: bool,
) -> Vec<Range<usize>> {
    if patterns.is_empty() || units.is_empty() {
        return Vec::new();
    }
    let mut raw = Vec::new();
    for (index, &text) in units.iter().enumerate() {
        if skip.is_some_and(|s| s.get(index).copied().unwrap_or(false)) {
            continue;
        }
        for c in text.chars() {
            raw.push((c, index));
        }
    }
    let mut stage1 = String::with_capacity(raw.len());
    let mut byte_owners = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if let Some(skip_len) = language_escape_len(&raw, i) {
            i += skip_len;
            continue;
        }
        if dehyphen_newlines && is_text_line_end_hyphen(&raw, i) {
            i += 1;
            continue;
        }
        let (c, owner) = raw[i];
        i += 1;
        if is_ignored(c) {
            continue;
        }
        match map_equivalent(c) {
            Mapped::One(mc) => {
                stage1.push(mc);
                byte_owners.resize(stage1.len(), owner);
            }
            Mapped::Many(s) => {
                stage1.push_str(s);
                byte_owners.resize(stage1.len(), owner);
            }
        }
    }
    let mut base_chars = Vec::new();
    let mut base_owners: Vec<(usize, usize)> = Vec::new();
    match nfc_with_spans(&stage1) {
        Some((normalized, spans)) => {
            for (byte_pos, c) in normalized.char_indices() {
                let src_start = spans.source_start(byte_pos);
                let src_end = spans.source_end(byte_pos + c.len_utf8());
                let owner_start = byte_owners.get(src_start).copied().unwrap_or(0);
                let owner_end = byte_owners
                    .get(src_end.saturating_sub(1))
                    .copied()
                    .unwrap_or(owner_start);
                base_chars.push(c);
                base_owners.push((owner_start.min(owner_end), owner_start.max(owner_end)));
            }
        }
        None => {
            for (byte_pos, c) in stage1.char_indices() {
                let owner = byte_owners.get(byte_pos).copied().unwrap_or(0);
                base_chars.push(c);
                base_owners.push((owner, owner));
            }
        }
    }
    let mut found = Vec::new();
    for ignore_case in [false, true] {
        if !patterns
            .iter()
            .any(|pattern| pattern.ignore_case == ignore_case)
        {
            continue;
        }
        let (chars, owners): (Vec<char>, Vec<(usize, usize)>) = if ignore_case {
            let mut folded_chars = Vec::with_capacity(base_chars.len());
            let mut folded_owners = Vec::with_capacity(base_owners.len());
            for (&c, &owner) in base_chars.iter().zip(&base_owners) {
                push_case_folded(c, true, |fc| {
                    folded_chars.push(fc);
                    folded_owners.push(owner);
                    false
                });
            }
            (folded_chars, folded_owners)
        } else {
            (base_chars.clone(), base_owners.clone())
        };
        for pattern in patterns
            .iter()
            .filter(|pattern| pattern.ignore_case == ignore_case)
        {
            let len = pattern.chars.len();
            if len == 0 || chars.len() < len {
                continue;
            }
            for start in 0..=chars.len() - len {
                if chars[start..start + len] == pattern.chars[..] {
                    let slice = &owners[start..start + len];
                    let lo = slice.iter().map(|&(a, _)| a).min().unwrap_or(0);
                    let hi = slice.iter().map(|&(_, b)| b).max().unwrap_or(lo);
                    found.push(lo..hi + 1);
                }
            }
        }
    }
    found
}

pub(crate) fn contains(pattern: &Pattern, text: &str) -> bool {
    holds_chars(pattern, &mut text.chars())
}

struct CharMatcher<'p> {
    pattern: &'p Pattern,
    window: VecDeque<char>,
    dehyphen: Option<VecDeque<char>>,
    pending_hyphen: Option<char>,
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
    window.len() == len && window.iter().eq(&pattern.chars)
}

impl<'p> CharMatcher<'p> {
    fn new(pattern: &'p Pattern) -> Self {
        Self {
            pattern,
            window: VecDeque::with_capacity(pattern.chars.len()),
            dehyphen: None,
            pending_hyphen: None,
            pending_starter: None,
            cluster: String::new(),
            esc_len: 0,
            esc_buf: ['\0'; 6],
            matched: false,
        }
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
        if let Some(h) = self.pending_hyphen {
            if matches!(c, ' ' | '\t') {
                return false;
            }
            self.pending_hyphen = None;
            if matches!(c, '\r' | '\n') {
                self.flush_nfc();
                if self.matched {
                    return true;
                }
                if self.dehyphen.is_none() {
                    self.dehyphen = Some(self.window.clone());
                }
                if push_case_folded(h, self.pattern.ignore_case, |fc| {
                    push_window(&mut self.window, self.pattern, fc)
                }) {
                    self.matched = true;
                }
                return self.matched;
            }
            if self.feed_char(h) {
                return true;
            }
        }
        if matches!(c, '-' | '\u{2010}') {
            self.pending_hyphen = Some('-');
            return false;
        }
        if c.is_whitespace() {
            return false;
        }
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
        let hit = push_case_folded(c, pattern.ignore_case, |fc| {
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
        if let Some(h) = self.pending_hyphen.take() {
            if self.feed_char(h) {
                return true;
            }
        }
        self.flush_nfc();
        self.matched
    }
}

/// Matches `chars` with a window of the pattern length, so a long stream
/// needs no copy of its text.
#[inline(never)]
fn holds_chars(pattern: &Pattern, chars: &mut dyn Iterator<Item = char>) -> bool {
    let mut matcher = CharMatcher::new(pattern);
    for c in chars {
        if matcher.feed(c) {
            return true;
        }
    }
    matcher.finish()
}

/// Matches `text` as it is, percent-decoded, with XML references read, and as
/// a reader of XML shows it (peeling escaped markup and nested entities up to
/// [`MAX_DECODE_PASSES`] layers).
#[inline(never)]
fn holds_text_str(pattern: &Pattern, text: &str) -> bool {
    if holds_chars(pattern, &mut text.chars()) {
        return true;
    }
    if text.contains('%') && holds_percent_decoded(pattern, text) {
        return true;
    }
    if !text.contains(['&', '<']) {
        return false;
    }
    let mut current = text.to_owned();
    for _ in 0..MAX_DECODE_PASSES {
        let unescaped: String = xml_units(&current).map(|(c, _)| c).collect();
        if unescaped != current {
            if holds_chars(pattern, &mut unescaped.chars()) {
                return true;
            }
            if unescaped.contains('%') && holds_percent_decoded(pattern, &unescaped) {
                return true;
            }
        }
        let shown = markup::shown(&unescaped).text.into_owned();
        if shown != unescaped {
            if holds_chars(pattern, &mut shown.chars()) {
                return true;
            }
            if shown.contains('%') && holds_percent_decoded(pattern, &shown) {
                return true;
            }
        }
        if shown == current {
            break;
        }
        current = shown;
    }
    false
}

fn holds_percent_decoded(pattern: &Pattern, text: &str) -> bool {
    let mut current = text.to_owned();
    for _ in 0..2 {
        let Some(units) = percent_units(&current) else {
            break;
        };
        let decoded: String = units.into_iter().map(|(c, _, _)| c).collect();
        if decoded == current {
            break;
        }
        if holds_chars(pattern, &mut decoded.chars()) {
            return true;
        }
        if !decoded.contains('%') {
            break;
        }
        current = decoded;
    }
    false
}

fn holds_text(pattern: &Pattern, chars: impl Iterator<Item = char> + Clone) -> bool {
    if holds_chars(pattern, &mut chars.clone()) {
        return true;
    }
    let needs_decode = chars.clone().any(|c| matches!(c, '&' | '<' | '%'));
    needs_decode && {
        let text: String = chars.collect();
        holds_text_str(pattern, &text)
    }
}

pub(crate) fn in_text(pattern: &Pattern, text: &str) -> bool {
    holds_text_str(pattern, text)
}

pub(crate) fn in_name(pattern: &Pattern, name: &Name) -> bool {
    let bytes = name.as_bytes();
    let no_space = pattern.spaced && bytes.iter().all(u8::is_ascii_graphic);
    !no_space && contains(pattern, &name_text(name))
}

pub(crate) fn name_text(name: &Name) -> String {
    std::str::from_utf8(name.as_bytes())
        .map_or_else(|_| text::decode(name.as_bytes()), str::to_owned)
}

pub(crate) fn in_bytes(pattern: &Pattern, data: &[u8]) -> bool {
    const REPLACEMENT: char = char::REPLACEMENT_CHARACTER;
    let bytes = |data: &[u8]| {
        let utf8 = data.utf8_chunks().flat_map(|chunk| {
            let bad = (!chunk.invalid().is_empty()).then_some(REPLACEMENT);
            chunk.valid().chars().chain(bad)
        });
        holds_text(pattern, utf8)
            || (!data.is_ascii() && holds_text(pattern, text::decode(data).chars()))
    };
    let utf16 = |data: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = data.as_chunks().0.iter().map(move |&pair| unit(pair));
        holds_text(
            pattern,
            char::decode_utf16(units).map(|c| c.unwrap_or(REPLACEMENT)),
        )
    };
    let utf32 = |data: &[u8], unit: fn([u8; 4]) -> u32| {
        let units = data.as_chunks().0.iter().map(move |&four| unit(four));
        holds_text(
            pattern,
            units.map(|code| char::from_u32(code).unwrap_or(REPLACEMENT)),
        )
    };
    let from = |start: usize| data.get(start..).unwrap_or_default();
    let zeros = data.windows(2).any(|pair| pair == [0, 0]);
    bytes(data)
        || (data.contains(&b'#') && bytes(&unescaped(data)))
        || (data.contains(&b'%') && bytes(&percent_unescaped(data)))
        || (0..2).any(|start| {
            utf16(from(start), u16::from_be_bytes) || utf16(from(start), u16::from_le_bytes)
        })
        || (zeros
            && (0..4).any(|start| {
                utf32(from(start), u32::from_be_bytes) || utf32(from(start), u32::from_le_bytes)
            }))
}

fn unescaped(data: &[u8]) -> Vec<u8> {
    unescape_prefix(data, b'#')
}

fn percent_unescaped(data: &[u8]) -> Vec<u8> {
    let once = unescape_prefix(data, b'%');
    if once.contains(&b'%') && once != data {
        unescape_prefix(&once, b'%')
    } else {
        once
    }
}

fn unescape_prefix(data: &[u8], marker: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut rest = data;
    while let [byte, tail @ ..] = rest {
        rest = tail;
        if *byte == marker
            && let [high, low, after @ ..] = tail
            && let (Some(high), Some(low)) = (hex_digit(*high), hex_digit(*low))
        {
            out.push(high << 4 | low);
            rest = after;
        } else {
            out.push(*byte);
        }
    }
    out
}

fn percent_units(text: &str) -> Option<Vec<(char, usize, usize)>> {
    let raw = text.as_bytes();
    let mut bytes = Vec::with_capacity(raw.len());
    let mut spans = Vec::with_capacity(raw.len());
    let mut decoded_any = false;
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%'
            && let Some(&[high, low]) = raw.get(i + 1..i + 3)
            && let (Some(high), Some(low)) = (hex_digit(high), hex_digit(low))
        {
            bytes.push(high << 4 | low);
            spans.push((i, i + 3));
            decoded_any = true;
            i += 3;
        } else {
            bytes.push(raw[i]);
            spans.push((i, i + 1));
            i += 1;
        }
    }
    if !decoded_any {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut offset = 0;
    for chunk in bytes.utf8_chunks() {
        for (rel, c) in chunk.valid().char_indices() {
            let start = spans[offset + rel].0;
            let end = spans[offset + rel + c.len_utf8() - 1].1;
            out.push((c, start, end));
        }
        offset += chunk.valid().len();
        for _ in chunk.invalid() {
            let (start, end) = spans[offset];
            out.push((char::REPLACEMENT_CHARACTER, start, end));
            offset += 1;
        }
    }
    Some(out)
}

/// The encodings of XMP metadata (ISO 16684-1, 7.1).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Encoding {
    Utf8,
    Utf16Be,
    Utf16Le,
    Utf32Be,
    Utf32Le,
}

impl Encoding {
    pub(super) fn is_utf16(self) -> bool {
        matches!(self, Encoding::Utf16Be | Encoding::Utf16Le)
    }

    /// Reads the encoding from a byte order mark or from the zero bytes of
    /// the first character, which is ASCII (XML 1.0, Appendix F).
    pub(super) fn of_xml(data: &[u8]) -> Encoding {
        match data {
            [0, 0, 0xFE, 0xFF, ..] | [0, 0, 0, _, ..] => Encoding::Utf32Be,
            [0xFF, 0xFE, 0, 0, ..] | [_, 0, 0, 0, ..] => Encoding::Utf32Le,
            [0xFE, 0xFF, ..] | [0, _, ..] => Encoding::Utf16Be,
            [0xFF, 0xFE, ..] | [_, 0, ..] => Encoding::Utf16Le,
            _ => Encoding::Utf8,
        }
    }

    pub(super) fn decode(self, data: &[u8]) -> String {
        let wide = |unit: fn([u8; 2]) -> u16| {
            let units: Vec<u16> = data.as_chunks().0.iter().map(|&pair| unit(pair)).collect();
            String::from_utf16_lossy(&units)
        };
        let full = |unit: fn([u8; 4]) -> u32| {
            let units = data
                .as_chunks()
                .0
                .iter()
                .map(|&unit_bytes| unit(unit_bytes));
            units
                .map(|code| char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        };
        match self {
            Encoding::Utf8 => String::from_utf8_lossy(data).into_owned(),
            Encoding::Utf16Be => wide(u16::from_be_bytes),
            Encoding::Utf16Le => wide(u16::from_le_bytes),
            Encoding::Utf32Be => full(u32::from_be_bytes),
            Encoding::Utf32Le => full(u32::from_le_bytes),
        }
    }

    pub(super) fn encode(self, text: &str) -> Vec<u8> {
        let full = |bytes: fn(u32) -> [u8; 4]| text.chars().flat_map(|c| bytes(c.into())).collect();
        match self {
            Encoding::Utf8 => text.as_bytes().to_vec(),
            Encoding::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            Encoding::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Encoding::Utf32Be => full(u32::to_be_bytes),
            Encoding::Utf32Le => full(u32::to_le_bytes),
        }
    }
}

pub(crate) fn scrub(patterns: &[Pattern], text: &str) -> Option<String> {
    let mut gone = vec![false; text.len()];
    let mut matched = false;
    let plain_units: Vec<(char, usize, usize)> = text
        .char_indices()
        .map(|(start, c)| (c, start, start + c.len_utf8()))
        .collect();
    matched |= mark_span_matches(patterns, &plain_units, &mut gone);
    if text.contains('%')
        && let Some(mut units) = percent_units(text)
    {
        matched |= mark_span_matches(patterns, &units, &mut gone);
        let decoded: String = units.iter().map(|&(c, _, _)| c).collect();
        if decoded.contains('%')
            && let Some(inner) = percent_units(&decoded)
        {
            let mut byte_map = Vec::with_capacity(decoded.len());
            for &(c, raw_start, raw_end) in &units {
                for _ in 0..c.len_utf8() {
                    byte_map.push((raw_start, raw_end));
                }
            }
            units = inner
                .into_iter()
                .map(|(c, s, e)| (c, byte_map[s].0, byte_map[e - 1].1))
                .collect();
            matched |= mark_span_matches(patterns, &units, &mut gone);
        }
    }
    matched.then(|| remove_marked_bytes(text, &gone))
}

pub(crate) fn scrub_xml(patterns: &[Pattern], text: &str) -> Option<String> {
    let mut gone = vec![false; text.len()];
    let mut matched = false;
    let mut units = xml_units_spanned(text);
    for _ in 0..MAX_DECODE_PASSES {
        matched |= mark_span_matches(patterns, &units, &mut gone);
        let stripped = strip_inline_markup_spanned(&units);
        if stripped.len() != units.len() {
            matched |= mark_span_matches(patterns, &stripped, &mut gone);
        }
        let next = decode_xml_spanned(&stripped);
        if next.len() == units.len()
            && next
                .iter()
                .zip(&units)
                .all(|(&(a, _, _), &(b, _, _))| a == b)
        {
            break;
        }
        units = next;
    }
    matched.then(|| remove_marked_bytes(text, &gone))
}

fn mark_span_matches(
    patterns: &[Pattern],
    units: &[(char, usize, usize)],
    gone: &mut [bool],
) -> bool {
    if units.is_empty() {
        return false;
    }
    let strings: Vec<String> = units.iter().map(|&(c, _, _)| c.to_string()).collect();
    let slices: Vec<&str> = strings.iter().map(String::as_str).collect();
    let found = find(patterns, &slices);
    if found.is_empty() {
        return false;
    }
    for range in found {
        let lo = units[range.start].1;
        let hi = units[range.end - 1].2;
        if let Some(slice) = gone.get_mut(lo..hi) {
            slice.fill(true);
        }
    }
    true
}

fn remove_marked_bytes(text: &str, gone: &[bool]) -> String {
    let mut out = String::with_capacity(text.len());
    for (start, c) in text.char_indices() {
        if !gone.get(start).copied().unwrap_or(false) {
            out.push(c);
        }
    }
    out
}

fn xml_units_spanned(text: &str) -> Vec<(char, usize, usize)> {
    let mut out = Vec::new();
    let mut offset = 0;
    for (c, unit) in xml_units(text) {
        let end = offset + unit.len();
        out.push((c, offset, end));
        offset = end;
    }
    out
}

fn decode_xml_spanned(units: &[(char, usize, usize)]) -> Vec<(char, usize, usize)> {
    let mut text = String::with_capacity(units.len());
    let mut byte_map = Vec::with_capacity(units.len());
    for &(c, raw_start, raw_end) in units {
        text.push(c);
        for _ in 0..c.len_utf8() {
            byte_map.push((raw_start, raw_end));
        }
    }
    if !text.contains('&') {
        return units.to_vec();
    }
    let mut out = Vec::with_capacity(units.len());
    let mut offset = 0;
    for (c, unit) in xml_units(&text) {
        let end = offset + unit.len();
        let raw_start = byte_map[offset].0;
        let raw_end = byte_map[end - 1].1;
        out.push((c, raw_start, raw_end));
        offset = end;
    }
    out
}

fn strip_inline_markup_spanned(units: &[(char, usize, usize)]) -> Vec<(char, usize, usize)> {
    let mut text = String::with_capacity(units.len());
    let mut byte_to_unit = Vec::with_capacity(units.len());
    for (idx, &(c, _, _)) in units.iter().enumerate() {
        text.push(c);
        for _ in 0..c.len_utf8() {
            byte_to_unit.push(idx);
        }
    }
    if !text.contains('<') {
        return units.to_vec();
    }
    let mut out = Vec::with_capacity(units.len());
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if let Some(len) = markup::inline_tag_len(rest) {
            at += len;
            continue;
        }
        if rest.starts_with("<!--")
            && let Some(end) = rest[4..].find("-->")
        {
            at += 4 + end + 3;
            continue;
        }
        let c = rest.chars().next().unwrap_or_default();
        out.push(units[byte_to_unit[at]]);
        at += c.len_utf8();
    }
    out
}

pub(super) struct XmlUnits<'t> {
    rest: &'t str,
}

impl<'t> Iterator for XmlUnits<'t> {
    type Item = (char, &'t str);

    #[inline(never)]
    fn next(&mut self) -> Option<Self::Item> {
        let c = self.rest.chars().next()?;
        let (c, len) = match c {
            '&' => reference(self.rest).unwrap_or((c, 1)),
            _ => (c, c.len_utf8()),
        };
        let (unit, tail) = self.rest.split_at(len);
        self.rest = tail;
        Some((c, unit))
    }
}

/// Splits XML text into characters. A character reference or a reference
/// to a predefined entity is one character (XML 1.0, 4.1 and 4.6).
pub(super) fn xml_units(text: &str) -> XmlUnits<'_> {
    XmlUnits { rest: text }
}

fn reference(text: &str) -> Option<(char, usize)> {
    let Some(number) = text.strip_prefix("&#") else {
        let end = text.bytes().take(6).position(|byte| byte == b';')?;
        let c = match &text[1..end] {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => return None,
        };
        return Some((c, end + 1));
    };
    let (radix, digits) = match number.strip_prefix('x') {
        Some(hex) => (16, hex),
        None => (10, number),
    };
    let zeros = digits.bytes().take_while(|&byte| byte == b'0').count();
    let significant = &digits[zeros..];
    let len = significant
        .bytes()
        .take(8)
        .take_while(|&byte| char::from(byte).is_digit(radix))
        .count();
    if zeros + len == 0 || significant.as_bytes().get(len) != Some(&b';') {
        return None;
    }
    let value = match len {
        0 => 0,
        _ => u32::from_str_radix(&significant[..len], radix).ok()?,
    };
    Some((
        char::from_u32(value)?,
        text.len() - significant.len() + len + 1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patterns(texts: &[(&str, bool)]) -> Vec<Pattern> {
        texts
            .iter()
            .filter_map(|&(text, fold)| Pattern::new(text, fold))
            .collect()
    }

    #[test]
    fn a_match_skips_whitespace_and_spans_units() {
        let found = find(
            &patterns(&[("John Smith", false)]),
            &["Jo", "hn", " ", "Sm", "ith", "!"],
        );
        assert_eq!(found, vec![0..5]);
        assert!(find(&patterns(&[("john", false)]), &["John"]).is_empty());
        assert_eq!(find(&patterns(&[("john", true)]), &["xJOHN"]), vec![0..1]);
        assert!(Pattern::new(" \t", true).is_none());
    }

    #[test]
    fn a_scrub_removes_each_match_and_keeps_the_rest() {
        let all = patterns(&[("John Smith", true), ("555-0100", false)]);
        assert_eq!(
            scrub(&all, "Report on JOHN  SMITH, tel 555-0100.").as_deref(),
            Some("Report on , tel .")
        );
        assert_eq!(scrub(&all, "nothing here"), None);
    }

    #[test]
    fn an_xml_scrub_removes_the_whole_reference_of_a_matched_character() {
        let all = patterns(&[("R&D", true), ("<b>", false)]);
        assert_eq!(
            scrub_xml(&all, "x R&#38;D &#x52;&amp;d &lt;b&gt; &bogus; &").as_deref(),
            Some("x    &bogus; &")
        );
        assert!(in_bytes(&all[0], b"r&#x26;D"));
        assert!(!in_bytes(&all[0], b"r&#x27;D"));
    }
}

//! Token multisets, compound amount tokens, and punctuation keys.

use weavon_ast::SortCold as _;

pub(super) const BAG_TEXT: u8 = 0;
pub(super) const BAG_PUNCT: u8 = 2;

#[derive(Default)]
pub(super) struct TokenBag {
    tokens: Vec<String>,
}

fn is_cjk_or_kana(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FFFF
    )
}

fn is_currency_char(ch: char) -> bool {
    matches!(
        ch,
        '$' | '\u{00A2}'..='\u{00A5}' | '\u{20A0}'..='\u{20CF}'
    )
}

fn is_meaningful_symbol(ch: char) -> bool {
    is_currency_char(ch)
        || matches!(
            ch,
            '%' | '‰'
                | '\u{00A6}'..='\u{00A7}'
                | '\u{00A9}'
                | '\u{00AE}'
                | '\u{00B0}'..='\u{00B1}'
                | '\u{00D7}'
                | '\u{00F7}'
                | '\u{2100}'..='\u{214F}'
                | '\u{2190}'..='\u{2BFF}'
                | '\u{1F000}'..='\u{1FBFF}'
        )
}

#[cold]
#[inline(never)]
pub(super) fn push_char_tok(out: &mut Vec<String>, ch: char) {
    let mut s = String::new();
    s.push(ch);
    out.push(s);
}

#[cold]
#[inline(never)]
fn push_lower(s: &mut String, ch: char) {
    for lc in ch.to_lowercase() {
        s.push(lc);
    }
}

#[cold]
#[inline(never)]
pub(super) fn flush_tok(buf: &mut String, out: &mut Vec<String>) {
    if !buf.is_empty() {
        out.push(std::mem::take(buf));
    }
}

fn skip_one_space(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix(' ') {
        rest
    } else if let Some(rest) = s.strip_prefix('\u{00A0}') {
        rest
    } else {
        s
    }
}

fn consume_alnum_run(s: &str, buf: &mut String) -> usize {
    let mut n = 0;
    for ch in s.chars() {
        if ch.is_alphanumeric() && !is_cjk_or_kana(ch) {
            push_lower(buf, ch);
            n += ch.len_utf8();
        } else {
            break;
        }
    }
    n
}

#[cold]
#[inline(never)]
fn try_compound_amount(
    slice: &str,
    prev_alnum: bool,
    at_line_start: bool,
) -> Option<(String, usize)> {
    let mut rest = slice;
    let first = rest.chars().next()?;
    let mut sign = None;
    let mut currency = None;

    if matches!(first, '-' | '\u{2212}' | '+') {
        if prev_alnum && first != '\u{2212}' {
            return None;
        }
        sign = Some(if first == '\u{2212}' { '-' } else { first });
        let after_sign = &rest[first.len_utf8()..];
        rest = skip_one_space(after_sign);
        if first == '-' && at_line_start && rest.len() != after_sign.len() {
            return None;
        }
        if let Some(c) = rest.chars().next()
            && is_currency_char(c)
        {
            currency = Some(c);
            rest = skip_one_space(&rest[c.len_utf8()..]);
        }
    } else if is_currency_char(first) {
        currency = Some(first);
        rest = skip_one_space(&rest[first.len_utf8()..]);
        if let Some(s) = rest.chars().next()
            && matches!(s, '-' | '\u{2212}' | '+')
        {
            sign = Some(if s == '\u{2212}' { '-' } else { s });
            rest = skip_one_space(&rest[s.len_utf8()..]);
        }
    } else {
        return None;
    }

    if !rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut tok = String::new();
    if let Some(s) = sign {
        tok.push(s);
    }
    if let Some(c) = currency {
        tok.push(c);
    }
    let num_bytes = consume_alnum_run(rest, &mut tok);
    let consumed = slice.len() - rest.len() + num_bytes;
    Some((tok, consumed))
}

#[cold]
#[inline(never)]
fn push_tokens(text: &str, out: &mut Vec<String>) {
    let mut current = String::new();
    let mut prev_alnum = false;
    let mut at_line_start = true;
    let mut i = 0;
    while i < text.len() {
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if is_cjk_or_kana(ch) {
            flush_tok(&mut current, out);
            push_char_tok(out, ch);
            prev_alnum = true;
            at_line_start = false;
            i += ch.len_utf8();
        } else if ch.is_alphanumeric() {
            push_lower(&mut current, ch);
            prev_alnum = true;
            at_line_start = false;
            i += ch.len_utf8();
        } else {
            flush_tok(&mut current, out);
            if let Some((tok, consumed)) =
                try_compound_amount(&text[i..], prev_alnum, at_line_start)
            {
                out.push(tok);
                prev_alnum = true;
                at_line_start = false;
                i += consumed;
                continue;
            }
            if ch == '\u{2212}' {
                push_char_tok(out, '-');
            } else if is_meaningful_symbol(ch) {
                push_char_tok(out, ch);
            }
            prev_alnum = false;
            if matches!(ch, '\n' | '\r') {
                at_line_start = true;
            } else if !matches!(ch, ' ' | '\t') {
                at_line_start = false;
            }
            i += ch.len_utf8();
        }
    }
    flush_tok(&mut current, out);
}

#[cold]
#[inline(never)]
pub(super) fn norm_text_key(text: &str) -> String {
    let mut toks = Vec::new();
    push_tokens(text, &mut toks);
    toks.join(" ")
}

#[cold]
#[inline(never)]
pub(super) fn punct_key(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if !ch.is_whitespace()
            && !ch.is_alphanumeric()
            && !matches!(ch, '\u{FE00}'..='\u{FE0F}' | '\u{200D}')
        {
            out.push(ch);
        }
    }
    out
}

#[cold]
#[inline(never)]
fn push_punct_tokens(text: &str, out: &mut Vec<String>) {
    for ch in punct_key(text).chars() {
        push_char_tok(out, ch);
    }
}

impl TokenBag {
    #[cold]
    #[inline(never)]
    pub(super) fn build(text: &str, mode: u8) -> Self {
        let mut tokens = Vec::new();
        if mode == BAG_PUNCT {
            push_punct_tokens(text, &mut tokens);
        } else {
            push_tokens(text, &mut tokens);
        }
        tokens.sort_cold();
        Self { tokens }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    #[cold]
    #[inline(never)]
    pub(super) fn consume(&mut self, needed: &TokenBag) -> bool {
        let mut ok = true;
        let mut i = 0usize;
        for tok in &needed.tokens {
            while i < self.tokens.len() && self.tokens[i].as_str() < tok.as_str() {
                i += 1;
            }
            if i < self.tokens.len() && self.tokens[i] == *tok {
                self.tokens[i].clear();
                i += 1;
            } else {
                ok = false;
            }
        }
        ok
    }
}

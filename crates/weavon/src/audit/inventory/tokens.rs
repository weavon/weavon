//! Token multisets for body, math, and punctuation-only inventory checks.

use weavon_ast::SortCold as _;

pub(super) const BAG_TEXT: u8 = 0;
pub(super) const BAG_MATH: u8 = 1;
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

fn starts_with_number_or_currency_number(rest: &str) -> bool {
    let mut chars = rest.chars();
    match chars.next() {
        Some(c) if c.is_ascii_digit() => true,
        Some(c) if is_currency_char(c) => chars.next().is_some_and(|d| d.is_ascii_digit()),
        _ => false,
    }
}

#[cold]
#[inline(never)]
fn push_char_tok(out: &mut Vec<String>, ch: char) {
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
fn push_tokens(text: &str, out: &mut Vec<String>) {
    let mut current = String::new();
    let mut prev_alnum = false;
    for (idx, ch) in text.char_indices() {
        if is_cjk_or_kana(ch) {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            push_char_tok(out, ch);
            prev_alnum = true;
        } else if ch.is_alphanumeric() {
            push_lower(&mut current, ch);
            prev_alnum = true;
        } else {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            if ch == '\u{2212}' {
                push_char_tok(out, '-');
            } else if (matches!(ch, '-' | '+')
                && !prev_alnum
                && starts_with_number_or_currency_number(&text[idx + ch.len_utf8()..]))
                || is_meaningful_symbol(ch)
            {
                push_char_tok(out, ch);
            }
            prev_alnum = false;
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
}

fn canonical_math_op(ch: char) -> Option<char> {
    match ch {
        '+' | '*' | '/' | '=' | '<' | '>' | '^' | '_' | '!' | '%' => Some(ch),
        '-' | '\u{2212}' => Some('-'),
        '\u{00D7}' | '\u{00F7}' | '\u{00B1}' | '\u{2260}' | '\u{2264}' | '\u{2265}'
        | '\u{2248}' | '\u{221E}' => Some(ch),
        _ => None,
    }
}

fn decode_superscript(ch: char) -> Option<char> {
    match ch {
        '\u{2070}' => Some('0'),
        '\u{00B9}' => Some('1'),
        '\u{00B2}' => Some('2'),
        '\u{00B3}' => Some('3'),
        '\u{2074}'..='\u{2079}' => Some((b'4' + (ch as u32 - 0x2074) as u8) as char),
        '\u{207A}' => Some('+'),
        '\u{207B}' => Some('-'),
        '\u{207C}' => Some('='),
        '\u{2071}' => Some('i'),
        '\u{207F}' => Some('n'),
        _ => None,
    }
}

fn decode_subscript(ch: char) -> Option<char> {
    match ch {
        '\u{2080}'..='\u{2089}' => Some((b'0' + (ch as u32 - 0x2080) as u8) as char),
        '\u{208A}' => Some('+'),
        '\u{208B}' => Some('-'),
        '\u{208C}' => Some('='),
        _ => None,
    }
}

fn push_script_char(ch: char, digits: &mut String, out: &mut Vec<String>) {
    if ch.is_ascii_digit() {
        digits.push(ch);
        return;
    }
    if !digits.is_empty() {
        out.push(std::mem::take(digits));
    }
    push_char_tok(out, ch);
}

#[cold]
#[inline(never)]
fn push_math_tokens(text: &str, out: &mut Vec<String>) {
    let mut digits = String::new();
    let mut script = 0u8;
    let mut alpha_run = 0usize;
    let mut prev_ok_for_sup = false;
    for ch in text.chars() {
        if let Some(base) = decode_superscript(ch) {
            if script == 0 {
                if !digits.is_empty() {
                    out.push(std::mem::take(&mut digits));
                }
                if prev_ok_for_sup {
                    script = 1;
                    push_char_tok(out, '^');
                } else {
                    script = 2;
                }
            }
            if script == 1 {
                push_script_char(base, &mut digits, out);
            }
            alpha_run = 0;
            prev_ok_for_sup = false;
            continue;
        }
        if let Some(base) = decode_subscript(ch) {
            if script != 3 {
                if !digits.is_empty() {
                    out.push(std::mem::take(&mut digits));
                }
                script = 3;
                push_char_tok(out, '_');
            }
            push_script_char(base, &mut digits, out);
            alpha_run = 0;
            prev_ok_for_sup = false;
            continue;
        }
        if script != 0 {
            if !digits.is_empty() {
                out.push(std::mem::take(&mut digits));
            }
            script = 0;
        }
        if ch.is_ascii_digit() {
            digits.push(ch);
            alpha_run = 0;
            prev_ok_for_sup = true;
            continue;
        }
        if !digits.is_empty() {
            out.push(std::mem::take(&mut digits));
        }
        if ch.is_alphabetic() {
            let mut s = String::new();
            push_lower(&mut s, ch);
            out.push(s);
            alpha_run += 1;
            prev_ok_for_sup = alpha_run <= 4;
        } else {
            if let Some(op) = canonical_math_op(ch) {
                push_char_tok(out, op);
            }
            alpha_run = 0;
            prev_ok_for_sup = matches!(ch, ')' | '|' | '}');
        }
    }
    if !digits.is_empty() {
        out.push(digits);
    }
}

#[cold]
#[inline(never)]
fn push_punct_tokens(text: &str, out: &mut Vec<String>) {
    for ch in text.chars() {
        if !ch.is_whitespace()
            && !ch.is_alphanumeric()
            && !matches!(ch, '\u{FE00}'..='\u{FE0F}' | '\u{200D}')
        {
            push_char_tok(out, ch);
        }
    }
}

impl TokenBag {
    #[cold]
    #[inline(never)]
    pub(super) fn build(text: &str, mode: u8) -> Self {
        let mut tokens = Vec::new();
        match mode {
            BAG_MATH => push_math_tokens(text, &mut tokens),
            BAG_PUNCT => push_punct_tokens(text, &mut tokens),
            _ => push_tokens(text, &mut tokens),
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

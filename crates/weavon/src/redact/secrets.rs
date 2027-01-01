//! Detects secrets: API keys, cloud credentials, JSON web tokens, credential assignments and private keys.

use weavon_ast::walk::{self, VisitorMut};
use weavon_ast::{Block, Inline, Pandoc};

use crate::shared::{str_from, str_range, str_to, stringify, text_from};

use super::pii::word_end;

fn token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}

pub(super) fn secret(s: &str, prefix: &str, doc_aws_context: bool) -> usize {
    if let Some((label, body)) = pem_start(s) {
        let header = s.len() - body.len();
        let next = body
            .match_indices("BEGIN ")
            .find_map(|(start, _)| {
                ARMOR_FENCES.split(' ').find_map(|fence| {
                    str_to(body, start)
                        .ends_with(fence)
                        .then(|| start - fence.len())
                })
            })
            .unwrap_or(body.len());
        let block = str_to(body, next);
        return header + pem_end(block, label).unwrap_or(block.len());
    }
    if let Some((head, token)) = s.split_at_checked(6)
        && head.eq_ignore_ascii_case("Bearer")
        && token.starts_with(char::is_whitespace)
    {
        let exact_case = head == "Bearer";
        let token = token.trim_start_matches(char::is_whitespace);
        let length = token
            .bytes()
            .take_while(|&b| token_byte(b) || b"./+~=".contains(&b))
            .count();
        let bytes = str_to(token, length).trim_end_matches('.').as_bytes();
        let min_len = if exact_case { 11 } else { 16 };
        let has_token_signal = bytes
            .iter()
            .any(|&b| b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'+' | b'/' | b'='));
        if bytes.len() >= min_len
            && bytes.first() != Some(&b'=')
            && has_token_signal
            && word_end(token, length)
        {
            return s.len() - token.len() + bytes.len();
        }
    }
    if s.starts_with("eyJ")
        && let Some(length) = jwt(s)
    {
        return length;
    }
    if let Some(rest) = s.strip_prefix("https://hooks.slack.com/services/") {
        let length = rest
            .bytes()
            .take_while(|&b| token_byte(b) || b == b'/')
            .count();
        let mut segments = str_to(rest, length).split('/');
        if (0..3).all(|_| segments.next().is_some_and(|part| !part.is_empty()))
            && word_end(rest, length)
        {
            return s.len() - rest.len() + length;
        }
    }
    for spec in crate::cold_lookup_list(1).split(' ') {
        let Some((prefix, len_spec)) = spec.split_once(':') else {
            continue;
        };
        if let Some(rest) = s.strip_prefix(prefix) {
            let (exact, len_str) = match len_spec.strip_prefix('=') {
                Some(n) => (true, n),
                None => (false, len_spec),
            };
            let len: usize = len_str.parse().unwrap_or(0);
            let allowed = |b: u8| {
                if matches!(prefix, "AKIA" | "ASIA") {
                    b.is_ascii_digit() || b.is_ascii_uppercase()
                } else {
                    token_byte(b)
                }
            };
            let count = rest.bytes().take_while(|&b| allowed(b)).count();
            if (if exact { count == len } else { count >= len })
                && word_end(s, prefix.len() + count)
            {
                return prefix.len() + count;
            }
            return 0;
        }
    }
    assignment(s)
        .or_else(|| aws_secret_access_key(s, prefix, doc_aws_context))
        .unwrap_or(0)
}

fn contains_ascii_ci(haystack: &str, needle: &[u8]) -> bool {
    let bytes = haystack.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    bytes
        .windows(needle.len())
        .any(|win| win.eq_ignore_ascii_case(needle))
}

pub(super) fn has_doc_aws_context(text: &str) -> bool {
    const CI_MARKERS: &[&[u8]] = &[
        b"aws",
        b"secret_access_key",
        b"secret access key",
        b"secret_key",
        b"secret key",
    ];
    CI_MARKERS.iter().any(|m| contains_ascii_ci(text, m))
        || text.contains("AKIA")
        || text.contains("ASIA")
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn has_local_aws_context(prefix: &str, suffix: &str) -> bool {
    const CI_MARKERS: &[&[u8]] = &[b"aws", b"secret"];
    let pre_start = ceil_char_boundary(prefix, prefix.len().saturating_sub(200));
    let pre_win = str_from(prefix, pre_start);
    let suf_end = floor_char_boundary(suffix, 120);
    let suf_win = str_to(suffix, suf_end);
    CI_MARKERS
        .iter()
        .any(|m| contains_ascii_ci(pre_win, m) || contains_ascii_ci(suf_win, m))
        || pre_win.contains("AKIA")
        || pre_win.contains("ASIA")
        || suf_win.contains("AKIA")
        || suf_win.contains("ASIA")
}

pub(super) fn doc_has_aws_secret_context(doc: &Pandoc) -> bool {
    struct AwsContextScanner(bool);
    impl AwsContextScanner {
        fn check(&mut self, text: &str) {
            if !self.0 && has_doc_aws_context(text) {
                self.0 = true;
            }
        }
    }
    impl walk::Visitor for AwsContextScanner {
        fn inline(&mut self, inline: &Inline) {
            if self.0 {
                return;
            }
            match inline {
                Inline::Str(s) => self.check(s),
                Inline::Code(b) => self.check(&b.1),
                Inline::RawInline(b) => self.check(&b.1),
                _ => {}
            }
        }

        fn block(&mut self, block: &Block) {
            if self.0 {
                return;
            }
            match block {
                Block::CodeBlock(b) => self.check(&b.1),
                Block::RawBlock(b) => self.check(&b.1),
                _ => {}
            }
        }
    }
    let mut scanner = AwsContextScanner(false);
    for (k, v) in &doc.meta.0 {
        scanner.check(k);
        if !scanner.0 {
            scanner.check(&crate::shared::stringify_meta(v));
        }
    }
    if !scanner.0 {
        walk::query(doc, &mut scanner);
    }
    scanner.0
}

fn aws_secret_access_key(s: &str, prefix: &str, doc_aws_context: bool) -> Option<usize> {
    if prefix.ends_with("base64,") {
        return None;
    }
    if prefix
        .as_bytes()
        .last()
        .is_some_and(|&b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'+'))
    {
        return None;
    }
    let bytes = s.as_bytes();
    let len = bytes
        .iter()
        .take(41)
        .take_while(|&&b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'+' | b'='))
        .count();
    if len != 40 || !bytes.first().is_some_and(u8::is_ascii_alphanumeric) {
        return None;
    }
    if !word_end(s, 40)
        || bytes
            .get(40)
            .is_some_and(|&b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'+' | b'='))
    {
        return None;
    }
    let cand = bytes.get(..40)?;
    let has_upper = cand.iter().any(u8::is_ascii_uppercase);
    let has_lower = cand.iter().any(u8::is_ascii_lowercase);
    let has_digit_or_sym = cand
        .iter()
        .any(|&b| b.is_ascii_digit() || matches!(b, b'/' | b'+'));
    if !(has_upper && has_lower && has_digit_or_sym) {
        return None;
    }
    if doc_aws_context || has_local_aws_context(prefix, str_from(s, 40)) {
        Some(40)
    } else {
        None
    }
}

fn jwt(s: &str) -> Option<usize> {
    let token_len = |token: &str| token.bytes().take_while(|&b| token_byte(b)).count();
    let (header, rest) = s.split_at_checked(token_len(s))?;
    let rest = rest.strip_prefix(".eyJ")?;
    let (payload, signature) = rest.split_at_checked(token_len(rest))?;
    let signature = signature.strip_prefix('.')?;
    let length = token_len(signature);
    let end = s.len() - signature.len() + length;
    (header.len() >= 11 && payload.len() >= 8 && length >= 8 && word_end(s, end)).then_some(end)
}

fn assignment(s: &str) -> Option<usize> {
    assignment_parts(s).map(|(_, end)| end)
}

/// Returns the start of the value and the end of a credential assignment
/// such as `password = value`.
pub(super) fn assignment_parts(s: &str) -> Option<(usize, usize)> {
    let quote = s.chars().next().and_then(quote_pair);
    let key_start = quote.map_or(0, |(open, _)| open.len_utf8());
    let key_end = key_start
        + str_from(s, key_start)
            .bytes()
            .take_while(|b| b.is_ascii_alphabetic() || *b == b'_')
            .count();
    if !credential_key(str_range(s, key_start, key_end)) {
        return None;
    }
    let mut rest = str_from(s, key_end);
    if let Some((_, close)) = quote {
        rest = rest.strip_prefix(close)?;
    }
    rest = rest
        .trim_start_matches(|ch: char| ch.is_whitespace() && !matches!(ch, '\r' | '\n'))
        .strip_prefix(['=', ':', '\u{FF1A}'])?
        .trim_start_matches(|ch: char| ch.is_whitespace() && !matches!(ch, '\r' | '\n'));
    let end = if let Some((open, close)) = rest.chars().next().and_then(quote_pair) {
        let value = str_from(rest, open.len_utf8());
        if value.is_empty() || value.starts_with(close) {
            return None;
        }
        let mut escaped = false;
        let mut end = rest.len();
        for (offset, ch) in value.char_indices() {
            if !escaped && ch == close {
                end = offset + open.len_utf8() + close.len_utf8();
                break;
            }
            escaped = !escaped && ch == '\\';
        }
        end
    } else {
        rest.find(|ch: char| ch.is_whitespace() || ",;)}]".contains(ch))
            .unwrap_or(rest.len())
    };
    let value = s.len() - rest.len();
    (end != 0).then_some((value, value + end))
}

fn quote_pair(open: char) -> Option<(char, char)> {
    let close = match open {
        '\'' | '"' => open,
        '‘' => '’',
        '“' => '”',
        _ => return None,
    };
    Some((open, close))
}

pub(super) fn credential_key(key: &str) -> bool {
    "api_key apikey password passwd secret secret_key secret_access_key access_token auth_token client_secret aws_secret_access_key aws_secret_key"
        .split(' ')
        .any(|name| key.eq_ignore_ascii_case(name))
}

const ARMOR_FENCES: &str = "----- —– –—";

fn pem_start(s: &str) -> Option<(&str, &str)> {
    let rest = ARMOR_FENCES
        .split(' ')
        .find_map(|fence| s.strip_prefix(fence))?
        .strip_prefix("BEGIN ")?;
    let prefix = str_to(rest, floor_char_boundary(rest, 78));
    let (label_length, fence_length) = ARMOR_FENCES
        .split(' ')
        .filter_map(|fence| prefix.find(fence).map(|start| (start, fence.len())))
        .min()?;
    let label = str_to(rest, label_length);
    if label_length > 72
        || !label.contains("PRIVATE KEY")
        || !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" -_.".contains(&b))
    {
        return None;
    }
    let body = str_from(rest, label_length + fence_length);
    Some((label, body))
}

fn pem_end(body: &str, label: &str) -> Option<usize> {
    body.match_indices("END ")
        .filter(|&(start, _)| {
            ARMOR_FENCES.split(' ').any(|fence| {
                body.get(..start)
                    .is_some_and(|prefix| prefix.ends_with(fence))
            })
        })
        .find_map(|(start, _)| {
            let tail = body.get(start + 4..)?.strip_prefix(label)?;
            let rest = ARMOR_FENCES
                .split(' ')
                .find_map(|fence| tail.strip_prefix(fence))?;
            Some(body.len() - rest.len())
        })
}

pub(super) struct PrivateKeyContinuations;

impl VisitorMut for PrivateKeyContinuations {
    fn blocks(&mut self, blocks: &mut Vec<Block>) {
        let mut open: Option<String> = None;
        blocks.retain_mut(|block| {
            let text = match block {
                Block::Plain(line) | Block::Para(line) => stringify(line),
                Block::Header(head) => stringify(&head.2),
                Block::CodeBlock(code) => code.1.clone(),
                _ => {
                    open = None;
                    return true;
                }
            };
            if let Some(label) = open.take() {
                if let Some(end) = pem_end(&text, &label) {
                    let trailing = str_from(&text, end).trim_start();
                    if !trailing.is_empty() {
                        *block = Block::Para(vec![Inline::Str(text_from(trailing))]);
                        return true;
                    }
                    return false;
                }
                if armor_continuation(&text) {
                    open = Some(label);
                    return false;
                }
            }
            for (start, _) in text.match_indices(['-', '—', '–']) {
                if let Some((label, body)) = pem_start(str_from(&text, start))
                    && pem_end(body, label).is_none()
                {
                    open = Some(String::from(label));
                    break;
                }
            }
            true
        });
    }
}

fn armor_continuation(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("Version:")
        || text.starts_with("Comment:")
        || text.split_whitespace().next().is_some_and(|token| {
            (token.len() >= 16
                || token.contains('=')
                || (token.len().is_multiple_of(4) && token == text.trim_end()))
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        })
}

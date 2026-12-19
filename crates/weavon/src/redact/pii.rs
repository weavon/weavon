//! Detects personal data: email addresses, phone numbers, SSNs, IP addresses, payment cards and IBANs.

use std::net::{Ipv4Addr, Ipv6Addr};

use crate::shared::{str_from, str_to};

use super::{Category, Hit};

/// Sorts the spans and joins the spans that overlap. A joined span keeps
/// the category of its first span.
pub(super) fn merge_hits(mut hits: Vec<Hit>) -> Vec<Hit> {
    use weavon_ast::SortCold as _;
    hits.sort_cold_by_key(|&(start, end, _)| (start, std::cmp::Reverse(end)));
    let mut merged: Vec<Hit> = Vec::with_capacity(hits.len());
    for hit in hits {
        match merged.last_mut() {
            Some(last) if hit.0 < last.1 => last.1 = last.1.max(hit.1),
            _ => merged.push(hit),
        }
    }
    merged
}

/// Decodes each `%XX` escape of `text`, and each `+` after the first `?`,
/// which a URL query uses for a space. The second value gives, for each
/// byte of the decoded text and for its end, the offset in `text`.
/// Returns `None` when `text` has no escape. An escape that does not give
/// UTF-8 text stays encoded unless it is ASCII.
pub(super) fn percent_decoded(text: &str) -> Option<(String, Vec<usize>)> {
    let query = text.find('?').map_or(text.len(), |at| at + 1);
    if !text.contains('%') && !text[query..].contains('+') {
        return None;
    }
    let decode = |ascii_only: bool| {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut origin = Vec::with_capacity(bytes.len() + 1);
        let mut at = 0;
        while let Some(&b) = bytes.get(at) {
            let escaped = (b == b'%')
                .then(|| bytes.get(at + 1..at + 3))
                .flatten()
                .filter(|pair| pair.iter().all(u8::is_ascii_hexdigit))
                .and_then(|pair| std::str::from_utf8(pair).ok())
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .filter(|byte| !ascii_only || byte.is_ascii());
            origin.push(at);
            match escaped {
                Some(byte) => {
                    out.push(byte);
                    at += 3;
                }
                None if b == b'+' && at >= query => {
                    out.push(b' ');
                    at += 1;
                }
                None => {
                    out.push(b);
                    at += 1;
                }
            }
        }
        origin.push(bytes.len());
        (out, origin)
    };
    let (bytes, origin) = decode(false);
    let (decoded, origin) = match String::from_utf8(bytes) {
        Ok(decoded) => (decoded, origin),
        Err(_) => {
            let (bytes, origin) = decode(true);
            (String::from_utf8(bytes).ok()?, origin)
        }
    };
    (decoded != text).then_some((decoded, origin))
}

/// Maps fullwidth ASCII (`U+FF01..=U+FF5E`) to ASCII (`!`..=`~`) and strips
/// zero-width obfuscation characters (`U+200B`, `U+200C`, `U+200D`, `U+FEFF`).
/// Returns `None` when `text` contains none of those characters. The second
/// and third vectors give, for each byte of the normalized string, the
/// inclusive start and exclusive end byte offsets in `text`.
pub(super) fn normalize_obfuscated(text: &str) -> Option<(String, Vec<usize>, Vec<usize>)> {
    let needs_norm = text.chars().any(|ch| {
        matches!(
            ch,
            '\u{FF01}'..='\u{FF5E}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}'
        )
    });
    if !needs_norm {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut starts = Vec::with_capacity(text.len());
    let mut ends = Vec::with_capacity(text.len());
    for (idx, ch) in text.char_indices() {
        let end = idx + ch.len_utf8();
        match ch {
            '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' => {}
            '\u{FF01}'..='\u{FF5E}' => {
                if let Some(ascii) = char::from_u32(u32::from(ch) - 0xFEE0) {
                    out.push(ascii);
                    starts.push(idx);
                    ends.push(end);
                }
            }
            other => {
                let before = out.len();
                out.push(other);
                for _ in before..out.len() {
                    starts.push(idx);
                    ends.push(end);
                }
            }
        }
    }
    Some((out, starts, ends))
}

/// Returns the length of the user and the password of a URI such as
/// `postgres://user:pass@host`, from the start of the user name. `prefix`
/// is the text before `s`. A URI with no password gives 0.
pub(super) fn uri_credentials(s: &str, prefix: &str) -> usize {
    let Some(before) = prefix.strip_suffix("://") else {
        return 0;
    };
    let scheme = before
        .rsplit(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '+' | '-' | '.'))
        .next()
        .unwrap_or_default()
        .trim_start_matches(|c: char| !c.is_ascii_alphabetic());
    if scheme.is_empty() {
        return 0;
    }
    let length = s
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || b"-._~%!$&'()*+,;=:".contains(b))
        .count();
    if s.as_bytes().get(length) != Some(&b'@') {
        return 0;
    }
    match s.get(..length).and_then(|value| value.split_once(':')) {
        Some((_, password)) if !password.is_empty() => length,
        _ => 0,
    }
}

pub(super) fn best_match(
    best: (usize, Category),
    len: usize,
    start: usize,
    kind: Category,
) -> (usize, Category) {
    if len != 0 && start + len >= best.0 {
        (start + len, kind)
    } else {
        best
    }
}

pub(super) fn record(
    longest: &mut Vec<usize>,
    size: usize,
    start: usize,
    end: usize,
    is_pattern: bool,
) {
    if start < end {
        if longest.is_empty() {
            longest.resize(size, 0);
        }
        if let Some(slot) = longest.get_mut(start)
            && end > *slot >> 1
        {
            *slot = (end << 1) | usize::from(is_pattern);
        }
    }
}

fn is_latin_letter(ch: char) -> bool {
    matches!(
        ch,
        '\u{00C0}'..='\u{02AF}'
            | '\u{1D00}'..='\u{1DBF}'
            | '\u{1E00}'..='\u{1EFF}'
            | '\u{2C60}'..='\u{2C7F}'
            | '\u{A720}'..='\u{A7FF}'
            | '\u{AB30}'..='\u{AB6F}'
            | '\u{FF21}'..='\u{FF3A}'
            | '\u{FF41}'..='\u{FF5A}'
            | '\u{10780}'..='\u{107BF}'
            | '\u{1DF00}'..='\u{1DFFF}'
    )
}

pub(super) fn word(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || ch == '_'
        || ch.is_numeric()
        || (is_latin_letter(ch) && ch.is_alphabetic())
}

pub(super) fn word_end(s: &str, end: usize) -> bool {
    !str_from(s, end).starts_with(word)
}

pub(super) fn email_local(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b".!$%'*+^_`{|}~-".contains(&b)
}

pub(super) fn email(text: &str) -> usize {
    let s = text.as_bytes();
    let local = s.iter().take(65).take_while(|&&b| email_local(b)).count();
    let Some(local_bytes) = s.get(..local) else {
        return 0;
    };
    if local == 0
        || local > 64
        || s.get(local) != Some(&b'@')
        || local_bytes.first() == Some(&b'.')
        || local_bytes.last() == Some(&b'.')
        || local_bytes.windows(2).any(|w| w == b"..")
    {
        return 0;
    }
    let domain = s.get(local + 1..).unwrap_or(&[]);
    let count = domain
        .iter()
        .take(255)
        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'-' || **b == b'.')
        .count();
    let end = count - usize::from(count > 0 && domain.get(count.wrapping_sub(1)) == Some(&b'.'));
    if end > 253 || !word_end(text, local + 1 + count) {
        return 0;
    }
    let mut labels = domain.get(..end).unwrap_or(&[]).split(|b| *b == b'.');
    let valid_label = |label: &[u8]| {
        (1..=63).contains(&label.len())
            && label.first() != Some(&b'-')
            && label.last() != Some(&b'-')
    };
    if !labels.next().is_some_and(valid_label) {
        return 0;
    }
    let mut tld: &[u8] = &[];
    for label in labels {
        if !valid_label(label) {
            return 0;
        }
        tld = label;
    }
    if tld.len() >= 2 && (tld.iter().all(u8::is_ascii_alphabetic) || tld.starts_with(b"xn--")) {
        local + 1 + end
    } else {
        0
    }
}

pub(super) fn pii_matches(
    s: &str,
    prefix: &str,
    prev: char,
    mut best: (usize, Category),
) -> (usize, Category) {
    let start = prefix.len();
    let Some(&first) = s.as_bytes().first() else {
        return best;
    };
    if first.is_ascii_alphabetic() {
        best = best_match(best, iban(s), start, Category::Iban);
    }
    if (first.is_ascii_hexdigit() || first == b':') && prev != '.' {
        best = best_match(best, ip(s, prefix, prev), start, Category::Ip);
    }
    let prev_before = prefix
        .strip_suffix(prev)
        .and_then(|rest| rest.chars().next_back());
    let numeric_sep = matches!(prev, '-' | '.') && prev_before.is_some_and(|c| c.is_ascii_digit());
    if (first.is_ascii_digit() || matches!(first, b'+' | b'(')) && !numeric_sep && prev != '+' {
        let phone_len = phone(s);
        let dotted_version =
            phone_len > 0 && is_dotted_numeric(str_to(s, phone_len)) && is_version_context(prefix);
        if !dotted_version {
            best = best_match(best, phone_len, start, Category::Phone);
        }
        best = best_match(best, card(s), start, Category::Card);
        best = best_match(best, ssn(s), start, Category::Ssn);
    }
    best
}

fn ssn(text: &str) -> usize {
    let s = text.as_bytes();
    let [a, b, c, b'-', d, e, b'-', f, g, h, i, ..] = s else {
        return 0;
    };
    if [*a, *b, *c, *d, *e, *f, *g, *h, *i]
        .iter()
        .all(u8::is_ascii_digit)
        && *a != b'9'
        && !matches!([*a, *b, *c], [b'0', b'0', b'0'] | [b'6', b'6', b'6'])
        && [*d, *e] != *b"00"
        && [*f, *g, *h, *i] != *b"0000"
        && word_end(text, 11)
        && s.get(11) != Some(&b'-')
    {
        11
    } else {
        0
    }
}

fn ip(s: &str, prefix: &str, prev: char) -> usize {
    let bytes = s.as_bytes();
    let n = bytes
        .iter()
        .take(47)
        .take_while(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'))
        .count();
    let end = n - usize::from(n > 0 && bytes.get(n.wrapping_sub(1)) == Some(&b'.'));
    if end == 0 || end > 45 || !word_end(s, n) {
        return 0;
    }
    let candidate = str_to(s, end);
    if prev != ':'
        && (!candidate.starts_with(':') || !word(prev))
        && candidate.parse::<Ipv6Addr>().is_ok()
    {
        let groups = candidate
            .split(':')
            .filter(|group| !group.is_empty())
            .count();
        let has_digit = candidate.bytes().any(|b| b.is_ascii_digit());
        let valid_v6 = candidate == "::1"
            || groups >= 4
            || (groups == 3 && has_digit)
            || (candidate.starts_with("::") && candidate.contains('.'))
            || (groups == 2
                && candidate
                    .split("::")
                    .next()
                    .is_some_and(|g| g.len() == 4 && g.bytes().any(|b| b.is_ascii_digit())));
        if valid_v6 {
            return end;
        }
    }
    // An IPv4 address can have a port.
    let host = candidate
        .split_once(':')
        .filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit()))
        .map_or(candidate, |(host, _)| host);
    if host.parse::<Ipv4Addr>().is_err() {
        return 0;
    }
    if is_version_context(prefix) {
        return 0;
    }
    host.len()
}

fn is_version_context(prefix: &str) -> bool {
    let previous_word = prefix
        .trim_end_matches(|ch: char| {
            ch.is_whitespace() || matches!(ch, ':' | '\u{FF1A}' | '=' | '-' | '#' | '(' | '[' | '.')
        })
        .rsplit(|ch| !word(ch))
        .next()
        .unwrap_or_default();
    "v version release"
        .split(' ')
        .any(|name| previous_word.eq_ignore_ascii_case(name))
}

fn is_dotted_numeric(text: &str) -> bool {
    text.contains('.') && text.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn phone(text: &str) -> usize {
    let s = text.as_bytes();
    let mut pos = usize::from(s.first() == Some(&b'+'));
    let international = pos == 1;
    let mut digits = [0u8; 15];
    let mut count = 0;
    let mut grouped = false;
    let mut paren = false;
    let mut groups = [0usize; 8];
    let mut group = 0;
    let mut best = 0;
    while pos < 32
        && let Some(&b) = s.get(pos)
    {
        if b.is_ascii_digit() {
            let Some(dslot) = digits.get_mut(count) else {
                break;
            };
            *dslot = b;
            count += 1;
            if let Some(g) = groups.get_mut(group) {
                *g += 1;
            }
        } else if b == b'(' && !paren && (pos <= 1 || s.get(pos.wrapping_sub(1)) == Some(&b' ')) {
            paren = true;
        } else if b == b')' && paren && pos > 0 && s.get(pos - 1).is_some_and(u8::is_ascii_digit) {
            paren = false;
        } else if !matches!(b, b' ' | b'-' | b'.')
            || !s
                .get(pos + 1)
                .is_some_and(|b| b.is_ascii_digit() || *b == b'(')
        {
            break;
        }
        if !b.is_ascii_digit() && groups.get(group).copied().unwrap_or(0) != 0 {
            grouped = true;
            group += 1;
            if group == groups.len() {
                break;
            }
        }
        pos += 1;
        if !b.is_ascii_digit()
            || paren
            || !word_end(text, pos)
            || s.get(pos..pos + 2)
                .is_some_and(|pair| matches!(pair, [b'-' | b'.', d] if d.is_ascii_digit()))
        {
            continue;
        }
        let nanp = match (count, groups.get(..=group).unwrap_or(&[])) {
            (10, [3, 3, 4]) => digits[0] >= b'2' && (digits[3] >= b'2' || &digits[..3] == b"555"),
            (11, [1, 3, 3, 4]) => {
                digits[0] == b'1'
                    && digits[1] >= b'2'
                    && (digits[4] >= b'2' || &digits[1..4] == b"555")
            }
            _ => false,
        };
        if (international && (8..=15).contains(&count) && digits[0] >= b'1') || (grouped && nanp) {
            best = pos;
        }
    }
    best
}

fn card(text: &str) -> usize {
    let s = text.as_bytes();
    if !s.first().is_some_and(u8::is_ascii_digit) {
        return 0;
    }
    let mut digits = [0u8; 19];
    let (mut count, mut pos, mut best) = (0, 0, 0);
    while let Some(&b) = s.get(pos) {
        if b.is_ascii_digit() {
            let Some(dslot) = digits.get_mut(count) else {
                break;
            };
            *dslot = b - b'0';
            count += 1;
            let cur = digits.get(..count).unwrap_or(&[]);
            if count >= 13
                && word_end(text, pos + 1)
                && !s
                    .get(pos + 1..pos + 3)
                    .is_some_and(|p| matches!(p, [b'-', d] if d.is_ascii_digit()))
                && card_prefix(cur)
            {
                let sum: u32 = cur
                    .iter()
                    .rev()
                    .enumerate()
                    .map(|(i, d)| {
                        let d = u32::from(*d);
                        if i % 2 == 0 {
                            d
                        } else {
                            d * 2 - 9 * u32::from(d > 4)
                        }
                    })
                    .sum();
                if sum.is_multiple_of(10) {
                    best = pos + 1;
                }
            }
        } else if !matches!(b, b' ' | b'-') || !s.get(pos + 1).is_some_and(u8::is_ascii_digit) {
            break;
        }
        pos += 1;
    }
    best
}

fn card_prefix(s: &[u8]) -> bool {
    let [a, b, c, d, ..] = s else {
        return false;
    };
    let head =
        (u16::from(*a) * 1000) + (u16::from(*b) * 100) + (u16::from(*c) * 10) + u16::from(*d);
    match head {
        4000..=4999 => matches!(s.len(), 13 | 16 | 19),
        2221..=2720 | 5100..=5599 => s.len() == 16,
        3400..=3499 | 3700..=3799 => s.len() == 15,
        3000..=3059 | 3600..=3699 | 3800..=3999 => s.len() == 14,
        3528..=3589 | 6200..=6299 => (16..=19).contains(&s.len()),
        6011 | 6440..=6599 => matches!(s.len(), 16 | 19),
        _ => false,
    }
}

fn iban(text: &str) -> usize {
    let [c0, c1, d0, d1, ..] = text.as_bytes() else {
        return 0;
    };
    if !d0.is_ascii_digit() || !d1.is_ascii_digit() {
        return 0;
    }
    let s = text.as_bytes();
    let country = [c0.to_ascii_uppercase(), c1.to_ascii_uppercase()];
    // National BBAN formats from the Swift IBAN Registry, release 101.
    // Each letter denotes a digit (n), a letter (a), or either (c).
    let shape: &[u8] = match &country {
        b"AD" => b"nnnnnnnncccccccccccc",
        b"AE" | b"IL" | b"SO" | b"TL" => b"nnnnnnnnnnnnnnnnnnn",
        b"AL" | b"CY" => b"nnnnnnnncccccccccccccccc",
        b"AT" | b"BA" | b"EE" | b"LT" | b"MN" | b"XK" => b"nnnnnnnnnnnnnnnn",
        b"AZ" => b"aaaacccccccccccccccccccc",
        b"BE" => b"nnnnnnnnnnnn",
        b"BG" => b"aaaannnnnncccccccc",
        b"BH" => b"aaaacccccccccccccc",
        b"BI" | b"DJ" | b"MR" => b"nnnnnnnnnnnnnnnnnnnnnnn",
        b"BR" => b"nnnnnnnnnnnnnnnnnnnnnnnac",
        b"BY" => b"ccccnnnncccccccccccccccc",
        b"CH" | b"LI" => b"nnnnncccccccccccc",
        b"CR" | b"DE" | b"ME" | b"RS" | b"VA" => b"nnnnnnnnnnnnnnnnnn",
        b"CZ" | b"ES" | b"SE" | b"SK" | b"TN" => b"nnnnnnnnnnnnnnnnnnnn",
        b"DK" | b"FI" | b"FO" | b"GL" | b"SD" => b"nnnnnnnnnnnnnn",
        b"DO" => b"ccccnnnnnnnnnnnnnnnnnnnn",
        b"EG" => b"nnnnnnnnnnnnnnnnnnnnnnnnn",
        b"FK" => b"aannnnnnnnnnnn",
        b"FR" | b"MC" => b"nnnnnnnnnncccccccccccnn",
        b"GB" | b"IE" => b"aaaannnnnnnnnnnnnn",
        b"GE" => b"aannnnnnnnnnnnnnnn",
        b"GI" => b"aaaaccccccccccccccc",
        b"GR" => b"nnnnnnncccccccccccccccc",
        b"GT" => b"cccccccccccccccccccccccc",
        b"HN" | b"NI" | b"SV" => b"aaaannnnnnnnnnnnnnnnnnnn",
        b"HR" => b"nnnnnnnnnnnnnnnnn",
        b"HU" | b"PL" => b"nnnnnnnnnnnnnnnnnnnnnnnn",
        b"IQ" => b"aaaannnnnnnnnnnnnnn",
        b"IS" => b"nnnnnnnnnnnnnnnnnnnnnn",
        b"IT" | b"SM" => b"annnnnnnnnncccccccccccc",
        b"JO" | b"YE" => b"aaaannnncccccccccccccccccc",
        b"KW" => b"aaaacccccccccccccccccccccc",
        b"KZ" | b"LU" => b"nnnccccccccccccc",
        b"LB" => b"nnnncccccccccccccccccccc",
        b"LC" => b"aaaacccccccccccccccccccccccc",
        b"LV" => b"aaaaccccccccccccc",
        b"LY" | b"PT" | b"ST" => b"nnnnnnnnnnnnnnnnnnnnn",
        b"MD" => b"cccccccccccccccccccc",
        b"MK" => b"nnnccccccccccnn",
        b"MT" => b"aaaannnnncccccccccccccccccc",
        b"MU" => b"aaaannnnnnnnnnnnnnnnnnnaaa",
        b"NL" => b"aaaannnnnnnnnn",
        b"NO" => b"nnnnnnnnnnn",
        b"OM" => b"nnncccccccccccccccc",
        b"PK" | b"RO" => b"aaaacccccccccccccccc",
        b"PS" | b"QA" => b"aaaaccccccccccccccccccccc",
        b"RU" => b"nnnnnnnnnnnnnnccccccccccccccc",
        b"SA" => b"nncccccccccccccccccc",
        b"SC" => b"aaaannnnnnnnnnnnnnnnnnnnaaa",
        b"SI" => b"nnnnnnnnnnnnnnn",
        b"TR" => b"nnnnnncccccccccccccccc",
        b"UA" => b"nnnnnnccccccccccccccccccc",
        b"VG" => b"aaaannnnnnnnnnnnnnnn",
        _ => return 0,
    };
    let check = (d0 - b'0') * 10 + d1 - b'0';
    if !(2..=98).contains(&check) {
        return 0;
    }
    let mut end = 4;
    let mut rem = 0_u32;
    for (index, &kind) in shape.iter().enumerate() {
        if index % 4 == 0 && s.get(end) == Some(&b' ') {
            end += 1;
        }
        let Some(&b) = s.get(end) else { return 0 };
        let valid = match kind {
            b'n' => b.is_ascii_digit(),
            b'a' => b.is_ascii_alphabetic(),
            _ => b.is_ascii_alphanumeric(),
        };
        if !valid {
            return 0;
        }
        rem = iban_digit(rem, b);
        end += 1;
    }
    for b in [*c0, *c1, *d0, *d1] {
        rem = iban_digit(rem, b);
    }
    if rem == 1 && word_end(text, end) {
        end
    } else {
        0
    }
}

fn iban_digit(rem: u32, b: u8) -> u32 {
    if b.is_ascii_digit() {
        (rem * 10 + u32::from(b - b'0')) % 97
    } else {
        (rem * 100 + u32::from(b.to_ascii_uppercase() - b'A' + 10)) % 97
    }
}

//! Ordered per-expression canonical math tokenization and verification.

use super::tokens::{flush_tok, push_char_tok};

pub(super) const MATH_KEPT: u8 = 0;
pub(super) const MATH_LOST: u8 = 1;
pub(super) const MATH_UNCHECKED: u8 = 2;

pub(super) const MATH_FLAG_SVG_PATH: u8 = 1;
pub(super) const MATH_FLAG_HAS_TEX: u8 = 2;

const MODE_TEX: u8 = 0;
const MODE_VIS: u8 = 1;
const MODE_FLAT: u8 = 2;

#[cold]
#[inline(never)]
pub(super) fn push_tok(out: &mut Vec<String>, s: &str) {
    out.push(s.to_owned());
}

#[cold]
#[inline(never)]
fn emit_tok(out: &mut Vec<String>, flat: bool, s: &str) {
    if flat {
        out.push(weavon_data::concat2("B", s));
    } else {
        push_tok(out, s);
    }
}

#[cold]
#[inline(never)]
fn emit_char(out: &mut Vec<String>, flat: bool, ch: char) {
    if flat {
        let mut s = String::with_capacity(1 + ch.len_utf8());
        s.push('B');
        s.push(ch);
        out.push(s);
    } else {
        push_char_tok(out, ch);
    }
}

#[cold]
#[inline(never)]
pub(super) fn push_math_tex(is_output: bool, canon: String, out: &mut Vec<String>) {
    if is_output {
        let flags = if canon.is_empty() {
            0
        } else {
            MATH_FLAG_HAS_TEX
        };
        out.push(encode_math_out(flags, &canon, "", ""));
    } else {
        out.push(canon);
    }
}

#[cold]
#[inline(never)]
fn map_char(pairs: &str, ch: char) -> Option<char> {
    let mut it = pairs.chars();
    while let (Some(k), Some(v)) = (it.next(), it.next()) {
        if k == ch {
            return Some(v);
        }
    }
    None
}

#[cold]
#[inline(never)]
fn fold_math_alnum(ch: char) -> char {
    let u = ch as u32;
    if (0x1D400..=0x1D6A3).contains(&u) {
        let rem = ((u - 0x1D400) % 52) as u8;
        return if rem < 26 {
            b'A' + rem
        } else {
            b'a' + rem - 26
        } as char;
    }
    if (0x1D7CE..=0x1D7FF).contains(&u) {
        return (b'0' + ((u - 0x1D7CE) % 10) as u8) as char;
    }
    map_char(
        "\u{210E}h\u{2212}-\u{2217}*\u{03F5}ε\u{03D5}φ\u{03D1}θ\u{03F1}ρ\u{03C2}σ\u{03D6}π\u{03F0}κ\u{2A7D}≤\u{2A7E}≥\u{27F9}⇒\u{27F8}⇐\u{27FA}⇔\u{27F6}→\u{27F5}←\u{27F7}↔",
        ch,
    )
    .unwrap_or(ch)
}

fn is_invisible_math(ch: char) -> bool {
    matches!(ch, '\u{2061}'..='\u{2064}' | '\u{200B}'..='\u{200D}' | '\u{FEFF}')
}

fn is_kept_math_punct(ch: char) -> bool {
    "+-*/=<>()[]{}|!?%,;:\\\u{00B1}\u{00D7}\u{00F7}\u{00B7}\u{2022}\u{2026}\u{2032}\u{25B3}\u{27E8}\u{27E9}"
        .contains(ch)
        || ('\u{2100}'..='\u{23FF}').contains(&ch)
}

fn is_sup_base_punct(ch: char) -> bool {
    ")]}|‖⟩∑∏∫∮⋃⋂".contains(ch)
}

fn decode_script(ch: char, is_sup: bool) -> Option<char> {
    if is_sup {
        if ('\u{2074}'..='\u{2079}').contains(&ch) {
            return Some((b'4' + (ch as u32 - 0x2074) as u8) as char);
        }
        map_char(
            "\u{2070}0\u{00B9}1\u{00B2}2\u{00B3}3\u{207A}+\u{207B}-\u{207C}=\u{2071}i\u{207F}n",
            ch,
        )
    } else {
        if ('\u{2080}'..='\u{2089}').contains(&ch) {
            return Some((b'0' + (ch as u32 - 0x2080) as u8) as char);
        }
        map_char("\u{208A}+\u{208B}-\u{208C}=", ch)
    }
}

fn is_transparent_tex_cmd(cmd: &str) -> bool {
    weavon_data::cold::get(weavon_data::cold::AUDIT_MATH)
        .lines()
        .next()
        .is_some_and(|line| line.split('\t').any(|w| w == cmd))
}

fn strip_outer_math_delims(raw: &str) -> &str {
    let t = raw.trim();
    for (open, close) in [("$$", "$$"), ("$", "$"), ("\\(", "\\)"), ("\\[", "\\]")] {
        if let Some(inner) = t.strip_prefix(open).and_then(|s| s.strip_suffix(close)) {
            return inner;
        }
    }
    t
}

fn skip_tex_ws(s: &str, i: &mut usize) {
    let b = s.as_bytes();
    while *i < b.len() {
        if b[*i].is_ascii_whitespace() {
            *i += 1;
        } else if b[*i] == b'%' {
            while *i < b.len() && b[*i] != b'\n' {
                *i += 1;
            }
        } else {
            break;
        }
    }
}

#[cold]
#[inline(never)]
fn read_braced_slice<'a>(s: &'a str, i: &mut usize) -> Option<&'a str> {
    skip_tex_ws(s, i);
    let b = s.as_bytes();
    if b.get(*i) != Some(&b'{') {
        return None;
    }
    *i += 1;
    let start = *i;
    let mut depth = 1usize;
    while *i < b.len() && depth > 0 {
        if b[*i] == b'\\' && *i + 1 < b.len() {
            *i += 2;
            continue;
        }
        if b[*i] == b'{' {
            depth += 1;
        } else if b[*i] == b'}' {
            depth -= 1;
            if depth == 0 {
                let slice = &s[start..*i];
                *i += 1;
                return Some(slice);
            }
        }
        *i += 1;
    }
    Some(&s[start..*i])
}

#[cold]
#[inline(never)]
fn parse_tex_arg(s: &str, i: &mut usize, out: &mut Vec<String>, depth: usize) {
    if depth > 24 {
        return;
    }
    skip_tex_ws(s, i);
    if let Some(group) = read_braced_slice(s, i) {
        parse_math_seq(group, MODE_TEX, out, depth + 1);
        return;
    }
    let b = s.as_bytes();
    if *i >= b.len() {
        return;
    }
    if b[*i] == b'\\' && *i + 1 < b.len() {
        let start = *i;
        *i += 1;
        if b[*i].is_ascii_alphabetic() {
            while *i < b.len() && b[*i].is_ascii_alphabetic() {
                *i += 1;
            }
        } else {
            *i += 1;
        }
        parse_math_seq(&s[start..*i], MODE_TEX, out, depth + 1);
    } else if let Some(ch) = s[*i..].chars().next() {
        let end = *i + ch.len_utf8();
        parse_math_seq(&s[*i..end], MODE_TEX, out, depth + 1);
        *i = end;
    }
}

#[cold]
#[inline(never)]
fn push_unicode_script_run(
    s: &str,
    i: &mut usize,
    is_sup: bool,
    emit: bool,
    flat: bool,
    out: &mut Vec<String>,
) {
    if emit {
        emit_tok(out, flat, if is_sup { "#^{" } else { "#_{" });
    }
    let mut digits = if flat {
        String::from("B")
    } else {
        String::new()
    };
    let min_len = usize::from(flat);
    while *i < s.len() {
        let Some(ch) = s[*i..].chars().next() else {
            break;
        };
        let Some(base) = decode_script(ch, is_sup) else {
            break;
        };
        *i += ch.len_utf8();
        if emit {
            if base.is_ascii_digit() {
                digits.push(base);
            } else {
                if digits.len() > min_len {
                    flush_tok(&mut digits, out);
                    if flat {
                        digits.push('B');
                    }
                }
                emit_char(out, flat, base);
            }
        }
    }
    if emit {
        if digits.len() > min_len {
            flush_tok(&mut digits, out);
        }
        emit_tok(out, flat, "#}");
    }
}

#[cold]
#[inline(never)]
fn parse_tex_cmd(s: &str, i: &mut usize, out: &mut Vec<String>, depth: usize) -> bool {
    let b = s.as_bytes();
    if b[*i].is_ascii_alphabetic() {
        let start = *i;
        while *i < b.len() && b[*i].is_ascii_alphabetic() {
            *i += 1;
        }
        let cmd = &s[start..*i];
        match cmd {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                push_tok(out, "#F{");
                parse_tex_arg(s, i, out, depth + 1);
                push_tok(out, "#F/");
                parse_tex_arg(s, i, out, depth + 1);
                push_tok(out, "#F}");
                true
            }
            "sqrt" => {
                skip_tex_ws(s, i);
                push_tok(out, "#R{");
                if b.get(*i) == Some(&b'[') {
                    let end_opt = s[*i + 1..].find(']').map_or(b.len(), |p| *i + 1 + p);
                    let deg = &s[*i + 1..end_opt];
                    *i = (end_opt + 1).min(b.len());
                    push_tok(out, "[");
                    parse_math_seq(deg, MODE_TEX, out, depth + 1);
                    push_tok(out, "]");
                }
                parse_tex_arg(s, i, out, depth + 1);
                push_tok(out, "#R}");
                true
            }
            "begin" | "end" => {
                let is_begin = cmd == "begin";
                if let Some(env) = read_braced_slice(s, i) {
                    let delim = match env.trim() {
                        "pmatrix" => Some(if is_begin { "(" } else { ")" }),
                        "bmatrix" => Some(if is_begin { "[" } else { "]" }),
                        "vmatrix" => Some("|"),
                        "Bmatrix" => Some(if is_begin { "{" } else { "}" }),
                        "Vmatrix" => Some("‖"),
                        _ => None,
                    };
                    if let Some(d) = delim {
                        push_tok(out, d);
                    }
                }
                !is_begin
            }
            _ if is_transparent_tex_cmd(cmd) => {
                if matches!(cmd, "left" | "right" | "middle") {
                    skip_tex_ws(s, i);
                    if b.get(*i) == Some(&b'.') {
                        *i += 1;
                    }
                }
                false
            }
            _ => {
                if let Some(val) = weavon_data::cold::lookup(weavon_data::cold::AUDIT_MATH, cmd) {
                    if val.len() > 1 && val.bytes().all(|c| c.is_ascii_alphabetic()) {
                        for ch in val.chars() {
                            push_char_tok(out, ch);
                        }
                    } else {
                        push_tok(out, val);
                    }
                } else {
                    out.push(weavon_data::concat2("\\", cmd));
                }
                true
            }
        }
    } else {
        let esc = b[*i] as char;
        *i += 1;
        match esc {
            '{' | '}' => {
                push_char_tok(out, esc);
                esc == '}'
            }
            '|' => {
                push_tok(out, "‖");
                true
            }
            '(' | ')' | '[' | ']' | ',' | ';' | ':' | '!' | ' ' | '/' | '\\' => false,
            _ => {
                push_char_tok(out, esc);
                false
            }
        }
    }
}

#[cold]
#[inline(never)]
fn parse_math_seq(s: &str, mode: u8, out: &mut Vec<String>, depth: usize) {
    if depth > 24 {
        return;
    }
    let flat = mode == MODE_FLAT;
    let b = s.as_bytes();
    let mut i = 0;
    let mut prev_ok_for_sup = false;
    while i < b.len() {
        if mode == MODE_TEX {
            skip_tex_ws(s, &mut i);
            if i >= b.len() {
                break;
            }
            if b[i] == b'\\' && i + 1 < b.len() {
                i += 1;
                prev_ok_for_sup = parse_tex_cmd(s, &mut i, out, depth);
                continue;
            }
            match b[i] {
                b'^' | b'_' => {
                    let tag = if b[i] == b'^' { "#^{" } else { "#_{" };
                    i += 1;
                    push_tok(out, tag);
                    parse_tex_arg(s, &mut i, out, depth + 1);
                    push_tok(out, "#}");
                    prev_ok_for_sup = true;
                    continue;
                }
                b'{' => {
                    if let Some(group) = read_braced_slice(s, &mut i) {
                        parse_math_seq(group, MODE_TEX, out, depth + 1);
                        prev_ok_for_sup = true;
                    }
                    continue;
                }
                b'}' | b'&' => {
                    i += 1;
                    prev_ok_for_sup = false;
                    continue;
                }
                _ => {}
            }
        }
        let Some(raw_ch) = s[i..].chars().next() else {
            break;
        };
        if raw_ch.is_whitespace() || is_invisible_math(raw_ch) {
            if flat {
                prev_ok_for_sup = false;
            }
            i += raw_ch.len_utf8();
            continue;
        }
        if decode_script(raw_ch, true).is_some() || decode_script(raw_ch, false).is_some() {
            let is_sup = decode_script(raw_ch, true).is_some();
            push_unicode_script_run(s, &mut i, is_sup, !is_sup || prev_ok_for_sup, flat, out);
            prev_ok_for_sup = true;
            continue;
        }
        let ch = fold_math_alnum(raw_ch);
        if ch.is_ascii_digit() {
            let mut digits = if flat {
                String::from("B")
            } else {
                String::new()
            };
            while i < b.len() {
                let Some(c) = s[i..].chars().next() else {
                    break;
                };
                let fc = fold_math_alnum(c);
                if fc.is_ascii_digit() {
                    digits.push(fc);
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            out.push(digits);
            prev_ok_for_sup = true;
            continue;
        }
        if flat && ch.is_ascii_alphabetic() {
            let start = out.len();
            while i < b.len() {
                let Some(c) = s[i..].chars().next() else {
                    break;
                };
                let fc = fold_math_alnum(c);
                if fc.is_ascii_alphabetic() {
                    let mut tok = String::with_capacity(2);
                    tok.push('M');
                    tok.push(fc);
                    out.push(tok);
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            let len = out.len() - start;
            if len == 1 {
                out[start].replace_range(0..1, "B");
            } else if len > 1 {
                out[start].replace_range(0..1, "S");
                out[start + len - 1].replace_range(0..1, "E");
            }
            prev_ok_for_sup = true;
            continue;
        }
        i += raw_ch.len_utf8();
        if ch == '.' {
            let prev_digits = out.last().is_some_and(|t| {
                let body = if flat { &t[1..] } else { t.as_str() };
                !body.is_empty() && body.bytes().all(|c| c.is_ascii_digit())
            });
            if prev_digits && s[i..].bytes().next().is_some_and(|c| c.is_ascii_digit()) {
                emit_char(out, flat, '.');
            }
            prev_ok_for_sup = false;
        } else if ch.is_alphabetic() {
            emit_char(out, flat, ch);
            prev_ok_for_sup = true;
        } else if is_kept_math_punct(ch) {
            emit_char(out, flat, ch);
            prev_ok_for_sup = is_sup_base_punct(ch);
        } else {
            prev_ok_for_sup = false;
        }
    }
}

fn find_script_end(tokens: &[String], open_idx: usize, strip_tag: bool) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, tok) in tokens.iter().enumerate().skip(open_idx) {
        let t = if strip_tag { &tok[1..] } else { tok.as_str() };
        match t {
            "#^{" | "#_{" => depth += 1,
            "#}" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx + 1);
                }
            }
            _ => {}
        }
    }
    None
}

#[cold]
#[inline(never)]
pub(super) fn normalize_script_order(tokens: &mut [String], strip_tag: bool) {
    let mut i = 0;
    while i < tokens.len() {
        let t = if strip_tag {
            &tokens[i][1..]
        } else {
            tokens[i].as_str()
        };
        if t == "#^{"
            && let Some(sup_end) = find_script_end(tokens, i, strip_tag)
            && sup_end < tokens.len()
        {
            let next_t = if strip_tag {
                &tokens[sup_end][1..]
            } else {
                tokens[sup_end].as_str()
            };
            if next_t == "#_{"
                && let Some(sub_end) = find_script_end(tokens, sup_end, strip_tag)
            {
                tokens[i..sub_end].rotate_left(sup_end - i);
                i = sub_end;
                continue;
            }
        }
        i += 1;
    }
}

#[cold]
#[inline(never)]
pub(super) fn canonicalize_tex(tex: &str) -> String {
    let mut tokens = Vec::new();
    parse_math_seq(strip_outer_math_delims(tex), MODE_TEX, &mut tokens, 0);
    normalize_script_order(&mut tokens, false);
    tokens.join(" ")
}

#[cold]
#[inline(never)]
pub(super) fn canonicalize_math_visible(raw: &str) -> String {
    let mut tokens = Vec::new();
    for piece in raw.split_ascii_whitespace() {
        if matches!(
            piece,
            "#F{" | "#F/" | "#F}" | "#^{" | "#_{" | "#}" | "#R{" | "#R}"
        ) {
            push_tok(&mut tokens, piece);
        } else {
            parse_math_seq(piece, MODE_VIS, &mut tokens, 0);
        }
    }
    normalize_script_order(&mut tokens, false);
    tokens.join(" ")
}

#[cold]
#[inline(never)]
pub(super) fn push_flat_math_tokens(text: &str, out: &mut Vec<String>) {
    parse_math_seq(text, MODE_FLAT, out, 0);
}

#[cold]
#[inline(never)]
pub(super) fn push_canonical_as_flat(canon: &str, out: &mut Vec<String>) {
    for tok in canon.split_ascii_whitespace() {
        emit_tok(out, true, tok);
    }
}

#[cold]
#[inline(never)]
pub(super) fn encode_math_out(flags: u8, primary: &str, visible: &str, secondary: &str) -> String {
    let mut s = String::with_capacity(primary.len() + visible.len() + secondary.len() + 4);
    s.push((b'0' + flags) as char);
    s.push('\x1e');
    s.push_str(primary);
    s.push('\x1e');
    s.push_str(visible);
    s.push('\x1e');
    s.push_str(secondary);
    s
}

fn decode_math_out(encoded: &str) -> (u8, &str, &str, &str) {
    let mut parts = encoded.split('\x1e');
    let flags = parts
        .next()
        .and_then(|s| s.as_bytes().first().copied())
        .unwrap_or(b'0')
        .saturating_sub(b'0');
    let primary = parts.next().unwrap_or("");
    let visible = parts.next().unwrap_or("");
    let secondary = parts.next().unwrap_or("");
    (flags, primary, visible, secondary)
}

fn is_unknown_cmd(tok: &str) -> bool {
    tok.starts_with('\\') && tok.len() > 1
}

fn svg_visible_matches(src: &str, vis: &str) -> bool {
    let mut v_iter = vis.split_ascii_whitespace().peekable();
    for st in src.split_ascii_whitespace() {
        if v_iter.peek() == Some(&st) {
            v_iter.next();
        } else if !matches!(
            st,
            "#R{" | "#R}" | "(" | ")" | "[" | "]" | "{" | "}" | "|" | "‖" | "⟨" | "⟩"
        ) {
            return false;
        }
    }
    v_iter.next().is_none()
}

fn visual_matches_known_tokens(src: &str, vis: &str) -> bool {
    let mut v_iter = vis.split_ascii_whitespace();
    let mut any_known = false;
    for st in src.split_ascii_whitespace() {
        if is_unknown_cmd(st) {
            continue;
        }
        any_known = true;
        if !v_iter.any(|vt| vt == st) {
            return false;
        }
    }
    any_known || !vis.is_empty()
}

#[cold]
#[inline(never)]
fn match_one_math(src: &str, out_enc: &str) -> u8 {
    let (flags, primary, visible, secondary) = decode_math_out(out_enc);
    if src.is_empty() {
        return MATH_KEPT;
    }
    let has_tex = flags & MATH_FLAG_HAS_TEX != 0;
    let svg_has_path = flags & MATH_FLAG_SVG_PATH != 0;
    let has_unknown = src.split_ascii_whitespace().any(is_unknown_cmd);

    let mut checked_any = false;
    let mut unchecked = false;

    for label in [primary, secondary] {
        if label.is_empty() {
            continue;
        }
        checked_any = true;
        if label != src {
            if !has_tex && has_unknown && visual_matches_known_tokens(src, label) {
                unchecked = true;
            } else {
                return MATH_LOST;
            }
        }
    }

    if !visible.is_empty() {
        checked_any = true;
        let vis_ok = if svg_has_path {
            svg_visible_matches(src, visible)
        } else {
            visible == src
        };
        if !vis_ok {
            if !has_tex && has_unknown && visual_matches_known_tokens(src, visible) {
                unchecked = true;
            } else {
                return MATH_LOST;
            }
        }
    }

    if !checked_any {
        return if !has_tex && has_unknown {
            MATH_UNCHECKED
        } else {
            MATH_LOST
        };
    }
    if unchecked { MATH_UNCHECKED } else { MATH_KEPT }
}

#[cold]
#[inline(never)]
pub(super) fn match_structured_math(src: &[String], out: &[String]) -> u8 {
    if out.len() < src.len() {
        return MATH_LOST;
    }
    let mut pos = 0;
    let mut any_unchecked = false;
    for req in src {
        let mut matched = None;
        for (j, cand) in out.iter().enumerate().skip(pos) {
            let st = match_one_math(req, cand);
            if st != MATH_LOST {
                matched = Some((j, st));
                break;
            }
        }
        match matched {
            Some((j, st)) => {
                if st == MATH_UNCHECKED {
                    any_unchecked = true;
                }
                pos = j + 1;
            }
            None => return MATH_LOST,
        }
    }
    if any_unchecked {
        MATH_UNCHECKED
    } else {
        MATH_KEPT
    }
}

fn find_flat_at(stream: &[String], req: &str, pat_len: usize, from: usize) -> Option<usize> {
    if pat_len == 0 || stream.len() < from + pat_len {
        return None;
    }
    let last = pat_len - 1;
    for start in from..=stream.len() - pat_len {
        let first_tag = stream[start].as_bytes().first().copied().unwrap_or(0);
        let last_tag = stream[start + last]
            .as_bytes()
            .first()
            .copied()
            .unwrap_or(0);
        if !matches!(first_tag, b'B' | b'S') || !matches!(last_tag, b'B' | b'E') {
            continue;
        }
        if req
            .split_ascii_whitespace()
            .enumerate()
            .all(|(k, p)| stream[start + k].get(1..) == Some(p))
        {
            return Some(start);
        }
    }
    None
}

fn count_flat_occurrences(stream: &[String], req: &str, pat_len: usize) -> usize {
    let mut count = 0;
    let mut pos = 0;
    while let Some(at) = find_flat_at(stream, req, pat_len, pos) {
        count += 1;
        pos = at + pat_len.max(1);
    }
    count
}

#[cold]
#[inline(never)]
pub(super) fn match_flat_math(src: &[String], prose: &[String], out_stream: &[String]) -> u8 {
    let mut cursor = 0;
    let mut any_unchecked = false;
    for (idx, req) in src.iter().enumerate() {
        let pat_len = req.split_ascii_whitespace().count();
        if pat_len == 0 {
            continue;
        }
        if req.split_ascii_whitespace().any(is_unknown_cmd) {
            if out_stream.is_empty() {
                return MATH_LOST;
            }
            any_unchecked = true;
            continue;
        }
        let Some(at) = find_flat_at(out_stream, req, pat_len, cursor) else {
            return MATH_LOST;
        };
        cursor = at + pat_len;
        if !src[..idx].iter().any(|prev| prev == req) {
            let need_math = src.iter().filter(|e| *e == req).count();
            let need_prose = count_flat_occurrences(prose, req, pat_len);
            let have = count_flat_occurrences(out_stream, req, pat_len);
            if have < need_math + need_prose {
                return MATH_LOST;
            }
        }
    }
    if any_unchecked {
        MATH_UNCHECKED
    } else {
        MATH_KEPT
    }
}

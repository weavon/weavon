use crate::{Limit, Result, Trials, Unsafe, archive::sort_charged, tree::Output};
use alloc::{borrow::Cow, string::String, vec::Vec};
use weavon_base::{
    BoundedBuf, BoundedVec, Fuel,
    xml::{is_char, is_name_char, is_name_start, is_space},
};

pub(crate) const MAX_DEPTH: usize = 96;
pub(crate) const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
pub(crate) const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";
const XML_PREFIX: &str = "xml";

const MODE_LITERAL: u8 = 0;
const MODE_TEXT: u8 = 1;
const MODE_ATTR: u8 = 2;

pub(crate) struct Attr<'a> {
    pub(crate) ns: Cow<'a, str>,
    pub(crate) local: &'a str,
    pub(crate) value: Cow<'a, str>,
}

pub(crate) enum Event<'a> {
    Start {
        ns: &'a str,
        local: &'a str,
        attrs: &'a [Attr<'a>],
    },
    End,
    Text(Cow<'a, str>),
    Cdata(Cow<'a, str>),
    Comment(Cow<'a, str>),
}

#[inline(never)]
pub(crate) fn decode_utf16(bytes: &[u8], le: bool, f: &mut Fuel) -> Result<Vec<u8>> {
    if bytes.len() & 1 != 0 {
        return Err(Unsafe);
    }
    let mut out = Output::new(f);
    let mut enc = [0u8; 4];
    let iter = bytes.as_chunks::<2>().0.iter().map(|&pair| {
        if le {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    });
    for c in char::decode_utf16(iter) {
        let ch = c.map_err(|_| Unsafe)?;
        out.raw(ch.encode_utf8(&mut enc).as_bytes());
    }
    out.finish()
}

pub(crate) fn decode_text<'a>(bytes: &'a [u8], f: &mut Fuel) -> Result<Cow<'a, str>> {
    f.step(bytes.len())?;
    let (le, body) = match bytes {
        [0xff, 0xfe, rest @ ..] => (true, rest),
        [0xfe, 0xff, rest @ ..] => (false, rest),
        [0xef, 0xbb, 0xbf, rest @ ..] => {
            return Ok(Cow::Borrowed(
                core::str::from_utf8(rest).map_err(|_| Unsafe)?,
            ));
        }
        _ => {
            return Ok(Cow::Borrowed(
                core::str::from_utf8(bytes).map_err(|_| Unsafe)?,
            ));
        }
    };
    let mut text = String::from_utf8(decode_utf16(body, le, f)?).map_err(|_| Unsafe)?;
    if text.starts_with("<?xml")
        && let Some((decl, _)) = text.split_once("?>")
        && let Some(at) = decl.find("encoding")
    {
        let mut rest = &decl[at + 8..];
        let enc = take_quoted(&mut rest)?;
        let expected = if le { "UTF-16LE" } else { "UTF-16BE" };
        if !enc.eq_ignore_ascii_case("UTF-16") && !enc.eq_ignore_ascii_case(expected) {
            return Err(Unsafe);
        }
        let start = decl.len() - rest.len() - 1 - enc.len();
        text.replace_range(start..start + enc.len(), "UTF-8");
    }
    Ok(Cow::Owned(text))
}

#[inline(never)]
fn check_xml_chars(s: &str) -> Result<()> {
    if s.chars().all(is_char) {
        Ok(())
    } else {
        Err(Unsafe)
    }
}

fn valid_ncname(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first != ':' && is_name_start(first) && chars.all(|c| c != ':' && is_name_char(c))
}

fn split_qname(raw: &str) -> Result<(&str, &str)> {
    match raw.split_once(':') {
        Some((p, l)) if valid_ncname(p) && valid_ncname(l) => Ok((p, l)),
        Some(_) => Err(Unsafe),
        None if valid_ncname(raw) => Ok(("", raw)),
        None => Err(Unsafe),
    }
}

fn skip_ws(s: &mut &str) -> usize {
    let start = s.len();
    while s.as_bytes().first().is_some_and(|&b| is_space(b)) {
        *s = &s[1..];
    }
    start - s.len()
}

fn take_name<'a>(s: &mut &'a str) -> Result<&'a str> {
    let end = crate::text::find_any(s, b" \t\r\n/>=<\"'");
    if end == 0 {
        return Err(Unsafe);
    }
    let name = &s[..end];
    *s = &s[end..];
    Ok(name)
}

fn take_quoted<'a>(s: &mut &'a str) -> Result<&'a str> {
    skip_ws(s);
    *s = s.strip_prefix('=').ok_or(Unsafe)?;
    skip_ws(s);
    let quote = match s.as_bytes().first() {
        Some(&q @ (b'"' | b'\'')) => q as char,
        _ => return Err(Unsafe),
    };
    let (val, after) = s[1..].split_once(quote).ok_or(Unsafe)?;
    *s = after;
    Ok(val)
}

fn check_xml_decl(mut rest: &str) -> Result<()> {
    if skip_ws(&mut rest) == 0
        || take_name(&mut rest)? != "version"
        || take_quoted(&mut rest)? != "1.0"
    {
        return Err(Unsafe);
    }
    let mut encoding = false;
    let mut standalone = false;
    loop {
        let ws = skip_ws(&mut rest);
        if rest.is_empty() {
            return Ok(());
        }
        if ws == 0 || standalone {
            return Err(Unsafe);
        }
        match take_name(&mut rest)? {
            "encoding" if !encoding => {
                if !take_quoted(&mut rest)?.eq_ignore_ascii_case("UTF-8") {
                    return Err(Unsafe);
                }
                encoding = true;
            }
            "standalone" => {
                if !matches!(take_quoted(&mut rest)?, "yes" | "no") {
                    return Err(Unsafe);
                }
                standalone = true;
            }
            _ => return Err(Unsafe),
        }
    }
}

fn parse_entity(raw: &str) -> Result<char> {
    match raw {
        "lt" => Ok('<'),
        "gt" => Ok('>'),
        "amp" => Ok('&'),
        "quot" => Ok('"'),
        "apos" => Ok('\''),
        _ => {
            let digits = raw.strip_prefix('#').ok_or(Unsafe)?;
            let (radix, body) = match digits.strip_prefix('x') {
                Some(hex) => (16u32, hex),
                None => (10u32, digits),
            };
            if body.is_empty() {
                return Err(Unsafe);
            }
            let mut val = 0u32;
            for b in body.bytes() {
                let d = (b as char).to_digit(radix).ok_or(Unsafe)?;
                val = val
                    .checked_mul(radix)
                    .and_then(|v| v.checked_add(d))
                    .filter(|&v| v <= 0x10_FFFF)
                    .ok_or(Unsafe)?;
            }
            char::from_u32(val).filter(|&c| is_char(c)).ok_or(Unsafe)
        }
    }
}

#[inline(never)]
fn decode_entities<'a>(raw: &'a str, mode: u8, f: &mut Fuel) -> Result<Cow<'a, str>> {
    f.step(raw.len())?;
    let bytes = raw.as_bytes();
    let needs_copy = bytes.iter().any(|&b| {
        b == b'\r'
            || (mode != MODE_LITERAL && b == b'&')
            || (mode == MODE_ATTR && matches!(b, b'\t' | b'\n'))
    });
    if !needs_copy {
        check_xml_chars(raw)?;
        return Ok(Cow::Borrowed(raw));
    }
    let mut out = BoundedBuf::new();
    let mut i = 0;
    let mut enc = [0u8; 4];
    while i < bytes.len() {
        let b = bytes[i];
        if mode != MODE_LITERAL && b == b'&' {
            let rel = raw[i + 1..].find(';').ok_or(Unsafe)?;
            let ch = parse_entity(&raw[i + 1..i + 1 + rel])?;
            out.extend_from_slice(ch.encode_utf8(&mut enc).as_bytes(), f)?;
            i += rel + 2;
        } else if b == b'\r' {
            if bytes.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            out.push(if mode == MODE_ATTR { b' ' } else { b'\n' }, f)?;
            i += 1;
        } else if mode == MODE_ATTR && matches!(b, b'\t' | b'\n') {
            out.push(b' ', f)?;
            i += 1;
        } else {
            let ch = raw[i..].chars().next().ok_or(Unsafe)?;
            if !is_char(ch) {
                return Err(Unsafe);
            }
            let len = ch.len_utf8();
            out.extend_from_slice(&bytes[i..i + len], f)?;
            i += len;
        }
    }
    Ok(Cow::Owned(
        String::from_utf8(out.into_vec()).map_err(|_| Unsafe)?,
    ))
}

fn clone_cow<'a>(value: &Cow<'a, str>, f: &mut Fuel) -> Result<Cow<'a, str>> {
    match value {
        Cow::Borrowed(s) => Ok(Cow::Borrowed(s)),
        Cow::Owned(s) => {
            f.reserve(s.len())?;
            Ok(Cow::Owned(s.clone()))
        }
    }
}

fn tick(ticks: &mut u32, trials: &mut Option<&mut Trials<'_>>) -> Result<()> {
    *ticks = ticks.wrapping_add(1);
    if *ticks & 1023 == 0
        && let Some(t) = trials.as_deref_mut()
    {
        t.check()?;
    }
    Ok(())
}

type Scope<'a> = (&'a str, Cow<'a, str>, usize);

fn lookup_ns<'a>(
    scopes: &[Scope<'a>],
    index: Option<&[(&'a str, usize)]>,
    prefix: &str,
    f: &mut Fuel,
) -> Result<Option<Cow<'a, str>>> {
    if prefix == XML_PREFIX {
        return Ok(Some(Cow::Borrowed(XML_NS)));
    }
    if prefix == "xmlns" {
        return Ok(Some(Cow::Borrowed(XMLNS_NS)));
    }
    let found = if let Some(idx) = index {
        let pos = idx.partition_point(|&(p, _)| p < prefix);
        idx.get(pos)
            .filter(|&&(p, _)| p == prefix)
            .map(|&(_, i)| &scopes[i].1)
    } else {
        scopes
            .iter()
            .rev()
            .find(|(p, _, _)| *p == prefix)
            .map(|(_, uri, _)| uri)
    };
    match found {
        Some(uri) => Ok(Some(clone_cow(uri, f)?)),
        None => Ok(None),
    }
}

struct WalkState<'a> {
    scopes: BoundedVec<Scope<'a>>,
    attrs: BoundedVec<Attr<'a>>,
    ticks: u32,
}

fn parse_start_tag<'a>(
    s: &mut &'a str,
    next_depth: usize,
    state: &mut WalkState<'a>,
    trials: &mut Option<&mut Trials<'_>>,
    f: &mut Fuel,
) -> Result<(&'a str, Cow<'a, str>, &'a str, bool)> {
    let raw_elem = take_name(s)?;
    let (eprefix, elocal) = split_qname(raw_elem)?;
    while state.attrs.pop().is_some() {}
    let mut prefixed = 0usize;
    let empty = loop {
        tick(&mut state.ticks, trials)?;
        f.step(1)?;
        let ws = skip_ws(s);
        if let Some(after) = s.strip_prefix("/>") {
            *s = after;
            break true;
        }
        if let Some(after) = s.strip_prefix('>') {
            *s = after;
            break false;
        }
        if ws == 0 {
            return Err(Unsafe);
        }
        let raw_attr = take_name(s)?;
        let (aprefix, alocal) = split_qname(raw_attr)?;
        let val_raw = take_quoted(s)?;
        if val_raw.contains('<') {
            return Err(Unsafe);
        }
        let value = decode_entities(val_raw, MODE_ATTR, f)?;
        if aprefix.is_empty() && alocal == "xmlns" {
            let uri = value.as_ref();
            if uri == XML_NS || uri == XMLNS_NS {
                return Err(Unsafe);
            }
            state
                .scopes
                .push(("", clone_cow(&value, f)?, next_depth), f)?;
        } else if aprefix == "xmlns" {
            let uri = value.as_ref();
            if alocal == "xmlns"
                || (alocal == XML_PREFIX) != (uri == XML_NS)
                || uri == XMLNS_NS
                || uri.is_empty()
            {
                return Err(Unsafe);
            }
            state
                .scopes
                .push((alocal, clone_cow(&value, f)?, next_depth), f)?;
        } else if !aprefix.is_empty() {
            prefixed += 1;
        }
        state.attrs.push(
            Attr {
                ns: Cow::Borrowed(aprefix),
                local: alocal,
                value,
            },
            f,
        )?;
    };
    let mut scope_idx: BoundedVec<(&str, usize)> = BoundedVec::new();
    if state.scopes.len() > 16 && prefixed > 16 {
        for (i, (p, _, _)) in state.scopes.iter().enumerate() {
            scope_idx.push((*p, i), f)?;
        }
        sort_charged(
            &mut scope_idx,
            f,
            |&(p, _)| p.len(),
            |a, b| a.0.cmp(b.0).then_with(|| b.1.cmp(&a.1)),
        )?;
        if let Some(t) = trials.as_deref_mut() {
            t.check()?;
        }
    }
    let idx = (!scope_idx.is_empty()).then_some(scope_idx.as_ref());
    let ens = if eprefix.is_empty() {
        lookup_ns(&state.scopes, idx, "", f)?.unwrap_or(Cow::Borrowed(""))
    } else {
        lookup_ns(&state.scopes, idx, eprefix, f)?.ok_or(Unsafe)?
    };
    for attr in state.attrs.iter_mut() {
        tick(&mut state.ticks, trials)?;
        let p = attr.ns.as_ref();
        attr.ns = if p == "xmlns" || (p.is_empty() && attr.local == "xmlns") {
            Cow::Borrowed(XMLNS_NS)
        } else if p.is_empty() {
            Cow::Borrowed("")
        } else {
            lookup_ns(&state.scopes, idx, p, f)?.ok_or(Unsafe)?
        };
    }
    sort_charged(
        &mut state.attrs,
        f,
        |a| a.ns.len() + a.local.len(),
        |a, b| {
            a.ns.as_ref()
                .cmp(b.ns.as_ref())
                .then_with(|| a.local.cmp(b.local))
        },
    )?;
    if state.attrs.len() >= 1024
        && let Some(t) = trials.as_deref_mut()
    {
        t.check()?;
    }
    for pair in state.attrs.windows(2) {
        if pair[0].ns == pair[1].ns && pair[0].local == pair[1].local {
            return Err(Unsafe);
        }
    }
    Ok((raw_elem, ens, elocal, empty))
}

#[inline(never)]
pub(crate) fn walk(
    mut s: &str,
    allow_misc: bool,
    trials: &mut Option<&mut Trials<'_>>,
    f: &mut Fuel,
    visit: &mut dyn FnMut(Event<'_>, &mut Fuel) -> Result<()>,
) -> Result<()> {
    s = s.strip_prefix('\u{feff}').unwrap_or(s);
    let mut max_depth = 0usize;
    while max_depth < MAX_DEPTH && f.enter().is_ok() {
        max_depth += 1;
    }
    for _ in 0..max_depth {
        f.leave()?;
    }
    let mut stack = [""; MAX_DEPTH];
    let mut depth = 0usize;
    let mut state = WalkState {
        scopes: BoundedVec::new(),
        attrs: BoundedVec::new(),
        ticks: 0,
    };
    let mut seen_root = false;
    let mut at_start = true;

    while !s.is_empty() {
        tick(&mut state.ticks, trials)?;
        f.step(1)?;
        if !s.starts_with('<') {
            let end = s.find('<').unwrap_or(s.len());
            let chunk = &s[..end];
            s = &s[end..];
            at_start = false;
            if depth == 0 {
                if !chunk.bytes().all(is_space) {
                    return Err(Unsafe);
                }
            } else {
                if chunk.contains("]]>") {
                    return Err(Unsafe);
                }
                let text = decode_entities(chunk, MODE_TEXT, f)?;
                visit(Event::Text(text), f)?;
            }
            continue;
        }
        if let Some(rest) = s.strip_prefix("<!--") {
            at_start = false;
            let (body, after) = rest.split_once("-->").ok_or(Unsafe)?;
            if !allow_misc || body.contains("--") || body.ends_with('-') {
                return Err(Unsafe);
            }
            let comment = decode_entities(body, MODE_LITERAL, f)?;
            s = after;
            visit(Event::Comment(comment), f)?;
            continue;
        }
        if let Some(rest) = s.strip_prefix("<![CDATA[") {
            at_start = false;
            if depth == 0 {
                return Err(Unsafe);
            }
            let (body, after) = rest.split_once("]]>").ok_or(Unsafe)?;
            let data = decode_entities(body, MODE_LITERAL, f)?;
            s = after;
            visit(Event::Cdata(data), f)?;
            continue;
        }
        if let Some(rest) = s.strip_prefix("<?") {
            let (body, after) = rest.split_once("?>").ok_or(Unsafe)?;
            if !allow_misc {
                return Err(Unsafe);
            }
            check_xml_chars(body)?;
            let target_end = body.bytes().position(is_space).unwrap_or(body.len());
            let target = &body[..target_end];
            if !valid_ncname(target) {
                return Err(Unsafe);
            }
            if target.eq_ignore_ascii_case(XML_PREFIX) {
                if !at_start || target != XML_PREFIX {
                    return Err(Unsafe);
                }
                check_xml_decl(&body[target_end..])?;
            }
            at_start = false;
            s = after;
            continue;
        }
        if s.starts_with("<!") {
            return Err(Unsafe);
        }
        at_start = false;
        if let Some(mut rest) = s.strip_prefix("</") {
            let name = take_name(&mut rest)?;
            skip_ws(&mut rest);
            s = rest.strip_prefix('>').ok_or(Unsafe)?;
            if depth == 0 || stack[depth - 1] != name {
                return Err(Unsafe);
            }
            depth -= 1;
            while state.scopes.last().is_some_and(|(_, _, d)| *d > depth) {
                let _ = state.scopes.pop();
            }
            visit(Event::End, f)?;
            continue;
        }
        if depth == 0 && seen_root {
            return Err(Unsafe);
        }
        if depth >= max_depth {
            return Err(Limit);
        }
        s = &s[1..];
        let next_depth = depth + 1;
        let (raw_elem, ens, elocal, empty) =
            parse_start_tag(&mut s, next_depth, &mut state, trials, f)?;
        seen_root = true;
        visit(
            Event::Start {
                ns: &ens,
                local: elocal,
                attrs: &state.attrs,
            },
            f,
        )?;
        if empty {
            while state
                .scopes
                .last()
                .is_some_and(|(_, _, d)| *d >= next_depth)
            {
                let _ = state.scopes.pop();
            }
            visit(Event::End, f)?;
        } else {
            stack[depth] = raw_elem;
            depth = next_depth;
        }
    }
    if !seen_root || depth != 0 {
        return Err(Unsafe);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdata_normalizes_crlf_and_cr_to_lf() -> Result<()> {
        let mut f = Fuel::new(1 << 20, usize::MAX, 96);
        let mut seen = String::new();
        walk(
            "<a><![CDATA[line1\r\nline2\rline3\n]]></a>",
            true,
            &mut None,
            &mut f,
            &mut |ev, _| {
                if let Event::Cdata(data) = ev {
                    seen.push_str(&data);
                }
                Ok(())
            },
        )?;
        assert_eq!(seen, "line1\nline2\nline3\n");
        Ok(())
    }
}

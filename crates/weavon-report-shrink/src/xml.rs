use crate::{Limit, Result, Unsafe, tree::Output};
use alloc::{borrow::Cow, string::String, vec::Vec};
use weavon_base::{BoundedBuf, BoundedVec, Fuel};

pub(crate) const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
pub(crate) const XMLNS_NS: &str = "http://www.w3.org/2000/xmlns/";

pub(crate) struct Attr<'a> {
    pub(crate) ns: &'a str,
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
    Cdata(&'a str),
    Comment(&'a str),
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
    let text = String::from_utf8(decode_utf16(body, le, f)?).map_err(|_| Unsafe)?;
    Ok(Cow::Owned(text))
}

fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

#[inline(never)]
fn check_xml_chars(s: &str) -> Result<()> {
    if s.chars().all(is_xml_char) {
        Ok(())
    } else {
        Err(Unsafe)
    }
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

fn valid_ncname(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || !first.is_ascii()) {
        return false;
    }
    chars.all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '_' | '-' | '.')
            || (!c.is_ascii() && is_xml_char(c))
    })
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
    while s.as_bytes().first().is_some_and(|&b| is_ws(b)) {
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
            char::from_u32(val)
                .filter(|&c| is_xml_char(c))
                .ok_or(Unsafe)
        }
    }
}

#[inline(never)]
fn decode_entities<'a>(raw: &'a str, attr: bool, f: &mut Fuel) -> Result<Cow<'a, str>> {
    f.step(raw.len())?;
    let bytes = raw.as_bytes();
    let needs_copy = bytes
        .iter()
        .any(|&b| b == b'&' || b == b'\r' || (attr && matches!(b, b'\t' | b'\n')));
    if !needs_copy {
        check_xml_chars(raw)?;
        return Ok(Cow::Borrowed(raw));
    }
    let mut out = BoundedBuf::new();
    let mut i = 0;
    let mut enc = [0u8; 4];
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'&' {
            let rel = raw[i + 1..].find(';').ok_or(Unsafe)?;
            let ch = parse_entity(&raw[i + 1..i + 1 + rel])?;
            out.extend_from_slice(ch.encode_utf8(&mut enc).as_bytes(), f)?;
            i += rel + 2;
        } else if b == b'\r' {
            if bytes.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            out.push(if attr { b' ' } else { b'\n' }, f)?;
            i += 1;
        } else if attr && matches!(b, b'\t' | b'\n') {
            out.push(b' ', f)?;
            i += 1;
        } else {
            let ch = raw[i..].chars().next().ok_or(Unsafe)?;
            if !is_xml_char(ch) {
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

fn lookup_ns<'a>(scopes: &[(&'a str, &'a str, usize)], prefix: &str) -> Option<&'a str> {
    if prefix == "xml" {
        return Some(XML_NS);
    }
    if prefix == "xmlns" {
        return Some(XMLNS_NS);
    }
    scopes
        .iter()
        .rev()
        .find(|(p, _, _)| *p == prefix)
        .map(|(_, uri, _)| *uri)
}

#[inline(never)]
pub(crate) fn walk(
    mut s: &str,
    allow_misc: bool,
    f: &mut Fuel,
    visit: &mut dyn FnMut(Event<'_>, &mut Fuel) -> Result<()>,
) -> Result<()> {
    let mut stack = [""; 64];
    let mut depth = 0usize;
    let mut scopes: BoundedVec<(&str, &str, usize)> = BoundedVec::new();
    let mut attrs: BoundedVec<Attr<'_>> = BoundedVec::new();
    let mut seen_root = false;
    let mut at_start = true;

    while !s.is_empty() {
        f.step(1)?;
        if !s.starts_with('<') {
            let end = s.find('<').unwrap_or(s.len());
            let chunk = &s[..end];
            s = &s[end..];
            at_start = false;
            if depth == 0 {
                if !chunk.bytes().all(is_ws) {
                    return Err(Unsafe);
                }
            } else {
                if chunk.contains("]]>") {
                    return Err(Unsafe);
                }
                let text = decode_entities(chunk, false, f)?;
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
            check_xml_chars(body)?;
            s = after;
            visit(Event::Comment(body), f)?;
            continue;
        }
        if let Some(rest) = s.strip_prefix("<![CDATA[") {
            at_start = false;
            if depth == 0 {
                return Err(Unsafe);
            }
            let (body, after) = rest.split_once("]]>").ok_or(Unsafe)?;
            check_xml_chars(body)?;
            s = after;
            visit(Event::Cdata(body), f)?;
            continue;
        }
        if let Some(rest) = s.strip_prefix("<?") {
            let (body, after) = rest.split_once("?>").ok_or(Unsafe)?;
            if !allow_misc {
                return Err(Unsafe);
            }
            check_xml_chars(body)?;
            let target_end = body.bytes().position(is_ws).unwrap_or(body.len());
            let target = &body[..target_end];
            if !valid_ncname(target)
                || (target.eq_ignore_ascii_case("xml") && (!at_start || target != "xml"))
            {
                return Err(Unsafe);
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
            while scopes.last().is_some_and(|(_, _, d)| *d > depth) {
                let _ = scopes.pop();
            }
            visit(Event::End, f)?;
            f.leave()?;
            continue;
        }
        if depth == 0 && seen_root {
            return Err(Unsafe);
        }
        if depth >= 64 {
            return Err(Limit);
        }
        s = &s[1..];
        let raw_elem = take_name(&mut s)?;
        let (eprefix, elocal) = split_qname(raw_elem)?;
        while attrs.pop().is_some() {}
        let next_depth = depth + 1;
        let empty = loop {
            let ws = skip_ws(&mut s);
            if let Some(after) = s.strip_prefix("/>") {
                s = after;
                break true;
            }
            if let Some(after) = s.strip_prefix('>') {
                s = after;
                break false;
            }
            if ws == 0 {
                return Err(Unsafe);
            }
            let raw_attr = take_name(&mut s)?;
            let (aprefix, alocal) = split_qname(raw_attr)?;
            skip_ws(&mut s);
            s = s.strip_prefix('=').ok_or(Unsafe)?;
            skip_ws(&mut s);
            let quote = match s.as_bytes().first() {
                Some(&q @ (b'"' | b'\'')) => q as char,
                _ => return Err(Unsafe),
            };
            let (val_raw, after) = s[1..].split_once(quote).ok_or(Unsafe)?;
            if val_raw.contains('<') {
                return Err(Unsafe);
            }
            s = after;
            let value = decode_entities(val_raw, true, f)?;
            if attrs.iter().any(|a| a.ns == aprefix && a.local == alocal) {
                return Err(Unsafe);
            }
            if aprefix.is_empty() && alocal == "xmlns" {
                let Cow::Borrowed(uri) = value else {
                    return Err(Unsafe);
                };
                if uri == XML_NS || uri == XMLNS_NS {
                    return Err(Unsafe);
                }
                scopes.push(("", uri, next_depth), f)?;
            } else if aprefix == "xmlns" {
                let Cow::Borrowed(uri) = value else {
                    return Err(Unsafe);
                };
                if alocal == "xmlns"
                    || (alocal == "xml") != (uri == XML_NS)
                    || uri == XMLNS_NS
                    || uri.is_empty()
                {
                    return Err(Unsafe);
                }
                scopes.push((alocal, uri, next_depth), f)?;
            }
            attrs.push(
                Attr {
                    ns: aprefix,
                    local: alocal,
                    value,
                },
                f,
            )?;
        };
        let ens = if eprefix.is_empty() {
            lookup_ns(&scopes, "").unwrap_or("")
        } else {
            lookup_ns(&scopes, eprefix).ok_or(Unsafe)?
        };
        for i in 0..attrs.len() {
            let p = attrs[i].ns;
            let l = attrs[i].local;
            let resolved = if p == "xmlns" || (p.is_empty() && l == "xmlns") {
                XMLNS_NS
            } else if p.is_empty() {
                ""
            } else {
                lookup_ns(&scopes, p).ok_or(Unsafe)?
            };
            attrs[i].ns = resolved;
            for j in 0..i {
                if attrs[j].ns == resolved && attrs[j].local == l {
                    return Err(Unsafe);
                }
            }
        }
        seen_root = true;
        f.enter()?;
        visit(
            Event::Start {
                ns: ens,
                local: elocal,
                attrs: &attrs,
            },
            f,
        )?;
        if empty {
            while scopes.last().is_some_and(|(_, _, d)| *d >= next_depth) {
                let _ = scopes.pop();
            }
            visit(Event::End, f)?;
            f.leave()?;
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

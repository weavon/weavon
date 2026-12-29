use super::{Metadata, field, from_utf8};

fn take_until<'a>(s: &mut &'a [u8], end: impl Fn(&u8) -> bool) -> &'a [u8] {
    let n = s.iter().position(end).unwrap_or(s.len());
    let (head, tail) = s.split_at(n);
    *s = tail;
    head
}

fn reference(data: &mut &[u8]) -> Option<u8> {
    if let Some(number) = data.strip_prefix(b"#") {
        let (base, digits) = match number {
            [b'x' | b'X', rest @ ..] => (16, rest),
            _ => (10, number),
        };
        *data = digits;
        let value = take_until(data, |c| !(*c as char).is_digit(base));
        let n = u8::from_str_radix(from_utf8(value).ok()?, base).ok()?;
        *data = data.strip_prefix(b";").unwrap_or(data);
        return Some(n);
    }
    let name = take_until(data, |&c| c == b';');
    *data = data.strip_prefix(b";")?;
    Some(match name {
        b"plus" => b'+',
        b"colon" => b':',
        b"period" => b'.',
        b"Tab" => b'\t',
        b"NewLine" => b'\n',
        _ => return None,
    })
}

fn date<'a>(mut data: &[u8], buf: &'a mut [u8; 48]) -> Option<&'a str> {
    let mut n = 0;
    while let Some((&c, tail)) = data.split_first() {
        data = tail;
        *buf.get_mut(n)? = if c == b'&' { reference(&mut data)? } else { c };
        n += 1;
    }
    from_utf8(&buf[..n]).ok()
}

fn tag<'a>(s: &mut &'a [u8], meta: &mut Metadata, closing: bool) -> Option<&'a [u8]> {
    let name = take_until(s, |c| c.is_ascii_whitespace() || b"/>".contains(c));
    let is_meta = !closing && name.eq_ignore_ascii_case(b"meta");
    let (mut key, mut content) = (None, None);
    loop {
        *s = s.trim_ascii_start();
        match s.first()? {
            b'>' => {
                *s = &s[1..];
                break;
            }
            b'/' | b'=' => {
                *s = &s[1..];
                continue;
            }
            _ => {}
        }
        let attr = take_until(s, |c| c.is_ascii_whitespace() || b"=/>".contains(c));
        *s = s.trim_ascii_start();
        let Some(tail) = s.strip_prefix(b"=") else {
            continue;
        };
        *s = tail.trim_ascii_start();
        let value = match s.first()? {
            &quote @ (b'\'' | b'"') => {
                *s = &s[1..];
                let raw = take_until(s, |&c| c == quote);
                *s = s.get(1..)?;
                raw
            }
            _ => take_until(s, |c| c.is_ascii_whitespace() || *c == b'>'),
        };
        if is_meta {
            if attr.eq_ignore_ascii_case(b"content") {
                content.get_or_insert(value);
            } else if key.is_none()
                && ["name", "property", "itemprop"]
                    .iter()
                    .any(|a| attr.eq_ignore_ascii_case(a.as_bytes()))
            {
                key = from_utf8(value).ok().and_then(field);
            }
        }
    }
    if let (Some(k), Some(v)) = (key, content) {
        meta.record(k, date(v.trim_ascii(), &mut [0; 48]).unwrap_or_default());
    }
    Some(name)
}

pub(super) fn read(mut s: &[u8], meta: &mut Metadata) {
    while let Some(tail) = s.trim_ascii_start().strip_prefix(b"<") {
        if let Some(comment) = tail.strip_prefix(b"!--") {
            let Some(end) = comment.windows(3).position(|w| w == b"-->") else {
                break;
            };
            s = &comment[end + 3..];
            continue;
        }
        if matches!(tail.first(), Some(b'!' | b'?')) {
            s = tail;
            take_until(&mut s, |&c| c == b'>');
            s = s.get(1..).unwrap_or_default();
            continue;
        }
        let closing = tail.strip_prefix(b"/");
        s = closing.unwrap_or(tail);
        let Some(name) = tag(&mut s, meta, closing.is_some()) else {
            break;
        };
        let is = |names: &[&str]| {
            names
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n.as_bytes()))
        };
        if closing.is_some() {
            if is(&["head", "body", "html", "br"]) {
                break;
            }
            continue;
        }
        if is(&[
            "script", "style", "title", "noscript", "template", "noframes",
        ]) {
            let Some(end) = s.windows(name.len() + 3).position(|w| {
                w.starts_with(b"</")
                    && w[2..2 + name.len()].eq_ignore_ascii_case(name)
                    && (w[name.len() + 2].is_ascii_whitespace() || w[name.len() + 2] == b'>')
            }) else {
                break;
            };
            s = &s[end + 2 + name.len()..];
            take_until(&mut s, |&c| c == b'>');
            s = s.get(1..).unwrap_or_default();
        } else if !is(&[
            "html", "head", "base", "basefont", "bgsound", "link", "meta",
        ]) {
            break;
        }
    }
}

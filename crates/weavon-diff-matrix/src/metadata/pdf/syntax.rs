use super::{BoundedVec, Error, Fuel, Object, Range, Result, Source, from_utf8, slice, sort};

fn white(b: u8) -> bool {
    b == 0 || b.is_ascii_whitespace()
}

fn delimiter(b: u8) -> bool {
    white(b) || b"<>/()%[]".contains(&b)
}

fn skip(mut s: &[u8]) -> &[u8] {
    loop {
        while s.first().is_some_and(|&b| white(b)) {
            s = &s[1..];
        }
        if !s.starts_with(b"%") {
            return s;
        }
        s = s
            .iter()
            .position(|b| matches!(b, b'\r' | b'\n'))
            .map_or(&[], |i| &s[i..]);
    }
}

fn literal_len(data: &[u8]) -> Option<usize> {
    let mut depth = 0;
    let mut escaped = false;
    for (i, &c) in data.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            b'\\' => escaped = true,
            b'(' => depth += 1usize,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn token<'a>(s: &mut &'a [u8]) -> Option<&'a [u8]> {
    let data = skip(s);
    let n = match data.first()? {
        b'(' => literal_len(data)?,
        b'<' if data.starts_with(b"<<") => 2,
        b'>' if data.starts_with(b">>") => 2,
        b'<' => data.iter().position(|&c| c == b'>')? + 1,
        b'>' | b'[' | b']' | b')' => 1,
        _ => 1 + data[1..].iter().take_while(|&&b| !delimiter(b)).count(),
    };
    *s = &data[n..];
    Some(&data[..n])
}

pub(super) fn number(s: &[u8]) -> Option<u32> {
    from_utf8(s).ok()?.parse().ok()
}

pub(super) fn reference(mut s: &[u8]) -> Option<(u32, u32)> {
    let id = number(token(&mut s)?)?;
    let generation = number(token(&mut s)?)?;
    (token(&mut s)? == b"R").then_some((id, generation))
}

pub(super) fn value<'a>(s: &mut &'a [u8]) -> Option<&'a [u8]> {
    let start = skip(s);
    let first = token(s)?;
    if matches!(first, b"<<" | b"[") {
        let mut depth = 1usize;
        while depth != 0 {
            match token(s)? {
                b"<<" | b"[" => depth += 1,
                b">>" | b"]" => depth -= 1,
                _ => {}
            }
        }
    } else if number(first).is_some() {
        let mut rest = *s;
        if token(&mut rest).and_then(number).is_some() && token(&mut rest) == Some(b"R") {
            *s = rest;
        }
    }
    Some(&start[..start.len() - s.len()])
}

pub(super) fn get<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut s = dict.strip_prefix(b"<<")?;
    while let Some(name) = token(&mut s) {
        if !name.starts_with(b"/") {
            break;
        }
        let v = value(&mut s)?;
        if name == key {
            return Some(v);
        }
    }
    None
}

fn eol(s: &[u8]) -> Option<&[u8]> {
    s.strip_prefix(b"\r\n")
        .or_else(|| s.strip_prefix(b"\n"))
        .or_else(|| s.strip_prefix(b"\r"))
}

/// Collect provisional integer definitions without parsing binary stream contents
/// as strings or dictionaries. The completed object table verifies each length.
fn integers(file: &[u8], fuel: &mut Fuel) -> Result<BoundedVec<Object>> {
    fuel.step(file.len())?;
    let mut objects = BoundedVec::new();
    let mut previous = (None, None);
    let mut s = file;
    loop {
        s = skip(s);
        let Some(&first) = s.first() else { break };
        if !matches!(first, b'0'..=b'9' | b'+' | b'o') {
            previous = (None, None);
            s = &s[1..];
            continue;
        }
        let word = token(&mut s).ok_or(Error::InvalidMetadata)?;
        if word == b"obj"
            && let (Some(id), Some(generation)) = previous
        {
            s = skip(s);
            if matches!(s.first(), Some(b'0'..=b'9' | b'+')) {
                let position = (file.len() - s.len()) as u32;
                let raw = token(&mut s).ok_or(Error::InvalidMetadata)?;
                if number(raw).is_some() {
                    objects.push(
                        Object {
                            id,
                            generation,
                            position,
                            body: position..(file.len() - s.len()) as u32,
                            source: Source::File,
                        },
                        fuel,
                    )?;
                }
            }
        }
        previous = (previous.1, number(word));
    }
    sort(&mut objects, fuel)?;
    Ok(objects)
}

fn after_stream(data: &[u8], length: u32) -> Option<&[u8]> {
    let tail = data.get(length as usize..)?;
    let next = eol(tail).unwrap_or(tail).strip_prefix(b"endstream")?;
    next.first().is_none_or(|&c| delimiter(c)).then_some(next)
}

pub(super) fn stream(
    s: &mut &[u8],
    dict: &[u8],
    file: &[u8],
    index: &mut Option<BoundedVec<Object>>,
    fuel: &mut Fuel,
) -> Result<Range<u32>> {
    let data = eol(s).ok_or(Error::InvalidMetadata)?;
    let start = file.len() - data.len();
    let raw = get(dict, b"/Length");
    if let Some((id, generation)) = raw.and_then(reference) {
        let objects = match index {
            Some(objects) => objects,
            None => index.insert(integers(file, fuel)?),
        };
        fuel.step((usize::BITS - objects.len().leading_zeros()) as usize)?;
        let first = objects.partition_point(|o| o.id < id);
        let mut selected: Option<Range<u32>> = None;
        for o in objects[first..].iter().take_while(|o| o.id == id) {
            fuel.step(1 + o.body.len())?;
            if o.generation != generation
                || selected
                    .as_ref()
                    .is_some_and(|span| span.contains(&o.position))
            {
                continue;
            }
            if let Some(len) = number(slice(file, &o.body))
                && let Some(next) = after_stream(data, len)
            {
                let span = start as u32..start as u32 + len;
                if !span.contains(&o.position) {
                    *s = next;
                    selected = Some(span);
                }
            }
        }
        return selected.ok_or(Error::InvalidMetadata);
    }
    if let Some(len) = raw.and_then(number)
        && let Some(next) = after_stream(data, len)
    {
        *s = next;
        return Ok(start as u32..start as u32 + len);
    }
    let pos = data
        .windows(9)
        .position(|w| w == b"endstream")
        .ok_or(Error::InvalidMetadata)?;
    *s = &data[pos + 9..];
    Ok(start as u32..(start + pos) as u32)
}

fn decode_literal(mut s: &[u8], buf: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    while let Some((&first, rest)) = s.split_first() {
        let mut byte = first;
        s = rest;
        if byte == b'\\' {
            if let Some(next) = eol(s) {
                s = next;
                continue;
            }
            let (&escape, rest) = s.split_first()?;
            s = rest;
            byte = match escape {
                b'0'..=b'7' => {
                    let mut v = escape - b'0';
                    for _ in 0..2 {
                        let Some((&digit @ b'0'..=b'7', rest)) = s.split_first() else {
                            break;
                        };
                        v = (v << 3) | (digit - b'0');
                        s = rest;
                    }
                    v
                }
                b'n' => b'\n',
                b'r' => b'\r',
                b'b' => 8,
                b't' => b'\t',
                b'f' => 12,
                v => v,
            };
        }
        *buf.get_mut(n)? = byte;
        n += 1;
    }
    Some(n)
}

pub(super) fn date<'a>(raw: &[u8], buf: &'a mut [u8; 98]) -> Option<&'a str> {
    let mut n = match raw {
        [b'(', inner @ .., b')'] => decode_literal(inner, buf)?,
        [b'<', inner @ .., b'>'] => {
            let mut digits = 0usize;
            for &c in inner.iter().filter(|&&b| !white(b)) {
                let nibble = (c as char).to_digit(16)? as u8;
                let byte = buf.get_mut(digits / 2)?;
                if digits.is_multiple_of(2) {
                    *byte = nibble << 4;
                } else {
                    *byte |= nibble;
                }
                digits += 1;
            }
            digits.div_ceil(2)
        }
        _ => return None,
    };
    if buf[..n].starts_with(&[0xfe, 0xff]) {
        if !n.is_multiple_of(2) {
            return None;
        }
        n = n / 2 - 1;
        for i in 0..n {
            if buf[2 * i + 2] != 0 {
                return None;
            }
            buf[i] = buf[2 * i + 3];
        }
    }
    from_utf8(&buf[..n]).ok().filter(|s| s.starts_with("D:"))
}

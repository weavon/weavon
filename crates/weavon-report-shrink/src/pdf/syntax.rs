use super::*;

pub(super) fn trim(mut s: &[u8]) -> &[u8] {
    loop {
        s = s.trim_ascii_start();
        if !s.starts_with(b"%") {
            return s;
        }
        s = &s[s
            .iter()
            .position(|c| matches!(c, b'\r' | b'\n'))
            .unwrap_or(s.len())..];
    }
}

pub(super) fn token<'a>(s: &mut &'a [u8]) -> Result<&'a [u8]> {
    let input = trim(s);
    let n = match *input.first().ok_or(Unsafe)? {
        b'(' => {
            let mut level = 1;
            let mut i = 1;
            while level > 0 {
                match input.get(i).ok_or(Unsafe)? {
                    b'\\' => i += 1,
                    b'(' => {
                        level += 1;
                        if level > 64 {
                            return Err(Limit);
                        }
                    }
                    b')' => level -= 1,
                    _ => {}
                }
                i += 1;
            }
            i
        }
        b'<' if input.starts_with(b"<<") => 2,
        b'>' if input.starts_with(b">>") => 2,
        b'<' => input.iter().position(|&b| b == b'>').ok_or(Unsafe)? + 1,
        b'[' | b']' => 1,
        b')' | b'>' => return Err(Unsafe),
        _ => {
            let first = usize::from(input[0] == b'/');
            first
                + input[first..]
                    .iter()
                    .take_while(|c| !c.is_ascii_whitespace() && !b"/<>[]()%".contains(c))
                    .count()
        }
    };
    *s = &input[n..];
    Ok(&input[..n])
}

pub(super) fn integer(s: &[u8]) -> Result<usize> {
    core::str::from_utf8(s)
        .map_err(|_| Unsafe)?
        .parse()
        .map_err(|_| Unsafe)
}

pub(super) fn number(s: &mut &[u8]) -> Result<usize> {
    integer(token(s)?)
}

pub(super) fn reference(s: &mut &[u8]) -> Result<usize> {
    let id = number(s)?;
    if number(s)? != 0 || token(s)? != b"R" {
        return Err(Unsafe);
    }
    Ok(id)
}

pub(super) fn array(s: &[u8]) -> Result<&[u8]> {
    s.strip_prefix(b"[")
        .and_then(|v| v.strip_suffix(b"]"))
        .ok_or(Unsafe)
}

pub(super) fn value<'a>(s: &mut &'a [u8], depth: usize) -> Result<&'a [u8]> {
    if depth > 64 {
        return Err(Limit);
    }
    let start = trim(s);
    let first = token(s)?;
    match first {
        b"<<" | b"[" => {
            let dict = first == b"<<";
            let close = if dict { b">>".as_slice() } else { b"]" };
            while !trim(s).starts_with(close) {
                if dict && !token(s)?.starts_with(b"/") {
                    return Err(Unsafe);
                }
                value(s, depth + 1)?;
            }
            token(s)?;
        }
        b"]" | b">>" => return Err(Unsafe),
        _ if first[0].is_ascii_digit() && trim(s).first().is_some_and(u8::is_ascii_digit) => {
            let mut look = *s;
            if number(&mut look).is_ok()
                && trim(look).starts_with(b"R")
                && token(&mut look)? == b"R"
            {
                *s = look;
            }
        }
        _ => {}
    }
    Ok(&start[..start.len() - s.len()])
}

pub(super) fn field<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut s = dict.strip_prefix(b"<<")?.strip_suffix(b">>")?;
    while !trim(s).is_empty() {
        let name = token(&mut s).ok()?;
        let data = value(&mut s, 1).ok()?;
        if name == key {
            return Some(data);
        }
    }
    None
}

fn literal(s: &[u8], f: &mut Fuel) -> Result<Vec<u8>> {
    let mut buf = BoundedVec::new();
    buf.try_reserve_exact(s.len(), f)?;
    let mut i = 0;
    while i < s.len() {
        let mut c = s[i];
        i += 1;
        if c == b'\\' {
            c = *s.get(i).ok_or(Unsafe)?;
            i += 1;
            c = match c {
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                b'b' => 8,
                b'f' => 12,
                b'\r' | b'\n' => {
                    i += usize::from(c == b'\r' && s.get(i) == Some(&b'\n'));
                    continue;
                }
                b'0'..=b'7' => {
                    let mut value = c - b'0';
                    for _ in 0..2 {
                        if let Some(&next @ b'0'..=b'7') = s.get(i) {
                            value = value.wrapping_mul(8) + (next - b'0');
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    value
                }
                _ => c,
            };
        }
        buf.push(c, f)?;
    }
    Ok(buf.into_vec())
}

fn hex(s: &[u8], f: &mut Fuel) -> Result<Vec<u8>> {
    let mut buf = BoundedVec::new();
    buf.try_reserve_exact(s.len().div_ceil(2), f)?;
    let mut high = None;
    for &b in s.iter().filter(|b| !b.is_ascii_whitespace()) {
        let digit = (b as char).to_digit(16).ok_or(Unsafe)? as u8;
        if let Some(upper) = high.take() {
            buf.push(upper | digit, f)?;
        } else {
            high = Some(digit << 4);
        }
    }
    if let Some(last) = high {
        buf.push(last, f)?;
    }
    Ok(buf.into_vec())
}

pub(super) fn strings(
    mut s: &[u8],
    f: &mut Fuel,
    visit: &mut dyn FnMut(&[u8], &mut Fuel) -> Result<()>,
) -> Result<()> {
    f.step(s.len())?;
    while !trim(s).is_empty() {
        let tok = token(&mut s)?;
        let data = match tok[0] {
            b'(' if !tok.contains(&b'\\') => Cow::Borrowed(&tok[1..tok.len() - 1]),
            b'(' => Cow::Owned(literal(&tok[1..tok.len() - 1], f)?),
            b'<' if tok != b"<<" => Cow::Owned(hex(&tok[1..tok.len() - 1], f)?),
            _ => continue,
        };
        let be = data.strip_prefix(b"\xfe\xff").or_else(|| {
            (data.len() >= 4 && data.as_chunks::<2>().0.iter().all(|p| p[0] == 0))
                .then_some(data.as_ref())
        });
        if let Some(utf) = be {
            if utf.len() % 2 != 0 {
                return Err(Unsafe);
            }
            let mut text = Output::new(f);
            for c in char::decode_utf16(
                utf.as_chunks::<2>()
                    .0
                    .iter()
                    .copied()
                    .map(u16::from_be_bytes),
            ) {
                text.write_char(c.map_err(|_| Unsafe)?)?;
            }
            visit(&text.finish(), f)?;
        } else {
            visit(&data, f)?;
        }
    }
    Ok(())
}

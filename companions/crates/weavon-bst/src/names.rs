use super::*;
use crate::text::{group, lower_token, short};

pub(crate) fn names(s: &str) -> impl Iterator<Item = &str> {
    let mut rest = s;
    core::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut depth = 0usize;
        let bytes = rest.as_bytes();
        for (i, &c) in bytes.iter().enumerate() {
            match c {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                b'a' | b'A'
                    if depth == 0
                        && i > 0
                        && bytes[i - 1].is_ascii_whitespace()
                        && bytes.get(i + 3).is_some_and(u8::is_ascii_whitespace)
                        && bytes[i..i + 3].eq_ignore_ascii_case(b"and") =>
                {
                    let name = &rest[..i];
                    rest = &rest[i + 3..];
                    return Some(name);
                }
                _ => {}
            }
        }
        Some(core::mem::take(&mut rest))
    })
}

struct Word<'a> {
    token: &'a str,
    sep: char,
}

struct Parts<'a> {
    words: BoundedVec<Word<'a>>,
    first: core::ops::Range<usize>,
    von: core::ops::Range<usize>,
    last: core::ops::Range<usize>,
    jr: core::ops::Range<usize>,
}

impl<'a> Parts<'a> {
    fn parse(s: &'a str, warnings: &mut BoundedVec<String>, f: &mut Fuel) -> Result<Self> {
        let mut depth = 0usize;
        let mut start = 0;
        let mut sep = ' ';
        let mut words = BoundedVec::new();
        let mut commas = [0; 2];
        let mut count = 0;
        for (i, c) in s.char_indices().chain(core::iter::once((s.len(), ' '))) {
            if c == '{' {
                depth += 1;
            }
            if c == '}' {
                depth = depth.saturating_sub(1);
            }
            if depth > 0 || !(c.is_whitespace() || matches!(c, '-' | '~' | ',')) {
                continue;
            }
            if i > start {
                words.push(
                    Word {
                        token: &s[start..i],
                        sep,
                    },
                    f,
                )?;
                sep = if matches!(c, '-' | '~') { c } else { ' ' };
            }
            if c == ',' {
                if count < 2 {
                    commas[count] = words.len();
                } else if count == 2 {
                    warn(warnings, &["Too many commas in name ", s.trim_ascii()], f)?;
                }
                count += 1;
            }
            start = i + c.len_utf8();
        }
        let n = words.len();
        let end = if count > 0 { commas[0] } else { n };
        let before_last = &words[..end.saturating_sub(1)];
        let mut last = before_last
            .iter()
            .rposition(|w| lower_token(w.token))
            .map_or(0, |i| i + 1);
        let (first, von, jr) = if count == 0 {
            if last == 0 {
                last = end.saturating_sub(1);
                while last > 0 && words[last].sep == '-' {
                    last -= 1;
                }
            }
            let v = match before_last.iter().position(|w| lower_token(w.token)) {
                Some(i) => i,
                None => last,
            };
            (0..v, v..last, n..n)
        } else {
            let first = commas[count.min(2) - 1];
            (first..n, 0..last, end..first)
        };
        Ok(Self {
            words,
            first,
            von,
            last: last..end,
            jr,
        })
    }

    fn part(&self, c: char) -> Result<&[Word<'a>]> {
        let range = match c.to_ascii_lowercase() {
            'f' => &self.first,
            'v' => &self.von,
            'l' => &self.last,
            'j' => &self.jr,
            _ => return Err(Error::InvalidNameFormat),
        };
        Ok(&self.words[range.clone()])
    }

    fn piece(&self, pattern: &str, out: &mut String, f: &mut Fuel) -> Result<()> {
        let mut depth = 0usize;
        let mut letter = None;
        for (i, c) in pattern.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                c if depth == 0 && c.is_ascii_alphabetic() => {
                    if let Some((start, l, false)) = letter {
                        if i == start + 1 && c == l {
                            letter = Some((start, c, true));
                            continue;
                        }
                        return Err(Error::InvalidNameFormat);
                    }
                    if letter.is_some() {
                        return Err(Error::InvalidNameFormat);
                    }
                    letter = Some((i, c, false));
                }
                _ => {}
            }
        }
        let Some((i, c, full)) = letter else {
            return append(out, pattern, f);
        };
        let words = self.part(c)?;
        if words.is_empty() {
            return Ok(());
        }
        let mut tail = &pattern[i + 1 + usize::from(full)..];
        let sep = if tail.starts_with('{') {
            let (g, t) = group(tail);
            tail = t;
            Some(g[1..].strip_suffix('}').ok_or(Error::InvalidNameFormat)?)
        } else {
            None
        };
        let start = out.len();
        append(out, &pattern[..i], f)?;
        let mut may_tie = true;
        for (j, w) in words.iter().enumerate() {
            f.step(w.token.len() + 1)?;
            if j > 0 {
                if let Some(sep) = sep {
                    append(out, sep, f)?;
                } else {
                    if !full {
                        put(out, '.', f)?;
                    }
                    let glue = if w.sep != ' ' {
                        w.sep
                    } else if j + 1 == words.len() {
                        '~'
                    } else {
                        may_tie = may_tie && short(&out[start..], f)?;
                        if may_tie { '~' } else { ' ' }
                    };
                    put(out, glue, f)?;
                }
            }
            if full {
                append(out, w.token, f)?;
            } else {
                for (idx, ch) in w.token.char_indices() {
                    if ch.is_alphabetic() {
                        put(out, ch, f)?;
                        break;
                    }
                    if w.token[idx..].starts_with(r"{\") {
                        append(out, group(&w.token[idx..]).0, f)?;
                        break;
                    }
                }
            }
        }
        if let Some(t) = tail.strip_suffix('~') {
            append(out, t, f)?;
            if !t.ends_with('~') {
                put(
                    out,
                    if may_tie && short(&out[start..], f)? {
                        '~'
                    } else {
                        ' '
                    },
                    f,
                )?;
            }
        } else {
            append(out, tail, f)?;
        }
        Ok(())
    }
}

pub(crate) fn format(
    s: &str,
    index: i32,
    mut pattern: &str,
    warnings: &mut BoundedVec<String>,
    f: &mut Fuel,
) -> Result<String> {
    let mut out = String::new();
    let name = (index > 0)
        .then(|| names(s).nth(index as usize - 1))
        .flatten();
    let Some(name) = name else {
        warn(warnings, &["Name index out of range for ", s], f)?;
        return Ok(out);
    };
    let parts = Parts::parse(name, warnings, f)?;
    while let Some(i) = pattern.find('{') {
        append(&mut out, &pattern[..i], f)?;
        let (g, tail) = group(&pattern[i..]);
        let piece = g[1..].strip_suffix('}').ok_or(Error::InvalidNameFormat)?;
        parts.piece(piece, &mut out, f)?;
        pattern = tail;
    }
    append(&mut out, pattern, f)?;
    Ok(out)
}

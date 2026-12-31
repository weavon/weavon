use super::*;

const WIDTH: [i32; 95] = [
    278, 278, 500, 833, 500, 833, 778, 278, 389, 389, 500, 778, 278, 333, 278, 500, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 278, 278, 278, 778, 472, 472, 778, 750, 708, 722, 764, 681,
    653, 785, 750, 361, 514, 778, 625, 917, 750, 778, 681, 778, 736, 556, 722, 750, 750, 1028, 750,
    750, 611, 278, 500, 278, 500, 278, 278, 500, 556, 444, 556, 444, 306, 500, 556, 278, 306, 528,
    278, 833, 556, 500, 556, 528, 392, 394, 389, 556, 528, 722, 528, 528, 444, 500, 1000, 500, 500,
];

fn glyph(c: char) -> i32 {
    if (' '..='~').contains(&c) {
        WIDTH[c as usize - 32]
    } else {
        0
    }
}

pub(crate) fn group(s: &str) -> (&str, &str) {
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth <= 1 => return s.split_at(i + 1),
            '}' => depth -= 1,
            _ => {}
        }
    }
    (s, "")
}

fn command(s: &str) -> (&str, &str) {
    let s = &s[1..];
    let letters = s.bytes().take_while(u8::is_ascii_alphabetic).count();
    if letters == 0 {
        s.split_at(s.chars().next().map_or(0, char::len_utf8))
    } else {
        s.split_at(letters)
    }
}

fn letter(cmd: &str) -> Option<(&str, &str, &str, i32)> {
    Some(match cmd {
        "ae" => ("ae", r"\ae", r"\AE", 722),
        "AE" => ("AE", r"\ae", r"\AE", 903),
        "oe" => ("oe", r"\oe", r"\OE", 778),
        "OE" => ("OE", r"\oe", r"\OE", 1014),
        "ss" => ("ss", r"\ss", "SS", 500),
        "aa" | "AA" => (
            &cmd[..1],
            r"\aa",
            r"\AA",
            glyph(char::from(cmd.as_bytes()[0])),
        ),
        "o" | "O" => (cmd, r"\o", r"\O", glyph(char::from(cmd.as_bytes()[0]))),
        "l" | "L" => (cmd, r"\l", r"\L", glyph(char::from(cmd.as_bytes()[0]))),
        "i" => ("i", r"\i", "I", 278),
        "j" => ("j", r"\j", "J", 306),
        _ => return None,
    })
}

pub(crate) fn lower_token(mut s: &str) -> bool {
    while let Some(c) = s.chars().next() {
        if c == '{' {
            let (part, tail) = group(s);
            if part.starts_with(r"{\") {
                let (cmd, body) = command(&part[1..]);
                if let Some((l, ..)) = letter(cmd) {
                    return l.as_bytes()[0].is_ascii_lowercase();
                }
                return body
                    .chars()
                    .find(char::is_ascii_alphabetic)
                    .is_some_and(|c| c.is_ascii_lowercase());
            }
            s = tail;
        } else {
            if c.is_alphabetic() {
                return c.is_lowercase();
            }
            s = &s[c.len_utf8()..];
        }
    }
    false
}

fn units(mut s: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut depth = 0usize;
    core::iter::from_fn(move || {
        let before = depth;
        if depth == 0 && s.starts_with(r"{\") {
            let (part, tail) = group(s);
            s = tail;
            return Some((0, part));
        }
        let c = s.chars().next()?;
        if c == '{' {
            depth += 1;
        }
        if c == '}' {
            depth = depth.saturating_sub(1);
        }
        let (part, tail) = s.split_at(c.len_utf8());
        s = tail;
        Some((before, part))
    })
}

pub(crate) fn short(s: &str, f: &mut Fuel) -> Result<bool> {
    let mut count = 0;
    for (_, part) in units(s) {
        f.step(part.len())?;
        if !matches!(part, "{" | "}") {
            count += 1;
            if count == 3 {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(crate) fn length(s: &str) -> usize {
    units(s)
        .filter(|(_, part)| !matches!(*part, "{" | "}"))
        .count()
}

pub(crate) fn prefix(s: &str, count: usize, f: &mut Fuel) -> Result<String> {
    let mut out = String::new();
    let mut open = 0usize;
    let mut remaining = count;
    for (_, part) in units(s) {
        if remaining == 0 {
            break;
        }
        for b in part.bytes() {
            if b == b'{' {
                open += 1;
            }
            if b == b'}' {
                open = open.saturating_sub(1);
            }
        }
        if !matches!(part, "{" | "}") {
            remaining -= 1;
        }
        append(&mut out, part, f)?;
    }
    for _ in 0..open {
        put(&mut out, '}', f)?;
    }
    Ok(out)
}

pub(crate) fn substring(s: &str, start: i32, count: i32, f: &mut Fuel) -> Result<String> {
    if count <= 0 || start == 0 {
        return Ok(String::new());
    }
    let len = s.chars().count();
    let (lo, hi) = if start < 0 {
        let end = len.saturating_sub(start.unsigned_abs() as usize - 1);
        (end.saturating_sub(count as usize), end)
    } else {
        let begin = (start as usize - 1).min(len);
        (begin, begin.saturating_add(count as usize).min(len))
    };
    let offset = |n| s.char_indices().nth(n).map_or(s.len(), |(i, _)| i);
    copy(&s[offset(lo)..offset(hi)], f)
}

pub(crate) fn width(s: &str) -> i32 {
    let mut total = 0i32;
    for (_, mut part) in units(s) {
        let special = part.starts_with(r"{\");
        while let Some(c) = part.chars().next() {
            if special && c == '\\' {
                let (word, tail) = command(part);
                if let Some((_, _, _, w)) = letter(word) {
                    total = total.wrapping_add(w);
                }
                part = tail.trim_start();
            } else {
                if !special || !matches!(c, '{' | '}') {
                    total = total.wrapping_add(glyph(c));
                }
                part = &part[c.len_utf8()..];
            }
        }
    }
    total
}

pub(crate) fn purify(s: &str, f: &mut Fuel) -> Result<String> {
    let mut out = String::new();
    for (_, mut part) in units(s) {
        let special = part.starts_with(r"{\");
        while let Some(c) = part.chars().next() {
            if special && c == '\\' {
                let (word, tail) = command(part);
                if let Some((name, ..)) = letter(word) {
                    append(&mut out, name, f)?;
                }
                part = tail;
            } else {
                if c.is_alphanumeric() {
                    put(&mut out, c, f)?;
                } else if !special && (matches!(c, '-' | '~') || c.is_whitespace()) {
                    put(&mut out, ' ', f)?;
                }
                part = &part[c.len_utf8()..];
            }
        }
    }
    Ok(out)
}

pub(crate) fn change(s: &str, mode: &str, f: &mut Fuel) -> Result<String> {
    let upper = mode.eq_ignore_ascii_case("u");
    let title = mode.eq_ignore_ascii_case("t");
    if !upper && !title && !mode.eq_ignore_ascii_case("l") {
        return Err(Error::InvalidCase);
    }
    let mut out = String::new();
    let mut colon = false;
    let mut keep = title;
    for (depth, mut part) in units(s) {
        let preserve = keep || depth != 0;
        keep = title && colon && part.trim().is_empty();
        colon = keep || (depth == 0 && part == ":");
        if preserve {
            append(&mut out, part, f)?;
            continue;
        }
        while let Some(c) = part.chars().next() {
            if c == '\\' && part.len() > 1 {
                let (word, tail) = command(part);
                if let Some((_, low, up, _)) = letter(word) {
                    append(&mut out, if upper { up } else { low }, f)?;
                    part = if upper && !up.starts_with('\\') {
                        tail.trim_start()
                    } else {
                        tail
                    };
                } else {
                    put(&mut out, '\\', f)?;
                    append(&mut out, word, f)?;
                    part = tail;
                }
            } else {
                put(
                    &mut out,
                    if upper {
                        c.to_ascii_uppercase()
                    } else {
                        c.to_ascii_lowercase()
                    },
                    f,
                )?;
                part = &part[c.len_utf8()..];
            }
        }
    }
    Ok(out)
}

#[derive(Default)]
pub(crate) struct Writer {
    output: String,
    line: String,
}

impl Writer {
    pub fn write(&mut self, s: &str, f: &mut Fuel) -> Result<()> {
        append(&mut self.line, s, f)
    }

    pub fn newline(&mut self, f: &mut Fuel) -> Result<()> {
        f.step(self.line.len() + 1)?;
        let mut s = self.line.trim_ascii_end();
        if s.is_empty() && !self.line.is_empty() {
            self.line.clear();
            return Ok(());
        }
        let mut indent = false;
        loop {
            let limit = if indent { 77 } else { 79 };
            if indent {
                append(&mut self.output, "  ", f)?;
            }
            if s.len() <= limit {
                append(&mut self.output, s, f)?;
                break;
            }
            let bytes = s.as_bytes();
            let split = bytes[..=limit]
                .iter()
                .rposition(u8::is_ascii_whitespace)
                .filter(|&i| i >= 3)
                .or_else(|| {
                    bytes[limit..]
                        .iter()
                        .position(u8::is_ascii_whitespace)
                        .map(|i| limit + i)
                });
            let Some(pos) = split else {
                append(&mut self.output, s, f)?;
                break;
            };
            append(&mut self.output, s[..pos].trim_ascii_end(), f)?;
            put(&mut self.output, '\n', f)?;
            s = &s[pos + 1..];
            indent = true;
        }
        put(&mut self.output, '\n', f)?;
        self.line.clear();
        Ok(())
    }

    pub fn finish(self) -> String {
        self.output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_ascii_metrics() {
        let mut weighted = 0;
        let mut sum = 0;
        for b in 32u8..=126 {
            let w = width(char::from(b).encode_utf8(&mut [0; 4]));
            weighted += i32::from(b) * w;
            sum += w;
        }
        assert_eq!((sum, weighted), (52023, 4123521));
    }

    #[test]
    fn tex_letters_and_accents() {
        for (token, want) in [
            (r"{\ss}", 500),
            (r"{\aa}", 500),
            (r"{\AA}", 750),
            (r"{\ae}", 722),
            (r"{\AE}", 903),
            (r"{\oe}", 778),
            (r"{\OE}", 1014),
            (r"{\l}", 278),
            (r"{\L}", 625),
            (r"{\o}", 500),
            (r"{\O}", 778),
            (r"{\i}", 278),
            (r"{\j}", 306),
            (r"{\'{e}}", 444),
            (r"{\v{Z}}", 611),
        ] {
            assert_eq!(width(token), want, "{token}");
        }
    }

    #[test]
    fn every_prefix_balances_groups_and_preserves_characters() -> Result<()> {
        let mut f = Fuel::new(4096, 4096, 32);
        let s = r"Ó{ab{cd}}{\H{o}}{\ae}!";
        for n in 0..=10 {
            let p = prefix(s, n, &mut f)?;
            assert_eq!(length(&p), n.min(8));
            assert_eq!(p.matches('{').count(), p.matches('}').count());
        }
        Ok(())
    }

    #[test]
    fn utf8_wrapping_preserves_every_scalar() -> Result<()> {
        let s = "界".repeat(110);
        let mut w = Writer::default();
        let mut f = Fuel::new(8192, 8192, 32);
        w.write(&s, &mut f)?;
        w.newline(&mut f)?;
        assert_eq!(w.finish(), alloc::format!("{s}\n"));
        Ok(())
    }
}

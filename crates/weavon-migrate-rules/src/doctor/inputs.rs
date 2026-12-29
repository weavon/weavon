use super::*;
use weavon_base::json::{JsonError, JsonValue};

/// Inspect a YAML or JSON defaults file with physical source positions.
pub fn defaults<'a>(
    file: &'a str,
    text: &str,
    ctx: Context<'a>,
    fuel: &mut Fuel,
) -> Result<Report<'a>> {
    check_size(text.len(), fuel)?;
    let mut report = Report::new(file, ctx.source, fuel)?;
    let opts = defaults_options(text, &mut report, fuel)?;
    inspect(&opts, ctx, true, false, &mut report, fuel)?;
    report.finish(fuel)
}

fn scalar(s: &str) -> &str {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with(['\'', '"']) && s.as_bytes().first() == s.as_bytes().last() {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn delimiter(s: &str, delim: char) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None
            } else if q == '"' && c == '\\' {
                escaped = true
            }
        } else if c == delim
            && depth == 0
            && (c != '#' || i == 0 || s[..i].ends_with(char::is_whitespace))
        {
            return Some(i);
        } else if matches!(c, '\'' | '"') {
            quote = Some(c)
        } else if matches!(c, '[' | '{') {
            depth += 1
        } else if matches!(c, ']' | '}') {
            depth = depth.saturating_sub(1)
        }
    }
    None
}

fn fields(s: &str) -> impl Iterator<Item = &str> {
    let mut rest = s;
    core::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let n = delimiter(rest, ',').unwrap_or(rest.len());
        let part = &rest[..n];
        rest = rest.get(n + 1..).unwrap_or("");
        Some(part)
    })
}

struct Cursor<'a> {
    remaining: &'a str,
    line: usize,
    column: usize,
}
impl<'a> Cursor<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            remaining: text,
            line: 1,
            column: 1,
        }
    }
    fn advance(&mut self, part: &str) -> Result<(usize, usize)> {
        let n = (part.as_ptr() as usize)
            .checked_sub(self.remaining.as_ptr() as usize)
            .ok_or(Error::InvalidInput)?;
        let (prefix, rest) = self
            .remaining
            .split_at_checked(n)
            .ok_or(Error::InvalidInput)?;
        for c in prefix.chars() {
            if c == '\n' {
                self.line += 1;
                self.column = 1
            } else {
                self.column += 1
            }
        }
        self.remaining = rest;
        Ok((self.line, self.column))
    }
}

pub(crate) fn defaults_options<'a>(
    text: &'a str,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<BoundedVec<Opt<'a>>> {
    let mut opts = BoundedVec::new();
    let mut list = None;
    let json = report.file.ends_with(".json");
    if json {
        match JsonValue::parse(text, fuel) {
            Ok(_) => {}
            Err(JsonError::DuplicateKey) => {
                let mut keys = BoundedVec::new();
                let mut duplicate = None;
                for field in fields(text.trim().trim_start_matches('{').trim_end_matches('}')) {
                    if let Some(i) = delimiter(field, ':') {
                        let key = field[..i].trim();
                        fuel.step((keys.len() + 1).saturating_mul(key.len() + 1))?;
                        if keys.contains(&key) {
                            duplicate = Some(Cursor::new(text).advance(key)?);
                            break;
                        }
                        keys.push(key, fuel)?;
                    }
                }
                report.add(
                    M31,
                    duplicate.unwrap_or((1, 1)),
                    "duplicate JSON key",
                    None,
                    fuel,
                )?;
                return Ok(opts);
            }
            Err(JsonError::Budget(e)) => return Err(e.into()),
            Err(_) => return Err(Error::InvalidInput),
        }
    }
    let flow = text
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'));
    let lines = text
        .lines()
        .filter(|_| flow.is_none())
        .chain(fields(flow.unwrap_or("")));
    let indent = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut cursor = Cursor::new(text);
    for line in lines {
        let raw = line[..delimiter(line, '#').unwrap_or(line.len())].trim();
        if raw.is_empty() || matches!(raw, "---" | "...") {
            continue;
        }
        let item = if list.is_some() && raw.starts_with("path:") {
            raw.strip_prefix("path:").map(str::trim)
        } else {
            raw.strip_prefix("- ")
        };
        let (key, value) = if let Some(value) = item {
            let Some(key) = list else { continue };
            (key, value)
        } else {
            if flow.is_none() && line.len() - line.trim_start().len() > indent {
                continue;
            }
            list = None;
            let Some(i) = delimiter(raw, ':') else {
                report.complete = false;
                continue;
            };
            let key = key_alias(scalar(&raw[..i]));
            let value = raw[i + 1..].trim();
            if value.is_empty()
                && matches!(
                    key,
                    "filter" | "bibliography" | "resource-path" | "lua-filter" | "defaults"
                )
            {
                list = Some(key);
                continue;
            }
            (key, value)
        };
        if key == "filter" && item.is_some() && value.starts_with("type:") {
            const JSON_FILTER: &str = "json";
            list = match value[5..].trim() {
                JSON_FILTER => Some("filter"),
                "lua" => Some("lua-filter"),
                _ => {
                    report.complete = false;
                    None
                }
            };
            continue;
        }
        if matches!(key, "metadata" | "variables") {
            continue;
        }
        let array = value.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
        let parts =
            fields(array.unwrap_or("")).chain(core::iter::once(value).filter(|_| array.is_none()));
        for entry in parts {
            let entry = entry.trim();
            let literal = scalar(entry);
            if entry.starts_with(['\'', '"'])
                && (entry.len() < 2 || entry.as_bytes().last() != entry.as_bytes().first())
            {
                report.complete = false;
                continue;
            }
            let start = if array.is_some() || item.is_some() {
                entry
            } else {
                raw
            };
            let at = cursor.advance(start)?;
            let dynamic =
                literal.contains(['$', '\x60']) || literal.starts_with(['*', '&', '{', '|', '>']);
            if dynamic {
                report.complete = false
            }
            opts.push(
                Opt {
                    key,
                    value: Some(literal),
                    at,
                    width: 1,
                    dynamic,
                },
                fuel,
            )?;
        }
    }
    Ok(opts)
}

struct Word {
    text: String,
    at: (usize, usize),
    dynamic: bool,
}

fn command(
    words: &[Word],
    piped: bool,
    mut ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut it = words.iter();
    let Some(cmd) = it.find(|w| {
        !w.text.contains('=')
            && !matches!(
                w.text.as_str(),
                "env" | "command" | "exec" | "then" | "do" | "if" | "run:" | "script:" | "-"
            )
    }) else {
        return Ok(());
    };
    let name = cmd
        .text
        .trim_start_matches(['@', '-', '+'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    if !matches!(
        name,
        "pandoc" | "pandoc.exe" | "weavon" | "$(PANDOC)" | "${PANDOC}" | "$PANDOC"
    ) {
        return Ok(());
    }
    ctx.current |= name == "weavon";
    let words = it.as_slice();
    let mut args = BoundedVec::new();
    for w in words {
        args.push(w.text.as_str(), fuel)?;
    }
    let mut opts = parse(&args, fuel)?;
    let dynamic = words.iter().any(|w| w.dynamic);
    if dynamic {
        report.complete = false
    }
    for o in opts.iter_mut() {
        o.at = words[o.at.1 - 1].at;
        o.dynamic = dynamic;
    }
    inspect(&opts, ctx, false, piped, report, fuel)
}

/// Find literal Pandoc jobs in shell commands and Make recipes.
pub fn script<'a>(
    file: &'a str,
    text: &str,
    ctx: Context<'a>,
    fuel: &mut Fuel,
) -> Result<Report<'a>> {
    check_size(text.len(), fuel)?;
    let mut report = Report::new(file, ctx.source, fuel)?;
    let mut words = BoundedVec::new();
    let mut buf = BoundedBuf::new();
    let mut quote = None;
    let mut start = None;
    let mut dynamic = false;
    let mut heredoc = None;
    let mut escaped = false;
    let mut program = None;
    for (n, line) in text.lines().enumerate() {
        if let Some(end) = heredoc {
            if line.trim() == end {
                heredoc = None
            }
            continue;
        }
        if quote.is_none()
            && words.is_empty()
            && let Some((key, value)) = line.trim().split_once('=')
            && key.trim_end_matches([' ', ':', '?']) == "PANDOC"
        {
            program = Some(scalar(value.split('#').next().unwrap_or("")));
            continue;
        }
        let mut comment = false;
        for (col, c) in line.chars().chain(core::iter::once('\n')).enumerate() {
            if comment && c != '\n' {
                continue;
            }
            if escaped {
                escaped = false;
                if c == '\n' {
                    continue;
                }
            } else if c == '\\' && quote != Some('\'') {
                escaped = true;
                continue;
            } else if let Some(q) = quote {
                if c == q {
                    quote = None;
                    continue;
                }
                if q == '"' && matches!(c, '$' | '\x60') {
                    dynamic = true
                }
            } else if c == '#' && start.is_none() {
                comment = true;
                continue;
            } else if c.is_whitespace() || matches!(c, ';' | '|' | '&') {
                if let Some(at) = start.take() {
                    let text = String::from_utf8(core::mem::take(&mut buf).into_vec())
                        .map_err(|_| Error::InvalidInput)?;
                    words.push(Word { text, at, dynamic }, fuel)?;
                    dynamic = false;
                }
                if matches!(c, '\n' | ';' | '|' | '&') {
                    if c == '\n'
                        && let Some((_, tail)) = line.split_once("<<")
                        && !comment
                    {
                        heredoc = tail
                            .trim_start_matches('-')
                            .split_whitespace()
                            .next()
                            .map(scalar);
                    }
                    if let Some(program) = program
                        && let Some(first) = words.first_mut()
                        && matches!(
                            first.text.trim_start_matches('@'),
                            "$(PANDOC)" | "${PANDOC}" | "$PANDOC"
                        )
                    {
                        first.text = join(&[program], fuel)?;
                    }
                    command(&words, c == '|', ctx, &mut report, fuel)?;
                    while words.pop().is_some() {}
                }
                continue;
            } else if matches!(c, '\'' | '"') {
                start.get_or_insert((n + 1, col + 1));
                quote = Some(c);
                continue;
            } else if matches!(c, '$' | '\x60') {
                dynamic = true
            }
            start.get_or_insert((n + 1, col + 1));
            buf.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes(), fuel)?;
        }
    }
    if quote.is_some() || heredoc.is_some() || !words.is_empty() {
        report.complete = false;
    }
    report.finish(fuel)
}

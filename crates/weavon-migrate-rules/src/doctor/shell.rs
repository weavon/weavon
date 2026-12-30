use super::inputs::scalar_plain;
use super::*;

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

#[inline(never)]
pub(super) fn has_pandoc_word(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.match_indices("pandoc").any(|(i, _)| {
        let before_ok = i == 0
            || !is_word_char(bytes[i - 1])
            || (i >= 2 && bytes[i - 2] == b':' && bytes[i - 1] == b'-');
        let after = i + 6;
        let end = after
            + if bytes.get(after..after + 4) == Some(b".exe") {
                4
            } else {
                0
            };
        before_ok && bytes.get(end).is_none_or(|&b| !is_word_char(b))
    })
}

pub(super) struct Word {
    pub(super) text: String,
    pub(super) at: (usize, usize),
    pub(super) dynamic: bool,
}

fn redirect_skip(word: &str) -> usize {
    let rest = word.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = rest
        .strip_prefix('&')
        .filter(|r| r.starts_with('>'))
        .unwrap_or(rest);
    for op in [">>", "<>", ">&", "<&", ">|", ">", "<"] {
        if let Some(tail) = rest.strip_prefix(op) {
            return if tail.is_empty() { 2 } else { 1 };
        }
    }
    0
}

fn cmd_base(word: &str) -> &str {
    word.trim_start_matches(['@', '-', '+'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
}

fn is_pandoc_name(word: &str) -> bool {
    in_pool_list(rules::LIST_PANDOC_NAMES, cmd_base(word))
}

fn wrapper_takes_arg(cmd: &str, arg: &str) -> bool {
    pool_str(rules::LIST_SHELL_WRAPPER_ARGS)
        .split('\n')
        .find_map(|row| row.strip_prefix(cmd)?.strip_prefix(':'))
        .is_some_and(|opts| opts.split(':').any(|k| k == arg))
}

const DECL_BUILTINS: [&str; 5] = ["export", "local", "readonly", "declare", "typeset"];

fn mentions_pandoc_var(text: &str, pandoc_vars: &[String]) -> bool {
    if pandoc_vars.is_empty() || !text.contains('$') {
        return false;
    }
    let bytes = text.as_bytes();
    text.match_indices('$').any(|(i, _)| {
        if i > 0 && bytes[i - 1] == b'\\' {
            return false;
        }
        let rest = &text[i + 1..];
        let body = rest
            .strip_prefix('{')
            .or_else(|| rest.strip_prefix('('))
            .unwrap_or(rest);
        let name = body
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap_or("");
        !name.is_empty() && pandoc_vars.iter().any(|v| v == name)
    })
}

fn record_assignment(
    word: &str,
    pandoc_vars: &mut BoundedVec<String>,
    fuel: &mut Fuel,
) -> Result<()> {
    let Some((lhs, rhs)) = word.split_once('=') else {
        return Ok(());
    };
    let name = lhs.strip_suffix('+').unwrap_or(lhs);
    if name.is_empty()
        || name.as_bytes()[0].is_ascii_digit()
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Ok(());
    }
    let tracks_pandoc = has_pandoc_word(rhs) || mentions_pandoc_var(rhs, pandoc_vars);
    let existing = pandoc_vars.iter().position(|v| v == name);
    if tracks_pandoc {
        if existing.is_none() {
            pandoc_vars.push(join(&[name], fuel)?, fuel)?;
        }
    } else if let Some(pos) = existing {
        let last = pandoc_vars.len() - 1;
        pandoc_vars.swap(pos, last);
        pandoc_vars.pop();
    }
    Ok(())
}

#[inline(never)]
pub(super) fn command(
    words: &[Word],
    piped: bool,
    ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut vars = BoundedVec::new();
    command_with_vars(words, piped, &mut vars, ctx, report, fuel)
}

#[inline(never)]
fn command_with_vars(
    words: &[Word],
    piped: bool,
    pandoc_vars: &mut BoundedVec<String>,
    mut ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut i = 0;
    let mut saw_env = false;
    while let Some(w) = words.get(i) {
        let t = w.text.as_str();
        let skip = redirect_skip(t);
        if skip != 0 {
            i += skip;
        } else if !t.starts_with('-') && t.contains('=') {
            record_assignment(t, pandoc_vars, fuel)?;
            i += 1;
        } else if in_pool_list(rules::LIST_SHELL_KW, t) {
            i += 1;
        } else if in_pool_list(rules::LIST_SHELL_WRAPPERS, t) {
            saw_env |= t == "env";
            i += 1;
            while let Some(arg) = words.get(i).map(|w| w.text.as_str()) {
                if arg == "--" {
                    i += 1;
                    break;
                }
                if !arg.starts_with('-') || arg == "-" {
                    break;
                }
                i += 1;
                if wrapper_takes_arg(t, arg) && i < words.len() {
                    i += 1;
                }
            }
            if t == "timeout" && i < words.len() {
                i += 1;
            }
        } else {
            break;
        }
    }
    let Some(cmd) = words.get(i) else {
        if words.iter().any(|w| {
            saw_env && has_pandoc_word(&w.text)
                || !w.dynamic
                    && w.text
                        .split_once('=')
                        .is_some_and(|(_, rhs)| is_pandoc_name(rhs))
        }) {
            report.complete = false;
        }
        return Ok(());
    };
    let name = cmd_base(&cmd.text);
    if DECL_BUILTINS.contains(&name) {
        for arg in &words[i + 1..] {
            if !arg.text.starts_with(['-', '+']) && arg.text.contains('=') {
                record_assignment(&arg.text, pandoc_vars, fuel)?;
            }
        }
        return Ok(());
    }
    if !is_pandoc_name(&cmd.text) && name != "weavon" {
        if words.iter().any(|w| is_pandoc_name(&w.text))
            || mentions_pandoc_var(&cmd.text, pandoc_vars)
            || (cmd.dynamic && has_pandoc_word(&cmd.text))
            || ((saw_env || in_pool_list(rules::LIST_SHELL_NAMES, name))
                && words
                    .iter()
                    .any(|w| has_pandoc_word(&w.text) || mentions_pandoc_var(&w.text, pandoc_vars)))
        {
            report.complete = false;
        }
        return Ok(());
    }
    ctx.current |= name == "weavon";
    let words = &words[i + 1..];
    let mut args = BoundedVec::new();
    for w in words {
        args.push(w.text.as_str(), fuel)?;
    }
    let mut opts = parse(&args, fuel)?;
    let dynamic = words.iter().any(|w| w.dynamic);
    if dynamic {
        report.complete = false;
    }
    for o in opts.iter_mut() {
        o.at = words[o.at.1 - 1].at;
        o.dynamic = dynamic;
    }
    inspect(&opts, ctx, Target::Shell, piped, report, fuel)
}

#[inline(never)]
fn find_close(rest: &str, backtick: bool) -> Option<usize> {
    let mut depth = 1usize;
    let mut quote = 0u8;
    let mut escaped = false;
    for (i, &b) in rest.as_bytes().iter().enumerate() {
        if escaped {
            escaped = false;
        } else if backtick {
            if b == b'\\' {
                escaped = true;
            } else if b == b'\x60' {
                return Some(i);
            }
        } else if quote != 0 {
            if b == quote {
                quote = 0;
            } else if quote == b'"' && b == b'\\' {
                escaped = true;
            }
        } else if b == b'\\' {
            escaped = true;
        } else if matches!(b, b'\'' | b'"') {
            quote = b;
        } else if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

#[inline(never)]
fn heredoc_delim(after: &str) -> Option<&str> {
    let token = after
        .trim_start_matches('-')
        .trim_start()
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | ')' | '#'))
        .next()
        .filter(|s| !s.is_empty())?;
    Some(scalar_plain(token.strip_prefix('\\').unwrap_or(token)))
}

struct ShellWord {
    buf: BoundedBuf,
    start: Option<(usize, usize)>,
    dynamic: bool,
}

impl ShellWord {
    #[inline(never)]
    fn push(&mut self, at: (usize, usize), slice: &[u8], fuel: &mut Fuel) -> Result<()> {
        self.start.get_or_insert(at);
        push_bytes(&mut self.buf, slice, fuel)
    }

    #[inline(never)]
    fn flush(&mut self, words: &mut BoundedVec<Word>, fuel: &mut Fuel) -> Result<()> {
        if let Some(at) = self.start.take() {
            let text = into_utf8(core::mem::take(&mut self.buf))?;
            words.push(
                Word {
                    text,
                    at,
                    dynamic: self.dynamic,
                },
                fuel,
            )?;
            self.dynamic = false;
        }
        Ok(())
    }

    #[inline(never)]
    fn try_subst(
        &mut self,
        line: &str,
        byte_idx: usize,
        at: (usize, usize),
        ctx: Context<'_>,
        report: &mut Report<'_>,
        fuel: &mut Fuel,
    ) -> Result<Option<(usize, usize)>> {
        let bytes = line.as_bytes();
        let (prefix_len, backtick) = match bytes.get(byte_idx) {
            Some(b'$') if bytes.get(byte_idx + 1) == Some(&b'(') => (2, false),
            Some(b'\x60') => (1, true),
            _ => return Ok(None),
        };
        let Some(end) = find_close(&line[byte_idx + prefix_len..], backtick) else {
            report.complete = false;
            self.dynamic = true;
            return Ok(None);
        };
        let inner = &line[byte_idx + prefix_len..byte_idx + prefix_len + end];
        let make_var = !backtick
            && !inner.is_empty()
            && inner
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
        if !make_var {
            self.dynamic = true;
            scan_shell(inner, at.0, at.1 + prefix_len, ctx, report, fuel)?;
        } else if inner != "PANDOC" {
            self.dynamic = true;
        }
        let consumed = &line[byte_idx..byte_idx + prefix_len + 1 + end];
        self.push(at, consumed.as_bytes(), fuel)?;
        Ok(Some((consumed.len(), consumed.chars().count())))
    }
}

pub(super) fn scan_shell(
    text: &str,
    base_line: usize,
    base_col: usize,
    ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    fuel.enter()?;
    let res = scan_shell_inner(text, base_line, base_col, ctx, report, fuel);
    fuel.leave()?;
    res
}

#[inline(never)]
fn scan_shell_inner(
    text: &str,
    base_line: usize,
    base_col: usize,
    ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut words = BoundedVec::new();
    let mut word = ShellWord {
        buf: BoundedBuf::new(),
        start: None,
        dynamic: false,
    };
    let mut quote = 0u8;
    let mut heredoc: Option<(&str, bool)> = None;
    let mut escaped = false;
    let mut program = None;
    let mut pandoc_vars: BoundedVec<String> = BoundedVec::new();
    for (n, line) in text.lines().enumerate() {
        let line_no = base_line + n;
        if let Some((end, shell_heredoc)) = heredoc {
            if line.trim() == end {
                heredoc = None;
            } else if shell_heredoc
                && (has_pandoc_word(line) || mentions_pandoc_var(line, &pandoc_vars))
            {
                report.complete = false;
            }
            continue;
        }
        if quote == 0
            && words.is_empty()
            && let Some((key, value)) = line.trim().split_once('=')
            && key.trim_end_matches([' ', ':', '?']) == "PANDOC"
        {
            program = Some(scalar_plain(value.split('#').next().unwrap_or("")));
            continue;
        }
        let mut pending_heredoc: Option<(&str, Option<bool>)> = None;
        let mut i = 0usize;
        let mut col = if n == 0 { base_col } else { 1 };
        let bytes = line.as_bytes();
        while i <= bytes.len() {
            let at_eol = i == bytes.len();
            let b = if at_eol { b'\n' } else { bytes[i] };
            let at = (line_no, col);
            let redir_amp = !at_eol
                && b == b'&'
                && (matches!(word.buf.last(), Some(b'>' | b'<'))
                    || (word.start.is_none() && bytes.get(i + 1) == Some(&b'>')));
            if escaped {
                escaped = false;
                if at_eol {
                    break;
                }
                word.push(at, &bytes[i..i + 1], fuel)?;
            } else if !at_eol
                && quote != b'\''
                && let Some((db, dc)) = word.try_subst(line, i, at, ctx, report, fuel)?
            {
                i += db;
                col += dc;
                continue;
            } else if quote != 0 {
                if !at_eol && quote == b'"' && b == b'\\' {
                    escaped = true;
                } else if !at_eol && b == quote {
                    quote = 0;
                } else {
                    if !at_eol && quote == b'"' && b == b'$' {
                        word.dynamic = true;
                    }
                    word.push(at, &[b], fuel)?;
                }
            } else if !at_eol && b == b'\\' {
                escaped = true;
            } else if !at_eol && b == b'#' && word.start.is_none() {
                i = bytes.len();
                continue;
            } else if !at_eol && b == b'<' && bytes.get(i + 1) == Some(&b'<') {
                let skip = if bytes.get(i + 2) == Some(&b'<') {
                    3
                } else {
                    pending_heredoc = pending_heredoc
                        .or_else(|| heredoc_delim(&line[i + 2..]).map(|d| (d, None)));
                    2
                };
                i += skip;
                col += skip;
                continue;
            } else if !redir_amp && b" \t\r\n;|&()".contains(&b) {
                word.flush(&mut words, fuel)?;
                if b"\n;|&()".contains(&b) {
                    if let Some((_, ref mut is_shell)) = pending_heredoc
                        && is_shell.is_none()
                    {
                        *is_shell = Some(
                            words
                                .iter()
                                .any(|w| in_pool_list(rules::LIST_SHELL_NAMES, cmd_base(&w.text))),
                        );
                    }
                    if at_eol && let Some((delim, is_shell)) = pending_heredoc.take() {
                        heredoc = Some((delim, is_shell.unwrap_or(false)));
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
                    command_with_vars(&words, b == b'|', &mut pandoc_vars, ctx, report, fuel)?;
                    while words.pop().is_some() {}
                }
            } else if matches!(b, b'\'' | b'"') {
                word.start.get_or_insert(at);
                quote = b;
            } else {
                if b == b'$' {
                    word.dynamic = true;
                }
                word.push(at, &[b], fuel)?;
            }
            i += 1;
            if (b & 0xc0) != 0x80 {
                col += 1;
            }
        }
    }
    if quote != 0 || heredoc.is_some() || !words.is_empty() {
        report.complete = false;
    }
    Ok(())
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
    scan_shell(text, 1, 1, ctx, &mut report, fuel)?;
    report.finish(fuel)
}

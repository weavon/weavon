use super::inputs::scalar_plain;
use super::*;

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')
}

#[inline(never)]
pub(super) fn has_pandoc_word(text: &str) -> bool {
    let bytes = text.as_bytes();
    for (i, _) in text.match_indices("pandoc") {
        let before_ok = i == 0 || !is_word_char(bytes[i - 1]);
        let after = i + 6;
        let end = if bytes.get(after..after + 4) == Some(b".exe") {
            after + 4
        } else {
            after
        };
        let after_ok = bytes.get(end).is_none_or(|&b| !is_word_char(b));
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

struct Word {
    text: String,
    at: (usize, usize),
    dynamic: bool,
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
    in_list(
        "pandoc\npandoc.exe\n$(PANDOC)\n${PANDOC}\n$PANDOC",
        cmd_base(word),
    )
}

fn wrapper_takes_arg(cmd: &str, arg: &str) -> bool {
    match cmd {
        "env" => in_list("-u\n-C\n-S\n--unset\n--chdir\n--split-string", arg),
        "nice" => matches!(arg, "-n" | "--adjustment"),
        "timeout" => in_list("-k\n-s\n--kill-after\n--signal", arg),
        "sudo" => in_list(
            "-u\n-g\n-C\n-D\n-h\n-p\n-r\n-t\n-T\n-U\n--user\n--group\n--chdir",
            arg,
        ),
        "xargs" => in_list(
            "-a\n-d\n-E\n-I\n-L\n-l\n-n\n-P\n-s\n--arg-file\n--delimiter\n--eof\n--replace\n--max-lines\n--max-args\n--max-procs\n--max-chars",
            arg,
        ),
        _ => false,
    }
}

#[inline(never)]
fn command(
    words: &[Word],
    piped: bool,
    mut ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut i = 0;
    let mut saw_eval_wrapper = false;
    while let Some(w) = words.get(i) {
        let t = w.text.as_str();
        let skip = redirect_skip(t);
        if skip != 0 {
            i += skip;
            continue;
        }
        if !t.starts_with('-') && t.contains('=') {
            i += 1;
            continue;
        }
        if in_list(
            "if\nthen\nelse\nelif\nwhile\nuntil\ndo\n{\n!\nnohup\nrun:\nscript:\n-",
            t,
        ) {
            i += 1;
            continue;
        }
        if in_list("env\ncommand\nexec\ntime\nnice\nsudo\nxargs\ntimeout", t) {
            let wrap = t;
            saw_eval_wrapper |= wrap == "env";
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
                if wrapper_takes_arg(wrap, arg) && i < words.len() {
                    i += 1;
                }
            }
            if wrap == "timeout" && i < words.len() {
                i += 1;
            }
            continue;
        }
        break;
    }
    let Some(cmd) = words.get(i) else {
        if saw_eval_wrapper && words.iter().any(|w| has_pandoc_word(&w.text)) {
            report.complete = false;
        }
        return Ok(());
    };
    let name = cmd_base(&cmd.text);
    if !is_pandoc_name(&cmd.text) && name != "weavon" {
        let is_shell = in_list("sh\nbash\nzsh\ndash\nksh\neval", name);
        if words.iter().any(|w| is_pandoc_name(&w.text))
            || ((is_shell || saw_eval_wrapper) && words.iter().any(|w| has_pandoc_word(&w.text)))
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
        report.complete = false
    }
    for o in opts.iter_mut() {
        o.at = words[o.at.1 - 1].at;
        o.dynamic = dynamic;
    }
    inspect(&opts, ctx, Target::Shell, piped, report, fuel)
}

fn is_make_var(inner: &str) -> bool {
    !inner.is_empty()
        && inner
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

#[inline(never)]
fn find_subst_end(rest: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if q == '"' && c == '\\' {
                escaped = true;
            }
            continue;
        }
        match c {
            '\\' => escaped = true,
            '\'' | '"' => quote = Some(c),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

#[inline(never)]
fn find_backtick_end(rest: &str) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
        } else if c == '\x60' {
            return Some(i);
        }
    }
    None
}

#[inline(never)]
fn heredoc_delim(after: &str) -> Option<&str> {
    let tail = after.trim_start_matches('-').trim_start();
    let token = tail
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | ')' | '#'))
        .next()
        .filter(|s| !s.is_empty())?;
    let trimmed = token.strip_prefix('\\').unwrap_or(token);
    Some(scalar_plain(trimmed))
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
        self.buf.extend_from_slice(slice, fuel)?;
        Ok(())
    }

    #[inline(never)]
    fn flush(&mut self, words: &mut BoundedVec<Word>, fuel: &mut Fuel) -> Result<()> {
        if let Some(at) = self.start.take() {
            let text = String::from_utf8(core::mem::take(&mut self.buf).into_vec())
                .map_err(|_| Error::InvalidInput)?;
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
        let (prefix_len, end_opt, is_dollar) = match bytes.get(byte_idx) {
            Some(b'$') if bytes.get(byte_idx + 1) == Some(&b'(') => {
                (2usize, find_subst_end(&line[byte_idx + 2..]), true)
            }
            Some(b'\x60') => (1usize, find_backtick_end(&line[byte_idx + 1..]), false),
            _ => return Ok(None),
        };
        let Some(end) = end_opt else {
            report.complete = false;
            self.dynamic = true;
            return Ok(None);
        };
        let inner = &line[byte_idx + prefix_len..byte_idx + prefix_len + end];
        if !is_dollar || !is_make_var(inner) {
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
    let mut quote = None;
    let mut heredoc: Option<&str> = None;
    let mut escaped = false;
    let mut program = None;
    for (n, line) in text.lines().enumerate() {
        let line_no = base_line + n;
        let col_offset = if n == 0 { base_col } else { 1 };
        if let Some(end) = heredoc {
            if line.trim() == end {
                heredoc = None;
            }
            continue;
        }
        if quote.is_none()
            && words.is_empty()
            && let Some((key, value)) = line.trim().split_once('=')
            && key.trim_end_matches([' ', ':', '?']) == "PANDOC"
        {
            program = Some(scalar_plain(value.split('#').next().unwrap_or("")));
            continue;
        }
        let mut pending_heredoc = None;
        let mut byte_idx = 0usize;
        let mut col = col_offset;
        let bytes = line.as_bytes();
        while byte_idx <= bytes.len() {
            let at_eol = byte_idx == bytes.len();
            let (b, step) = if at_eol {
                (b'\n', 1)
            } else if bytes[byte_idx] < 0x80 {
                (bytes[byte_idx], 1)
            } else {
                (
                    0x80,
                    line[byte_idx..].chars().next().map_or(1, char::len_utf8),
                )
            };
            let at = (line_no, col);
            let slice = if at_eol {
                b"\n"
            } else {
                &bytes[byte_idx..byte_idx + step]
            };
            let redir_amp = !at_eol
                && b == b'&'
                && (matches!(word.buf.last(), Some(b'>' | b'<'))
                    || (word.start.is_none() && bytes.get(byte_idx + 1) == Some(&b'>')));
            if escaped {
                escaped = false;
                if at_eol {
                    break;
                }
                word.push(at, slice, fuel)?;
            } else if !at_eol
                && quote != Some(b'\'')
                && let Some((db, dc)) = word.try_subst(line, byte_idx, at, ctx, report, fuel)?
            {
                byte_idx += db;
                col += dc;
                continue;
            } else if let Some(q) = quote {
                if !at_eol && q == b'"' && b == b'\\' {
                    escaped = true;
                } else if !at_eol && b == q {
                    quote = None;
                } else {
                    if !at_eol && q == b'"' && b == b'$' {
                        word.dynamic = true;
                    }
                    word.push(at, slice, fuel)?;
                }
            } else if !at_eol && b == b'\\' {
                escaped = true;
            } else if !at_eol && b == b'#' && word.start.is_none() {
                byte_idx = bytes.len();
                continue;
            } else if !at_eol && b == b'<' && bytes.get(byte_idx + 1) == Some(&b'<') {
                let skip = if bytes.get(byte_idx + 2) == Some(&b'<') {
                    3
                } else {
                    if pending_heredoc.is_none() {
                        pending_heredoc = heredoc_delim(&line[byte_idx + 2..]);
                    }
                    2
                };
                byte_idx += skip;
                col += skip;
                continue;
            } else if !redir_amp
                && matches!(
                    b,
                    b' ' | b'\t' | b'\r' | b'\n' | b';' | b'|' | b'&' | b'(' | b')'
                )
            {
                word.flush(&mut words, fuel)?;
                if matches!(b, b'\n' | b';' | b'|' | b'&' | b'(' | b')') {
                    if at_eol && let Some(delim) = pending_heredoc.take() {
                        heredoc = Some(delim);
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
                    command(&words, b == b'|', ctx, report, fuel)?;
                    while words.pop().is_some() {}
                }
            } else if matches!(b, b'\'' | b'"') {
                word.start.get_or_insert(at);
                quote = Some(b);
            } else {
                if b == b'$' {
                    word.dynamic = true;
                }
                word.push(at, slice, fuel)?;
            }
            byte_idx += step;
            col += 1;
        }
    }
    if quote.is_some() || heredoc.is_some() || !words.is_empty() {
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

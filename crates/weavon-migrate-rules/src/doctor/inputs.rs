use super::*;

const JSON_KIND: &str = "json";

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
    inspect(&opts, ctx, Target::Yaml, false, &mut report, fuel)?;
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

#[inline(never)]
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
    #[inline(never)]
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

struct JsonScanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonScanner<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn eat(&mut self, want: u8) -> bool {
        if self.peek() == Some(want) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, want: u8) -> Result<()> {
        if self.eat(want) {
            Ok(())
        } else {
            Err(Error::InvalidInput)
        }
    }

    fn skip_ws(&mut self) {
        while self
            .peek()
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        {
            self.pos += 1;
        }
    }

    fn skip_digits(&mut self) -> bool {
        let start = self.pos;
        while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
            self.pos += 1;
        }
        self.pos > start
    }

    #[inline(never)]
    fn string(&mut self, out: &mut BoundedBuf, fuel: &mut Fuel) -> Result<()> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(Error::InvalidInput);
        }
        self.pos += 1;
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'"' {
                self.pos += 1;
                return Ok(());
            }
            if b < 0x20 {
                return Err(Error::InvalidInput);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.bytes.get(self.pos).ok_or(Error::InvalidInput)?;
                self.pos += 1;
                let ch = match esc {
                    b'"' => '"',
                    b'\\' => '\\',
                    b'/' => '/',
                    b'b' => '\u{08}',
                    b'f' => '\u{0c}',
                    b'n' => '\n',
                    b'r' => '\r',
                    b't' => '\t',
                    b'u' => {
                        let code = self.hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err(Error::InvalidInput);
                            }
                            self.pos += 2;
                            let low = self.hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(Error::InvalidInput);
                            }
                            let scalar = 0x10000
                                + ((u32::from(code) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            char::from_u32(scalar).ok_or(Error::InvalidInput)?
                        } else {
                            char::from_u32(u32::from(code)).ok_or(Error::InvalidInput)?
                        }
                    }
                    _ => return Err(Error::InvalidInput),
                };
                out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes(), fuel)?;
            } else {
                let start = self.pos;
                while self
                    .bytes
                    .get(self.pos)
                    .is_some_and(|&c| c >= 0x20 && c != b'"' && c != b'\\')
                {
                    self.pos += 1;
                }
                out.extend_from_slice(&self.bytes[start..self.pos], fuel)?;
            }
        }
        Err(Error::InvalidInput)
    }

    #[inline(never)]
    fn hex4(&mut self) -> Result<u16> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or(Error::InvalidInput)?;
        self.pos += 4;
        let mut v = 0u16;
        for &b in slice {
            let digit = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return Err(Error::InvalidInput),
            };
            v = (v << 4) | u16::from(digit);
        }
        Ok(v)
    }

    #[inline(never)]
    fn number(&mut self) -> Result<()> {
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.bytes.get(self.pos) {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.skip_digits();
            }
            _ => return Err(Error::InvalidInput),
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            if !self.skip_digits() {
                return Err(Error::InvalidInput);
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.skip_digits() {
                return Err(Error::InvalidInput);
            }
        }
        Ok(())
    }

    fn value(&mut self, fuel: &mut Fuel) -> Result<Option<usize>> {
        fuel.enter()?;
        let res = self.value_inner(fuel);
        fuel.leave()?;
        res
    }

    #[inline(never)]
    fn value_inner(&mut self, fuel: &mut Fuel) -> Result<Option<usize>> {
        fuel.step(1)?;
        self.skip_ws();
        match self.peek().ok_or(Error::InvalidInput)? {
            b'{' => {
                self.pos += 1;
                self.skip_ws();
                let mut key_buf = BoundedBuf::new();
                let mut keys: BoundedVec<(usize, usize)> = BoundedVec::new();
                if self.eat(b'}') {
                    return Ok(None);
                }
                loop {
                    self.skip_ws();
                    let key_at = self.pos;
                    let start = key_buf.len();
                    self.string(&mut key_buf, fuel)?;
                    let end = key_buf.len();
                    fuel.step(keys.len() + 1)?;
                    if keys
                        .iter()
                        .any(|&(s, e)| key_buf[s..e] == key_buf[start..end])
                    {
                        return Ok(Some(key_at));
                    }
                    keys.push((start, end), fuel)?;
                    self.skip_ws();
                    self.expect(b':')?;
                    if let Some(dup) = self.value(fuel)? {
                        return Ok(Some(dup));
                    }
                    self.skip_ws();
                    if self.eat(b',') {
                        continue;
                    }
                    self.expect(b'}')?;
                    return Ok(None);
                }
            }
            b'[' => {
                self.pos += 1;
                self.skip_ws();
                if self.eat(b']') {
                    return Ok(None);
                }
                loop {
                    if let Some(dup) = self.value(fuel)? {
                        return Ok(Some(dup));
                    }
                    self.skip_ws();
                    if self.eat(b',') {
                        continue;
                    }
                    self.expect(b']')?;
                    return Ok(None);
                }
            }
            b'"' => {
                let mut scratch = BoundedBuf::new();
                self.string(&mut scratch, fuel)?;
                Ok(None)
            }
            b't' | b'f' | b'n' => {
                for lit in [&b"true"[..], b"false", b"null"] {
                    if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
                        self.pos += lit.len();
                        return Ok(None);
                    }
                }
                Err(Error::InvalidInput)
            }
            b'-' | b'0'..=b'9' => {
                self.number()?;
                Ok(None)
            }
            _ => Err(Error::InvalidInput),
        }
    }
}

fn check_json_duplicates(text: &str, fuel: &mut Fuel) -> Result<Option<(usize, usize)>> {
    let mut scanner = JsonScanner {
        bytes: text.as_bytes(),
        pos: 0,
    };
    if let Some(offset) = scanner.value(fuel)? {
        let pos = Cursor::new(text).advance(&text[offset..])?;
        return Ok(Some(pos));
    }
    scanner.skip_ws();
    if scanner.pos != scanner.bytes.len() {
        return Err(Error::InvalidInput);
    }
    Ok(None)
}

#[inline(never)]
fn push_flow_filter<'a>(
    inner: &'a str,
    at: (usize, usize),
    opts: &mut BoundedVec<Opt<'a>>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut kind = None;
    let mut path = None;
    for field in fields(inner) {
        let field = field.trim();
        if field.is_empty() {
            continue;
        }
        let Some(i) = delimiter(field, ':') else {
            report.complete = false;
            return Ok(());
        };
        let k = scalar(&field[..i]);
        let v = scalar(&field[i + 1..]);
        match k {
            "type" => kind = Some(v),
            "path" => path = Some(v),
            _ => {}
        }
    }
    match kind {
        Some("citeproc") => {
            opts.push(
                Opt {
                    key: "citeproc",
                    value: Some("true"),
                    at,
                    width: 1,
                    dynamic: false,
                    bundled: false,
                },
                fuel,
            )?;
            return Ok(());
        }
        Some(JSON_KIND) | None => {}
        Some("lua") => {}
        Some(_) => {
            report.complete = false;
            return Ok(());
        }
    }
    if let Some(path) = path {
        let key = if kind == Some("lua") {
            "lua-filter"
        } else {
            "filter"
        };
        let dynamic = path.contains(['$', '\x60']);
        if dynamic {
            report.complete = false;
        }
        opts.push(
            Opt {
                key,
                value: Some(path),
                at,
                width: 1,
                dynamic,
                bundled: false,
            },
            fuel,
        )?;
    }
    Ok(())
}

struct DefaultsState<'t, 'f, 'r> {
    opts: BoundedVec<Opt<'t>>,
    cursor: Cursor<'t>,
    list: Option<&'t str>,
    item_key: Option<&'t str>,
    flow: bool,
    indent: usize,
    report: &'r mut Report<'f>,
}

impl<'t> DefaultsState<'t, '_, '_> {
    fn push_value(
        &mut self,
        key: &'t str,
        entry: &'t str,
        raw: &'t str,
        use_entry: bool,
        fuel: &mut Fuel,
    ) -> Result<()> {
        let entry = entry.trim();
        if key == "filter"
            && let Some(inner) = entry.strip_prefix('{').and_then(|s| s.strip_suffix('}'))
        {
            let at = self.cursor.advance(entry)?;
            return push_flow_filter(inner, at, &mut self.opts, self.report, fuel);
        }
        let literal = scalar(entry);
        if entry.starts_with(['\'', '"'])
            && (entry.len() < 2 || entry.as_bytes().last() != entry.as_bytes().first())
        {
            self.report.complete = false;
            return Ok(());
        }
        let at = self.cursor.advance(if use_entry { entry } else { raw })?;
        let dynamic =
            literal.contains(['$', '\x60']) || literal.starts_with(['*', '&', '{', '|', '>']);
        if dynamic {
            self.report.complete = false;
        }
        self.opts.push(
            Opt {
                key,
                value: Some(literal),
                at,
                width: 1,
                dynamic,
                bundled: false,
            },
            fuel,
        )?;
        Ok(())
    }

    #[inline(never)]
    fn line(&mut self, line: &'t str, fuel: &mut Fuel) -> Result<()> {
        let raw = line[..delimiter(line, '#').unwrap_or(line.len())].trim();
        if raw.is_empty() || matches!(raw, "---" | "...") {
            return Ok(());
        }
        let dash = raw.strip_prefix("- ");
        if dash.is_some() {
            self.item_key = None;
        }
        let item = if let Some(rest) = dash {
            Some(rest.trim())
        } else if self.list == Some("filter")
            && (raw.starts_with("path:") || raw.starts_with("type:"))
        {
            Some(raw)
        } else {
            None
        };
        let (key, value) = if let Some(value) = item {
            let Some(base_key) = self.list else {
                return Ok(());
            };
            if base_key == "filter" {
                if let Some(rest) = value.strip_prefix("type:") {
                    match scalar(rest) {
                        "citeproc" => {
                            let at = self.cursor.advance(value)?;
                            self.opts.push(
                                Opt {
                                    key: "citeproc",
                                    value: Some("true"),
                                    at,
                                    width: 1,
                                    dynamic: false,
                                    bundled: false,
                                },
                                fuel,
                            )?;
                        }
                        JSON_KIND => self.item_key = Some("filter"),
                        "lua" => self.item_key = Some("lua-filter"),
                        _ => self.report.complete = false,
                    }
                    return Ok(());
                }
                if let Some(rest) = value.strip_prefix("path:") {
                    (self.item_key.unwrap_or("filter"), rest.trim())
                } else {
                    (self.item_key.unwrap_or("filter"), value)
                }
            } else {
                (base_key, value)
            }
        } else {
            if !self.flow && line.len() - line.trim_start().len() > self.indent {
                return Ok(());
            }
            self.list = None;
            self.item_key = None;
            let Some(i) = delimiter(raw, ':') else {
                self.report.complete = false;
                return Ok(());
            };
            let key = key_alias(scalar(&raw[..i]));
            let value = raw[i + 1..].trim();
            if value.is_empty()
                && in_list(
                    "filter\nbibliography\nresource-path\nlua-filter\ndefaults\nlatex-engine-opt\npdf-engine-opt",
                    key,
                )
            {
                self.list = Some(key);
                return Ok(());
            }
            (key, value)
        };
        if matches!(key, "metadata" | "variables") {
            return Ok(());
        }
        if let Some(array) = value.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            for entry in fields(array) {
                self.push_value(key, entry, raw, true, fuel)?;
            }
        } else {
            self.push_value(key, value, raw, item.is_some(), fuel)?;
        }
        Ok(())
    }
}

pub(crate) fn defaults_options<'t>(
    text: &'t str,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<BoundedVec<Opt<'t>>> {
    let json = has_ext_in(report.file, JSON_KIND);
    if json && let Some(duplicate) = check_json_duplicates(text, fuel)? {
        report.add(M31, duplicate, "duplicate JSON key", None, fuel)?;
        return Ok(BoundedVec::new());
    }
    let flow = text
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'));
    let indent = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut state = DefaultsState {
        opts: BoundedVec::new(),
        cursor: Cursor::new(text),
        list: None,
        item_key: None,
        flow: flow.is_some(),
        indent,
        report,
    };
    if let Some(inner) = flow {
        for entry in fields(inner) {
            state.line(entry, fuel)?;
        }
    } else {
        for line in text.lines() {
            state.line(line, fuel)?;
        }
    }
    Ok(state.opts)
}

struct Word {
    text: String,
    at: (usize, usize),
    dynamic: bool,
}

#[inline(never)]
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
            && !in_list(
                "env\ncommand\nexec\nthen\ndo\nif\nrun:\nscript:\n-",
                &w.text,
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
    if !in_list(
        "pandoc\npandoc.exe\nweavon\n$(PANDOC)\n${PANDOC}\n$PANDOC",
        name,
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
    Some(scalar(trimmed))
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

fn scan_shell(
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
            program = Some(scalar(value.split('#').next().unwrap_or("")));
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
            } else if matches!(
                b,
                b' ' | b'\t' | b'\r' | b'\n' | b';' | b'|' | b'&' | b'(' | b')'
            ) {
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

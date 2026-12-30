use super::shell::{self, Word, has_pandoc_word, scan_shell};
use super::*;

const JSON_KIND: &str = "json";

/// Inspect a YAML or JSON defaults file with physical source positions.
#[inline(never)]
pub fn defaults<'a>(
    file: &'a str,
    text: &str,
    ctx: Context<'a>,
    fuel: &mut Fuel,
) -> Result<Report<'a>> {
    check_size(text.len(), fuel)?;
    let mut report = Report::new(file, ctx.source, fuel)?;
    let (opts, has_pandoc_key) = defaults_options(text, &mut report, fuel)?;
    if !has_ext_in(file, JSON_KIND) {
        if !has_pandoc_key {
            let mut alt = Report::new(file, ctx.source, fuel)?;
            scan_yaml_scripts(text, ctx, &mut alt, fuel)?;
            return alt.finish(fuel);
        }
        scan_yaml_scripts(text, ctx, &mut report, fuel)?;
    }
    inspect(&opts, ctx, Target::Yaml, false, &mut report, fuel)?;
    report.finish(fuel)
}

pub(super) fn scalar_plain(s: &str) -> &str {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with(['\'', '"']) && s.as_bytes().first() == s.as_bytes().last() {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

#[inline(never)]
fn read_hex(bytes: &[u8], pos: &mut usize, count: usize) -> Result<u32> {
    let slice = bytes.get(*pos..*pos + count).ok_or(Error::InvalidInput)?;
    *pos += count;
    let mut v = 0u32;
    for &b in slice {
        let d = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return Err(Error::InvalidInput),
        };
        v = (v << 4) | u32::from(d);
    }
    Ok(v)
}

#[inline(never)]
fn decode_double_quoted(
    bytes: &[u8],
    pos: &mut usize,
    yaml: bool,
    out: &mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<()> {
    const SIMPLE: &[u8] = b"\"\"\\\\//b\x08f\x0cn\nr\rt\t0\0a\x07v\x0be\x1b  \t\t";
    if bytes.get(*pos) != Some(&b'"') {
        return Err(Error::InvalidInput);
    }
    *pos += 1;
    while let Some(&b) = bytes.get(*pos) {
        if b == b'"' {
            *pos += 1;
            return Ok(());
        }
        if !yaml && b < 0x20 {
            return Err(Error::InvalidInput);
        }
        if b != b'\\' {
            let start = *pos;
            while bytes
                .get(*pos)
                .is_some_and(|&c| (yaml || c >= 0x20) && c != b'"' && c != b'\\')
            {
                *pos += 1;
            }
            push_bytes(out, &bytes[start..*pos], fuel)?;
            continue;
        }
        *pos += 1;
        let esc = *bytes.get(*pos).ok_or(Error::InvalidInput)?;
        *pos += 1;
        let limit = if yaml { SIMPLE.len() } else { 16 };
        if let Some(pair) = SIMPLE[..limit]
            .as_chunks::<2>()
            .0
            .iter()
            .find(|p| p[0] == esc)
        {
            push_bytes(out, &pair[1..2], fuel)?;
            continue;
        }
        let code = match esc {
            b'u' => {
                let hi = read_hex(bytes, pos, 4)?;
                if (0xD800..=0xDBFF).contains(&hi) {
                    if bytes.get(*pos..*pos + 2) != Some(b"\\u") {
                        return Err(Error::InvalidInput);
                    }
                    *pos += 2;
                    let lo = read_hex(bytes, pos, 4)?;
                    if !(0xDC00..=0xDFFF).contains(&lo) {
                        return Err(Error::InvalidInput);
                    }
                    0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                } else {
                    hi
                }
            }
            b'N' if yaml => 0x85,
            b'_' if yaml => 0xa0,
            b'L' if yaml => 0x2028,
            b'P' if yaml => 0x2029,
            b'x' if yaml => read_hex(bytes, pos, 2)?,
            b'U' if yaml => read_hex(bytes, pos, 8)?,
            _ => return Err(Error::InvalidInput),
        };
        let ch = char::from_u32(code).ok_or(Error::InvalidInput)?;
        push_bytes(out, ch.encode_utf8(&mut [0; 4]).as_bytes(), fuel)?;
    }
    Err(Error::InvalidInput)
}

#[inline(never)]
fn decode_yaml_scalar<'t>(s: &'t str, fuel: &mut Fuel) -> Result<Option<Cow<'t, str>>> {
    let s = s.trim();
    let Some(&first) = s.as_bytes().first().filter(|&&b| b == b'\'' || b == b'"') else {
        return Ok(Some(Cow::Borrowed(s)));
    };
    if s.len() < 2 || s.as_bytes().last() != Some(&first) {
        return Ok(None);
    }
    let inner = &s[1..s.len() - 1];
    if first == b'\'' {
        if !inner.contains('\'') {
            return Ok(Some(Cow::Borrowed(inner)));
        }
        let mut buf = BoundedBuf::new();
        let bytes = inner.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\'' {
                if bytes.get(i + 1) != Some(&b'\'') {
                    return Ok(None);
                }
                push_bytes(&mut buf, b"'", fuel)?;
                i += 2;
            } else {
                let start = i;
                while i < bytes.len() && bytes[i] != b'\'' {
                    i += 1;
                }
                push_bytes(&mut buf, &bytes[start..i], fuel)?;
            }
        }
        return Ok(Some(Cow::Owned(into_utf8(buf)?)));
    }
    if !inner.contains(['\\', '"']) {
        return Ok(Some(Cow::Borrowed(inner)));
    }
    let mut buf = BoundedBuf::new();
    let mut pos = 0;
    match decode_double_quoted(s.as_bytes(), &mut pos, true, &mut buf, fuel) {
        Ok(()) if pos == s.len() => Ok(Some(Cow::Owned(into_utf8(buf)?))),
        Ok(()) | Err(Error::InvalidInput) => Ok(None),
        Err(err) => Err(err),
    }
}

#[inline(never)]
fn delimiter(s: &str, delim: u8) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut quote = 0u8;
    let mut escaped = false;
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
        } else if quote != 0 {
            if b == quote {
                quote = 0;
            } else if quote == b'"' && b == b'\\' {
                escaped = true;
            }
        } else if b == delim
            && depth == 0
            && (b != b'#' || i == 0 || bytes[i - 1].is_ascii_whitespace())
        {
            return Some(i);
        } else if matches!(b, b'\'' | b'"') {
            quote = b;
        } else if matches!(b, b'[' | b'{') {
            depth += 1;
        } else if matches!(b, b']' | b'}') {
            depth = depth.saturating_sub(1);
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
        let n = delimiter(rest, b',').unwrap_or(rest.len());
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
                self.column = 1;
            } else {
                self.column += 1;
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

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(|b| b" \t\r\n".contains(&b)) {
            self.pos += 1;
        }
    }

    fn digits(&mut self) -> bool {
        let start = self.pos;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        self.pos > start
    }

    #[inline(never)]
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
            b'{' | b'[' => {
                let obj = self.bytes[self.pos] == b'{';
                let close = if obj { b'}' } else { b']' };
                self.pos += 1;
                self.skip_ws();
                if self.peek() == Some(close) {
                    self.pos += 1;
                    return Ok(None);
                }
                let mut key_buf = BoundedBuf::new();
                let mut keys: BoundedVec<(usize, usize)> = BoundedVec::new();
                loop {
                    if obj {
                        self.skip_ws();
                        let key_at = self.pos;
                        let start = key_buf.len();
                        decode_double_quoted(self.bytes, &mut self.pos, false, &mut key_buf, fuel)?;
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
                        if self.peek() != Some(b':') {
                            return Err(Error::InvalidInput);
                        }
                        self.pos += 1;
                    }
                    if let Some(dup) = self.value(fuel)? {
                        return Ok(Some(dup));
                    }
                    self.skip_ws();
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b) if b == close => {
                            self.pos += 1;
                            return Ok(None);
                        }
                        _ => return Err(Error::InvalidInput),
                    }
                }
            }
            b'"' => {
                let mut scratch = BoundedBuf::new();
                decode_double_quoted(self.bytes, &mut self.pos, false, &mut scratch, fuel)?;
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
                if self.peek() == Some(b'-') {
                    self.pos += 1;
                }
                match self.peek() {
                    Some(b'0') => self.pos += 1,
                    Some(b'1'..=b'9') => {
                        self.digits();
                    }
                    _ => return Err(Error::InvalidInput),
                }
                if self.peek() == Some(b'.') {
                    self.pos += 1;
                    if !self.digits() {
                        return Err(Error::InvalidInput);
                    }
                }
                if matches!(self.peek(), Some(b'e' | b'E')) {
                    self.pos += 1;
                    if matches!(self.peek(), Some(b'+' | b'-')) {
                        self.pos += 1;
                    }
                    if !self.digits() {
                        return Err(Error::InvalidInput);
                    }
                }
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
        let mut cursor = Cursor {
            remaining: text,
            line: 1,
            column: 1,
        };
        return Ok(Some(cursor.advance(&text[offset..])?));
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
    let (mut kind, mut path) = (None, None);
    for field in fields(inner).map(str::trim).filter(|f| !f.is_empty()) {
        let Some(i) = delimiter(field, b':') else {
            report.complete = false;
            return Ok(());
        };
        let Some(v) = decode_yaml_scalar(&field[i + 1..], fuel)? else {
            report.complete = false;
            return Ok(());
        };
        match scalar_plain(&field[..i]) {
            "type" => kind = Some(v),
            "path" => path = Some(v),
            _ => {}
        }
    }
    match kind.as_deref() {
        Some("citeproc") => {
            return push_opt(
                opts,
                Opt {
                    key: "citeproc",
                    value: Some(Cow::Borrowed("true")),
                    at,
                    width: 1,
                    dynamic: false,
                    bundled: false,
                },
                fuel,
            );
        }
        Some(JSON_KIND) | None | Some("lua") => {}
        Some(_) => {
            report.complete = false;
            return Ok(());
        }
    }
    if let Some(path) = path {
        let key = if kind.as_deref() == Some("lua") {
            "lua-filter"
        } else {
            "filter"
        };
        let dynamic = path.contains(['$', '\x60']);
        if dynamic {
            report.complete = false;
        }
        push_opt(
            opts,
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

fn is_pandoc_defaults_key(key: &str) -> bool {
    takes_value(key)
        || RULES
            .iter()
            .any(|r| r.matcher != Matcher::VersionPipeline && r.variant(key).is_some())
        || in_pool_list(rules::LIST_DEFAULTS_KEYS, key)
}

struct DefaultsState<'t, 'f, 'r> {
    opts: BoundedVec<Opt<'t>>,
    cursor: Cursor<'t>,
    list: Option<&'t str>,
    item_key: Option<&'t str>,
    flow: bool,
    indent: usize,
    has_pandoc_key: bool,
    report: &'r mut Report<'f>,
}

impl<'t> DefaultsState<'t, '_, '_> {
    #[inline(never)]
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
        let quoted = entry.starts_with(['\'', '"']);
        let Some(literal) = decode_yaml_scalar(entry, fuel)? else {
            self.report.complete = false;
            return Ok(());
        };
        let at = self.cursor.advance(if use_entry { entry } else { raw })?;
        let dynamic = literal.contains(['$', '\x60'])
            || (!quoted && literal.starts_with(['*', '&', '{', '|', '>']));
        if dynamic {
            self.report.complete = false;
        }
        if key == "defaults" {
            self.has_pandoc_key = true;
        }
        push_opt(
            &mut self.opts,
            Opt {
                key,
                value: Some(literal),
                at,
                width: 1,
                dynamic,
                bundled: false,
            },
            fuel,
        )
    }

    #[inline(never)]
    fn line(&mut self, line: &'t str, fuel: &mut Fuel) -> Result<()> {
        let raw = line[..delimiter(line, b'#').unwrap_or(line.len())].trim();
        if raw.is_empty() || matches!(raw, "---" | "...") {
            return Ok(());
        }
        let dash = raw.strip_prefix("- ");
        if dash.is_some() {
            self.item_key = None;
        }
        let item = dash.map(str::trim).or_else(|| {
            (self.list == Some("filter") && (raw.starts_with("path:") || raw.starts_with("type:")))
                .then_some(raw)
        });
        let (key, value) = if let Some(value) = item {
            let Some(base_key) = self.list else {
                return Ok(());
            };
            if base_key == "filter" {
                if let Some(rest) = value.strip_prefix("type:") {
                    match scalar_plain(rest) {
                        "citeproc" => {
                            let at = self.cursor.advance(value)?;
                            push_opt(
                                &mut self.opts,
                                Opt {
                                    key: "citeproc",
                                    value: Some(Cow::Borrowed("true")),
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
                (
                    self.item_key.unwrap_or("filter"),
                    value.strip_prefix("path:").map_or(value, str::trim),
                )
            } else {
                (base_key, value)
            }
        } else {
            if !self.flow && line.len() - line.trim_start().len() > self.indent {
                return Ok(());
            }
            self.list = None;
            self.item_key = None;
            let Some(i) = delimiter(raw, b':') else {
                self.report.complete = false;
                return Ok(());
            };
            let key = key_alias(scalar_plain(&raw[..i]));
            let value = raw[i + 1..].trim();
            if !is_pandoc_defaults_key(key) {
                return Ok(());
            }
            if key != "defaults" || !value.is_empty() {
                self.has_pandoc_key = true;
            }
            if value.is_empty() && in_pool_list(rules::LIST_DEFAULTS_LISTS, key) {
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

#[inline(never)]
pub(crate) fn defaults_options<'t>(
    text: &'t str,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<(BoundedVec<Opt<'t>>, bool)> {
    if has_ext_in(report.file, JSON_KIND)
        && let Some(duplicate) = check_json_duplicates(text, fuel)?
    {
        report.add(M31, duplicate, "duplicate JSON key", None, fuel)?;
        return Ok((BoundedVec::new(), true));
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
        cursor: Cursor {
            remaining: text,
            line: 1,
            column: 1,
        },
        list: None,
        item_key: None,
        flow: flow.is_some(),
        indent,
        has_pandoc_key: false,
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
    Ok((state.opts, state.has_pandoc_key))
}

fn is_block_header(val: &str) -> Option<bool> {
    let first = val.as_bytes().first().copied()?;
    (first == b'|' || first == b'>')
        .then(|| {
            val[1..]
                .split('#')
                .next()
                .unwrap_or("")
                .trim()
                .bytes()
                .all(|b| matches!(b, b'-' | b'+' | b'1'..=b'9'))
                .then_some(first == b'>')
        })
        .flatten()
}

#[inline(never)]
fn scan_yaml_inline(
    line: &str,
    val: &str,
    line_no: usize,
    ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let code = val[..delimiter(val, b'#').unwrap_or(val.len())].trim();
    if let Some(inner) = code.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let mut words = BoundedVec::new();
        for entry in fields(inner).map(str::trim).filter(|s| !s.is_empty()) {
            let Some(decoded) = decode_yaml_scalar(entry, fuel)? else {
                report.complete = false;
                return Ok(());
            };
            let col = line[..entry.as_ptr() as usize - line.as_ptr() as usize]
                .chars()
                .count()
                + 1;
            let dynamic = decoded.contains(['$', '\x60']);
            words.push(
                Word {
                    text: join(&[&decoded], fuel)?,
                    at: (line_no, col),
                    dynamic,
                },
                fuel,
            )?;
        }
        return shell::command(&words, false, ctx, report, fuel);
    }
    let col = line[..code.as_ptr() as usize - line.as_ptr() as usize]
        .chars()
        .count()
        + 1;
    if code.starts_with(['\'', '"']) {
        if let Some(decoded) = decode_yaml_scalar(code, fuel)? {
            scan_shell(&decoded, line_no, col, ctx, report, fuel)?;
        } else {
            report.complete = false;
        }
    } else {
        scan_shell(val, line_no, col, ctx, report, fuel)?;
    }
    Ok(())
}

#[inline(never)]
fn scan_yaml_scripts(
    text: &str,
    ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let base_indent = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut top_pandoc = false;
    let mut top_metadata = false;
    let mut block: Option<(usize, usize, bool, BoundedBuf)> = None;
    let mut list_indent: Option<usize> = None;
    let flush = |block: &mut Option<(usize, usize, bool, BoundedBuf)>,
                 report: &mut Report<'_>,
                 fuel: &mut Fuel|
     -> Result<()> {
        if let Some((_, start_line, _, buf)) = block.take() {
            scan_shell(&into_utf8(buf)?, start_line, 1, ctx, report, fuel)?;
        }
        Ok(())
    };
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed_start = line.trim_start();
        let indent = line.len() - trimmed_start.len();
        if let Some((base_indent, _, folded, ref mut buf)) = block {
            if trimmed_start.is_empty() || indent > base_indent {
                push_bytes(buf, line.as_bytes(), fuel)?;
                push_bytes(buf, if folded { b" " } else { b"\n" }, fuel)?;
                continue;
            }
            flush(&mut block, report, fuel)?;
        }
        if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
            continue;
        }
        if indent == base_indent {
            let raw =
                &trimmed_start[..delimiter(trimmed_start, b'#').unwrap_or(trimmed_start.len())];
            if trimmed_start.starts_with("- ") {
                top_pandoc = false;
                top_metadata = false;
            } else if let Some(i) = delimiter(raw, b':') {
                let k = key_alias(scalar_plain(&raw[..i]));
                let v = raw[i + 1..].trim();
                top_metadata = k == "metadata";
                top_pandoc = is_pandoc_defaults_key(k)
                    && k != "variables"
                    && (k != "defaults" || !v.is_empty());
            } else {
                top_pandoc = false;
                top_metadata = false;
            }
        }
        if top_metadata {
            continue;
        }
        let body = trimmed_start
            .strip_prefix("- ")
            .map_or(trimmed_start, str::trim_start);
        if let Some((key, after_colon)) = delimiter(body, b':').and_then(|i| {
            let key = scalar_plain(&body[..i]);
            in_pool_list(rules::LIST_YAML_SCRIPTS, key).then_some((key, &body[i + 1..]))
        }) {
            list_indent = None;
            let val = after_colon.trim();
            if val.is_empty() {
                if key != "run" && key != "command" {
                    list_indent = Some(indent);
                }
            } else if let Some(folded) = is_block_header(val) {
                block = Some((indent, line_no + 1, folded, BoundedBuf::new()));
            } else {
                scan_yaml_inline(line, val, line_no, ctx, report, fuel)?;
            }
            continue;
        }
        if let Some(li) = list_indent {
            if indent >= li
                && let Some(item) = trimmed_start.strip_prefix("- ")
            {
                let val = item.trim();
                if let Some(folded) = is_block_header(val) {
                    block = Some((indent, line_no + 1, folded, BoundedBuf::new()));
                } else {
                    scan_yaml_inline(line, val, line_no, ctx, report, fuel)?;
                }
                continue;
            }
            if indent <= li {
                list_indent = None;
            }
        }
        if !top_pandoc {
            let code = &line[..delimiter(line, b'#').unwrap_or(line.len())];
            if has_pandoc_word(code) {
                report.complete = false;
            }
        }
    }
    flush(&mut block, report, fuel)
}

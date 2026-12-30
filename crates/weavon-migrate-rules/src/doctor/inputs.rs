use super::shell::{has_pandoc_word, scan_shell};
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
    let (opts, has_pandoc_key) = defaults_options(text, &mut report, fuel)?;
    if !has_ext_in(file, JSON_KIND) && !has_pandoc_key {
        let mut alt = Report::new(file, ctx.source, fuel)?;
        scan_yaml_scripts(text, ctx, &mut alt, fuel)?;
        return alt.finish(fuel);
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
        let digit = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return Err(Error::InvalidInput),
        };
        v = (v << 4) | u32::from(digit);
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
        if b == b'\\' {
            *pos += 1;
            let esc = *bytes.get(*pos).ok_or(Error::InvalidInput)?;
            *pos += 1;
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
                    let code = read_hex(bytes, pos, 4)?;
                    if (0xD800..=0xDBFF).contains(&code) {
                        if bytes.get(*pos..*pos + 2) != Some(b"\\u") {
                            return Err(Error::InvalidInput);
                        }
                        *pos += 2;
                        let low = read_hex(bytes, pos, 4)?;
                        if !(0xDC00..=0xDFFF).contains(&low) {
                            return Err(Error::InvalidInput);
                        }
                        let scalar = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                        char::from_u32(scalar).ok_or(Error::InvalidInput)?
                    } else {
                        char::from_u32(code).ok_or(Error::InvalidInput)?
                    }
                }
                b'0' if yaml => '\0',
                b'a' if yaml => '\u{07}',
                b'v' if yaml => '\u{0b}',
                b'e' if yaml => '\u{1b}',
                b' ' if yaml => ' ',
                b'\t' if yaml => '\t',
                b'N' if yaml => '\u{85}',
                b'_' if yaml => '\u{a0}',
                b'L' if yaml => '\u{2028}',
                b'P' if yaml => '\u{2029}',
                b'x' if yaml => {
                    char::from_u32(read_hex(bytes, pos, 2)?).ok_or(Error::InvalidInput)?
                }
                b'U' if yaml => {
                    char::from_u32(read_hex(bytes, pos, 8)?).ok_or(Error::InvalidInput)?
                }
                _ => return Err(Error::InvalidInput),
            };
            out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes(), fuel)?;
        } else {
            let start = *pos;
            while bytes
                .get(*pos)
                .is_some_and(|&c| (yaml || c >= 0x20) && c != b'"' && c != b'\\')
            {
                *pos += 1;
            }
            out.extend_from_slice(&bytes[start..*pos], fuel)?;
        }
    }
    Err(Error::InvalidInput)
}

#[inline(never)]
fn decode_yaml_scalar<'t>(s: &'t str, fuel: &mut Fuel) -> Result<Option<Cow<'t, str>>> {
    let s = s.trim();
    if let Some(first) = s
        .as_bytes()
        .first()
        .copied()
        .filter(|&b| b == b'\'' || b == b'"')
    {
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
                    buf.extend_from_slice(b"'", fuel)?;
                    i += 2;
                } else {
                    let start = i;
                    while i < bytes.len() && bytes[i] != b'\'' {
                        i += 1;
                    }
                    buf.extend_from_slice(&bytes[start..i], fuel)?;
                }
            }
            return Ok(Some(Cow::Owned(
                String::from_utf8(buf.into_vec()).map_err(|_| Error::InvalidInput)?,
            )));
        }
        if !inner.contains(['\\', '"']) {
            return Ok(Some(Cow::Borrowed(inner)));
        }
        let mut buf = BoundedBuf::new();
        let mut pos = 0;
        return match decode_double_quoted(s.as_bytes(), &mut pos, true, &mut buf, fuel) {
            Ok(()) if pos == s.len() => Ok(Some(Cow::Owned(
                String::from_utf8(buf.into_vec()).map_err(|_| Error::InvalidInput)?,
            ))),
            Ok(()) | Err(Error::InvalidInput) => Ok(None),
            Err(err) => Err(err),
        };
    }
    Ok(Some(Cow::Borrowed(s)))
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
    fn number(&mut self) -> Result<()> {
        self.eat(b'-');
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                self.skip_digits();
            }
            _ => return Err(Error::InvalidInput),
        }
        if self.eat(b'.') && !self.skip_digits() {
            return Err(Error::InvalidInput);
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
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
        let k = scalar_plain(&field[..i]);
        let Some(v) = decode_yaml_scalar(&field[i + 1..], fuel)? else {
            report.complete = false;
            return Ok(());
        };
        match k {
            "type" => kind = Some(v),
            "path" => path = Some(v),
            _ => {}
        }
    }
    match kind.as_deref() {
        Some("citeproc") => {
            opts.push(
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
            return Ok(());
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

fn is_pandoc_defaults_key(key: &str) -> bool {
    takes_value(key)
        || RULES.iter().any(|r| r.variant(key).is_some())
        || in_list(
            "input-files\ninput-file\nmetadata\nmetadata-files\nvariables\ntoc\ntable-of-contents\nstandalone\nembed-resources\nciteproc\nsection-divs\nascii\nstrip-comments\nfail-if-warnings\nsandbox\nverbosity\neol\ndpi\ntab-stop\nfile-scope\ntrack-changes\nreference-links\nreference-location\nlist-tables\nslide-level\ncite-method\nnatbib\nbiblatex\nipynb-output",
            key,
        )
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
                    match scalar_plain(rest) {
                        "citeproc" => {
                            let at = self.cursor.advance(value)?;
                            self.opts.push(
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
            let key = key_alias(scalar_plain(&raw[..i]));
            let value = raw[i + 1..].trim();
            if (key != "defaults" || !value.is_empty()) && is_pandoc_defaults_key(key) {
                self.has_pandoc_key = true;
            }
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
) -> Result<(BoundedVec<Opt<'t>>, bool)> {
    let json = has_ext_in(report.file, JSON_KIND);
    if json && let Some(duplicate) = check_json_duplicates(text, fuel)? {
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
        cursor: Cursor::new(text),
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
    if first != b'|' && first != b'>' {
        return None;
    }
    let rest = val[1..].split('#').next().unwrap_or("").trim();
    if rest.bytes().all(|b| matches!(b, b'-' | b'+' | b'1'..=b'9')) {
        Some(first == b'>')
    } else {
        None
    }
}

fn scan_yaml_inline(
    line: &str,
    val: &str,
    line_no: usize,
    ctx: Context<'_>,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let col = line[..val.as_ptr() as usize - line.as_ptr() as usize]
        .chars()
        .count()
        + 1;
    if val.starts_with(['\'', '"']) {
        if let Some(decoded) = decode_yaml_scalar(val, fuel)? {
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
    let mut block: Option<(usize, usize, bool, BoundedBuf)> = None;
    let mut list_indent: Option<usize> = None;
    let flush = |block: &mut Option<(usize, usize, bool, BoundedBuf)>,
                 report: &mut Report<'_>,
                 fuel: &mut Fuel|
     -> Result<()> {
        if let Some((_, start_line, _, buf)) = block.take() {
            let script_text = String::from_utf8(buf.into_vec()).map_err(|_| Error::InvalidInput)?;
            scan_shell(&script_text, start_line, 1, ctx, report, fuel)?;
        }
        Ok(())
    };
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed_start = line.trim_start();
        let indent = line.len() - trimmed_start.len();
        if let Some((base_indent, _, folded, ref mut buf)) = block {
            if trimmed_start.is_empty() || indent > base_indent {
                buf.extend_from_slice(line.as_bytes(), fuel)?;
                buf.extend_from_slice(if folded { b" " } else { b"\n" }, fuel)?;
                continue;
            }
            flush(&mut block, report, fuel)?;
        }
        if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
            continue;
        }
        let body = trimmed_start
            .strip_prefix("- ")
            .map_or(trimmed_start, str::trim_start);
        let script_val = delimiter(body, ':').and_then(|i| {
            let key = scalar_plain(&body[..i]);
            in_list("run\nscript\nbefore_script\nafter_script\ncommand", key)
                .then_some((key, &body[i + 1..]))
        });
        if let Some((key, after_colon)) = script_val {
            list_indent = None;
            let val = after_colon.trim();
            if val.is_empty() {
                if in_list("script\nbefore_script\nafter_script", key) {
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
            if indent > li || (indent == li && trimmed_start.starts_with("- ")) {
                if let Some(rest) = trimmed_start.strip_prefix("- ") {
                    let val = rest.trim();
                    if let Some(folded) = is_block_header(val) {
                        block = Some((indent, line_no + 1, folded, BoundedBuf::new()));
                    } else if !val.is_empty() {
                        scan_yaml_inline(line, val, line_no, ctx, report, fuel)?;
                    }
                    continue;
                }
            } else {
                list_indent = None;
            }
        }
        let code = &trimmed_start[..delimiter(trimmed_start, '#').unwrap_or(trimmed_start.len())];
        if has_pandoc_word(code) {
            report.complete = false;
        }
    }
    flush(&mut block, report, fuel)
}

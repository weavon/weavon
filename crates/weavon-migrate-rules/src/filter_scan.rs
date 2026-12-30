use crate::{rules::Id::*, *};

/// Pandoc's diagnostic for the retired external citation filter.
pub const CITEPROC_WARNING: &str =
    "[WARNING] Deprecated: pandoc-citeproc filter. Use --citeproc instead.";

/// Match the original basename after removing at most one extension.
pub fn warns_citeproc(path: &str) -> bool {
    let base = path.rsplit(['/', '\\']).next().unwrap_or("");
    base.rsplit_once('.').map_or(base, |p| p.0) == "pandoc-citeproc"
}

/// How to interpret a referenced input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    /// A nested defaults file.
    Defaults,
    /// An external JSON filter.
    External,
    /// A Pandoc Lua filter.
    LuaFilter,
    /// A custom Lua writer.
    LuaWriter,
    /// A CSS file.
    Stylesheet,
    /// A writer template.
    Template,
}

fn has_ext(file: &str, expected: &str) -> bool {
    crate::doctor::has_ext_in(file, expected)
}

/// Inspect a Lua or external JSON filter, inferred from its file name.
pub fn scan_filter<'a>(file: &'a str, bytes: &[u8], fuel: &mut Fuel) -> Result<Report<'a>> {
    let kind = if has_ext(file, "lua") {
        Script::LuaFilter
    } else {
        Script::External
    };
    scan(file, bytes, kind, Source::default(), fuel)
}

#[derive(Clone, Copy)]
enum BlockEnd {
    Literal(&'static str),
    LuaLong(usize),
}

#[inline(never)]
fn lua_long_open(bytes: &[u8]) -> Option<(usize, usize)> {
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut eq = 0;
    while bytes.get(1 + eq) == Some(&b'=') {
        eq += 1;
    }
    (bytes.get(1 + eq) == Some(&b'[')).then_some((eq, eq + 2))
}

#[inline(never)]
fn lua_long_close(rest: &str, eq: usize) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b']'
            && bytes
                .get(i + 1..i + 1 + eq)
                .is_some_and(|s| s.iter().all(|&b| b == b'='))
            && bytes.get(i + 1 + eq) == Some(&b']')
        {
            return Some(i + eq + 2);
        }
        i += 1;
    }
    None
}

#[inline(never)]
fn lua_fn(code: &str, name: &str) -> Option<usize> {
    for (i, _) in code.match_indices("function") {
        let before_ok = !code[..i].ends_with(|c: char| c == '_' || c.is_alphanumeric());
        if !before_ok {
            continue;
        }
        let after = &code[i + 8..];
        let trimmed = after.trim_start();
        if trimmed.len() == after.len() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(name)
            && rest.trim_start().starts_with('(')
        {
            return Some(i);
        }
    }
    let i = word(code, name)?;
    let after = code[i + name.len()..].trim_start();
    if let Some(rest) = after.strip_prefix('=') {
        let rhs = rest.trim_start();
        if rhs.starts_with("function")
            && rhs[8..]
                .trim_start()
                .starts_with(|c: char| c == '(' || !c.is_alphanumeric() && c != '_')
        {
            return Some(i);
        }
    }
    None
}

/// Read source bytes as text without loading or invoking the script.
pub fn scan<'a>(
    file: &'a str,
    bytes: &[u8],
    kind: Script,
    source: Source<'a>,
    fuel: &mut Fuel,
) -> Result<Report<'a>> {
    check_size(bytes.len(), fuel)?;
    let text = core::str::from_utf8(bytes).map_err(|_| Error::InvalidInput)?;
    if text.contains('\0') {
        return Err(Error::InvalidInput);
    }
    if kind == Script::Defaults {
        return doctor::defaults(
            file,
            text,
            doctor::Context {
                source,
                ..Default::default()
            },
            fuel,
        );
    }
    let mut report = Report::new(file, source, fuel)?;
    let mut block = None;
    let mut doc = None;
    let mut writer = false;
    let mut figure = None;
    let mut handles_figure = false;
    let mut external = External::default();
    let mut lua_table: Option<((usize, usize), Arguments)> = None;
    let mut buf = BoundedBuf::new();
    let lua = matches!(kind, Script::LuaFilter | Script::LuaWriter);
    let js = has_ext(file, "js\nmjs\ncjs");
    for (n, line) in text.lines().enumerate() {
        let code = mask(line, lua, js, kind, &mut block, &mut buf, fuel)?;
        let at = |pos: usize| (n + 1, line[..pos].chars().count() + 1);
        match kind {
            Script::Defaults => return Err(Error::InvalidInput),
            Script::External => {
                if let Some((pos, why)) = external.inspect(code, n + 1, line) {
                    report.add(M32, pos, why, None, fuel)?;
                }
            }
            Script::LuaFilter | Script::LuaWriter => {
                if let Some(i) = lua_fn(code, "Doc") {
                    if kind == Script::LuaFilter {
                        report.add(M15, at(i), "Doc", None, fuel)?;
                    } else {
                        doc = Some(at(i));
                    }
                }
                writer |= lua_fn(code, "Writer").is_some() || code.contains("pandoc.write_classic");
                if kind == Script::LuaWriter {
                    continue;
                }
                let mut rest = code;
                if lua_table.is_none()
                    && let Some((i, body)) = constructor(code, "Table")
                {
                    lua_table = Some((at(i), Arguments::default()));
                    rest = body;
                }
                if let Some((origin, mut args)) = lua_table.take() {
                    match args.consume(rest, b')') {
                        Some(5) => report.add(M11, origin, "Table", None, fuel)?,
                        Some(_) => {}
                        None => lua_table = Some((origin, args)),
                    }
                }
                if let Some(i) = code.find(".headers").or_else(|| code.find(".rows")) {
                    report.add(M11, at(i), "Table", None, fuel)?;
                }
                if let Some(i) = find_any(
                    code,
                    "pandoc.DoubleQuoted(\npandoc.InlineMath(\nel.c[\nel[1]\ninline[1]",
                ) {
                    report.add(M13, at(i), "inline", None, fuel)?;
                }
                if let Some(i) = code.find("pandoc.Null(") {
                    report.add(M19, at(i), "Null", None, fuel)?;
                }
                handles_figure |= word(code, "Figure").is_some();
                if let Some(i) = word(code, "Image").filter(|_| {
                    code.contains("content[1]") || code.contains("Para") || code.contains("fig:")
                }) {
                    figure = Some(at(i));
                }
            }
            Script::Stylesheet | Script::Template => {
                for selector in ["tr.odd", "tr.even", "tr.header", "div.figure"] {
                    if let Some(i) = word(code, selector) {
                        report.add(M25, at(i), selector, None, fuel)?;
                    }
                }
            }
        }
    }
    if !writer && let Some(at) = doc {
        report.add(M22, at, "classic Doc writer", None, fuel)?;
    }
    if !handles_figure && let Some(at) = figure {
        report.add(M20, at, "Para image", None, fuel)?;
    }
    report.finish(fuel)
}

#[inline(never)]
fn find_any(code: &str, list: &str) -> Option<usize> {
    list.split('\n').find_map(|p| code.find(p))
}

#[inline(never)]
fn word(line: &str, needle: &str) -> Option<usize> {
    let ident = |c: char| c == '_' || c.is_alphanumeric() || c == '-';
    line.match_indices(needle).find_map(|(i, _)| {
        (!line[..i].ends_with(ident) && !line[i + needle.len()..].starts_with(ident)).then_some(i)
    })
}

#[derive(Default)]
struct External {
    table_lines: u8,
    header_lines: u8,
    api: bool,
    pending: Option<((usize, usize), usize, Arguments)>,
}

impl External {
    #[inline(never)]
    fn inspect(
        &mut self,
        code: &str,
        line_no: usize,
        raw_line: &str,
    ) -> Option<((usize, usize), &'static str)> {
        let at = |pos: usize| (line_no, raw_line[..pos].chars().count() + 1);
        let s = code.trim_start();
        if s.is_empty()
            || "def \nclass \nfunction \nfn \nsub "
                .split('\n')
                .any(|p| s.starts_with(p))
        {
            self.table_lines = 0;
            self.header_lines = 0;
        } else {
            self.table_lines = self.table_lines.saturating_sub(1);
            self.header_lines = self.header_lines.saturating_sub(1);
        }
        let mut hit = None;
        for name in ["pandocfilters", "panflute", "pandoc-citeproc"] {
            if let Some(i) = word(code, name) {
                let prefix = code[..i].trim_end();
                if prefix.ends_with(['\'', '"'])
                    && find_any(
                        prefix,
                        "import\nfrom\nrequire\nrun(\ncall(\nPopen(\nexec\nsystem\nspawn\n[",
                    )
                    .is_none()
                {
                    continue;
                }
                hit = Some((i, name));
                break;
            }
        }
        self.api |= find_any(code, "pandoc-api-version\nPANDOC_API_VERSION\napi_version").is_some();
        if self.api
            && let Some(i) = version(code)
        {
            hit = Some((i, "API 1.22"));
        }
        if let Some((_, fields)) = code.split_once("\"c\"").or_else(|| code.split_once("'c'"))
            && let Some(items) = fields
                .trim_start()
                .strip_prefix(':')
                .and_then(|v| v.trim_start().strip_prefix('['))
            && let Some(count) = Arguments::default().consume(items, b']')
        {
            if word(code, "Table").is_some() && count == 5 {
                return Some((at(code.len() - s.len()), "Table with five fields"));
            }
            if word(code, "Header").is_some() && count == 2 {
                return Some((at(code.len() - s.len()), "legacy Header or Attr"));
            }
        }
        let mut rest = code;
        let mut matched_modern = false;
        if self.pending.is_none() {
            for (name, arity) in [("Table", 5), ("Header", 2), ("Attr", 2)] {
                if let Some((i, body)) = constructor(code, name) {
                    self.pending = Some((at(i), arity, Arguments::default()));
                    rest = body;
                    break;
                }
            }
        }
        if let Some((origin, arity, mut args)) = self.pending.take() {
            match args.consume(rest, b')') {
                Some(count) if count == arity => {
                    let why = if arity == 5 {
                        "Table with five fields"
                    } else {
                        "legacy Header or Attr"
                    };
                    return Some((origin, why));
                }
                Some(_) => matched_modern = true,
                None => self.pending = Some((origin, arity, args)),
            }
        }
        if !matched_modern {
            if word(code, "Header").is_some() || word(code, "Attr").is_some() {
                self.header_lines = 4;
            }
            if word(code, "Table").is_some() {
                self.table_lines = 4;
            }
        }
        if self.table_lines > 0
            && (find_any(code, ".headers\n.rows").is_some()
                || code.contains("widths") && code.contains("align") && code.contains("rows")
                || code.contains("len(") && code.contains("== 5"))
        {
            hit = Some((code.len() - s.len(), "legacy Table fields"));
        } else if self.header_lines > 0 && find_any(code, ".c[1]\n['c'][1]\n[\"c\"][1]").is_some() {
            hit = Some((code.len() - s.len(), "positional Header or Attr"));
        }
        hit.map(|(pos, why)| (at(pos), why))
    }
}

#[derive(Default)]
struct Arguments {
    depth: usize,
    commas: usize,
    has_arg: bool,
}

impl Arguments {
    #[inline(never)]
    fn consume(&mut self, code: &str, end: u8) -> Option<usize> {
        for b in code.bytes() {
            match b {
                c if c == end && self.depth == 0 => {
                    return Some(self.commas + usize::from(self.has_arg));
                }
                b'(' | b'[' | b'{' => {
                    self.depth += 1;
                    self.has_arg = true;
                }
                b')' | b']' | b'}' => self.depth = self.depth.saturating_sub(1),
                b',' if self.depth == 0 => {
                    self.commas += 1;
                    self.has_arg = false;
                }
                _ if !b.is_ascii_whitespace() => self.has_arg = true,
                _ => {}
            }
        }
        None
    }
}

#[inline(never)]
fn version(code: &str) -> Option<usize> {
    for (i, _) in code.match_indices("1.22") {
        if !code[..i].ends_with(|c: char| c.is_ascii_digit())
            && !code[i + 4..].starts_with(|c: char| c.is_ascii_digit())
        {
            return Some(i);
        }
    }
    for (i, _) in code.match_indices(['[', '(']) {
        if let Some(end) = code[i + 1..]
            .trim_start()
            .strip_prefix('1')
            .and_then(|s| s.trim_start().strip_prefix(','))
            .and_then(|s| s.trim_start().strip_prefix("22"))
            && end.trim_start().starts_with([',', ']', ')'])
        {
            return Some(i);
        }
    }
    None
}

#[inline(never)]
fn constructor<'a>(line: &'a str, name: &str) -> Option<(usize, &'a str)> {
    let i = word(line, name)?;
    Some((i, line[i + name.len()..].trim_start().strip_prefix('(')?))
}

#[inline(never)]
fn mask<'a>(
    line: &str,
    lua: bool,
    js: bool,
    kind: Script,
    block: &mut Option<BlockEnd>,
    buf: &'a mut BoundedBuf,
    fuel: &mut Fuel,
) -> Result<&'a str> {
    while buf.pop().is_some() {}
    buf.extend_from_slice(line.as_bytes(), fuel)?;
    let bytes = line.as_bytes();
    let css = matches!(kind, Script::Stylesheet | Script::Template);
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let rest = &line[i..];
        if let Some(end) = *block {
            match end {
                BlockEnd::Literal(marker) => {
                    if let Some(j) = rest.find(marker) {
                        i += j + marker.len();
                        *block = None;
                    } else {
                        i = bytes.len();
                    }
                }
                BlockEnd::LuaLong(eq) => {
                    if let Some(consumed) = lua_long_close(rest, eq) {
                        i += consumed;
                        *block = None;
                    } else {
                        i = bytes.len();
                    }
                }
            }
        } else if lua
            && rest.starts_with("--")
            && let Some((eq, len)) = lua_long_open(&bytes[i + 2..])
        {
            *block = Some(BlockEnd::LuaLong(eq));
            i += 2 + len;
        } else if lua && let Some((eq, len)) = lua_long_open(&bytes[i..]) {
            *block = Some(BlockEnd::LuaLong(eq));
            i += len;
        } else if (css || js) && rest.starts_with("/*") {
            *block = Some(BlockEnd::Literal("*/"));
            i += 2;
        } else if rest.starts_with("<!--") && css {
            *block = Some(BlockEnd::Literal("-->"));
            i += 4;
        } else if lua && rest.starts_with("--")
            || js && rest.starts_with("//")
            || !lua && !css && !js && bytes[i] == b'#'
        {
            i = bytes.len();
        } else if !lua && !js && !css && (rest.starts_with("\"\"\"") || rest.starts_with("'''")) {
            *block = Some(BlockEnd::Literal(if bytes[i] == b'"' {
                "\"\"\""
            } else {
                "'''"
            }));
            i += 3;
        } else if matches!(bytes[i], b'"' | b'\'' | b'\x60') {
            let quote = bytes[i];
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
                i += 1;
                if c == quote {
                    break;
                }
                if c == b'\\' && i < bytes.len() {
                    i += 1;
                }
            }
            if i > start + 1 && bytes[i - 1] == quote {
                let literal = &line[start + 1..i - 1];
                if crate::doctor::in_list(
                    "Table\nHeader\nAttr\nc\nFigure\nImage\npandoc-api-version\npandoc-citeproc\npandocfilters\npanflute",
                    literal,
                ) || literal.starts_with("1.22")
                {
                    continue;
                }
            }
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        }
        buf[start..i].fill(b' ');
        if matches!(bytes[start], b'\'' | b'"' | b'\x60') {
            buf[start] = b'_';
        }
    }
    core::str::from_utf8(buf).map_err(|_| Error::InvalidInput)
}

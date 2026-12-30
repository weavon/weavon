use crate::{
    doctor::{has_ext_in, in_pool_list},
    rules::{self, Id::*, pool_str},
    *,
};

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

/// Inspect a Lua or external JSON filter, inferred from its file name.
pub fn scan_filter<'a>(file: &'a str, bytes: &[u8], fuel: &mut Fuel) -> Result<Report<'a>> {
    let kind = if has_ext_in(file, "lua") {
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

fn lua_long(bytes: &[u8], open: bool) -> Option<(usize, usize)> {
    let ch = if open { b'[' } else { b']' };
    if bytes.first() != Some(&ch) {
        return None;
    }
    let eq = bytes[1..].iter().take_while(|&&b| b == b'=').count();
    (bytes.get(1 + eq) == Some(&ch)).then_some((eq, eq + 2))
}

#[inline(never)]
fn lua_fn(code: &str, name: &str) -> Option<usize> {
    for (i, _) in code.match_indices("function") {
        if code[..i].ends_with(|c: char| c == '_' || c.is_alphanumeric()) {
            continue;
        }
        let after = &code[i + 8..];
        let trimmed = after.trim_start();
        if trimmed.len() < after.len()
            && trimmed
                .strip_prefix(name)
                .is_some_and(|r| r.trim_start().starts_with('('))
        {
            return Some(i);
        }
    }
    let i = word(code, name)?;
    let rhs = code[i + name.len()..]
        .trim_start()
        .strip_prefix('=')?
        .trim_start();
    (rhs.starts_with("function")
        && rhs[8..]
            .trim_start()
            .starts_with(|c: char| c == '(' || !c.is_alphanumeric() && c != '_'))
    .then_some(i)
}

enum CallMatch {
    None,
    Modern,
    Legacy((usize, usize), usize),
}

#[derive(Default)]
struct PendingCall(Option<((usize, usize), usize, Arguments)>);

impl PendingCall {
    #[inline(never)]
    fn step(
        &mut self,
        code: &str,
        line_no: usize,
        raw_line: &str,
        specs: &[(&str, usize)],
    ) -> CallMatch {
        let mut rest = code;
        if self.0.is_none() {
            for &(name, arity) in specs {
                if let Some((i, body)) = constructor(code, name) {
                    let at = (line_no, raw_line[..i].chars().count() + 1);
                    self.0 = Some((at, arity, Arguments::default()));
                    rest = body;
                    break;
                }
            }
        }
        let Some((origin, arity, mut args)) = self.0.take() else {
            return CallMatch::None;
        };
        match args.consume(rest, b')') {
            Some(count) if count == arity => CallMatch::Legacy(origin, arity),
            Some(_) => CallMatch::Modern,
            None => {
                self.0 = Some((origin, arity, args));
                CallMatch::None
            }
        }
    }
}

/// Read source bytes as text without loading or invoking the script.
#[inline(never)]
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
    let mut lua_table = PendingCall::default();
    let mut buf = BoundedBuf::new();
    let lua = matches!(kind, Script::LuaFilter | Script::LuaWriter);
    let js = has_ext_in(file, "js\nmjs\ncjs");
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
                if let CallMatch::Legacy(origin, _) =
                    lua_table.step(code, n + 1, line, &[("Table", 5)])
                {
                    report.add(M11, origin, "Table", None, fuel)?;
                }
                for (rule, why, pats) in [
                    (M11, "Table", ".headers\n.rows"),
                    (M13, "inline", pool_str(rules::LIST_LUA_INLINES)),
                    (M19, "Null", "pandoc.Null("),
                ] {
                    if let Some(i) = find_any(code, pats) {
                        report.add(rule, at(i), why, None, fuel)?;
                    }
                }
                handles_figure |= word(code, "Figure").is_some();
                if let Some(i) = word(code, "Image")
                    .filter(|_| find_any(code, "content[1]\nPara\nfig:").is_some())
                {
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
    pending: PendingCall,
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
            || ["def ", "class ", "function ", "fn ", "sub "]
                .iter()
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
                if !prefix.ends_with(['\'', '"'])
                    || find_any(prefix, pool_str(rules::LIST_EXT_IMPORT)).is_some()
                {
                    hit = Some((i, name));
                    break;
                }
            }
        }
        self.api |= find_any(code, pool_str(rules::LIST_API_KEYS)).is_some();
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
        let matched_modern = match self.pending.step(
            code,
            line_no,
            raw_line,
            &[("Table", 5), ("Header", 2), ("Attr", 2)],
        ) {
            CallMatch::Legacy(origin, arity) => {
                return Some((
                    origin,
                    if arity == 5 {
                        "Table with five fields"
                    } else {
                        "legacy Header or Attr"
                    },
                ));
            }
            CallMatch::Modern => true,
            CallMatch::None => false,
        };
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
            if b == end && self.depth == 0 {
                return Some(self.commas + usize::from(self.has_arg));
            }
            if matches!(b, b'(' | b'[' | b'{') {
                self.depth += 1;
                self.has_arg = true;
            } else if matches!(b, b')' | b']' | b'}') {
                self.depth = self.depth.saturating_sub(1);
            } else if b == b',' && self.depth == 0 {
                self.commas += 1;
                self.has_arg = false;
            } else if !b.is_ascii_whitespace() {
                self.has_arg = true;
            }
        }
        None
    }
}

#[inline(never)]
fn version(code: &str) -> Option<usize> {
    let bytes = code.as_bytes();
    for (i, _) in code.match_indices("1.22") {
        if bytes
            .get(i.wrapping_sub(1))
            .is_none_or(|b| !b.is_ascii_digit())
            && bytes.get(i + 4).is_none_or(|b| !b.is_ascii_digit())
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
    push_bytes(buf, line.as_bytes(), fuel)?;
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
                    let close = (i..bytes.len()).find_map(|k| {
                        lua_long(&bytes[k..], false)
                            .filter(|&(n, _)| n == eq)
                            .map(|(_, len)| k + len)
                    });
                    if let Some(next) = close {
                        i = next;
                        *block = None;
                    } else {
                        i = bytes.len();
                    }
                }
            }
        } else if lua
            && rest.starts_with("--")
            && let Some((eq, len)) = lua_long(&bytes[i + 2..], true)
        {
            *block = Some(BlockEnd::LuaLong(eq));
            i += 2 + len;
        } else if lua && let Some((eq, len)) = lua_long(&bytes[i..], true) {
            *block = Some(BlockEnd::LuaLong(eq));
            i += len;
        } else if (css || js) && rest.starts_with("/*") {
            *block = Some(BlockEnd::Literal("*/"));
            i += 2;
        } else if css && rest.starts_with("<!--") {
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
                if in_pool_list(rules::LIST_MASK_LITERALS, literal) || literal.starts_with("1.22") {
                    continue;
                }
            }
        } else {
            i += 1;
            continue;
        }
        buf[start..i].fill(b' ');
        if matches!(bytes[start], b'\'' | b'"' | b'\x60') {
            buf[start] = b'_';
        }
    }
    core::str::from_utf8(buf).map_err(|_| Error::InvalidInput)
}

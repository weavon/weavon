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

/// Inspect a Lua or external JSON filter, inferred from its file name.
pub fn scan_filter<'a>(file: &'a str, bytes: &[u8], fuel: &mut Fuel) -> Result<Report<'a>> {
    let kind = if file.ends_with(".lua") {
        Script::LuaFilter
    } else {
        Script::External
    };
    scan(file, bytes, kind, Source::default(), fuel)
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
    let mut buf = BoundedBuf::new();
    let lua = matches!(kind, Script::LuaFilter | Script::LuaWriter);
    let js = matches!(file.rsplit('.').next(), Some("js" | "mjs" | "cjs"));
    for (n, line) in text.lines().enumerate() {
        let code = mask(line, lua, js, kind, &mut block, &mut buf, fuel)?;
        let at = |pos: usize| (n + 1, line[..pos].chars().count() + 1);
        let mut add = |rule, pos, what| report.add(rule, at(pos), what, None, fuel);
        match kind {
            Script::Defaults => return Err(Error::InvalidInput),
            Script::External => {
                if let Some((pos, why)) = external.inspect(code, at) {
                    report.add(M32, pos, why, None, fuel)?;
                }
            }
            Script::LuaFilter | Script::LuaWriter => {
                if let Some(i) = code
                    .find("function Doc(")
                    .or_else(|| code.find("Doc = function"))
                {
                    if kind == Script::LuaFilter {
                        add(M15, i, "Doc")?;
                    } else {
                        doc = Some(at(i));
                    }
                }
                writer |= code.contains("function Writer(")
                    || code.contains("Writer = function")
                    || code.contains("pandoc.write_classic");
                if kind == Script::LuaWriter {
                    continue;
                }
                if let Some(i) = code
                    .find(".headers")
                    .or_else(|| code.find(".rows"))
                    .or_else(|| legacy_call(code, "Table", 5))
                {
                    add(M11, i, "Table")?;
                }
                if let Some(i) = [
                    "pandoc.DoubleQuoted(",
                    "pandoc.InlineMath(",
                    "el.c[",
                    "el[1]",
                    "inline[1]",
                ]
                .iter()
                .find_map(|p| code.find(p))
                {
                    add(M13, i, "inline")?;
                }
                if let Some(i) = code.find("pandoc.Null(") {
                    add(M19, i, "Null")?;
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
                        add(M25, i, selector)?;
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

fn word(line: &str, needle: &str) -> Option<usize> {
    let ident = |c: char| c == '_' || c.is_alphanumeric() || c == '-';
    line.match_indices(needle).find_map(|(i, _)| {
        (!line[..i].ends_with(ident) && !line[i + needle.len()..].starts_with(ident)).then_some(i)
    })
}

#[derive(Default)]
struct External {
    table: bool,
    header: bool,
    api: bool,
    pending: Option<((usize, usize), usize, Arguments)>,
}

impl External {
    fn inspect(
        &mut self,
        code: &str,
        at: impl Fn(usize) -> (usize, usize),
    ) -> Option<((usize, usize), &'static str)> {
        let s = code.trim_start();
        let mut hit = None;
        for name in ["pandocfilters", "panflute", "pandoc-citeproc"] {
            if let Some(i) = word(code, name) {
                let prefix = code[..i].trim_end();
                if prefix.ends_with(['\'', '"'])
                    && ![
                        "import", "from", "require", "run(", "call(", "Popen(", "exec", "system",
                        "spawn", "[",
                    ]
                    .iter()
                    .any(|token| prefix.contains(token))
                {
                    continue;
                }
                hit = Some((i, name));
                break;
            }
        }
        self.api |= code.contains("pandoc-api-version")
            || code.contains("PANDOC_API_VERSION")
            || code.contains("api_version");
        if self.api
            && let Some(i) = version(code)
        {
            hit = Some((i, "API 1.22"));
        }
        self.header |= word(code, "Header").is_some() || word(code, "Attr").is_some();
        self.table |= word(code, "Table").is_some();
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
                Some(_) => {}
                None => self.pending = Some((origin, arity, args)),
            }
        }
        if self.table
            && (code.contains(".headers")
                || code.contains(".rows")
                || code.contains("widths") && code.contains("align") && code.contains("rows")
                || code.contains("len(") && code.contains("== 5"))
        {
            hit = Some((code.len() - s.len(), "legacy Table fields"));
        } else if self.header
            && (code.contains(".c[1]") || code.contains("['c'][1]") || code.contains("[\"c\"][1]"))
        {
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

fn constructor<'a>(line: &'a str, name: &str) -> Option<(usize, &'a str)> {
    let i = word(line, name)?;
    Some((i, line[i + name.len()..].trim_start().strip_prefix('(')?))
}

fn legacy_call(line: &str, name: &str, arity: usize) -> Option<usize> {
    let (i, rest) = constructor(line, name)?;
    (Arguments::default().consume(rest, b')') == Some(arity)).then_some(i)
}

fn mask<'a>(
    line: &str,
    lua: bool,
    js: bool,
    kind: Script,
    block: &mut Option<&'static str>,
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
            if let Some(j) = rest.find(end) {
                i += j + end.len();
                *block = None;
            } else {
                i = bytes.len();
            }
        } else if lua && rest.starts_with("--[[") {
            *block = Some("]]");
            i += 4;
        } else if (css || js) && rest.starts_with("/*") {
            *block = Some("*/");
            i += 2;
        } else if rest.starts_with("<!--") && css {
            *block = Some("-->");
            i += 4;
        } else if lua && rest.starts_with("--")
            || js && rest.starts_with("//")
            || !lua && !css && !js && bytes[i] == b'#'
        {
            i = bytes.len();
        } else if !lua && !js && !css && (rest.starts_with("\"\"\"") || rest.starts_with("'''")) {
            *block = Some(if bytes[i] == b'"' { "\"\"\"" } else { "'''" });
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
                if matches!(
                    literal,
                    "Table"
                        | "Header"
                        | "Attr"
                        | "c"
                        | "Figure"
                        | "Image"
                        | "pandoc-api-version"
                        | "pandoc-citeproc"
                        | "pandocfilters"
                        | "panflute"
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

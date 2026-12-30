use crate::{
    filter_scan::warns_citeproc,
    rules::{
        self, CHK_HIGHLIGHT, CHK_MATH, CHK_PDF_ENGINE, CHK_REFERENCE, CHK_SPLIT, Disposition,
        G_CITATIONS, G_CITE_FILTERS, G_DIVISION, G_ENGINE, G_HEADINGS, G_HIGHLIGHT, G_MATH,
        G_REFERENCE, G_SHIFT, G_SPLIT, G_STANDALONE, Id::*, Matcher, RULES, Rewrite, intern,
        pool_str,
    },
    *,
};
use alloc::borrow::Cow;
use weavon_base::BoundedVec;

const HTML_WRITERS: [&str; 3] = ["html", "html4", rules::HTML5];
const MARKDOWN_WRITER: &str = "markdown";
const GFM_READER: &str = "gfm";

pub(crate) mod inputs;
mod shell;
pub use inputs::defaults;
pub use shell::script;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Argv,
    Shell,
    Yaml,
}

/// Evidence about a job supplied by the host.
#[derive(Debug, Default, Clone, Copy)]
pub struct Context<'a> {
    /// Version of Pandoc used for the original job, if known.
    pub source: Source<'a>,
    /// Level of the first heading when known.
    pub first_heading: Option<u8>,
    /// Whether the document contains math.
    pub has_formulas: Option<bool>,
    /// Whether this job reads only metadata.
    pub metadata_only: bool,
    /// Set for a job that already targets Weavon.
    pub current: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Opt<'a> {
    pub key: &'a str,
    pub value: Option<Cow<'a, str>>,
    pub at: (usize, usize),
    pub width: usize,
    pub dynamic: bool,
    pub bundled: bool,
}

#[inline(never)]
pub(crate) fn in_list(list: &str, needle: &str) -> bool {
    !needle.is_empty() && list.split('\n').any(|k| k == needle)
}

#[inline(never)]
pub(crate) fn in_pool_list(id: u8, needle: &str) -> bool {
    in_list(pool_str(id), needle)
}

#[inline(never)]
pub(crate) fn has_ext_in(file: &str, list: &str) -> bool {
    file.rsplit_once('.')
        .is_some_and(|(_, ext)| list.split('\n').any(|k| ext.eq_ignore_ascii_case(k)))
}

pub(crate) fn takes_value(key: &str) -> bool {
    in_pool_list(rules::LIST_TAKES_VALUE, key)
}

pub(crate) fn key_alias(key: &str) -> &str {
    match key {
        "read" | "reader" => "from",
        "write" | "writer" => "to",
        "filters" => "filter",
        _ => key,
    }
}

pub(crate) fn parse<'a>(args: &'a [&str], fuel: &mut Fuel) -> Result<BoundedVec<Opt<'a>>> {
    parse_with(args, fuel, &|_| false)
}

#[inline(never)]
pub(crate) fn push_opt<'a>(
    opts: &mut BoundedVec<Opt<'a>>,
    opt: Opt<'a>,
    fuel: &mut Fuel,
) -> Result<()> {
    opts.push(opt, fuel)?;
    Ok(())
}

#[inline(never)]
pub(crate) fn parse_with<'a>(
    args: &'a [&str],
    fuel: &mut Fuel,
    required: &dyn Fn(&str) -> bool,
) -> Result<BoundedVec<Opt<'a>>> {
    let mut total = 0usize;
    for arg in args {
        total = total.saturating_add(arg.len() + 1);
        if total > MAX_BYTES {
            return Err(Error::TooLarge);
        }
        fuel.step(1 + arg.len())?;
    }
    let mut opts = BoundedVec::new();
    let mut i = 0;
    while let Some(&raw) = args.get(i) {
        let index = i;
        i += 1;
        if raw == "--" {
            break;
        }
        let take_next = |i: &mut usize| -> Option<&'a str> {
            let next = args.get(*i).copied().filter(|&v| v != "--")?;
            *i += 1;
            Some(next)
        };
        if let Some(body) = raw.strip_prefix("--") {
            let (key, mut value) = body
                .split_once('=')
                .map_or((body, None), |(k, v)| (k, Some(v)));
            if matches!(key, "filters" | "reader" | "writer") {
                continue;
            }
            let key = key_alias(key);
            if value.is_none() && (takes_value(key) || required(raw)) {
                value = take_next(&mut i);
            }
            push_opt(
                &mut opts,
                Opt {
                    key,
                    value: value.map(Cow::Borrowed),
                    at: (1, index + 1),
                    width: i - index,
                    dynamic: false,
                    bundled: false,
                },
                fuel,
            )?;
        } else if let Some(short) = raw.strip_prefix('-')
            && !short.is_empty()
        {
            let clustered = short.chars().nth(1).is_some();
            for (pos, ch) in short.char_indices() {
                let tail = &short[pos + ch.len_utf8()..];
                if let Some(key) = rules::short(ch) {
                    let valued = takes_value(key);
                    let value = if valued {
                        (!tail.is_empty())
                            .then_some(tail)
                            .or_else(|| take_next(&mut i))
                    } else {
                        None
                    };
                    push_opt(
                        &mut opts,
                        Opt {
                            key,
                            value: value.map(Cow::Borrowed),
                            at: (1, index + 1),
                            width: if valued { i - index } else { 1 },
                            dynamic: false,
                            bundled: if valued { pos > 0 } else { clustered },
                        },
                        fuel,
                    )?;
                    if valued {
                        break;
                    }
                } else {
                    let single = [b'-', ch as u8];
                    let takes = ch.is_ascii() && core::str::from_utf8(&single).is_ok_and(required);
                    if tail.is_empty() && (takes || (pos == 0 && required(raw))) {
                        let _ = take_next(&mut i);
                    }
                    break;
                }
            }
        }
    }
    Ok(opts)
}

/// Inspect tokens in their original order. Columns are one-based argument numbers.
pub fn argv<'a>(
    file: &'a str,
    args: &[&str],
    context: Context<'a>,
    fuel: &mut Fuel,
) -> Result<Report<'a>> {
    let opts = parse(args, fuel)?;
    let mut report = Report::new(file, context.source, fuel)?;
    inspect(&opts, context, Target::Shell, false, &mut report, fuel)?;
    report.finish(fuel)
}

pub(crate) fn math(key: &str) -> bool {
    matches!(key, "math-method" | "math-svg" | "html-math-method")
        || M28.rule().variant(key).is_some()
}

fn is_bool(v: Option<&str>, want: &str) -> bool {
    v.is_some_and(|s| s.eq_ignore_ascii_case(want))
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Guards {
    counts: [u32; 11],
    pub wrap: bool,
    pub unknown: bool,
}

impl Guards {
    pub(crate) fn math(self) -> u32 {
        self.counts[usize::from(G_MATH)]
    }

    pub(crate) fn get(self, slot: u8) -> u32 {
        self.counts[usize::from(slot)]
    }

    #[inline(never)]
    pub(crate) fn observe(&mut self, opt: &Opt<'_>) {
        const CHK: u8 = 0x80;
        const SLOTS: &[(u8, u8)] = &[
            (intern("citeproc"), G_CITATIONS | CHK),
            (intern("natbib"), G_CITATIONS),
            (intern("biblatex"), G_CITATIONS),
            (intern("self-contained"), G_STANDALONE),
            (intern("standalone"), G_STANDALONE),
            (intern("embed-resources"), G_STANDALONE),
            (intern("markdown-headings"), G_HEADINGS),
            (intern("atx-headers"), G_HEADINGS | CHK),
            (intern("top-level-division"), G_DIVISION),
            (intern("chapters"), G_DIVISION | CHK),
            (intern("epub-chapter-level"), G_SPLIT),
            (intern("split-level"), G_SPLIT),
            (intern("base-header-level"), G_SHIFT),
            (intern("shift-heading-level-by"), G_SHIFT),
            (intern("latex-engine"), G_ENGINE),
            (intern("pdf-engine"), G_ENGINE),
            (intern("reference-docx"), G_REFERENCE),
            (intern("reference-odt"), G_REFERENCE),
            (intern("reference-doc"), G_REFERENCE),
        ];
        let key = opt.key;
        let value = opt.value.as_deref();
        self.unknown |= opt.dynamic;
        let disabled = is_bool(value, "false");
        if math(key) && !(disabled && M28.rule().variant(key).is_some()) {
            self.counts[usize::from(G_MATH)] += 1;
        }
        if (M26.rule().variant(key).is_some() && !(disabled && key != "highlight-style"))
            || key == "syntax-highlighting"
        {
            self.counts[usize::from(G_HIGHLIGHT)] += 1;
        }
        if key == "filter" && value.is_some_and(|v| warns_citeproc(v) || v == "citeproc") {
            self.counts[usize::from(G_CITE_FILTERS)] += 1;
        } else if key == "wrap" {
            self.wrap = true;
        } else if let Some(&(_, spec)) = SLOTS.iter().find(|&&(k, _)| pool_str(k) == key)
            && !(spec & CHK != 0 && disabled)
        {
            self.counts[usize::from(spec & !CHK)] += 1;
        }
    }
}

pub(crate) fn inspect(
    opts: &[Opt<'_>],
    ctx: Context<'_>,
    target: Target,
    piped: bool,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut g = Guards::default();
    for o in opts {
        g.observe(o);
    }
    inspect_with(opts, ctx, target, piped, g, report, fuel)
}

#[inline(never)]
fn track_reference(
    o: &Opt<'_>,
    val: &str,
    yaml: bool,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    if o.dynamic || val.is_empty() {
        return Ok(());
    }
    use filter_scan::Script;
    let is_lua = has_ext_in(val, "lua");
    let kind = match o.key {
        "filter" if !warns_citeproc(val) && val != "citeproc" => {
            if yaml && is_lua {
                Script::LuaFilter
            } else {
                Script::External
            }
        }
        "lua-filter" => Script::LuaFilter,
        "to" if is_lua => Script::LuaWriter,
        "defaults" => Script::Defaults,
        "css" => Script::Stylesheet,
        "template" => Script::Template,
        _ => return Ok(()),
    };
    if !report::local(val) || val.contains(['$', '\x60']) {
        if !matches!(kind, Script::Stylesheet | Script::Template) {
            report.complete = false;
        }
    } else {
        report.references.push(
            Reference {
                path: join(&[val], fuel)?,
                kind,
                line: o.at.0,
                column: o.at.1,
            },
            fuel,
        )?;
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn inspect_with(
    opts: &[Opt<'_>],
    ctx: Context<'_>,
    target: Target,
    piped: bool,
    g: Guards,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let yaml = target == Target::Yaml;
    let last_to = opts.iter().rposition(|o| o.key == "to");
    let last_from = opts.iter().rposition(|o| o.key == "from");
    let implicit = !ctx.current && !g.unknown;
    for (i, o) in opts.iter().enumerate() {
        let val = o.value.as_deref().unwrap_or("");
        let format = val.split(['+', '-']).next();
        let html = format.is_some_and(|name| HTML_WRITERS.contains(&name));
        fuel.step(RULES.len())?;
        track_reference(o, val, yaml, report, fuel)?;
        for r in &RULES {
            let Some(v) = r.variant(o.key) else { continue };
            let mut since = r.since;
            let inferred = match r.matcher {
                Matcher::Switch => false,
                Matcher::DefaultsKey if yaml => false,
                Matcher::CiteprocFilter if warns_citeproc(val) => false,
                Matcher::CitationIntent
                    if implicit
                        && !ctx.metadata_only
                        && g.get(G_CITATIONS) + g.get(G_CITE_FILTERS) == 0
                        && !val.is_empty() =>
                {
                    true
                }
                Matcher::SearchPath
                    if val.starts_with("~/.csl/")
                        || val.starts_with("$HOME/.csl/")
                        || yaml && val.starts_with("../") =>
                {
                    false
                }
                Matcher::BibliographyFormat if has_ext_in(val, pool_str(rules::LIST_BIB_EXTS)) => {
                    false
                }
                Matcher::MarkdownHeadings if o.key == "base-header-level" => false,
                Matcher::MarkdownHeadings
                    if implicit
                        && Some(i) == last_to
                        && g.get(G_HEADINGS) == 0
                        && format == Some(MARKDOWN_WRITER) =>
                {
                    true
                }
                Matcher::HtmlWrap if implicit && Some(i) == last_to && html && !g.wrap => true,
                Matcher::FigureOrAlert
                    if implicit
                        && Some(i) == last_from
                        && format == Some(GFM_READER)
                        && !val.split(['+', '-']).any(|s| s == "alerts") =>
                {
                    since = rules::Since::Pandoc(3, 1, 10);
                    true
                }
                Matcher::VersionPipeline if piped => false,
                Matcher::FirstHeading
                    if implicit
                        && ctx.first_heading == Some(2)
                        && !is_bool(o.value.as_deref(), "false") =>
                {
                    true
                }
                Matcher::HtmlMath
                    if implicit
                        && Some(i) == last_to
                        && html
                        && g.get(G_MATH) == 0
                        && ctx.has_formulas != Some(false) =>
                {
                    true
                }
                _ => continue,
            };
            if inferred {
                report.implicit(r.id, since, o.at, v.key(), fuel)?;
            } else {
                let fix = match v.action {
                    Disposition::ProvedRewrite(plan) if !g.unknown => {
                        replacement(plan, o, g, target, fuel)?
                    }
                    _ => None,
                };
                report.add(r.id, o.at, v.key(), fix, fuel)?;
            }
        }
    }
    Ok(())
}

#[inline(never)]
fn shell_quote(value: &str, fuel: &mut Fuel) -> Result<String> {
    if !value
        .bytes()
        .any(|b| b.is_ascii_whitespace() || b"\"'\\*?;|&<>()[]{}#~!".contains(&b))
    {
        return join(&[value], fuel);
    }
    let mut buf = BoundedBuf::new();
    push_bytes(&mut buf, b"'", fuel)?;
    for part in value.split('\'') {
        if buf.len() > 1 {
            push_bytes(&mut buf, b"'\\''", fuel)?;
        }
        push_bytes(&mut buf, part.as_bytes(), fuel)?;
    }
    push_bytes(&mut buf, b"'", fuel)?;
    into_utf8(buf)
}

fn needs_yaml_quote(value: &str) -> bool {
    let bytes = value.as_bytes();
    let Some(&first) = bytes.first() else {
        return true;
    };
    let last = bytes[bytes.len() - 1];
    first.is_ascii_whitespace()
        || last.is_ascii_whitespace()
        || b"-?:,[]{}#&*!|>'\"%@`~+".contains(&first)
        || matches!(value, "=" | "<<" | "...")
        || (first == b'.'
            && (value.eq_ignore_ascii_case(".inf")
                || value.eq_ignore_ascii_case(".nan")
                || bytes.get(1).is_some_and(u8::is_ascii_digit)))
        || pool_str(rules::LIST_YAML_KW)
            .split('\n')
            .any(|kw| value.eq_ignore_ascii_case(kw))
        || (first.is_ascii_digit()
            && (bytes
                .iter()
                .all(|b| b.is_ascii_digit() || b"_.+-eEtTzZ".contains(b))
                || (first == b'0' && bytes.get(1).is_some_and(|b| b"xXoObB".contains(b)))))
        || bytes.iter().any(|&b| b"#:[]{}'\",\\".contains(&b))
        || value.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}'
                )
        })
}

#[inline(never)]
fn yaml_scalar(value: &str, fuel: &mut Fuel) -> Result<String> {
    if !needs_yaml_quote(value) {
        return join(&[value], fuel);
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buf = BoundedBuf::new();
    push_bytes(&mut buf, b"\"", fuel)?;
    for c in value.chars() {
        let mut tmp = [0u8; 6];
        let slice: &[u8] = match c {
            '\\' => b"\\\\",
            '"' => b"\\\"",
            '\t' => b"\\t",
            '\n' => b"\\n",
            '\r' => b"\\r",
            '\u{85}' => b"\\N",
            '\u{2028}' => b"\\L",
            '\u{2029}' => b"\\P",
            c if c.is_control() => {
                let v = c as usize;
                tmp[..4].copy_from_slice(&[b'\\', b'x', HEX[v >> 4], HEX[v & 0xf]]);
                &tmp[..4]
            }
            '\u{feff}' | '\u{fffe}' | '\u{ffff}' => {
                let v = c as usize;
                tmp = [
                    b'\\',
                    b'u',
                    HEX[(v >> 12) & 0xf],
                    HEX[(v >> 8) & 0xf],
                    HEX[(v >> 4) & 0xf],
                    HEX[v & 0xf],
                ];
                &tmp
            }
            _ => c.encode_utf8(&mut tmp[..4]).as_bytes(),
        };
        push_bytes(&mut buf, slice, fuel)?;
    }
    push_bytes(&mut buf, b"\"", fuel)?;
    into_utf8(buf)
}

#[inline(never)]
fn format_kv(key: &str, v: &str, target: Target, fuel: &mut Fuel) -> Result<String> {
    match target {
        Target::Yaml if matches!(key, "shift-heading-level-by" | "split-level") => {
            join(&[key, ": ", v], fuel)
        }
        Target::Yaml => join(&[key, ": ", &yaml_scalar(v, fuel)?], fuel),
        Target::Shell => join(&["--", key, "=", &shell_quote(v, fuel)?], fuel),
        Target::Argv => join(&["--", key, "=", v], fuel),
    }
}

#[inline(never)]
pub(crate) fn replacement(
    plan: Rewrite,
    o: &Opt<'_>,
    g: Guards,
    target: Target,
    fuel: &mut Fuel,
) -> Result<Option<String>> {
    use Rewrite::*;
    if o.bundled {
        return Ok(None);
    }
    let yaml = target == Target::Yaml;
    let val = o.value.as_deref();
    let v = val.unwrap_or("");
    if v.contains(['$', '\x60', '\n', '\r', '\0'])
        || (takes_value(o.key)
            && (v.is_empty() || (!yaml && v.starts_with("--") && o.key != "latex-engine-opt")))
    {
        return Ok(None);
    }
    let disabled = yaml && is_bool(val, "false");
    if disabled && matches!(plan, Replace(..) | Remove | Math) {
        return Ok(Some(String::new()));
    }
    let enabled = val.is_none() || ((yaml || o.key == "self-contained") && is_bool(val, "true"));
    let out = match plan {
        Citeproc
            if v == "pandoc-citeproc" && g.get(G_CITE_FILTERS) == 1 && g.get(G_CITATIONS) == 0 =>
        {
            join(&[if yaml { "citeproc" } else { "--citeproc" }], fuel)?
        }
        Embed if enabled && g.get(G_STANDALONE) == 1 => join(
            &[if yaml {
                "embed-resources: true\nstandalone: true"
            } else {
                "--embed-resources --standalone"
            }],
            fuel,
        )?,
        Remove if enabled => String::new(),
        Replace(text_id, slot) if enabled && g.get(slot) <= 1 => {
            let text = pool_str(text_id);
            if yaml && let Some((k, val)) = text.strip_prefix("--").and_then(|s| s.split_once('='))
            {
                format_kv(k, val, target, fuel)?
            } else {
                join(&[text], fuel)?
            }
        }
        HeadingShift if g.get(G_SHIFT) == 1 => {
            let Some(n) = v.parse::<usize>().ok().filter(|n| (1..=5).contains(n)) else {
                return Ok(None);
            };
            format_kv(
                "shift-heading-level-by",
                ["0", "1", "2", "3", "4"][n - 1],
                target,
                fuel,
            )?
        }
        Rename(key_id, chk) => {
            let valid = match chk {
                CHK_PDF_ENGINE => g.get(G_ENGINE) == 1 && in_pool_list(rules::LIST_PDF_ENGINES, v),
                CHK_REFERENCE => g.get(G_REFERENCE) == 1,
                CHK_HIGHLIGHT => g.get(G_HIGHLIGHT) == 1,
                CHK_SPLIT => {
                    g.get(G_SPLIT) == 1 && v.len() == 1 && matches!(v.as_bytes()[0], b'1'..=b'6')
                }
                CHK_MATH => g.get(G_MATH) == 1 && !v.is_empty(),
                _ => true,
            };
            if !valid {
                return Ok(None);
            }
            format_kv(pool_str(key_id), v, target, fuel)?
        }
        Math if g.get(G_MATH) == 1 => {
            if !v.is_empty()
                && !is_bool(val, "false")
                && !is_bool(val, "true")
                && matches!(o.key, "mathjax" | "katex" | "webtex")
            {
                if yaml {
                    join(
                        &[
                            "math-method:\n  method: ",
                            o.key,
                            "\n  url: ",
                            &yaml_scalar(v, fuel)?,
                        ],
                        fuel,
                    )?
                } else {
                    format_kv("math-method", &join(&[o.key, ":", v], fuel)?, target, fuel)?
                }
            } else if enabled {
                format_kv("math-method", o.key, target, fuel)?
            } else {
                return Ok(None);
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(out))
}

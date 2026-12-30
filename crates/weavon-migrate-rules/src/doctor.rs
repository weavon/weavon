use crate::{
    filter_scan::warns_citeproc,
    rules::{self, Disposition, Id::*, Matcher, RULES, Rewrite},
    *,
};
use weavon_base::BoundedVec;

const HTML_WRITERS: [&str; 3] = ["html", "html4", rules::HTML5];
const MARKDOWN_WRITER: &str = "markdown";
const GFM_READER: &str = "gfm";
const BIBLATEX_OPTION: &str = "biblatex";

pub(crate) mod inputs;
pub use inputs::{defaults, script};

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

#[derive(Debug, Clone, Copy)]
pub(crate) struct Opt<'a> {
    pub key: &'a str,
    pub value: Option<&'a str>,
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
pub(crate) fn has_ext_in(file: &str, list: &str) -> bool {
    file.rsplit_once('.')
        .is_some_and(|(_, ext)| list.split('\n').any(|k| ext.eq_ignore_ascii_case(k)))
}

pub(crate) fn takes_value(key: &str) -> bool {
    const KEYS: &str = "\
from
to
filter
lua-filter
bibliography
csl
defaults
css
output
math-method
legacy-preset
compat
filter-api
pdf-engine
pdf-engine-opt
latex-engine
latex-engine-opt
top-level-division
reference-doc
reference-docx
reference-odt
epub-stylesheet
epub-chapter-level
split-level
wrap
base-header-level
shift-heading-level-by
markdown-headings
highlight-style
syntax-highlighting
resource-path
template
metadata
metadata-file
variable
include-in-header
include-before-body
include-after-body
print-default-template
title-prefix
data-dir
extract-media
number-offset
request-header
toc-depth
columns
log
highlighting
id-prefix
abbreviations
syntax-definition";
    in_list(KEYS, key)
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
fn push_opt<'a>(
    opts: &mut BoundedVec<Opt<'a>>,
    key: &'a str,
    value: Option<&'a str>,
    at: (usize, usize),
    width: usize,
    bundled: bool,
    fuel: &mut Fuel,
) -> Result<()> {
    opts.push(
        Opt {
            key,
            value,
            at,
            width,
            dynamic: false,
            bundled,
        },
        fuel,
    )?;
    Ok(())
}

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
        if let Some(body) = raw.strip_prefix("--") {
            let (key, mut value) = body
                .split_once('=')
                .map_or((body, None), |(k, v)| (k, Some(v)));
            if matches!(key, "filters" | "reader" | "writer") {
                continue;
            }
            let key = key_alias(key);
            if (takes_value(key) || required(raw))
                && value.is_none()
                && let Some(&next) = args.get(i).filter(|v| **v != "--")
            {
                value = Some(next);
                i += 1;
            }
            push_opt(
                &mut opts,
                key,
                value,
                (1, index + 1),
                i - index,
                false,
                fuel,
            )?;
        } else if let Some(short) = raw.strip_prefix('-')
            && !short.is_empty()
        {
            let clustered = short.chars().nth(1).is_some();
            for (pos, ch) in short.char_indices() {
                if let Some(key) = rules::short(ch) {
                    if takes_value(key) {
                        let tail = &short[pos + ch.len_utf8()..];
                        let mut value = (!tail.is_empty()).then_some(tail);
                        if value.is_none()
                            && let Some(&next) = args.get(i).filter(|v| **v != "--")
                        {
                            value = Some(next);
                            i += 1;
                        }
                        push_opt(
                            &mut opts,
                            key,
                            value,
                            (1, index + 1),
                            i - index,
                            pos > 0,
                            fuel,
                        )?;
                        break;
                    }
                    push_opt(&mut opts, key, None, (1, index + 1), 1, clustered, fuel)?;
                } else {
                    let tail = &short[pos + ch.len_utf8()..];
                    let mut single = [b'-', 0];
                    let takes = ch.is_ascii() && {
                        single[1] = ch as u8;
                        core::str::from_utf8(&single).is_ok_and(required)
                    };
                    if (takes || (pos == 0 && required(raw)))
                        && tail.is_empty()
                        && i < args.len()
                        && args[i] != "--"
                    {
                        i += 1;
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

fn is_false_bool(v: Option<&str>) -> bool {
    v.is_some_and(|s| s.eq_ignore_ascii_case("false"))
}

fn is_true_bool(v: Option<&str>) -> bool {
    v.is_some_and(|s| s.eq_ignore_ascii_case("true"))
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Guards {
    pub math: usize,
    pub citations: usize,
    pub cite_filters: usize,
    pub standalone: usize,
    pub highlight: usize,
    pub headings: usize,
    pub division: usize,
    pub split: usize,
    pub shift: usize,
    pub engine: usize,
    pub reference: usize,
    pub wrap: bool,
    pub unknown: bool,
}
impl Guards {
    #[inline(never)]
    pub(crate) fn observe(&mut self, opt: Opt<'_>) {
        let key = opt.key;
        self.unknown |= opt.dynamic;
        let disabled = is_false_bool(opt.value);
        if math(key) && !(disabled && M28.rule().variant(key).is_some()) {
            self.math += 1
        }
        if (M26.rule().variant(key).is_some() && !(disabled && key != "highlight-style"))
            || key == "syntax-highlighting"
        {
            self.highlight += 1
        }
        match key {
            "citeproc" if !disabled => self.citations += 1,
            "natbib" | BIBLATEX_OPTION => self.citations += 1,
            "filter"
                if opt
                    .value
                    .is_some_and(|v| warns_citeproc(v) || v == "citeproc") =>
            {
                self.cite_filters += 1
            }
            "self-contained" | "standalone" | "embed-resources" => self.standalone += 1,
            "markdown-headings" => self.headings += 1,
            "atx-headers" if !disabled => self.headings += 1,
            "top-level-division" => self.division += 1,
            "chapters" if !disabled => self.division += 1,
            "epub-chapter-level" | "split-level" => self.split += 1,
            "base-header-level" | "shift-heading-level-by" => self.shift += 1,
            "latex-engine" | "pdf-engine" => self.engine += 1,
            "reference-docx" | "reference-odt" | "reference-doc" => self.reference += 1,
            "wrap" => self.wrap = true,
            _ => {}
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
    for &o in opts {
        g.observe(o)
    }
    inspect_with(opts, ctx, target, piped, g, report, fuel)
}

fn has_lua_ext(path: &str) -> bool {
    has_ext_in(path, "lua")
}

#[inline(never)]
fn track_reference(
    o: Opt<'_>,
    val: &str,
    yaml: bool,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    if o.dynamic || val.is_empty() {
        return Ok(());
    }
    use filter_scan::Script;
    let kind = match o.key {
        "filter" if !warns_citeproc(val) && val != "citeproc" => {
            Some(if yaml && has_lua_ext(val) {
                Script::LuaFilter
            } else {
                Script::External
            })
        }
        "lua-filter" => Some(Script::LuaFilter),
        "to" if has_lua_ext(val) => Some(Script::LuaWriter),
        "defaults" => Some(Script::Defaults),
        "css" => Some(Script::Stylesheet),
        "template" => Some(Script::Template),
        _ => None,
    };
    let Some(kind) = kind else {
        return Ok(());
    };
    if !report::local(val) || val.contains(['$', '\x60']) {
        if matches!(
            kind,
            Script::Defaults | Script::External | Script::LuaFilter | Script::LuaWriter
        ) {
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
    for (i, &o) in opts.iter().enumerate() {
        let val = o.value.unwrap_or("");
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
                        && g.citations + g.cite_filters == 0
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
                Matcher::BibliographyFormat
                    if has_ext_in(
                        val,
                        "mods\nris\nmedline\nmed\nnbib\nisi\nenw\nendnote\ncopac",
                    ) =>
                {
                    false
                }
                Matcher::MarkdownHeadings if o.key == "base-header-level" => false,
                Matcher::MarkdownHeadings
                    if implicit
                        && Some(i) == last_to
                        && g.headings == 0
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
                    if implicit && ctx.first_heading == Some(2) && !is_false_bool(o.value) =>
                {
                    true
                }
                Matcher::HtmlMath
                    if implicit
                        && Some(i) == last_to
                        && html
                        && g.math == 0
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

fn needs_shell_quote(value: &str) -> bool {
    value.bytes().any(|b| {
        b.is_ascii_whitespace()
            || matches!(
                b,
                b'"' | b'\''
                    | b'\\'
                    | b'*'
                    | b'?'
                    | b';'
                    | b'&'
                    | b'|'
                    | b'<'
                    | b'>'
                    | b'('
                    | b')'
                    | b'['
                    | b']'
                    | b'{'
                    | b'}'
                    | b'#'
                    | b'~'
                    | b'!'
            )
    })
}

#[inline(never)]
fn shell_quote(value: &str, fuel: &mut Fuel) -> Result<String> {
    if !needs_shell_quote(value) {
        return join(&[value], fuel);
    }
    let mut buf = BoundedBuf::new();
    buf.extend_from_slice(b"'", fuel)?;
    for part in value.split('\'') {
        if buf.len() > 1 {
            buf.extend_from_slice(b"'\\''", fuel)?;
        }
        buf.extend_from_slice(part.as_bytes(), fuel)?;
    }
    buf.extend_from_slice(b"'", fuel)?;
    String::from_utf8(buf.into_vec()).map_err(|_| Error::InvalidInput)
}

#[inline(never)]
fn yaml_scalar(value: &str, fuel: &mut Fuel) -> Result<String> {
    let needs_quote = value.is_empty()
        || value.starts_with(char::is_whitespace)
        || value.ends_with(char::is_whitespace)
        || value.contains(['#', ':', '[', ']', '{', '}', '\'', '"', ',']);
    if !needs_quote {
        return join(&[value], fuel);
    }
    let mut buf = BoundedBuf::new();
    buf.extend_from_slice(b"\"", fuel)?;
    for c in value.chars() {
        match c {
            '\\' => buf.extend_from_slice(b"\\\\", fuel)?,
            '"' => buf.extend_from_slice(b"\\\"", fuel)?,
            _ => buf.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes(), fuel)?,
        }
    }
    buf.extend_from_slice(b"\"", fuel)?;
    String::from_utf8(buf.into_vec()).map_err(|_| Error::InvalidInput)
}

#[inline(never)]
fn format_kv(key: &str, v: &str, target: Target, fuel: &mut Fuel) -> Result<String> {
    match target {
        Target::Yaml => {
            let quoted = yaml_scalar(v, fuel)?;
            join(&[key, ": ", &quoted], fuel)
        }
        Target::Shell => {
            let quoted = shell_quote(v, fuel)?;
            join(&["--", key, "=", &quoted], fuel)
        }
        Target::Argv => join(&["--", key, "=", v], fuel),
    }
}

pub(crate) fn replacement(
    plan: Rewrite,
    o: Opt<'_>,
    g: Guards,
    target: Target,
    fuel: &mut Fuel,
) -> Result<Option<String>> {
    use Rewrite::*;
    if o.bundled {
        return Ok(None);
    }
    let yaml = target == Target::Yaml;
    let v = o.value.unwrap_or("");
    if v.contains(['$', '\x60', '\n', '\r', '\0'])
        || (takes_value(o.key)
            && (v.is_empty() || v.starts_with("--") && o.key != "latex-engine-opt"))
    {
        return Ok(None);
    }
    let disabled = yaml && is_false_bool(o.value);
    if disabled && matches!(plan, Replace(_) | Remove | Math) {
        return Ok(Some(String::new()));
    }
    let enabled = o.value.is_none()
        || (yaml && is_true_bool(o.value))
        || (o.key == "self-contained" && is_true_bool(o.value));
    let fix = match plan {
        Citeproc if v == "pandoc-citeproc" && g.cite_filters == 1 && g.citations == 0 => {
            join(&[if yaml { "citeproc" } else { "--citeproc" }], fuel)?
        }
        Embed if enabled && g.standalone == 1 => join(
            &[if yaml {
                "embed-resources: true\nstandalone: true"
            } else {
                "--embed-resources --standalone"
            }],
            fuel,
        )?,
        Remove if enabled => String::new(),
        Replace(s) if enabled => {
            if match o.key {
                "chapters" => g.division > 1,
                "atx-headers" => g.headings > 1,
                _ => g.highlight > 1,
            } {
                return Ok(None);
            }
            join(&[rules::pool_str(s)], fuel)?
        }
        HeadingShift if g.shift == 1 => {
            let Some(n) = v.parse::<usize>().ok().filter(|n| (1..=5).contains(n)) else {
                return Ok(None);
            };
            return Ok(Some(format_kv(
                "shift-heading-level-by",
                ["0", "1", "2", "3", "4"][n - 1],
                target,
                fuel,
            )?));
        }
        Rename(key_id) => {
            let key = rules::pool_str(key_id);
            let valid = match key {
                "pdf-engine" => {
                    g.engine == 1 && in_list("pdflatex\nlualatex\nxelatex\ntectonic\nlatexmk", v)
                }
                "reference-doc" => g.reference == 1,
                "syntax-highlighting" => g.highlight == 1,
                "split-level" => {
                    g.split == 1 && v.len() == 1 && matches!(v.as_bytes()[0], b'1'..=b'6')
                }
                "math-method" => g.math == 1 && !v.is_empty(),
                _ => true,
            };
            if !valid {
                return Ok(None);
            }
            return Ok(Some(format_kv(key, v, target, fuel)?));
        }
        Math if g.math == 1
            && !v.is_empty()
            && !is_false_bool(o.value)
            && matches!(o.key, "mathjax" | "katex" | "webtex")
            && !is_true_bool(o.value) =>
        {
            if yaml {
                let quoted = yaml_scalar(v, fuel)?;
                return Ok(Some(join(
                    &["math-method:\n  method: ", o.key, "\n  url: ", &quoted],
                    fuel,
                )?));
            }
            let combined = join(&[o.key, ":", v], fuel)?;
            return Ok(Some(format_kv("math-method", &combined, target, fuel)?));
        }
        Math if g.math == 1 && enabled => {
            return Ok(Some(format_kv("math-method", o.key, target, fuel)?));
        }
        _ => return Ok(None),
    };
    if yaml && let Some((key, value)) = fix.strip_prefix("--").and_then(|s| s.split_once('=')) {
        return Ok(Some(format_kv(key, value, target, fuel)?));
    }
    Ok(Some(fix))
}

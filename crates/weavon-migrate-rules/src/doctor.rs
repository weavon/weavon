use crate::{
    filter_scan::warns_citeproc,
    rules::{self, Disposition, Id::*, Matcher, RULES, Rewrite},
    *,
};
use weavon_base::BoundedVec;

// Historical spellings can outlive the corresponding reader, writer or option.
const HTML_WRITERS: [&str; 3] = ["html", "html4", rules::HTML5];
const MARKDOWN_WRITER: &str = "markdown";
const GFM_READER: &str = "gfm";
const BIBLATEX_OPTION: &str = "biblatex";

pub(crate) mod inputs;
pub use inputs::{defaults, script};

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
}

pub(crate) fn takes_value(key: &str) -> bool {
    matches!(
        key,
        "from"
            | "to"
            | "filter"
            | "lua-filter"
            | "bibliography"
            | "csl"
            | "defaults"
            | "css"
            | "output"
            | "math-method"
            | "legacy-preset"
            | "compat"
            | "filter-api"
            | "pdf-engine"
            | "pdf-engine-opt"
            | "latex-engine"
            | "latex-engine-opt"
            | "top-level-division"
            | "reference-doc"
            | "reference-docx"
            | "reference-odt"
            | "epub-stylesheet"
            | "epub-chapter-level"
            | "split-level"
            | "wrap"
            | "base-header-level"
            | "shift-heading-level-by"
            | "markdown-headings"
            | "highlight-style"
            | "syntax-highlighting"
            | "resource-path"
            | "template"
            | "metadata"
            | "metadata-file"
            | "variable"
            | "include-in-header"
            | "include-before-body"
            | "include-after-body"
            | "print-default-template"
            | "title-prefix"
            | "data-dir"
            | "extract-media"
            | "number-offset"
            | "request-header"
            | "toc-depth"
            | "columns"
            | "log"
            | "highlighting"
            | "id-prefix"
            | "abbreviations"
            | "syntax-definition"
    )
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
        let (key, mut value) = if let Some(body) = raw.strip_prefix("--") {
            let (key, v) = body
                .split_once('=')
                .map_or((body, None), |(k, v)| (k, Some(v)));
            if matches!(key, "filters" | "reader" | "writer") {
                continue;
            }
            (key_alias(key), v)
        } else if let Some(short) = raw.strip_prefix('-') {
            let Some(key) = short.chars().next().and_then(rules::short) else {
                if required(raw) && i < args.len() {
                    i += 1;
                }
                continue;
            };
            if short.len() > 1 && !takes_value(key) {
                if required(raw) && i < args.len() {
                    i += 1;
                }
                continue;
            }
            (key, (short.len() > 1).then(|| &short[1..]))
        } else {
            continue;
        };
        if (takes_value(key) || required(raw))
            && value.is_none()
            && let Some(&next) = args.get(i).filter(|v| **v != "--")
        {
            value = Some(next);
            i += 1;
        }
        opts.push(
            Opt {
                key,
                value,
                at: (1, index + 1),
                width: i - index,
                dynamic: false,
            },
            fuel,
        )?;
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
    inspect(&opts, context, false, false, &mut report, fuel)?;
    report.finish(fuel)
}

pub(crate) fn math(key: &str) -> bool {
    matches!(key, "math-method" | "math-svg" | "html-math-method")
        || M28.rule().variant(key).is_some()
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
    pub(crate) fn observe(&mut self, opt: Opt<'_>) {
        let key = opt.key;
        self.unknown |= opt.dynamic;
        if math(key) {
            self.math += 1
        }
        if M26.rule().variant(key).is_some() || key == "syntax-highlighting" {
            self.highlight += 1
        }
        match key {
            "citeproc" | "natbib" | BIBLATEX_OPTION => self.citations += 1,
            "filter"
                if opt
                    .value
                    .is_some_and(|v| warns_citeproc(v) || v == "citeproc") =>
            {
                self.cite_filters += 1
            }
            "self-contained" | "standalone" | "embed-resources" => self.standalone += 1,
            "markdown-headings" | "atx-headers" => self.headings += 1,
            "chapters" | "top-level-division" => self.division += 1,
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
    yaml: bool,
    piped: bool,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let mut g = Guards::default();
    for &o in opts {
        g.observe(o)
    }
    inspect_with(opts, ctx, yaml, piped, g, report, fuel)
}

pub(crate) fn inspect_with(
    opts: &[Opt<'_>],
    ctx: Context<'_>,
    yaml: bool,
    piped: bool,
    g: Guards,
    report: &mut Report<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let last_to = opts.iter().rposition(|o| o.key == "to");
    let last_from = opts.iter().rposition(|o| o.key == "from");
    let implicit = !ctx.current && !g.unknown;
    for (i, &o) in opts.iter().enumerate() {
        let val = o.value.unwrap_or("");
        let format = val.split(['+', '-']).next();
        let html = format.is_some_and(|name| HTML_WRITERS.contains(&name));
        fuel.step(RULES.len())?;
        if !o.dynamic && !val.is_empty() {
            use filter_scan::Script;
            let kind = match o.key {
                "filter" if !matches!(val, "pandoc-citeproc" | "citeproc") => {
                    Some(if yaml && val.ends_with(".lua") {
                        Script::LuaFilter
                    } else {
                        Script::External
                    })
                }
                "lua-filter" => Some(Script::LuaFilter),
                "to" if val.ends_with(".lua") => Some(Script::LuaWriter),
                "defaults" => Some(Script::Defaults),
                "css" => Some(Script::Stylesheet),
                "template" => Some(Script::Template),
                _ => None,
            };
            if let Some(kind) = kind
                && (!report::local(val) || val.contains(['$', '\x60']))
            {
                if matches!(
                    kind,
                    Script::Defaults | Script::External | Script::LuaFilter | Script::LuaWriter
                ) {
                    report.complete = false;
                }
            } else if let Some(kind) = kind
                && report::local(val)
                && !val.contains(['$', '\x60'])
            {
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
        }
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
                    if val.rsplit_once('.').is_some_and(|(_, ext)| {
                        [
                            "mods", "ris", "medline", "med", "nbib", "isi", "enw", "endnote",
                            "copac",
                        ]
                        .iter()
                        .any(|s| ext.eq_ignore_ascii_case(s))
                    }) =>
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
                    if implicit && ctx.first_heading == Some(2) && val != "false" =>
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
                report.implicit(r.id, since, o.at, v.key, fuel)?;
            } else {
                let fix = match v.action {
                    Disposition::ProvedRewrite(plan) if !g.unknown => {
                        replacement(plan, o, g, yaml, fuel)?
                    }
                    _ => None,
                };
                report.add(r.id, o.at, v.key, fix, fuel)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn replacement(
    plan: Rewrite,
    o: Opt<'_>,
    g: Guards,
    yaml: bool,
    fuel: &mut Fuel,
) -> Result<Option<String>> {
    use Rewrite::*;
    let v = o.value.unwrap_or("");
    if v.contains(['$', '\x60', '\n', '\r', '\0'])
        || (takes_value(o.key)
            && (v.is_empty() || v.starts_with("--") && o.key != "latex-engine-opt"))
    {
        return Ok(None);
    }
    let enabled =
        o.value.is_none() || yaml && v == "true" || o.key == "self-contained" && v == "true";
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
            join(&[s], fuel)?
        }
        HeadingShift if g.shift == 1 => {
            let Some(n) = v.parse::<usize>().ok().filter(|n| (1..=5).contains(n)) else {
                return Ok(None);
            };
            join(
                &[
                    "--shift-heading-level-by=",
                    ["0", "1", "2", "3", "4"][n - 1],
                ],
                fuel,
            )?
        }
        Rename(key) => {
            let valid = match key {
                "pdf-engine" => {
                    g.engine == 1
                        && matches!(
                            v,
                            "pdflatex" | "lualatex" | "xelatex" | "tectonic" | "latexmk"
                        )
                }
                "reference-doc" => g.reference == 1,
                "syntax-highlighting" => g.highlight == 1,
                "split-level" => g.split == 1 && matches!(v, "1" | "2" | "3" | "4" | "5" | "6"),
                "math-method" => g.math == 1 && !v.is_empty(),
                _ => true,
            };
            if !valid {
                return Ok(None);
            }
            join(&["--", key, "=", v], fuel)?
        }
        Math if g.math == 1
            && !matches!(v, "false" | "")
            && matches!(o.key, "mathjax" | "katex" | "webtex")
            && v != "true" =>
        {
            join(&["--math-method=", o.key, ":", v], fuel)?
        }
        Math if g.math == 1 && enabled => join(&["--math-method=", o.key], fuel)?,
        _ => return Ok(None),
    };
    if yaml && let Some((key, value)) = fix.strip_prefix("--").and_then(|s| s.split_once('=')) {
        if value.contains(['#', ':', '[', ']', '{', '}', '\'', '"']) {
            return Ok(None);
        }
        return Ok(Some(join(&[key, ": ", value], fuel)?));
    }
    Ok(Some(fix))
}

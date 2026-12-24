//! The boundary between raw LaTeX and the layout.
//!
//! The engine typesets a small part of LaTeX natively: page breaks
//! (`\newpage`, `\clearpage`, `\pagebreak`), vertical space (`\vspace`,
//! `\bigskip`), `\noindent`, `\hfill`, line breaks and the text commands
//! `\textbf`, `\emph`, `\textit` and `\texttt`. It reads `geometry`
//! options, accepts the common packages, and expands `\newcommand` macros
//! in math. Other raw LaTeX gives a warning, or with
//! `--pdf-fallback=fragment` compiles with an external engine as a
//! standalone fragment that the PDF imports as a form XObject.

use weavon_ast::{Block, Inline, MetaValue, Pandoc};
use weavon_core::FormatId;
use weavon_core::shared::{str_from, str_range, str_to};

use super::page_size::{PageSize, parse_points};

/// The most expansion passes of the macros in one formula.
const MAX_PASSES: usize = 32;

/// The largest result of a macro expansion, in bytes.
const MAX_EXPANSION: usize = 256 * 1024;

/// The deepest group nesting that the scanner follows.
const MAX_DEPTH: usize = 32;

/// A run of text with one style.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Run {
    pub(crate) text: String,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) mono: bool,
}

/// One item of raw LaTeX.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tex {
    Run(Run),
    /// A forced line break: `\\`, `\newline` or a blank line.
    Break,
    PageBreak,
    /// Vertical space in points.
    VSpace(f64),
    Package {
        name: String,
        options: String,
    },
    Define {
        name: String,
        args: usize,
        body: String,
    },
    /// An environment, with its full source.
    Env {
        name: String,
        source: String,
    },
    /// A command that the engine does not support.
    Unknown(String),
}

/// The style flags of a scan.
#[derive(Clone, Copy, Default)]
struct Flags {
    bold: bool,
    italic: bool,
    mono: bool,
}

struct Scanner<'a> {
    src: &'a str,
    pos: usize,
    font_size: f64,
    out: Vec<Tex>,
}

/// Parses raw LaTeX into items. `font_size` resolves `em` and `ex`.
pub(crate) fn parse(src: &str, font_size: f64) -> Vec<Tex> {
    let mut scanner = Scanner {
        src,
        pos: 0,
        font_size,
        out: Vec::new(),
    };
    scanner.group(Flags::default(), 0);
    scanner.out
}

impl Scanner<'_> {
    fn peek(&self) -> Option<char> {
        str_from(self.src, self.pos).chars().next()
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(|c| c == ' ' || c == '\t') {
            self.pos += 1;
        }
    }

    fn text(&mut self, text: &str, flags: Flags) {
        if let Some(Tex::Run(run)) = self.out.last_mut()
            && (run.bold, run.italic, run.mono) == (flags.bold, flags.italic, flags.mono)
        {
            run.text.push_str(text);
            return;
        }
        self.out.push(Tex::Run(Run {
            text: text.to_owned(),
            bold: flags.bold,
            italic: flags.italic,
            mono: flags.mono,
        }));
    }

    fn command_name(&mut self) -> String {
        let rest = str_from(self.src, self.pos);
        let letters = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let take = if letters > 0 {
            letters
        } else {
            rest.chars().next().map_or(0, char::len_utf8)
        };
        self.pos += take;
        str_to(rest, take).to_owned()
    }

    /// Reads a balanced group that starts at the current `{`, or one token.
    fn argument(&mut self) -> String {
        self.skip_spaces();
        match self.peek() {
            Some('{') => self.balanced('{', '}'),
            Some('\\') => {
                self.pos += 1;
                weavon_ast::join_text!("\\", self.command_name())
            }
            Some(c) => {
                self.pos += c.len_utf8();
                c.to_string()
            }
            None => String::new(),
        }
    }

    fn optional(&mut self) -> Option<String> {
        self.skip_spaces();
        (self.peek() == Some('[')).then(|| self.balanced('[', ']'))
    }

    fn balanced(&mut self, open: char, close: char) -> String {
        let start = self.pos + open.len_utf8();
        let mut depth = 0usize;
        let mut escaped = false;
        for (offset, c) in str_from(self.src, self.pos).char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                c if c == open => depth += 1,
                c if c == close => {
                    depth -= 1;
                    if depth == 0 {
                        let end = self.pos + offset;
                        self.pos = end + close.len_utf8();
                        return str_range(self.src, start, end).to_owned();
                    }
                }
                _ => {}
            }
        }
        self.pos = self.src.len();
        str_from(self.src, start).to_owned()
    }

    fn nested(&mut self, src: &str, flags: Flags, depth: usize) {
        let mut inner = Scanner {
            src,
            pos: 0,
            font_size: self.font_size,
            out: std::mem::take(&mut self.out),
        };
        inner.group(flags, depth + 1);
        self.out = inner.out;
    }

    /// Scans until the end of the source or the `}` of the group.
    fn group(&mut self, mut flags: Flags, depth: usize) {
        if depth > MAX_DEPTH {
            let rest = str_from(self.src, self.pos).to_owned();
            self.pos = self.src.len();
            self.text(&rest.replace(['{', '}', '\\'], ""), flags);
            return;
        }
        while let Some(c) = self.peek() {
            match c {
                '%' => {
                    self.pos = str_from(self.src, self.pos)
                        .find('\n')
                        .map_or(self.src.len(), |end| self.pos + end + 1);
                }
                '{' => {
                    let inner = self.balanced('{', '}');
                    self.nested(&inner, flags, depth);
                }
                '}' => self.pos += 1,
                '~' => {
                    self.pos += 1;
                    self.text("\u{A0}", flags);
                }
                '$' => {
                    self.pos += 1;
                    let end = str_from(self.src, self.pos)
                        .find('$')
                        .map_or(self.src.len(), |end| self.pos + end);
                    let math = super::math::tex_to_text(str_range(self.src, self.pos, end));
                    self.pos = (end + 1).min(self.src.len());
                    self.text(
                        &math,
                        Flags {
                            italic: true,
                            ..flags
                        },
                    );
                }
                '\n' => {
                    self.pos += 1;
                    let rest = str_from(self.src, self.pos);
                    let blank = rest.trim_start_matches([' ', '\t']).starts_with('\n');
                    if blank {
                        self.out.push(Tex::Break);
                        while self.peek().is_some_and(char::is_whitespace) {
                            self.pos += self.peek().map_or(1, char::len_utf8);
                        }
                    } else {
                        self.text(" ", flags);
                    }
                }
                '\\' => {
                    self.pos += 1;
                    let name = self.command_name();
                    self.command(&name, &mut flags, depth);
                }
                c => {
                    let rest = str_from(self.src, self.pos);
                    let end = rest
                        .find(['%', '{', '}', '~', '$', '\n', '\\'])
                        .unwrap_or(rest.len());
                    let end = if end == 0 { c.len_utf8() } else { end };
                    let text = str_to(rest, end).to_owned();
                    self.pos += end;
                    self.text(&text, flags);
                }
            }
        }
    }

    fn command(&mut self, name: &str, flags: &mut Flags, depth: usize) {
        let styled = |bold: Option<bool>, italic: Option<bool>, mono: Option<bool>| Flags {
            bold: bold.unwrap_or(flags.bold),
            italic: italic.unwrap_or(flags.italic),
            mono: mono.unwrap_or(flags.mono),
        };
        weavon_ast::match_name! { name,
            "" => {},
            "\\" | "newline" | "linebreak" | "par" => {
                self.optional();
                self.out.push(Tex::Break);
            },
            "newpage" | "clearpage" | "pagebreak" | "cleardoublepage" => {
                self.optional();
                self.out.push(Tex::PageBreak);
            },
            "vspace" | "vskip" => {
                if self.peek() == Some('*') {
                    self.pos += 1;
                }
                let length = self.argument();
                let points = self.length(&length).unwrap_or(0.0);
                self.out.push(Tex::VSpace(points));
            },
            "bigskip" => self.out.push(Tex::VSpace(12.0)),
            "medskip" => self.out.push(Tex::VSpace(6.0)),
            "smallskip" => self.out.push(Tex::VSpace(3.0)),
            "noindent" | "indent" | "centering" | "nopagebreak" | "relax" | "vfill"
            | "raggedright" | "raggedleft" | "maketitle" => {},
            "hfill" | "quad" | "qquad" | "enspace" | "," | " " => self.text(" ", *flags),
            "textbf" | "emph" | "textit" | "texttt" | "textrm" | "textsf" | "textmd" | "textup"
            | "textsl" | "underline" | "mbox" => {
                let argument = self.argument();
                let inner = weavon_ast::match_name! { name,
                    "textbf" => styled(Some(true), None, None),
                    "emph" => styled(None, Some(!flags.italic), None),
                    "textit" | "textsl" => styled(None, Some(true), None),
                    "texttt" => styled(None, None, Some(true)),
                    "textmd" => styled(Some(false), None, None),
                    "textup" => styled(None, Some(false), None),
                    _ => *flags,
                };
                self.nested(&argument, inner, depth);
            },
            "bfseries" => flags.bold = true,
            "itshape" | "em" | "slshape" => flags.italic = true,
            "ttfamily" => flags.mono = true,
            "normalfont" | "rmfamily" => *flags = Flags::default(),
            "usepackage" | "RequirePackage" => {
                let options = self.optional().unwrap_or_default();
                for package in self.argument().split(',') {
                    let package = package.trim();
                    if !package.is_empty() {
                        self.out.push(Tex::Package {
                            name: package.to_owned(),
                            options: options.clone(),
                        });
                    }
                }
            },
            "newcommand" | "renewcommand" | "providecommand" | "DeclareRobustCommand" => {
                if self.peek() == Some('*') {
                    self.pos += 1;
                }
                let target = self.argument();
                let args = self
                    .optional()
                    .and_then(|count| count.trim().parse::<usize>().ok())
                    .unwrap_or(0)
                    .min(9);
                // A default for the first argument is not supported; the
                // first argument is then a normal one.
                let _ = self.optional();
                let body = self.argument();
                if let Some(target) = target.trim().strip_prefix('\\') {
                    self.out.push(Tex::Define {
                        name: target.to_owned(),
                        args,
                        body,
                    });
                }
            },
            "DeclareMathOperator" => {
                if self.peek() == Some('*') {
                    self.pos += 1;
                }
                let target = self.argument();
                let text = self.argument();
                if let Some(target) = target.trim().strip_prefix('\\') {
                    self.out.push(Tex::Define {
                        name: target.to_owned(),
                        args: 0,
                        body: format!("\\operatorname{{{text}}}"),
                    });
                }
            },
            "begin" => {
                let start = self.pos - "\\begin".len();
                let env = self.argument();
                let close = format!("\\end{{{env}}}");
                let open = format!("\\begin{{{env}}}");
                let mut depth = 1usize;
                let mut cursor = self.pos;
                let end = loop {
                    let rest = str_from(self.src, cursor);
                    let next_close = rest.find(&close);
                    let next_open = rest.find(&open);
                    match (next_open, next_close) {
                        (Some(o), Some(c)) if o < c => {
                            depth += 1;
                            cursor += o + open.len();
                        }
                        (_, Some(c)) => {
                            depth -= 1;
                            cursor += c + close.len();
                            if depth == 0 {
                                break cursor;
                            }
                        }
                        (_, None) => break self.src.len(),
                    }
                };
                self.pos = end;
                self.out.push(Tex::Env {
                    name: env,
                    source: str_range(self.src, start, end).to_owned(),
                });
            },
            "%" | "&" | "$" | "#" | "_" | "{" | "}" => self.text(name, *flags),
            "LaTeX" => self.text("LaTeX", *flags),
            "TeX" => self.text("TeX", *flags),
            "ldots" | "dots" | "textellipsis" => self.text("\u{2026}", *flags),
            "textendash" => self.text("\u{2013}", *flags),
            "textemdash" => self.text("\u{2014}", *flags),
            other => self.out.push(Tex::Unknown(other.to_owned())),
        }
    }

    fn length(&self, text: &str) -> Option<f64> {
        let text = text.trim();
        let relative = |suffix: &str, factor: f64| {
            text.strip_suffix(suffix)
                .and_then(|number| number.trim().parse::<f64>().ok())
                .map(|number| number * factor * self.font_size)
        };
        relative("em", 1.0)
            .or_else(|| relative("ex", 0.5))
            .or_else(|| parse_points(text))
            .filter(|points| points.is_finite())
            .map(|points| points.clamp(-2000.0, 2000.0))
    }
}

/// The `\newcommand` macros of a document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Macros {
    defs: Vec<(String, usize, String)>,
}

impl Macros {
    pub(crate) fn define(&mut self, name: &str, args: usize, body: &str) {
        if let Some(slot) = self.defs.iter_mut().find(|(k, _, _)| k == name) {
            slot.1 = args;
            slot.2 = body.to_owned();
        } else {
            self.defs.push((name.to_owned(), args, body.to_owned()));
        }
    }

    /// Expands the macros in TeX math. The expansion stops after
    /// [`MAX_PASSES`] passes or at [`MAX_EXPANSION`] bytes.
    pub(crate) fn expand(&self, tex: &str) -> String {
        if self.defs.is_empty() || !tex.contains('\\') {
            return tex.to_owned();
        }
        let mut current = tex.to_owned();
        for _ in 0..MAX_PASSES {
            let (next, changed) = self.pass(&current);
            if !changed || next.len() > MAX_EXPANSION {
                return if next.len() > MAX_EXPANSION {
                    current
                } else {
                    next
                };
            }
            current = next;
        }
        current
    }

    fn pass(&self, tex: &str) -> (String, bool) {
        let mut out = String::with_capacity(tex.len());
        let mut scanner = Scanner {
            src: tex,
            pos: 0,
            font_size: 10.0,
            out: Vec::new(),
        };
        let mut changed = false;
        while let Some(start) = str_from(tex, scanner.pos).find('\\') {
            out.push_str(str_range(tex, scanner.pos, scanner.pos + start));
            scanner.pos += start + 1;
            let name = scanner.command_name();
            match self.defs.iter().find(|(k, _, _)| k == &name) {
                Some((_, count, body)) => {
                    let args: Vec<String> = (0..*count).map(|_| scanner.argument()).collect();
                    let mut expanded = String::with_capacity(body.len());
                    let mut chars = body.chars().peekable();
                    while let Some(c) = chars.next() {
                        if c == '#'
                            && let Some(digit) = chars.peek().and_then(|d| d.to_digit(10))
                        {
                            chars.next();
                            if let Some(arg) = args.get((digit as usize).wrapping_sub(1)) {
                                expanded.push('{');
                                expanded.push_str(arg);
                                expanded.push('}');
                            }
                            continue;
                        }
                        expanded.push(c);
                    }
                    out.push('{');
                    out.push_str(&expanded);
                    out.push('}');
                    changed = true;
                }
                None => {
                    out.push('\\');
                    out.push_str(&name);
                }
            }
            if out.len() > MAX_EXPANSION {
                return (out, changed);
            }
        }
        out.push_str(str_from(tex, scanner.pos));
        (out, changed)
    }
}

/// What the header includes and the raw LaTeX of the body set up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preamble {
    /// The `\newcommand` macros.
    pub macros: Macros,
    /// The margin of the `geometry` package, in points.
    pub margin: Option<f64>,
    /// The page size of the `geometry` package.
    pub page_size: Option<PageSize>,
    /// The `geometry` package asks for a landscape page.
    pub landscape: bool,
    /// The packages that the engine does not support, each once.
    pub unsupported: Vec<String>,
    /// The header includes as LaTeX, for fragments.
    pub source: String,
}

/// Returns `true` for a package that needs no warning.
pub(crate) fn is_supported_package(name: &str) -> bool {
    crate::cold_tables::text(crate::cold_tables::SUPPORTED_PACKAGES)
        .split(' ')
        .any(|p| p == name)
}

/// Reads the header includes and the macros of the raw LaTeX in the body.
pub fn preamble(header: &[String], doc: &Pandoc, font_size: f64) -> Preamble {
    let mut out = Preamble::default();
    for text in header {
        out.source.push_str(text);
        out.source.push('\n');
        for item in parse(text, font_size) {
            match item {
                Tex::Package { name, options } => {
                    if name == "geometry" {
                        for option in options.split(',') {
                            let option = option.trim();
                            if let Some(value) = option.strip_prefix("margin=") {
                                out.margin =
                                    parse_points(value).filter(|m| *m >= 0.0).or(out.margin);
                            } else if option.eq_ignore_ascii_case("landscape") {
                                out.landscape = true;
                            } else if option.eq_ignore_ascii_case("portrait") {
                                out.landscape = false;
                            } else if let Some(size) = PageSize::parse(option) {
                                out.page_size = Some(size);
                            }
                        }
                    } else if !is_supported_package(&name) && !out.unsupported.contains(&name) {
                        out.unsupported.push(name);
                    }
                }
                Tex::Define { name, args, body } => out.macros.define(&name, args, &body),
                _ => {}
            }
        }
    }
    for text in raw_latex(doc) {
        if text.contains("command") || text.contains("DeclareMathOperator") {
            for item in parse(&text, font_size) {
                if let Tex::Define { name, args, body } = item {
                    out.macros.define(&name, args, &body);
                }
            }
        }
    }
    out
}

/// Returns the LaTeX text of the header includes.
pub fn header_texts(value: &MetaValue, out: &mut Vec<String>) {
    match value {
        MetaValue::MetaList(items) => items.iter().for_each(|item| header_texts(item, out)),
        MetaValue::MetaString(text) => out.push(text.to_string()),
        MetaValue::MetaBlocks(blocks) => {
            for block in blocks {
                match block {
                    Block::RawBlock(b) if is_latex(&b.0.0) => out.push(b.1.to_string()),
                    Block::Plain(inlines) | Block::Para(inlines) => inline_texts(inlines, out),
                    _ => {}
                }
            }
        }
        MetaValue::MetaInlines(inlines) => inline_texts(inlines, out),
        _ => {}
    }
}

fn inline_texts(inlines: &[Inline], out: &mut Vec<String>) {
    let text: String = inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::RawInline(b) if is_latex(&b.0.0) => Some(b.1.to_string()),
            _ => None,
        })
        .collect();
    if !text.is_empty() {
        out.push(text);
    }
}

/// Returns `true` for a raw format that is LaTeX.
pub(crate) fn is_latex(format: &str) -> bool {
    format.to_ascii_lowercase().as_str() == FormatId::Latex
        || format.to_ascii_lowercase().as_str() == "tex"
}

/// The deepest nesting that the scan for raw LaTeX follows, as the layout
/// does not typeset deeper raw LaTeX.
const MAX_SCAN_DEPTH: usize = 96;

/// Returns the text of each raw LaTeX block and inline of the body, down
/// to [`MAX_SCAN_DEPTH`].
fn raw_latex(doc: &Pandoc) -> Vec<String> {
    let mut out = Vec::new();
    scan_blocks(&doc.blocks, 0, &mut out);
    out
}

fn scan_blocks(blocks: &[Block], depth: usize, out: &mut Vec<String>) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let next = depth + 1;
    for block in blocks {
        match block {
            Block::RawBlock(b) if is_latex(&b.0.0) => out.push(b.1.to_string()),
            Block::Plain(inlines) | Block::Para(inlines) => scan_inlines(inlines, next, out),
            Block::LineBlock(lines) => lines.iter().for_each(|line| scan_inlines(line, next, out)),
            Block::BlockQuote(children) => scan_blocks(children, next, out),
            Block::OrderedList(b) => b.1.iter().for_each(|item| scan_blocks(item, next, out)),
            Block::BulletList(items) => items.iter().for_each(|item| scan_blocks(item, next, out)),
            Block::DefinitionList(items) => {
                for (term, definitions) in items {
                    scan_inlines(term, next, out);
                    definitions.iter().for_each(|d| scan_blocks(d, next, out));
                }
            }
            Block::Header(b) => scan_inlines(&b.2, next, out),
            Block::Figure(b) => scan_blocks(&b.2, next, out),
            Block::Div(b) => scan_blocks(&b.1, next, out),
            Block::Table(table) => {
                let rows = table
                    .head
                    .rows
                    .iter()
                    .chain(
                        table
                            .bodies
                            .iter()
                            .flat_map(|body| body.head.iter().chain(&body.body)),
                    )
                    .chain(&table.foot.rows);
                for row in rows {
                    row.cells
                        .iter()
                        .for_each(|cell| scan_blocks(&cell.content, next, out));
                }
            }
            _ => {}
        }
    }
}

fn scan_inlines(inlines: &[Inline], depth: usize, out: &mut Vec<String>) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let next = depth + 1;
    for inline in inlines {
        match inline {
            Inline::RawInline(b) if is_latex(&b.0.0) => out.push(b.1.to_string()),
            Inline::Emph(children)
            | Inline::Underline(children)
            | Inline::Strong(children)
            | Inline::Strikeout(children)
            | Inline::Superscript(children)
            | Inline::Subscript(children)
            | Inline::SmallCaps(children)
            | Inline::Quoted(_, children) => scan_inlines(children, next, out),
            Inline::Cite(b) => scan_inlines(&b.1, next, out),
            Inline::Link(b) => scan_inlines(&b.1, next, out),
            Inline::Image(b) => scan_inlines(&b.1, next, out),
            Inline::Span(b) => scan_inlines(&b.1, next, out),
            Inline::Note(blocks) => scan_blocks(blocks, next, out),
            _ => {}
        }
    }
}

/// Returns `true` when the document has raw LaTeX that the engine cannot
/// typeset natively.
pub fn needs_engine(doc: &Pandoc, preamble: &Preamble) -> bool {
    !preamble.unsupported.is_empty()
        || raw_latex(doc).iter().any(|text| {
            parse(text, 10.0).iter().any(|item| match item {
                Tex::Env { .. } | Tex::Unknown(_) => true,
                Tex::Package { name, .. } => !is_supported_package(name),
                _ => false,
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_commands_breaks_and_space() {
        let items = parse(
            "A \\textbf{bold} and \\emph{it}\\\\x\\vspace{1em}\\newpage\\foo",
            10.0,
        );
        assert_eq!(
            items,
            vec![
                Tex::Run(Run {
                    text: "A ".into(),
                    ..Run::default()
                }),
                Tex::Run(Run {
                    text: "bold".into(),
                    bold: true,
                    ..Run::default()
                }),
                Tex::Run(Run {
                    text: " and ".into(),
                    ..Run::default()
                }),
                Tex::Run(Run {
                    text: "it".into(),
                    italic: true,
                    ..Run::default()
                }),
                Tex::Break,
                Tex::Run(Run {
                    text: "x".into(),
                    ..Run::default()
                }),
                Tex::VSpace(10.0),
                Tex::PageBreak,
                Tex::Unknown("foo".into()),
            ]
        );
    }

    #[test]
    fn reads_packages_geometry_and_macros() {
        let header = vec![
            "\\usepackage[margin=1in,a4paper]{geometry}\\usepackage{amsmath,tikz}\\newcommand{\\R}{\\mathbb{R}}\\newcommand{\\norm}[1]{\\lVert #1\\rVert}".to_owned(),
        ];
        let doc = Pandoc {
            meta: Default::default(),
            blocks: Vec::new(),
        };
        let preamble = preamble(&header, &doc, 10.0);
        assert_eq!(preamble.margin, Some(72.0));
        assert_eq!(preamble.page_size, Some(PageSize::A4));
        assert_eq!(preamble.unsupported, vec!["tikz".to_owned()]);
        assert_eq!(
            preamble.macros.expand("\\norm{x} \\in \\R"),
            "{\\lVert {x}\\rVert} \\in {\\mathbb{R}}"
        );
    }

    #[test]
    fn macro_expansion_is_bounded() {
        let mut macros = Macros::default();
        macros.define("a", 0, "\\a\\a");
        let expanded = macros.expand("\\a");
        assert!(expanded.len() <= MAX_EXPANSION + 16);
        let items = parse(
            "\\begin{tikzpicture}\\begin{tikzpicture}\\end{tikzpicture}\\end{tikzpicture} after",
            10.0,
        );
        assert!(
            matches!(&items[0], Tex::Env { name, source } if name == "tikzpicture" && source.ends_with("\\end{tikzpicture}"))
        );
    }
}

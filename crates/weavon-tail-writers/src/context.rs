use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt::Write;
use weavon_ast::SortColdFn as _;
use weavon_ast::slicing::CellExt as _;

use crate::CrateResult as Result;
use crate::escapes::Escapes;
use crate::stack;
use weavon_ast::{
    Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, MetaValue,
    Pandoc, QuoteType, Table,
};
use weavon_core::shared::{sections::make_sections, stringify_meta};
use weavon_core::{Context, Extension, FormatId, TopLevelDivision, WrapOption, WriterOptions};
use weavon_layout::{
    Doc, Parts, blankline, chomp, cr, flush, hcat, literal, nest, nowrap, pattern, space, text,
};
use weavon_templates::Val;

mod tables;

pub(super) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<String> {
    let depth = context.limits.max_nesting_depth;
    let sections = make_sections(doc.blocks.clone(), false, None, depth)?;
    let render = RefCell::new(Renderer {
        options,
        url_counter: 0,
        list_depth: 0,
        depth,
        registry: None,
        highlighting: false,
        text_budget: context.limits.max_input_size,
        text_limit_exceeded: false,
    });
    if options.template.is_none() {
        let mut body = super::fragment_stream(context, super::columns(options)).chomped();
        render.write_ref().blocks_into(&sections, &mut body);
        render.read_ref().check_text_limit()?;
        let mut out = super::finish_fragment(body)?;
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        return Ok(out);
    }
    let body = chomp(render.write_ref().blocks(&sections));
    render
        .read_ref()
        .check_layout(&body, context.limits.max_input_size)?;
    let language = doc
        .meta
        .get("lang")
        .map(stringify_meta)
        .map(|lang| lang_name(&lang));
    let dir = doc
        .meta
        .get("dir")
        .map(stringify_meta)
        .map(|dir| direction(&dir));
    let commands = if render.read_ref().highlighting {
        let style = super::highlight::theme(options)?;
        highlighting_commands(&style)
    } else {
        String::new()
    };
    let fields = vec![
        ("highlighting-commands", Val::text(commands)),
        ("context-lang", Val::text(language.unwrap_or_default())),
        ("context-dir", Val::text(dir.unwrap_or_default())),
        ("toc", Val::Bool(options.table_of_contents)),
        ("lof", Val::Bool(options.list_of_figures)),
        ("lot", Val::Bool(options.list_of_tables)),
        ("number-sections", Val::Bool(options.number_sections)),
        (
            "chapter",
            Val::Bool(options.top_level_division == TopLevelDivision::TopLevelChapter),
        ),
        (
            "part",
            Val::Bool(options.top_level_division == TopLevelDivision::TopLevelPart),
        ),
        (
            "ntb",
            Val::Bool(options.extensions.contains(Extension::Ntb)),
        ),
        (
            "tagging",
            Val::Bool(options.extensions.contains(Extension::Tagging)),
        ),
    ];
    let mut scope = super::template_scope(
        doc,
        options,
        depth,
        &mut |blocks| {
            let body = chomp(render.write_ref().blocks(blocks));
            render
                .read_ref()
                .check_layout(&body, context.limits.max_input_size)?;
            Ok(body)
        },
        &mut |items| {
            let body = render.write_ref().inlines(items);
            render
                .read_ref()
                .check_layout(&body, context.limits.max_input_size)?;
            Ok(body)
        },
        fields,
    )?;
    let limit = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
    if let Some(scope) = &mut scope
        && (options.variables.get("papersize").is_some()
            || !matches!(doc.meta.get("papersize"), Some(MetaValue::MetaBlocks(_))))
        && let Some(Val::Simple(value)) = scope.get("papersize")
        && let Some(label) = value.render_limited(limit)
        && let Some(number) = label.strip_prefix('a')
        && !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
    {
        scope.insert("papersize", Val::text(weavon_data::concat2("A", number)));
    }
    Ok(super::render_template(
        options,
        context,
        body,
        scope,
        super::columns(options),
    )?)
}

struct Renderer<'a> {
    options: &'a WriterOptions,
    url_counter: usize,
    list_depth: usize,
    depth: usize,
    registry: Option<Cow<'static, weavon_highlight::Registry>>,
    highlighting: bool,
    text_budget: u64,
    text_limit_exceeded: bool,
}

impl Renderer<'_> {
    fn check_layout(&self, body: &Doc, limit: u64) -> Result<()> {
        self.check_size(body.estimated_size(), limit)
    }

    fn check_size(&self, size: usize, limit: u64) -> Result<()> {
        self.check_text_limit()?;
        (super::check_output(size, limit)).map_err(Into::into)
    }

    fn check_text_limit(&self) -> Result<()> {
        if self.text_limit_exceeded {
            return Err(crate::BoxError::from(super::output_limit_error()));
        }
        Ok(())
    }

    fn blocks(&mut self, blocks: &[Block]) -> Doc {
        let mut out = Doc::default();
        self.blocks_into(blocks, &mut out);
        out
    }

    fn blocks_into(&mut self, blocks: &[Block], out: &mut impl Parts) {
        for block in blocks {
            if self.text_limit_exceeded {
                break;
            }
            match section(block) {
                Some((level, attr, title, rest)) => {
                    self.section_into(level, attr, title, rest, out)
                }
                None => out.push(self.block(block)),
            }
        }
    }

    fn block(&mut self, block: &Block) -> Doc {
        match block {
            Block::Plain(items) => self.inlines(items) + cr(),
            Block::Para(items) => {
                let body = self.inlines(items);
                if self.options.extensions.contains(Extension::Tagging) {
                    pattern("\\bpar\n{}\n\\epar\n\n", [body])
                } else {
                    body + blankline()
                }
            }
            Block::LineBlock(lines) => {
                let mut body = Doc::default();
                for line in lines {
                    stack(&mut body, self.inlines(line), cr);
                }
                pattern("\\startlines\n{}\n\\stoplines\n\n", [body])
            }
            Block::Header(b) => {
                let (level, attr, items) = &**b;
                let mut out = Doc::default();
                self.section_into(*level, attr, items, &[], &mut out);
                out
            }
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                self.code_block(attr, code)
            }
            Block::RawBlock(b)
                if b.0 == FormatId::Context
                    || b.0 == "tex"
                    || self.options.extensions.contains(Extension::RawTex)
                        && b.0 == FormatId::Latex =>
            {
                literal(&b.1) + blankline()
            }
            Block::RawBlock(..) => Doc::default(),
            Block::BlockQuote(blocks) => pattern(
                "\\startblockquote\n{}\n\\stopblockquote\n\n",
                [chomp(self.blocks(blocks))],
            ),
            Block::Div(b) => {
                if let Some((level, attr, title, rest)) = section(block) {
                    let mut out = Doc::default();
                    self.section_into(level, attr, title, rest, &mut out);
                    return out;
                }
                let (attr, blocks) = &**b;
                let body = self.blocks(blocks);
                if attr.id == "refs" {
                    pattern("\\startcslreferences\n{}\n\n\\stopcslreferences\n", [body])
                } else {
                    pattern("\n\n{}\n\n", [self.scope(attr, body)])
                }
            }
            Block::HorizontalRule => text("\\thinrule") + blankline(),
            Block::OrderedList(b) => {
                let (attrs, items) = &**b;
                self.list(Some(attrs), items)
            }
            Block::BulletList(items) => self.list(None, items),
            Block::DefinitionList(items) => {
                let mut out = Doc::default();
                for (term, definitions) in items {
                    let term = self.inlines(term);
                    let mut body = Doc::default();
                    for definition in definitions {
                        stack(&mut body, chomp(self.blocks(definition)), blankline);
                    }
                    out += pattern(
                        "\\startdescription{{}}\n{}\n\\stopdescription\n\n",
                        [term, nest(2, body)],
                    );
                }
                out
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                let title = self.caption_content(&caption.long);
                let id = if attr.id.is_empty() {
                    Doc::default()
                } else {
                    pattern("reference={},", [text(reference(&attr.id))])
                };
                let content = chomp(self.blocks(blocks));
                let content = if blocks
                    .iter()
                    .any(|block| matches!(block, Block::Figure(..)))
                {
                    pattern(
                        "\\startfloatcombination\n{}\n\n\\stopfloatcombination",
                        [content],
                    )
                } else {
                    content
                };
                pattern(
                    "\\startplacefigure[{}title={{}}]\n{}\n\\stopplacefigure\n\n",
                    [id, title, content],
                )
            }
            Block::Table(table) => self.table(table),
        }
    }

    fn code_block(&mut self, attr: &Attr, code: &str) -> Doc {
        if !attr.classes.is_empty()
            && self.options.highlight_method != weavon_core::HighlightMethod::None
        {
            let registry = self
                .registry
                .get_or_insert_with(|| super::highlight::registry(self.options, &mut |_| {}));
            if let Some(Ok(result)) =
                super::highlight::code(registry, attr, code, self.options, self.depth)
            {
                self.highlighting = true;
                let mut output = String::from("\\starthighlighting");
                if attr.has_class("numberLines") || attr.has_class("number-lines") {
                    output.push_str("[numbering=line]");
                }
                for line in result.lines {
                    output.push('\n');
                    let mut tokens = line.into_iter();
                    if let Some((kind, source)) = tokens.next() {
                        let first = source.trim_start_matches(' ');
                        output.push_str(weavon_core::shared::str_to(
                            &source,
                            source.len() - first.len(),
                        ));
                        output.push_str("/BTEX");
                        if !first.is_empty() {
                            weavon_data::push_slices(
                                &mut output,
                                &["\\", kind.name(), "Tok{", &CODE.apply(first), "}"],
                            );
                        }
                        for (kind, source) in tokens {
                            if kind == weavon_highlight::TokenType::Normal
                                && source.chars().all(|c| c == ' ')
                            {
                                output.push_str(&source);
                            } else {
                                weavon_data::push_slices(
                                    &mut output,
                                    &["\\", kind.name(), "Tok{", &CODE.apply(&source), "}"],
                                );
                            }
                        }
                        output.push_str("/ETEX");
                    }
                }
                output.push_str("\n\\stophighlighting");
                return literal(output) + blankline();
            }
        }
        let code = code.strip_suffix('\n').unwrap_or(code);
        flush(literal(weavon_data::concat3(
            "\\starttyping\n",
            code,
            "\n\\stoptyping",
        ))) + blankline()
    }

    fn section_into(
        &mut self,
        level: i64,
        attr: &Attr,
        title: &[Inline],
        blocks: &[Block],
        out: &mut impl Parts,
    ) {
        let command = match self.options.top_level_division {
            TopLevelDivision::TopLevelPart => match level {
                1 => "part",
                2 => "chapter",
                3 => "section",
                4 => "subsection",
                5 => "subsubsection",
                _ => "subsubsubsection",
            },
            TopLevelDivision::TopLevelChapter => match level {
                1 => "chapter",
                2 => "section",
                3 => "subsection",
                4 => "subsubsection",
                _ => "subsubsubsection",
            },
            _ if attr.has_class("unnumbered") && attr.has_class("unlisted") => "subject",
            _ => "sectionlevel",
        };
        let title = self.inlines(title);
        let id = if attr.id.is_empty() {
            Doc::default()
        } else {
            pattern(",reference={{}}", [text(reference(&attr.id))])
        };
        let number = text(if attr.has_class("unnumbered") {
            ",number=no,incrementnumber=no"
        } else {
            ""
        });
        let end = if matches!(blocks.last(), Some(Block::Div(b)) if b.0.id == "refs") {
            cr()
        } else {
            blankline()
        };
        out.push(pattern(
            "\\start{}[title={{}}{}{}]\n\n",
            [text(command), title, id, number],
        ));
        self.blocks_into(blocks, out);
        out.push(end + text(weavon_data::concat2("\\stop", command)) + blankline());
    }

    fn scope(&self, attr: &Attr, body: Doc) -> Doc {
        let lang = attr.get("lang");
        let mut body = body;
        if !attr.id.is_empty() {
            let id = text(reference(&attr.id));
            body = pattern("\\reference[{}]{}%\n{}", [id, text("{}"), body]);
        }
        if let Some(dir) = attr.get("dir") {
            let end = if lang.is_some() { cr() } else { blankline() };
            body = pattern(
                "\\startalignment[{}]\n{}\\stopalignment{}",
                [text(direction(dir)), body, end],
            );
        }
        if let Some(lang) = lang {
            body = pattern(
                "\\start\\language[{}]\n{}\\stop\n\n",
                [text(lang_name(lang)), body],
            );
        }
        body
    }

    fn list(&mut self, attrs: Option<&ListAttributes>, items: &[Vec<Block>]) -> Doc {
        let tight = items
            .iter()
            .all(|item| !matches!(item.first(), Some(Block::Para(_))));
        let mut flags = Vec::new();
        if let Some(attrs) = attrs {
            flags.push(match attrs.style {
                ListNumberStyle::LowerRoman => "r",
                ListNumberStyle::UpperRoman => "R",
                ListNumberStyle::LowerAlpha => "a",
                ListNumberStyle::UpperAlpha => "A",
                ListNumberStyle::DefaultStyle => ["n", "a", "r"][self.list_depth % 3],
                _ => "n",
            });
        }
        if tight {
            flags.push("packed");
        }
        let command = if attrs.is_some() {
            "enumerate"
        } else {
            "itemize"
        };
        let open = if flags.is_empty() {
            weavon_data::concat2("\\start", command)
        } else {
            weavon_data::concat5("\\start", command, "[", &(flags.join(",")), "]")
        };
        let extras = attrs.map_or_else(String::new, |attr| {
            let mut fields = Vec::new();
            if attr.start != 1 {
                fields.push(weavon_data::prefix_i64("start=", attr.start));
            }
            match attr.delim {
                ListNumberDelim::TwoParens => fields.extend(["left=(".into(), "stopper=)".into()]),
                ListNumberDelim::OneParen => fields.push("stopper=)".into()),
                ListNumberDelim::Period => fields.push("stopper=.".into()),
                ListNumberDelim::DefaultDelim => {}
            }
            if fields.is_empty() {
                String::new()
            } else {
                weavon_data::concat3("[", &(fields.join(",")), "]")
            }
        });
        self.list_depth += usize::from(attrs.is_some());
        let mut body = Doc::default();
        for item in items {
            body += pattern("\\item\n{}\n", [nest(2, chomp(self.blocks(item)))]);
        }
        self.list_depth -= usize::from(attrs.is_some());
        pattern(
            "{}\n{}\\stop{}\n\n",
            [text(open + &extras), body, text(command)],
        )
    }

    fn inlines(&mut self, items: &[Inline]) -> Doc {
        let mut out = Doc::default();
        for item in items {
            if self.text_limit_exceeded {
                break;
            }
            out += self.inline(item);
        }
        out
    }

    fn inline(&mut self, item: &Inline) -> Doc {
        match item {
            Inline::Str(value) => {
                let left = usize::try_from(self.text_budget).unwrap_or(usize::MAX);
                let Some(value) = TEXT.apply_within(value, left) else {
                    self.text_limit_exceeded = true;
                    return Doc::default();
                };
                self.text_budget -= value.len() as u64;
                text(value)
            }
            Inline::Space => space(),
            Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => cr(),
            Inline::SoftBreak => space(),
            Inline::LineBreak => text("\\crlf") + cr(),
            Inline::Emph(items) => styled("em", self.inlines(items)),
            Inline::Strong(items) => styled("bf", self.inlines(items)),
            Inline::SmallCaps(items) => styled("setsmallcaps", self.inlines(items)),
            Inline::Strikeout(items) => argument("overstrikes", self.inlines(items)),
            Inline::Underline(items) => argument("underbar", self.inlines(items)),
            Inline::Superscript(items) => argument("high", self.inlines(items)),
            Inline::Subscript(items) => argument("low", self.inlines(items)),
            Inline::Quoted(kind, items) => argument(
                if *kind == QuoteType::SingleQuote {
                    "quote"
                } else {
                    "quotation"
                },
                self.inlines(items),
            ),
            Inline::Cite(b) => {
                let (_, items) = &**b;
                self.inlines(items)
            }
            Inline::Span(b) => {
                let (attr, items) = &**b;
                let mut body = self.inlines(items);
                if let Some(dir) = attr.get("dir") {
                    body = styled(direction(dir), body);
                }
                if let Some(lang) = attr.get("lang") {
                    body = pattern("{\\language[{}]{}}", [text(lang_name(lang)), body]);
                }
                if !attr.id.is_empty() {
                    let id = text(reference(&attr.id));
                    body = pattern("\\reference[{}]{}{}", [id, text("{}"), body]);
                }
                body
            }
            Inline::Code(b) => {
                let (_, code) = &**b;
                if code.contains('}') || code.contains('{') {
                    if let Some(sep) = [
                        '"', '\'', '`', '(', ')', '-', '%', '+', '=', ',', '.', ':', ';',
                    ]
                    .into_iter()
                    .find(|&c| !code.contains(c))
                    {
                        nowrap(text(weavon_data::concat4(
                            "\\type",
                            (sep).encode_utf8(&mut [0; 4]),
                            code,
                            (sep).encode_utf8(&mut [0; 4]),
                        )))
                    } else {
                        let escaped = TYPE.apply(code);
                        nowrap(text(weavon_data::concat3(
                            "\\type[escape=yes]{",
                            &escaped,
                            "}",
                        )))
                    }
                } else {
                    nowrap(argument("type", literal(code)))
                }
            }
            Inline::Math(kind, math) => {
                if *kind == MathType::DisplayMath {
                    pattern("\n\\startformula {} \\stopformula\n", [literal(math)])
                } else {
                    nowrap(pattern("${}$", [literal(math)]))
                }
            }
            Inline::Note(blocks) => {
                let body = nest(2, chomp(self.blocks(blocks)));
                let mut has_code_block = false;
                weavon_ast::walk::query_blocks(blocks, |block| {
                    has_code_block |= matches!(block, Block::CodeBlock(..));
                });
                if has_code_block {
                    pattern(
                        "\\startbuffer {}\\stopbuffer\\footnote{\\getbuffer}",
                        [body],
                    )
                } else {
                    argument("footnote", body)
                }
            }
            Inline::Link(b) => {
                let (_, items, target) = &**b;
                let label = self.inlines(items);
                let url = URL.apply(&target.url);
                if !target.url.starts_with('#')
                    && label.render_limited(url.len()).as_deref() == Some(url.as_str())
                {
                    self.url_counter += 1;
                    return text(weavon_data::concat_slices(&[
                        "\\useURL[url",
                        &weavon_data::usize_str(self.url_counter),
                        "][",
                        &url,
                        "]\\from[url",
                        &weavon_data::usize_str(self.url_counter),
                        "]",
                    ]));
                }
                let dest = target.url.strip_prefix('#').map_or_else(
                    || weavon_data::concat3("url(", &url, ")"),
                    |id| reference(&TEXT.apply(id)),
                );
                argument("goto", label) + text(weavon_data::concat3("[", &dest, "]"))
            }
            Inline::Image(b) => {
                let (attr, _, target) = &**b;
                let dims: Vec<_> = ["width", "height"]
                    .into_iter()
                    .filter_map(|name| {
                        attr.get(name)
                            .and_then(|value| dimension(value, self.options.dpi))
                            .map(|value| weavon_data::concat3(name, "=", &value))
                    })
                    .collect();
                let suffix = if dims.is_empty() {
                    String::new()
                } else {
                    weavon_data::concat3("[", &(dims.join(",")), "]")
                };
                text(weavon_data::concat5(
                    "{\\externalfigure[",
                    &weavon_core::shared::image_file_name(&target.url),
                    "]",
                    &suffix,
                    "}",
                ))
            }
            Inline::RawInline(b)
                if b.0 == FormatId::Context
                    || b.0 == "tex"
                    || self.options.extensions.contains(Extension::RawTex)
                        && b.0 == FormatId::Latex =>
            {
                literal(&b.1)
            }
            Inline::RawInline(..) => Doc::default(),
        }
    }
}

static TEXT: Escapes = Escapes::new(concat!(
    "’'\n\u{a0}~\n{\\{\n}\\}\n[{[}\n]{]}\n#\\#\n$\\$\n",
    "%\\letterpercent{}\n\\\\letterbackslash{}\n~\\lettertilde{}\n",
    "—---\n–--\n…\\ldots{}\n|\\letterbar{}",
));

static CODE: Escapes = Escapes::new(concat!(
    "{\\letteropenbrace{}\n}\\letterclosebrace{}\n#\\letterhash{}\n$\\letterdollar{}\n",
    "_\\letterunderscore{}\n%\\letterpercent{}\n\\\\letterbackslash{}\n",
    "~\\lettertilde{}\n|\\letterbar{}",
));

static TYPE: Escapes =
    Escapes::new("{/BTEX\\letteropenbrace /ETEX\n}/BTEX\\letterclosebrace /ETEX");

static URL: Escapes = Escapes::new("%\\%\n#\\#");

static REFERENCE: Escapes = Escapes::new(
    "\"ux22\n#ux23\n%ux25\n(ux28\n)ux29\n,ux2c\n=ux3d\n[ux5b\n\\ux5c\n]ux5d\n{ux7b\n|ux7c\n}ux7d",
);

fn styled(name: &str, body: Doc) -> Doc {
    pattern("{\\{}{}{}}", [text(name), space(), body])
}

fn argument(name: &str, body: Doc) -> Doc {
    pattern("\\{}{{}}", [text(name), body])
}

fn lang_name(lang: &str) -> String {
    lang.to_ascii_lowercase()
}

fn direction(dir: &str) -> &'static str {
    if dir == "rtl" {
        "righttoleft"
    } else {
        "lefttoright"
    }
}

fn reference(id: &str) -> String {
    REFERENCE.apply(id)
}

pub(super) fn dimension(value: &str, dpi: i64) -> Option<String> {
    let (number, unit) = value.split_at(
        value
            .find(|c: char| c.is_ascii_alphabetic() || c == '%')
            .unwrap_or(value.len()),
    );
    let number: f64 = number.trim().parse().ok()?;
    let (number, unit) = weavon_ast::match_name! { unit,
        "%" => (number / 100.0, "\\textwidth"),
        "" | "px" => (number / dpi.max(1) as f64, "in"),
        "in" | "cm" | "mm" | "pt" | "pc" | "em" => (number, unit),
        "inch" => (number, "in"),
        _ => return None,
    };
    let decimal = format!("{number:.5}");
    Some(weavon_data::concat2(
        decimal.trim_end_matches('0').trim_end_matches('.'),
        unit,
    ))
}

fn highlighting_commands(theme: &weavon_highlight::Style) -> String {
    let mut out = String::new();
    if let Some(color) = theme.background_color {
        let _ = writeln!(
            out,
            "\\definecolor[shadecolor][x={:02x}{:02x}{:02x}]",
            color.r, color.g, color.b
        );
    }
    out.push_str(concat!(
        "\\defineframedtext [shaded]\n  [backgroundcolor=shadecolor,\n",
        "   background=color,\n   frame=off,\n   offset=0pt,\n   width=local]\n",
        "\\definetyping [highlighting]\n  [escape=yes,\n   before={\\startshaded},\n   after={\\stopshaded}]\n",
        "\\definetype [highlight]\n  [escape=yes]\n",
    ));
    let mut tokens = weavon_highlight::TokenType::ALL;
    tokens.sort_cold_fn(|a, b| a.name().cmp(b.name()));
    for token in tokens {
        let style = theme.token_styles.get(&token).copied().unwrap_or_default();
        let mut body = String::new();
        if style.bold {
            body.push_str("\\bf ");
        }
        if style.italic {
            body.push_str("\\em ");
        }
        body.push_str("#1");
        if let Some(color) = style.color {
            let [r, g, b] = [color.r, color.g, color.b].map(|part| f64::from(part) / 255.0);
            body = format!("\\colored[r={r:.2},g={g:.2},b={b:.2}]{{{body}}}");
        }
        weavon_data::push_slices(
            &mut out,
            &["\\define[1]\\", token.name(), "Tok{", &body, "}\n"],
        );
    }
    out.trim_end_matches('\n').into()
}

fn section(block: &Block) -> Option<(i64, &Attr, &[Inline], &[Block])> {
    let Block::Div(b) = block else { return None };
    let (attr, blocks) = &**b;
    if attr.classes.first().is_some_and(|class| class == "section")
        && let Some((Block::Header(b), rest)) = blocks.split_first()
    {
        let (level, _, title) = &**b;
        return Some((*level, attr, title, rest));
    }
    None
}

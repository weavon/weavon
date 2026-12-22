use weavon_core::shared::IntoText as _;

mod depth;
mod highlight;
mod inline;
mod table;
mod uri;

use crate::CrateResult as Result;
use inline::{Breaks, Font};
use weavon_ast::walk::{query_blocks, query_inlines};
use weavon_ast::{
    Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MetaValue, Pandoc,
};
use weavon_core::shared::meta_context::check_variable_depth;
use weavon_core::shared::{blocks_to_inlines, stringify, stringify_meta};
use weavon_core::{Context, WrapOption, WriterOptions};
use weavon_layout::{Doc, Parts, Stream, chomp, literal, nowrap};
use weavon_templates::{Context as Vars, Val};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Format {
    Man,
    Ms,
}

impl Format {
    fn name(self) -> &'static str {
        match self {
            Self::Man => "man",
            Self::Ms => "ms",
        }
    }
}

pub(crate) fn write(
    format: Format,
    doc: &Pandoc,
    options: &WriterOptions,
    ctx: &mut Context,
) -> Result<String> {
    let output_limit = usize::try_from(ctx.limits.max_output_size).unwrap_or(usize::MAX);
    let mut renderer = Renderer {
        format,
        options,
        pdf: format == Format::Ms && options.variables.get("pdf-engine").is_some(),
        notes: Vec::new(),
        waiting_notes: Vec::new(),
        table: false,
        highlighting: false,
        small_caps: false,
        syntax: None,
        inline_math: false,
        first_para: true,
        font: Font::ROMAN,
        heading_font: Font::ROMAN,
        breaks: Breaks::Sentences,
        sentence_end: false,
        level: 0,
        cells: ctx.limits.max_table_cells,
        cell_bytes_left: output_limit,
        limit: ctx.limits.max_nesting_depth,
        ctx,
    };
    let width = renderer.width();
    let title: &[Inline] = match doc.meta.get("title") {
        Some(MetaValue::MetaString(text)) => &[Inline::Str(text.clone())],
        Some(MetaValue::MetaInlines(text)) => text.as_slice(),
        Some(MetaValue::MetaBlocks(blocks)) => match blocks.as_slice() {
            [Block::Plain(text) | Block::Para(text)] => text.as_slice(),
            _ => &[],
        },
        _ => &[],
    };
    // The notes of the title are the first notes, also without a template.
    let title_doc = chomp(renderer.text(title, Breaks::Lines)?);
    let Some(template) = &options.template else {
        let mut out = Stream::limited(width, output_limit).with_stop(renderer.ctx.layout_stop());
        renderer.document(&doc.blocks, &mut out)?;
        let text = out.finish_limited();
        renderer.ctx.check_deadline()?;
        return text.ok_or_else(too_long);
    };
    let mut vars = renderer.metadata(doc, title, title_doc)?;
    let mut body = Doc::default();
    if renderer.needs_complete_body(&doc.blocks) {
        renderer.document(&doc.blocks, &mut body)?;
        renderer.add_variables(&mut vars);
    } else {
        renderer.add_variables(&mut vars);
        if let Some(mut parts) = renderer.ctx.template_body(template, &mut vars, width) {
            renderer.document(&doc.blocks, &mut parts)?;
            if let Some(text) = renderer.ctx.finish_template_body(parts)? {
                return Ok(text);
            }
        } else {
            renderer.document(&doc.blocks, &mut body)?;
        }
    }
    vars.insert("body", Val::Simple(body));
    (renderer.ctx)
        .render_template_owned(template, vars, width)
        .map_err(Into::into)
}

struct Renderer<'a> {
    format: Format,
    options: &'a WriterOptions,
    ctx: &'a mut Context,
    pdf: bool,
    notes: Vec<Vec<Block>>,
    waiting_notes: Vec<Vec<Block>>,
    table: bool,
    highlighting: bool,
    small_caps: bool,
    syntax: Option<weavon_highlight::Registry>,
    inline_math: bool,
    first_para: bool,
    font: Font,
    heading_font: Font,
    breaks: Breaks,
    sentence_end: bool,
    level: usize,
    cells: usize,
    cell_bytes_left: usize,
    limit: usize,
}

impl Renderer<'_> {
    fn document(&mut self, blocks: &[Block], out: &mut dyn Parts) -> Result<()> {
        self.blocks(blocks, out)?;
        for index in 0..self.notes.len() {
            if index == 0 {
                out.push_below(literal(".SH NOTES"));
            }
            let number = weavon_data::wrap_u64(".SS [", index as u64 + 1, "]");
            out.push_below(literal(number));
            let note = std::mem::take(&mut self.notes[index]);
            self.blocks(&note, out)?;
        }
        Ok(())
    }

    fn enter(&mut self) -> Result<()> {
        self.ctx.check_deadline()?;
        self.level += 1;
        if self.level > self.limit.saturating_add(1) {
            return Err(too_deep());
        }
        Ok(())
    }

    fn blocks(&mut self, blocks: &[Block], out: &mut dyn Parts) -> Result<()> {
        let mut after_header = false;
        for block in blocks {
            out.push_below(self.block(block, after_header)?);
            after_header = matches!(block, Block::Header(_));
        }
        Ok(())
    }

    fn block_doc(&mut self, blocks: &[Block]) -> Result<Doc> {
        let mut out = Doc::default();
        self.blocks(blocks, &mut out)?;
        Ok(out)
    }

    fn bare_block(&mut self, block: &Block) -> Result<Doc> {
        match block {
            Block::Para(text) => self.text(text, Breaks::Sentences),
            _ => self.block(block, false),
        }
    }

    fn block(&mut self, block: &Block, after_header: bool) -> Result<Doc> {
        self.enter()?;
        let man = self.format == Format::Man;
        let doc = match block {
            Block::Plain(text) => self.text(text, Breaks::Sentences)?,
            Block::Para(text) => {
                let request = if std::mem::replace(&mut self.first_para, false) && !man {
                    ".LP"
                } else if after_header && man {
                    ""
                } else {
                    ".PP"
                };
                literal(request).above(self.text(text, Breaks::Sentences)?)
            }
            Block::Header(b) => self.header(b)?,
            Block::CodeBlock(b) => {
                self.first_para = true;
                self.code_block(&b.0, &b.1)
            }
            Block::RawBlock(b) if b.0 == self.format.name() => literal(&*b.1),
            Block::RawBlock(_) => Doc::default(),
            Block::BlockQuote(blocks) => {
                let (start, end) = if man { (".RS", ".RE") } else { (".QS", ".QE") };
                self.first_para = true;
                let body = self.block_doc(blocks)?;
                self.first_para = true;
                enclosed(literal(start), body, end)
            }
            Block::BulletList(items) => {
                let mut out = Doc::default();
                for item in items {
                    out.push_below(self.list_item(item, None, if man { 2 } else { 3 })?);
                }
                self.first_para = true;
                out
            }
            Block::OrderedList(b) => {
                let (attributes, items) = &**b;
                let markers = (0..items.len())
                    .map(|index| marker(*attributes, index))
                    .collect::<Vec<_>>();
                let width = markers.iter().map(String::len).max().unwrap_or(0);
                let edge = usize::from(!man);
                let mut out = Doc::default();
                for (marker, item) in markers.iter().zip(items) {
                    let tag = format!("\"{marker:>0$}\"", width + edge);
                    out.push_below(self.list_item(item, Some(&tag), width + 1 + edge)?);
                }
                self.first_para = true;
                out
            }
            Block::DefinitionList(items) => self.definition_list(items)?,
            Block::HorizontalRule => {
                self.first_para = false;
                literal(if man {
                    ".PP\n   *   *   *   *   *"
                } else {
                    ".HLINE"
                })
            }
            Block::LineBlock(_) => {
                self.first_para = false;
                let text = self.flattened(std::slice::from_ref(block))?;
                literal(if man { ".PP" } else { ".LP" }).above(self.text(&text, Breaks::Sentences)?)
            }
            Block::Div(b) => {
                let (attr, blocks) = &**b;
                if man {
                    self.block_doc(blocks)?
                } else if attr.has_class("csl-bib-body") {
                    literal(csl_macros(attr)).above(self.block_doc(blocks)?)
                } else if attr.has_class("csl-entry") {
                    self.csl_entry(blocks)?
                } else {
                    self.first_para = true;
                    let body = self.block_doc(blocks)?;
                    self.first_para = true;
                    self.anchor(&attr.id).above(body)
                }
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                self.first_para = true;
                let image = match blocks.as_slice() {
                    [Block::Plain(text)] if !man => match text.as_slice() {
                        [Inline::Image(image)] => Some(image),
                        _ => None,
                    },
                    _ => None,
                };
                let body = if let Some(image) = image {
                    let caption = self.anchor(&attr.id).above(self.block_doc(&caption.long)?);
                    let lines = caption.render(None).split('\n').count();
                    literal(weavon_data::concat2("\\\" .IMAGE ", &self.picture(image)))
                        .above(literal(weavon_data::prefix_u64(".ce ", lines as u64)))
                        .above(caption)
                        .above(literal(".sp 1"))
                } else if man {
                    self.block_doc(blocks)?
                        .above(self.block_doc(&caption.long)?)
                } else {
                    self.block_doc(blocks)?
                };
                self.first_para = true;
                body
            }
            Block::Table(table) => {
                let table = self.write_table(table)?;
                self.first_para = true;
                table
            }
        };
        self.level -= 1;
        Ok(doc)
    }

    fn flattened(&self, blocks: &[Block]) -> Result<Vec<Inline>> {
        self.check_nesting(blocks)?;
        blocks_to_inlines(blocks, self.limit.saturating_add(1)).ok_or_else(too_deep)
    }

    fn csl_entry(&mut self, blocks: &[Block]) -> Result<Doc> {
        let mut out = literal(".CSLENTRY");
        for block in blocks {
            let Block::Para(text) = block else {
                out.push_below(self.block(block, false)?);
                continue;
            };
            let (request, text) = match text.as_slice() {
                [Inline::Span(label), rest @ ..]
                    if label.0.has_class("csl-left-margin")
                        && matches!(rest, [Inline::Span(body), ..]
                            if body.0.has_class("csl-right-inline")) =>
                {
                    let label = nowrap(self.text(&label.1, Breaks::Lines)?);
                    (literal(".IP \"") + label + literal("\" 5"), rest)
                }
                text => (literal(".CSLP"), text),
            };
            out.push_below(request);
            out.push_below(self.text(text, Breaks::Lines)?);
        }
        Ok(out)
    }

    fn anchor(&self, id: &str) -> Doc {
        if !self.pdf || id.is_empty() {
            return Doc::default();
        }
        literal(weavon_data::concat4(
            ".pdfhref M \"",
            &self.options.identifier_prefix,
            &self.escape(id),
            "\"",
        ))
    }

    fn header(&mut self, heading: &(i64, Attr, Vec<Inline>)) -> Result<Doc> {
        let (n, attr, text) = heading;
        if self.format == Format::Man {
            let title = nowrap(self.text(text, Breaks::Lines)?);
            return Ok(literal(if *n == 1 { ".SH " } else { ".SS " }) + title);
        }
        self.first_para = true;
        self.heading_font = Font::BOLD;
        let title = self.text(text, Breaks::None)?;
        self.heading_font = Font::ROMAN;
        self.first_para = true;
        let request =
            if self.options.number_sections && !attr.classes.iter().any(|c| c == "unnumbered") {
                ".NH "
            } else {
                ".SH "
            };
        let number = weavon_data::i64_str(*n);
        let mut out = literal(weavon_data::concat2(request, &number)).above(title);
        if self.pdf {
            out.push_below(literal(weavon_data::concat5(
                ".pdfhref O ",
                &number,
                " \"",
                &self.escape(&stringify(text)),
                "\"",
            )));
            out.push_below(self.anchor(&attr.id));
        }
        Ok(out)
    }

    fn definition_list(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)]) -> Result<Doc> {
        let mut out = Doc::default();
        for (term, definitions) in items {
            if self.format == Format::Man {
                out.push_below(literal(".TP"));
                out.push_below(nowrap(self.text(term, Breaks::Lines)?));
                let mut blocks = definitions.iter().flatten();
                if let Some(first) = blocks.next() {
                    out.push_below(self.bare_block(first)?);
                }
                let mut rest = Doc::default();
                let mut any = false;
                for block in blocks {
                    any = true;
                    rest.push_below(self.block(block, false)?);
                }
                if any {
                    out.push_below(enclosed(literal(".RS"), rest, ".RE"));
                }
                continue;
            }
            let bold = self.switch(Font::BOLD);
            let term = nowrap(self.text(term, Breaks::None)?);
            let term = bold + term + self.switch(Font::BOLD);
            out.push_below(literal(".IP \"") + term + literal("\" 3"));
            for definition in definitions {
                let (first, rest) = definition.split_at(definition.len().min(1));
                let rest = self.block_doc(rest)?;
                for block in first {
                    out.push_below(self.bare_block(block)?);
                }
                out.push_below(enclosed(literal(".RS 3"), rest, ".RE"));
            }
        }
        self.first_para = true;
        Ok(out)
    }

    fn list_item(&mut self, item: &[Block], tag: Option<&str>, indent: usize) -> Result<Doc> {
        let Some((first, rest)) = item.split_first() else {
            return Ok(Doc::default());
        };
        let indent_text = weavon_data::usize_str(indent);
        let paragraph = tag.is_some() || matches!(first, Block::Para(_) | Block::Plain(_));
        let head = self.bare_block(first)?;
        let tail = self.block_doc(rest)?;
        if !paragraph {
            let start = weavon_data::concat2("\\(bu .RS ", &indent_text);
            return Ok(enclosed(literal(start), head.above(tail), ".RE"));
        }
        let mut out = literal(weavon_data::concat4(
            ".IP ",
            tag.unwrap_or("\\(bu"),
            " ",
            &indent_text,
        ))
        .above(head);
        if !rest.is_empty() {
            let start = if tag.is_some() && self.format == Format::Man {
                ".RS 4".to_owned()
            } else {
                weavon_data::concat2(".RS ", &indent_text)
            };
            out.push_below(enclosed(literal(start), tail, ".RE"));
        }
        Ok(out)
    }

    fn width(&self) -> Option<usize> {
        (self.options.wrap_text == WrapOption::WrapAuto)
            .then(|| usize::try_from(self.options.columns).unwrap_or(0))
    }

    fn metadata(&mut self, doc: &Pandoc, title: &[Inline], title_doc: Doc) -> Result<Vars> {
        check_variable_depth(&self.options.variables, self.limit)?;
        let mut vars = Vars::new();
        let man = self.format == Format::Man;
        if man {
            man_title(&title_doc.render(None), &mut vars);
        } else {
            let author = doc
                .meta
                .get("author")
                .map_or_else(String::new, |val| match val {
                    MetaValue::MetaList(authors) => authors
                        .iter()
                        .map(stringify_meta)
                        .collect::<Vec<_>>()
                        .join("; "),
                    val => (stringify_meta(val)).into_string(),
                });
            vars.insert("title-meta", Val::text(self.escape(&stringify(title))));
            vars.insert("author-meta", Val::text(self.escape(&author)));
            vars.insert("hyphenate", Val::Bool(true));
            vars.insert("toc", Val::Bool(self.options.table_of_contents));
        }
        for (key, value) in &doc.meta.0 {
            if !man || key != "title" {
                vars.insert(key.as_str(), self.meta(value)?);
            }
        }
        if !man {
            vars.insert("title", Val::Simple(title_doc));
        }
        Ok(vars)
    }

    fn needs_complete_body(&self, blocks: &Vec<Block>) -> bool {
        let man = self.format == Format::Man;
        self.notes.iter().chain([blocks]).any(|blocks| {
            if self.check_nesting(blocks).is_err() {
                return true;
            }
            let mut found = false;
            query_blocks(blocks, |block| {
                found |= match block {
                    Block::Table(_) => man,
                    Block::CodeBlock(_) => !man,
                    _ => false,
                };
            });
            if !man {
                query_inlines(blocks, |inline| {
                    found |= matches!(inline, Inline::Code(_) | Inline::Math(..));
                });
            }
            found
        })
    }

    fn add_variables(&self, vars: &mut Vars) {
        if self.format == Format::Man {
            vars.insert("has-tables", Val::Bool(self.table));
        } else {
            vars.insert("has-inline-math", Val::Bool(self.inline_math));
            if self.highlighting
                && let Some(macros) = self.highlighting_macros()
            {
                vars.insert("highlighting-macros", Val::text(macros));
            }
        }
        vars.0.extend(self.options.variables.0.clone());
        vars.0.remove("body");
    }

    fn meta(&mut self, value: &MetaValue) -> Result<Val> {
        self.enter()?;
        let value = match value {
            MetaValue::MetaBool(value) => Val::Bool(*value),
            MetaValue::MetaString(value) => {
                Val::Simple(chomp(self.text(&words(value), Breaks::Lines)?))
            }
            MetaValue::MetaInlines(value) => Val::Simple(chomp(self.text(value, Breaks::Lines)?)),
            MetaValue::MetaBlocks(value) => Val::Simple(self.block_doc(value)?),
            MetaValue::MetaList(value) => {
                let mut out = Vec::with_capacity(value.len());
                for item in value {
                    out.push(self.meta(item)?);
                }
                Val::List(out)
            }
            MetaValue::MetaMap(value) => {
                let mut out = Vars::new();
                for (key, item) in value {
                    out.0.insert(key.to_string(), self.meta(item)?);
                }
                Val::Map(out)
            }
        };
        self.level -= 1;
        Ok(value)
    }
}

fn man_title(title: &str, vars: &mut Vars) {
    let (page, rest) = title.split_once(' ').unwrap_or((title, ""));
    let page = page.strip_suffix(')').and_then(|page| page.split_once('('));
    let Some((name, section)) = page else {
        vars.insert("title", Val::text(title));
        return;
    };
    let mut parts = rest.split('|');
    let footer = parts.next().unwrap_or_default();
    vars.insert("title", Val::text(name));
    vars.insert("section", Val::text(section));
    vars.insert("footer", Val::text(footer.trim()));
    vars.insert("header", Val::text(parts.collect::<String>().trim()));
}

fn words(text: &str) -> Vec<Inline> {
    let is_space = |ch: char| matches!(ch, ' ' | '\t' | '\n' | '\r');
    let mut words = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let space = is_space(first);
        let end = rest.find(|ch| is_space(ch) != space).unwrap_or(rest.len());
        let (run, tail) = rest.split_at(end);
        words.push(match (space, run.contains('\n')) {
            (false, _) => Inline::Str(run.into_text()),
            (true, true) => Inline::SoftBreak,
            (true, false) => Inline::Space,
        });
        rest = tail;
    }
    words
}

fn too_deep() -> crate::BoxError {
    crate::app_err("The roff nesting depth exceeds the writer limit.").into()
}

fn too_long() -> crate::BoxError {
    crate::app_err("The roff document exceeds the output limit.").into()
}

fn enclosed(start: Doc, body: Doc, end: &'static str) -> Doc {
    start.above(body).above(literal(end))
}

fn marker(
    ListAttributes {
        start,
        style,
        delim,
    }: ListAttributes,
    index: usize,
) -> String {
    use ListNumberStyle::{LowerAlpha, LowerRoman, UpperAlpha, UpperRoman};
    let index = i64::try_from(index).unwrap_or(i64::MAX);
    let number = start.saturating_add(index);
    let mut text = match style {
        LowerAlpha | UpperAlpha => {
            let letter = (start.saturating_sub(1).max(0) % 26 + index % 26) % 26;
            char::from(b'a' + letter as u8).to_string()
        }
        LowerRoman | UpperRoman if (0..4000).contains(&number) => {
            let mut n = number;
            let mut roman = String::new();
            for (value, digit) in [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ] {
                while n >= value {
                    roman.push_str(digit);
                    n -= value;
                }
            }
            roman
        }
        LowerRoman | UpperRoman => "?".to_owned(),
        _ => number.to_string(),
    };
    if matches!(style, UpperAlpha | UpperRoman) {
        text.make_ascii_uppercase();
    }
    match delim {
        ListNumberDelim::TwoParens => weavon_data::concat3("(", &text, ")"),
        ListNumberDelim::OneParen => weavon_data::concat2(&text, ")"),
        _ => weavon_data::concat2(&text, "."),
    }
}

fn csl_macros(attr: &Attr) -> String {
    let spaced = attr
        .get("entry-spacing")
        .and_then(weavon_data::parse_i64)
        .is_some_and(|n| n > 0);
    weavon_data::concat5(
        ".nr PI 3n\n.de CSLENTRY\n",
        if spaced { ".sp\n" } else { "" },
        "..\n.de CSLP\n",
        if attr.has_class("hanging-indent") {
            ".XP"
        } else {
            ".LP"
        },
        "\n..",
    )
}

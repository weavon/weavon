use weavon_core::shared::IntoText as _;

macro_rules! below {
    ($r:expr, $start:expr, $body:expr) => {{
        let _deferred = $r.begin_below($start);
        let _res = $body;
        $r.end_below(_deferred);
        _res
    }};
}

macro_rules! recorded {
    ($r:expr, $body:expr) => {{
        $r.out.begin();
        $r.in_line = false;
        let _res: Result<()> = $body;
        $r.in_line = false;
        let _tape = $r.out.end();
        _res.map(|()| _tape)
    }};
}

macro_rules! value_doc {
    ($r:expr, $body:expr) => {{ recorded!($r, $body).map(|tape| $r.finish_value_doc(tape)) }};
}

mod depth;
pub(crate) mod glyphs;
mod highlight;
mod inline;
mod table;
mod uri;

use crate::CrateResult as Result;
use inline::{Breaks, Font, InlineContext};
use weavon_ast::{
    Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MetaValue, Pandoc,
};
use weavon_core::shared::meta_context::check_variable_depth;
use weavon_core::shared::{blocks_to_inlines, stringify, stringify_meta};
use weavon_core::{Context, WrapOption, WriterOptions};
use weavon_layout::{Doc, Mark, Sink, Tape, chomp, doc_to_tape, tape_to_doc};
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
        inline_context: InlineContext::Normal,
        breaks: Breaks::Sentences,
        sentence_end: false,
        level: 0,
        cells: ctx.limits.max_table_cells,
        cell_bytes_left: output_limit,
        limit: ctx.limits.max_nesting_depth,
        out: Sink::recorder(),
        nowrap: false,
        in_line: false,
        scratch: String::new(),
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
    let title_doc = value_doc!(renderer, renderer.text(title, Breaks::Lines))?;
    let Some(template) = &options.template else {
        renderer.out = Sink::with_stop(width, output_limit, renderer.ctx.layout_stop());
        renderer.document(&doc.blocks)?;
        let text = renderer.out.finish();
        renderer.ctx.check_deadline()?;
        return text.ok_or_else(too_long);
    };
    let mut vars = renderer.metadata(doc, title, title_doc)?;
    renderer.out = Sink::recorder();
    renderer.document(&doc.blocks)?;
    renderer.add_variables(&mut vars);
    let body = renderer.out.into_tape();
    (renderer.ctx)
        .render_template_body(template, vars, body, width)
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
    inline_context: InlineContext,
    breaks: Breaks,
    sentence_end: bool,
    level: usize,
    cells: usize,
    cell_bytes_left: usize,
    limit: usize,
    out: Sink,
    nowrap: bool,
    /// `false` when the next text can come at the start of a line.
    in_line: bool,
    scratch: String,
}

impl Renderer<'_> {
    fn document(&mut self, blocks: &[Block]) -> Result<()> {
        let start = self.out.mark();
        self.blocks(blocks, start)?;
        for index in 0..self.notes.len() {
            if index == 0 {
                self.line(start, ".SH NOTES");
            }
            self.line(
                start,
                &weavon_data::wrap_u64(".SS [", index as u64 + 1, "]"),
            );
            let note = std::mem::take(&mut self.notes[index]);
            self.blocks(&note, start)?;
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

    #[inline(never)]
    fn put(&mut self, text: &str) {
        if !text.is_empty() {
            self.out.text(text);
            self.in_line = !text.ends_with('\n');
        }
    }

    fn cr(&mut self) {
        self.out.cr();
        self.in_line = false;
    }

    fn space(&mut self) {
        if self.nowrap {
            self.put(" ");
        } else {
            self.out.space();
            self.in_line = false;
        }
    }

    fn at_line_start(&mut self, text: &str) {
        if !self.in_line {
            self.out.after_break(text);
        }
    }

    #[inline(never)]
    fn line(&mut self, start: Mark, text: &str) {
        if !text.is_empty() {
            if self.out.wrote_since(start) {
                self.cr();
            }
            self.put(text);
        }
    }

    fn unwrapped(&mut self, text: &[Inline], breaks: Breaks) -> Result<()> {
        let outer = std::mem::replace(&mut self.nowrap, true);
        self.text(text, breaks)?;
        self.nowrap = outer;
        Ok(())
    }

    #[inline(never)]
    fn begin_below(&mut self, start: Mark) -> Option<weavon_layout::sink::DeferredCr> {
        let deferred = self.out.wrote_since(start).then(|| self.out.defer_cr());
        self.in_line &= deferred.is_none();
        deferred
    }

    #[inline(never)]
    fn end_below(&mut self, deferred: Option<weavon_layout::sink::DeferredCr>) {
        if let Some(deferred) = deferred {
            self.out.end_deferred_cr(deferred);
        }
    }

    #[inline(never)]
    fn finish_value_doc(&mut self, tape: Tape) -> Doc {
        let doc = chomp(tape_to_doc(&tape));
        self.out.recycle(tape);
        doc
    }

    fn blocks(&mut self, blocks: &[Block], start: Mark) -> Result<()> {
        let mut after_header = false;
        for block in blocks {
            below!(self, start, self.block(block, after_header))?;
            after_header = matches!(block, Block::Header(_));
        }
        Ok(())
    }

    fn bare_block(&mut self, block: &Block) -> Result<()> {
        match block {
            Block::Para(text) => self.text(text, Breaks::Sentences),
            _ => self.block(block, false),
        }
    }

    fn block(&mut self, block: &Block, after_header: bool) -> Result<()> {
        self.enter()?;
        let man = self.format == Format::Man;
        let start = self.out.mark();
        match block {
            Block::Plain(text) => self.text(text, Breaks::Sentences)?,
            Block::Para(text) => {
                let request = if std::mem::replace(&mut self.first_para, false) && !man {
                    ".LP"
                } else if after_header && man {
                    ""
                } else {
                    ".PP"
                };
                self.put(request);
                below!(self, start, self.text(text, Breaks::Sentences))?;
            }
            Block::Header(b) => self.header(b)?,
            Block::CodeBlock(b) => {
                self.first_para = true;
                self.code_block(&b.0, &b.1);
            }
            Block::RawBlock(b) if b.0 == self.format.name() => self.put(&b.1),
            Block::RawBlock(_) => {}
            Block::BlockQuote(blocks) => {
                let (open, close) = if man { (".RS", ".RE") } else { (".QS", ".QE") };
                self.first_para = true;
                self.put(open);
                self.blocks(blocks, start)?;
                self.first_para = true;
                self.line(start, close);
            }
            Block::BulletList(items) => {
                for item in items {
                    self.list_item(item, None, if man { 2 } else { 3 }, start)?;
                }
                self.first_para = true;
            }
            Block::OrderedList(b) => {
                let (attributes, items) = &**b;
                let markers = (0..items.len())
                    .map(|index| marker(*attributes, index))
                    .collect::<Vec<_>>();
                let width = markers.iter().map(String::len).max().unwrap_or(0);
                let edge = usize::from(!man);
                for (marker, item) in markers.iter().zip(items) {
                    let target = width + edge;
                    let mut tag = String::with_capacity(target.max(marker.len()) + 2);
                    tag.push('"');
                    for _ in marker.len()..target {
                        tag.push(' ');
                    }
                    tag.push_str(marker);
                    tag.push('"');
                    self.list_item(item, Some(&tag), width + 1 + edge, start)?;
                }
                self.first_para = true;
            }
            Block::DefinitionList(items) => self.definition_list(items)?,
            Block::HorizontalRule => {
                self.first_para = false;
                self.put(if man {
                    ".PP\n   *   *   *   *   *"
                } else {
                    ".HLINE"
                });
            }
            Block::LineBlock(_) => {
                self.first_para = false;
                let text = self.flattened(std::slice::from_ref(block))?;
                self.put(if man { ".PP" } else { ".LP" });
                below!(self, start, self.text(&text, Breaks::Sentences))?;
            }
            Block::Div(b) => {
                let (attr, blocks) = &**b;
                if man {
                    self.blocks(blocks, start)?;
                } else if attr.has_class("csl-bib-body") {
                    self.put(&csl_macros(attr));
                    self.blocks(blocks, start)?;
                } else if attr.has_class("csl-entry") {
                    self.csl_entry(blocks)?;
                } else {
                    self.first_para = true;
                    self.put(&self.anchor(&attr.id));
                    self.blocks(blocks, start)?;
                    self.first_para = true;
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
                if let Some(image) = image {
                    // The line count comes from the caption with breakable spaces.
                    let nowrap = std::mem::replace(&mut self.nowrap, false);
                    let mut caption = recorded!(self, {
                        let start = self.out.mark();
                        self.put(&self.anchor(&attr.id));
                        self.blocks(&caption.long, start)
                    })?;
                    self.nowrap = nowrap;
                    let lines = caption.height() as u64;
                    if nowrap {
                        let unwrapped = weavon_layout::nowrap(tape_to_doc(&caption));
                        caption = doc_to_tape(&unwrapped).unwrap_or(caption);
                    }
                    self.put(&weavon_data::concat2("\\\" .IMAGE ", &self.picture(image)));
                    self.line(start, &weavon_data::prefix_u64(".ce ", lines));
                    self.tape_below(start, caption)?;
                    self.line(start, ".sp 1");
                } else {
                    self.blocks(blocks, start)?;
                    if man {
                        self.blocks(&caption.long, start)?;
                    }
                }
                self.first_para = true;
            }
            Block::Table(table) => {
                self.write_table(table)?;
                self.first_para = true;
            }
        }
        self.level -= 1;
        Ok(())
    }

    fn tape_below(&mut self, start: Mark, tape: Tape) -> Result<()> {
        below!(self, start, {
            self.out.append(&tape);
            self.out.recycle(tape);
            self.in_line = false;
            Ok(())
        })
    }

    fn flattened(&self, blocks: &[Block]) -> Result<Vec<Inline>> {
        self.check_nesting(blocks)?;
        blocks_to_inlines(blocks, self.limit.saturating_add(1)).ok_or_else(too_deep)
    }

    fn csl_entry(&mut self, blocks: &[Block]) -> Result<()> {
        let start = self.out.mark();
        self.put(".CSLENTRY");
        for block in blocks {
            let Block::Para(text) = block else {
                below!(self, start, self.block(block, false))?;
                continue;
            };
            let text = match text.as_slice() {
                [Inline::Span(label), rest @ ..]
                    if label.0.has_class("csl-left-margin")
                        && matches!(rest, [Inline::Span(body), ..]
                            if body.0.has_class("csl-right-inline")) =>
                {
                    self.line(start, ".IP \"");
                    self.unwrapped(&label.1, Breaks::Lines)?;
                    self.put("\" 5");
                    rest
                }
                text => {
                    self.line(start, ".CSLP");
                    text
                }
            };
            below!(self, start, self.text(text, Breaks::Lines))?;
        }
        Ok(())
    }

    fn anchor(&self, id: &str) -> String {
        if !self.pdf || id.is_empty() {
            return String::new();
        }
        weavon_data::concat4(
            ".pdfhref M \"",
            &self.options.identifier_prefix,
            &self.escape(id),
            "\"",
        )
    }

    fn header(&mut self, heading: &(i64, Attr, Vec<Inline>)) -> Result<()> {
        let (n, attr, text) = heading;
        if self.format == Format::Man {
            let stripped = inline::strip_man_macros(text, self.limit)?;
            self.put(if *n == 1 { ".SH " } else { ".SS " });
            self.heading_font = Font::BOLD;
            let result = self.unwrapped(&stripped, Breaks::None);
            self.heading_font = Font::ROMAN;
            return result;
        }
        let start = self.out.mark();
        let numbered =
            self.options.number_sections && !attr.classes.iter().any(|c| c == "unnumbered");
        let request = if numbered { ".NH " } else { ".SH " };
        let number = weavon_data::i64_str(*n);
        self.put(&weavon_data::concat2(request, &number));
        self.first_para = true;
        self.heading_font = Font::BOLD;
        below!(self, start, self.text(text, Breaks::None))?;
        self.heading_font = Font::ROMAN;
        self.first_para = true;
        if self.pdf {
            let bookmark = self.pdf_bookmark_text(text, numbered);
            let title = weavon_data::concat5(".pdfhref O ", &number, " \"", &bookmark, "\"");
            self.line(start, &title);
            self.line(start, &self.anchor(&attr.id));
            if self.options.table_of_contents && *n <= self.options.toc_depth {
                self.heading_font = Font::BOLD;
                let outer_ctx = std::mem::replace(&mut self.inline_context, InlineContext::Toc);
                let toc_tape = recorded!(self, self.unwrapped(text, Breaks::None))?;
                self.inline_context = outer_ctx;
                self.heading_font = Font::ROMAN;
                let tabs = "\t".repeat(usize::try_from((*n).max(0)).unwrap_or(0));
                let num_prefix = if numbered { "\\*[SN]\\~\\~" } else { "" };
                self.line(start, ".XS");
                self.line(
                    start,
                    &weavon_data::concat5(
                        ".pdfhref L -D \"",
                        &self.options.identifier_prefix,
                        &self.escape(&attr.id),
                        "\" \\\n -- \"",
                        &weavon_data::concat2(&tabs, num_prefix),
                    ),
                );
                self.out.append(&toc_tape);
                self.out.recycle(toc_tape);
                self.put("\"");
                self.line(start, ".XE");
            }
        }
        Ok(())
    }

    fn pdf_bookmark_text(&self, text: &[Inline], numbered: bool) -> String {
        let plain = bookmark_stringify(text, self.limit);
        let is_pdfroff = self
            .options
            .variables
            .get("pdf-engine")
            .and_then(|v| match v {
                Val::Simple(doc) => Some(doc.render(None)),
                _ => None,
            })
            .is_some_and(|engine| engine == "pdfroff");
        let encoded = if is_pdfroff
            && plain
                .chars()
                .any(|c| !c.is_ascii() || matches!(c, '"' | '\\'))
        {
            encode_pdf_utf16be(&plain)
        } else {
            plain
        };
        if numbered {
            weavon_data::concat2("\\*[SN]  ", &encoded)
        } else {
            encoded
        }
    }

    fn definition_list(&mut self, items: &[(Vec<Inline>, Vec<Vec<Block>>)]) -> Result<()> {
        let start = self.out.mark();
        for (term, definitions) in items {
            if self.format == Format::Man {
                let stripped = inline::strip_man_macros(term, self.limit)?;
                self.line(start, ".TP");
                below!(self, start, self.unwrapped(&stripped, Breaks::None))?;
                let mut blocks = definitions.iter().flatten().peekable();
                if let Some(first) = blocks.next() {
                    below!(self, start, self.bare_block(first))?;
                }
                if blocks.peek().is_some() {
                    self.line(start, ".RS");
                    for block in blocks {
                        below!(self, start, self.block(block, false))?;
                    }
                    self.line(start, ".RE");
                }
                continue;
            }
            let (cleaned_term, term_notes) = inline::extract_ms_term_notes(term, self.limit)?;
            for index in 1..=term_notes.len() {
                let name = weavon_data::prefix_u64("pandoc*fn", index as u64);
                self.line(start, &weavon_data::concat2(".box ", &name));
                self.line(start, &weavon_data::concat2(".ev ", &name));
                self.line(start, "\\**");
                self.line(start, ".br");
                self.line(start, ".ev");
                self.line(start, ".box");
                self.line(start, &weavon_data::concat2(".chop ", &name));
            }
            let saved_notes = std::mem::take(&mut self.waiting_notes);
            self.line(start, ".IP \"");
            self.switch(Font::BOLD);
            let outer_ctx = std::mem::replace(&mut self.inline_context, InlineContext::SingleLine);
            let term_res = self.unwrapped(&cleaned_term, Breaks::None);
            self.inline_context = outer_ctx;
            term_res?;
            self.switch(Font::BOLD);
            self.put("\" 3");
            self.waiting_notes = saved_notes;
            self.waiting_notes.extend(term_notes);
            for definition in definitions {
                let (first, rest) = definition.split_at(definition.len().min(1));
                let rest = recorded!(self, {
                    let start = self.out.mark();
                    self.blocks(rest, start)
                })?;
                if let Some(block) = first.first() {
                    below!(self, start, self.bare_block(block))?;
                } else if !self.waiting_notes.is_empty() {
                    self.flush_notes()?;
                }
                self.line(start, ".RS 3");
                self.tape_below(start, rest)?;
                self.line(start, ".RE");
            }
        }
        self.first_para = true;
        Ok(())
    }

    fn list_item(
        &mut self,
        item: &[Block],
        tag: Option<&str>,
        indent: usize,
        start: Mark,
    ) -> Result<()> {
        let Some((first, rest)) = item.split_first() else {
            return Ok(());
        };
        let indent = weavon_data::usize_str(indent);
        let tagged = tag.is_some();
        let paragraph = tagged || matches!(first, Block::Para(_) | Block::Plain(_));
        if !paragraph {
            self.line(start, &weavon_data::concat2(".IP \\(bu ", &indent));
            self.line(start, &weavon_data::concat2(".RS ", &indent));
            below!(self, start, self.bare_block(first))?;
            self.blocks(rest, start)?;
            self.line(start, ".RE");
            return Ok(());
        }
        let tag = tag.unwrap_or("\\(bu");
        self.line(start, &weavon_data::concat4(".IP ", tag, " ", &indent));
        below!(self, start, self.bare_block(first))?;
        if !rest.is_empty() {
            self.line(start, &weavon_data::concat2(".RS ", &indent));
            self.blocks(rest, start)?;
            self.line(start, ".RE");
        }
        Ok(())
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
            vars.insert("title", Val::from(title_doc));
        }
        Ok(vars)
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
                Val::from(value_doc!(self, self.text(&words(value), Breaks::Lines))?)
            }
            MetaValue::MetaInlines(value) => {
                Val::from(value_doc!(self, self.text(value, Breaks::Lines))?)
            }
            MetaValue::MetaBlocks(value) => {
                let tape = recorded!(self, {
                    let start = self.out.mark();
                    self.blocks(value, start)
                })?;
                let doc = tape_to_doc(&tape);
                self.out.recycle(tape);
                Val::from(doc)
            }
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

fn bookmark_stringify(inlines: &[Inline], limit: usize) -> String {
    let mut out = String::new();
    bookmark_collect(inlines, limit.saturating_add(1), &mut out);
    out
}

fn bookmark_collect(inlines: &[Inline], remaining: usize, out: &mut String) {
    let Some(next) = remaining.checked_sub(1) else {
        return;
    };
    for inline in inlines {
        match inline {
            Inline::Math(kind, tex) => {
                if let Ok(converted) = weavon_math::to_inlines(*kind, tex, next) {
                    bookmark_collect(&converted, next, out);
                } else {
                    out.push_str(tex);
                }
            }
            Inline::Superscript(content) => {
                let text = bookmark_stringify(content, next);
                if text.chars().all(|c| unicode_super(c).is_some()) {
                    for ch in text.chars() {
                        if let Some(sup) = unicode_super(ch) {
                            out.push(sup);
                        }
                    }
                } else {
                    out.push('^');
                    out.push('(');
                    out.push_str(&text);
                    out.push(')');
                }
            }
            Inline::Subscript(content) => {
                let text = bookmark_stringify(content, next);
                if text.chars().all(|c| unicode_sub(c).is_some()) {
                    for ch in text.chars() {
                        if let Some(sub) = unicode_sub(ch) {
                            out.push(sub);
                        }
                    }
                } else {
                    out.push('_');
                    out.push('(');
                    out.push_str(&text);
                    out.push(')');
                }
            }
            Inline::Emph(v)
            | Inline::Underline(v)
            | Inline::Strong(v)
            | Inline::Strikeout(v)
            | Inline::SmallCaps(v) => bookmark_collect(v, next, out),
            Inline::Span(b) => bookmark_collect(&b.1, next, out),
            Inline::Cite(b) => bookmark_collect(&b.1, next, out),
            Inline::Link(b) | Inline::Image(b) => bookmark_collect(&b.1, next, out),
            Inline::Quoted(kind, v) => {
                let (open, close) = match kind {
                    weavon_ast::QuoteType::SingleQuote => ('\u{2018}', '\u{2019}'),
                    weavon_ast::QuoteType::DoubleQuote => ('\u{201C}', '\u{201D}'),
                };
                out.push(open);
                bookmark_collect(v, next, out);
                out.push(close);
            }
            Inline::Note(_) | Inline::RawInline(_) => {}
            other => out.push_str(&stringify(std::slice::from_ref(other))),
        }
    }
}

fn unicode_script(ch: char, super_script: bool) -> Option<char> {
    const KEYS: &str = "0123456789+-−=()ni";
    const SUP: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁻⁼⁽⁾ⁿⁱ";
    const SUB: &str = "₀₁₂₃₄₅₆₇₈₉₊₋₋₌₍₎";
    let idx = KEYS.chars().position(|k| k == ch)?;
    (if super_script { SUP } else { SUB }).chars().nth(idx)
}

fn unicode_super(ch: char) -> Option<char> {
    unicode_script(ch, true)
}

fn unicode_sub(ch: char) -> Option<char> {
    unicode_script(ch, false)
}

fn encode_pdf_utf16be(text: &str) -> String {
    let mut out = String::from("\\376\\377");
    for unit in text.encode_utf16() {
        for byte in unit.to_be_bytes() {
            if matches!(byte, b' '..=b'~') && !matches!(byte, b'\\' | b'(' | b')') {
                out.push(char::from(byte));
            } else {
                out.push('\\');
                out.push(char::from(b'0' + (byte >> 6)));
                out.push(char::from(b'0' + ((byte >> 3) & 7)));
                out.push(char::from(b'0' + (byte & 7)));
            }
        }
    }
    out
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
        words.push(match (space, run.as_bytes().contains(&b'\n')) {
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
            const VALS: [i64; 13] = [1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
            const DIGITS: &str = "m\0cm\0d\0cd\0c\0xc\0l\0xl\0x\0ix\0v\0iv\0i";
            let mut n = number;
            let mut roman = String::new();
            for (&value, digit) in VALS.iter().zip(DIGITS.split('\0')) {
                while n >= value {
                    roman.push_str(digit);
                    n -= value;
                }
            }
            roman
        }
        LowerRoman | UpperRoman => "?".to_owned(),
        _ => weavon_data::i64_str(number),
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

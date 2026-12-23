use weavon_ast::slicing::CellExt as _;

mod div;
mod escape;
mod highlight;
mod page;
mod table;

use std::cell::RefCell;

use crate::CrateResult as Result;
use escape::{Start, markup};
use page::{Lead, Page};
use weavon_ast::*;
use weavon_core::Term;
use weavon_core::shared::{meta_context::meta_to_context, stringify, stringify_meta};
use weavon_core::{
    CaptionPosition, Context, Error, Extension, FormatId, HighlightMethod, LogMessage, WrapOption,
    WriterOptions,
};
use weavon_templates::Val;

pub(super) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<String> {
    let depth = context.limits.max_nesting_depth;
    let native = options.native_features || context.compat_mode().is_native();
    let writer = RefCell::new(Renderer {
        options,
        context,
        depth,
        native,
        highlight: None,
        csl: Attr::default(),
    });
    let width = (options.wrap_text == WrapOption::WrapAuto)
        .then(|| usize::try_from(options.columns).ok())
        .flatten();
    let Some(template) = &options.template else {
        let mut page = Page::new(width);
        let last = writer.write_ref().blocks(&mut page, &doc.blocks, depth)?;
        let mut text = page.finish();
        if last.is_some_and(fragment_has_line) && !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        if native
            && let Some(dir) = options
                .variables
                .0
                .get("dir")
                .and_then(|val| match val {
                    Val::Simple(doc) => Some(doc.render(None)),
                    _ => None,
                })
                .or_else(|| {
                    doc.meta
                        .0
                        .get("dir")
                        .map(|v| stringify_meta(v).into_string())
                })
                .as_deref()
                .and_then(typst_direction)
        {
            let mut out = weavon_data::concat3("#set text(dir: ", dir, ")\n");
            if !text.is_empty() {
                out.push('\n');
                out.push_str(&text);
            }
            return Ok(out);
        }
        return Ok(text);
    };
    let mut body = Page::recorder();
    writer.write_ref().blocks(&mut body, &doc.blocks, depth)?;
    let mut vars = meta_to_context(
        &doc.meta,
        &options.variables,
        depth,
        &mut |blocks| {
            let mut page = Page::recorder();
            writer.write_ref().blocks(&mut page, blocks, depth)?;
            Ok(page.into_doc())
        },
        &mut |inlines| {
            let mut page = Page::recorder();
            writer.write_ref().inlines(&mut page, inlines, depth)?;
            Ok(page.into_doc())
        },
    )?;
    let writer = writer.into_inner();
    let lang = match vars.get("lang") {
        Some(Val::Simple(lang)) => Some(lang.render(None)),
        _ => None,
    };
    if let Some(lang) = &lang {
        let mut parts = lang.split('-');
        if let Some(primary) = parts.next() {
            vars.insert("lang", primary);
        }
        if let Some(region) = parts.find(|part| {
            part.len() == 2 || part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit())
        }) {
            vars.0
                .entry("region".into())
                .or_insert_with(|| Val::text(region.to_ascii_uppercase()));
        }
    }
    if native
        && let Some(Val::Simple(dir)) = vars.get("dir")
        && let Some(dir) = typst_direction(&dir.render(None))
    {
        let rule = Val::text(weavon_data::concat3("#set text(dir: ", dir, ")"));
        match vars.0.get_mut("header-includes") {
            Some(Val::List(items)) => items.insert(0, rule),
            Some(existing) => {
                let prev = std::mem::replace(existing, Val::List(Vec::new()));
                *existing = Val::List(vec![rule, prev]);
            }
            None => {
                vars.insert("header-includes", Val::List(vec![rule]));
            }
        }
    }
    let mut default = |key: &str, value: Val| {
        vars.0.entry(key.into()).or_insert(value);
    };
    default(
        "smart",
        Val::Bool(options.extensions.contains(Extension::Smart)),
    );
    default(
        "citations",
        Val::Bool(options.extensions.contains(Extension::Citations)),
    );
    default("toc", Val::Bool(options.table_of_contents));
    default("toc-depth", Val::text(options.toc_depth.to_string()));
    default(
        "abstract-title",
        Val::text(writer.context.term(Term::Abstract)),
    );
    default("page-numbering", Val::text("1"));
    if options.number_sections {
        default("section-numbering", Val::text("1.1.1.1.1"));
    }
    for (key, position) in [
        ("figure-caption-position", options.figure_caption_position),
        ("table-caption-position", options.table_caption_position),
    ] {
        default(
            key,
            Val::text(match position {
                CaptionPosition::CaptionAbove => "top",
                CaptionPosition::CaptionBelow => "bottom",
            }),
        );
    }
    if !writer.csl.is_empty() {
        default("csl-settings", Val::Bool(true));
        if writer.csl.has_class("hanging-indent") {
            default("csl-hanging-indent", Val::text("1.5em"));
        }
        if let Some(spacing) = writer.csl.get("entry-spacing") {
            default(
                "csl-entry-spacing",
                Val::text(weavon_data::concat2(spacing, "em")),
            );
        }
    }
    if let Some((style, _)) = writer.highlight {
        default(
            "highlighting-definitions",
            Val::text(highlight::definitions(&style)),
        );
    }
    if let Some(MetaValue::MetaInlines(inlines)) = doc.meta.0.get("nocite") {
        let mut ids = Vec::new();
        for inline in inlines {
            if let Inline::Cite(b) = inline {
                let (citations, _) = &**b;
                for citation in citations {
                    if citation.id == "*" {
                        default("full-bibliography", Val::Bool(true));
                    } else {
                        ids.push(Val::text(citation.id.as_str()));
                    }
                }
            }
        }
        default("nocite-ids", Val::List(ids));
    }
    vars.0.remove("body");
    (context.render_template_body(template, vars, body.into_tape(), width)).map_err(Into::into)
}

struct Renderer<'a> {
    options: &'a WriterOptions,
    context: &'a mut Context,
    depth: usize,
    native: bool,
    highlight: Option<(weavon_highlight::Style, Option<weavon_highlight::Registry>)>,
    csl: Attr,
}

impl Renderer<'_> {
    /// Like [`Self::blocks`], but keeps the break that follows the last
    /// block, as Pandoc does inside a table cell: a line break after a
    /// heading without a label, and a blank line after a block that is not
    /// inline text, raw Typst, a div or a heading.
    fn cell_blocks(&mut self, out: &mut Page, blocks: &[Block], depth: usize) -> Result<()> {
        let mut last = self.blocks(out, blocks, depth)?;
        // A section ends like its last block, unless that block is the
        // heading that takes the label of the div.
        while let Some(Block::Div(b)) = last
            && div::is_section(&b.1)
            && (b.0.id.is_empty() || b.1.len() > 1)
        {
            last = b.1.last();
        }
        match last {
            None | Some(Block::Plain(_) | Block::RawBlock(..) | Block::Div(..)) => {}
            Some(Block::Header(b)) if block_label(&b.1).is_empty() => out.cr(),
            Some(Block::Header(..)) => {}
            Some(_) => out.blankline(),
        }
        Ok(())
    }

    fn blocks<'a>(
        &mut self,
        out: &mut Page,
        blocks: &'a [Block],
        depth: usize,
    ) -> Result<Option<&'a Block>> {
        self.section(out, blocks, None, depth)
    }

    /// Writes blocks. `id` is the identifier of a first heading that has none.
    fn section<'a>(
        &mut self,
        out: &mut Page,
        blocks: &'a [Block],
        mut id: Option<&str>,
        depth: usize,
    ) -> Result<Option<&'a Block>> {
        check_depth(depth)?;
        let mut previous: Option<&Block> = None;
        // Like Pandoc, an empty paragraph keeps its blank line before the next block.
        let mut gap = false;
        for block in blocks {
            let start = out.position();
            if gap {
                out.lead(Lead::Blank);
            }
            if let Some(prior) = previous {
                out.lead(self.separator(prior, block));
            }
            match (id.take(), block) {
                (Some(id), Block::Header(b)) => {
                    let id = label(b.1.get("typst-label").unwrap_or(id), true);
                    self.header(out, b, &id, depth - 1)?;
                }
                _ => self.block(out, block, depth - 1)?,
            }
            let wrote = out.wrote_since(start);
            if wrote || matches!(block, Block::Para(_)) {
                gap = !wrote;
                previous = Some(block);
            }
        }
        Ok(previous)
    }

    fn separator(&self, prior: &Block, block: &Block) -> Lead {
        match (prior, block) {
            (Block::Plain(_) | Block::Header(..) | Block::Div(..) | Block::RawBlock(..), _) => {
                Lead::Line
            }
            (Block::CodeBlock(..), Block::CodeBlock(..))
                if matches!(self.options.highlight_method, HighlightMethod::Style(_)) =>
            {
                Lead::Line
            }
            _ => Lead::Blank,
        }
    }

    fn block(&mut self, out: &mut Page, block: &Block, depth: usize) -> Result<()> {
        match block {
            Block::Plain(inlines) | Block::Para(inlines) => self.inlines(out, inlines, depth)?,
            Block::LineBlock(lines) => {
                for (index, line) in lines.iter().enumerate() {
                    let start = if index == 0 {
                        Start::Markup
                    } else {
                        line_break(out);
                        Start::LineBlockBreak
                    };
                    self.inline_run(out, line, depth, start)?;
                }
            }
            Block::HorizontalRule => {
                out.blankline();
                out.ascii("#divider()");
            }
            Block::RawBlock(b) => {
                if b.0.0 == FormatId::Typst {
                    out.text(&b.1);
                }
            }
            Block::Header(b) => self.header(out, b, &block_label(&b.1), depth)?,
            Block::BlockQuote(blocks) => {
                self.bracketed(out, "#quote(block: true)[\n", blocks, depth)?;
            }
            Block::CodeBlock(b) => {
                let (attr, text) = &**b;
                self.code(out, attr, text, true)?;
            }
            Block::BulletList(items) => self.list(out, "-", items, depth)?,
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                if attr.start == 1
                    && matches!(
                        attr.style,
                        ListNumberStyle::DefaultStyle | ListNumberStyle::Decimal
                    )
                    && matches!(
                        attr.delim,
                        ListNumberDelim::DefaultDelim | ListNumberDelim::Period
                    )
                {
                    return self.list(out, "+", items, depth);
                }
                let number = match attr.style {
                    ListNumberStyle::LowerAlpha => "a",
                    ListNumberStyle::UpperAlpha => "A",
                    ListNumberStyle::LowerRoman => "i",
                    ListNumberStyle::UpperRoman => "I",
                    _ => "1",
                };
                let (open, close) = match attr.delim {
                    ListNumberDelim::TwoParens => ("(", ")"),
                    ListNumberDelim::OneParen => ("", ")"),
                    _ => ("", "."),
                };
                out.parts(&[
                    "#block[\n#set enum(numbering: \"",
                    open,
                    number,
                    close,
                    "\", start: ",
                    &weavon_data::i64_str(attr.start),
                    ")\n",
                ]);
                self.list(out, "+", items, depth)?;
                out.text("\n]");
            }
            Block::DefinitionList(items) => {
                let loose = !tight(items.iter().flat_map(|(_, d)| d));
                for (index, (term, definitions)) in items.iter().enumerate() {
                    if index > 0 {
                        item_break(out, loose);
                    }
                    out.ascii("/ ");
                    self.inlines(out, term, depth)?;
                    out.ascii(": ");
                    let wrapped = if let [definition] = definitions.as_slice() {
                        !matches!(definition.as_slice(), [Block::Plain(_)])
                    } else {
                        true
                    };
                    if wrapped {
                        out.text("#block[\n");
                    }
                    let start = out.position();
                    for definition in definitions {
                        let below = out.position();
                        if out.wrote_since(start) {
                            out.lead(Lead::Blank);
                        }
                        self.blocks(out, definition, depth)?;
                        out.wrote_since(below);
                    }
                    if wrapped {
                        out.end_body(start, "\n]", "]");
                    }
                }
            }
            Block::Div(b) => self.div(out, &b.0, &b.1, depth)?,
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                out.ascii("#figure(");
                if let [Block::Plain(inlines) | Block::Para(inlines)] = blocks.as_slice()
                    && let [Inline::Image(b)] = inlines.as_slice()
                {
                    out.text(&self.image(&b.0, &b.1, &b.2));
                } else {
                    // Pandoc indents the body and `]`, and ends it like a cell.
                    out.ascii("[");
                    out.lead(Lead::Nest(2));
                    self.cell_blocks(out, blocks, depth)?;
                    out.ascii("]");
                    out.close();
                }
                out.text(",\n  caption: [");
                out.cr();
                let start = out.position();
                out.lead(Lead::Nest(4));
                self.blocks(out, &caption.long, depth)?;
                if out.wrote_since(start) {
                    out.close();
                }
                out.cr();
                out.text("  ]\n)");
                label_line(out, &label(&attr.id, true));
            }
            Block::Table(table) => self.table(out, table, depth)?,
        }
        Ok(())
    }

    fn header(
        &mut self,
        out: &mut Page,
        (level, attr, inlines): &(i64, Attr, Vec<Inline>),
        label: &str,
        depth: usize,
    ) -> Result<()> {
        let level = (*level).max(1);
        if attr.has_class("unnumbered") || attr.has_class("unlisted") || level > 128 {
            let outlined = if attr.has_class("unlisted") {
                ", outlined: false"
            } else {
                ""
            };
            let numbered = if attr.has_class("unnumbered") {
                ", numbering: none"
            } else {
                ""
            };
            out.parts(&[
                "#heading(level: ",
                &weavon_data::i64_str(level),
                outlined,
                numbered,
                ")[",
            ]);
            self.inlines(out, inlines, depth)?;
            out.ascii("]");
        } else {
            out.parts(&[&"=".repeat(level as usize), " "]);
            self.unbroken(out, inlines, depth)?;
        }
        label_line(out, label);
        Ok(())
    }

    /// Writes inlines without a break at a space.
    fn unbroken(&mut self, out: &mut Page, inlines: &[Inline], depth: usize) -> Result<()> {
        let outer = std::mem::replace(&mut out.nowrap, true);
        self.inlines(out, inlines, depth)?;
        out.nowrap = outer;
        Ok(())
    }

    fn bracketed(
        &mut self,
        out: &mut Page,
        open: &str,
        blocks: &[Block],
        depth: usize,
    ) -> Result<()> {
        out.text(open);
        let start = out.position();
        self.blocks(out, blocks, depth)?;
        out.end_body(start, "\n]", "]");
        Ok(())
    }

    fn list(
        &mut self,
        out: &mut Page,
        marker: &str,
        items: &[Vec<Block>],
        depth: usize,
    ) -> Result<()> {
        let loose = !tight(items);
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                item_break(out, loose);
            }
            out.ascii(marker);
            let start = out.position();
            out.lead(Lead::Text(" "));
            out.lead(Lead::Nest(2));
            self.blocks(out, item, depth)?;
            if out.wrote_since(start) {
                out.close();
            }
        }
        Ok(())
    }

    fn inlines(&mut self, out: &mut Page, inlines: &[Inline], depth: usize) -> Result<()> {
        self.inline_run(out, inlines, depth, Start::Markup)
    }

    fn inline_run(
        &mut self,
        out: &mut Page,
        inlines: &[Inline],
        depth: usize,
        start: Start,
    ) -> Result<()> {
        check_depth(depth)?;
        let mut start = Some(start);
        let mut previous: Option<&Inline> = None;
        for (index, inline) in inlines.iter().enumerate() {
            match inline {
                Inline::Space => out.space(),
                Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => out.cr(),
                Inline::SoftBreak
                    if self
                        .options
                        .extensions
                        .contains(Extension::EastAsianLineBreaks)
                        && matches!(previous, Some(Inline::Str(s)) if s.chars().next_back().is_some_and(east_asian))
                        && matches!(inlines.get(index + 1), Some(Inline::Str(s)) if s.chars().next().is_some_and(east_asian)) =>
                    {}
                Inline::SoftBreak => out.space(),
                Inline::LineBreak => line_break(out),
                Inline::Str(text) => {
                    let smart = self.options.extensions.contains(Extension::Smart);
                    let attached = !matches!(
                        previous,
                        None | Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
                    );
                    if attached && text.starts_with('(') {
                        out.ascii("\\");
                    }
                    markup(out, text, smart, start);
                }
                _ => self.inline(out, inline, start, depth - 1)?,
            }
            start = None;
            previous = Some(inline);
        }
        Ok(())
    }

    /// Writes an inline that is not text, a space or a line break.
    fn inline(
        &mut self,
        out: &mut Page,
        inline: &Inline,
        start: Option<Start>,
        depth: usize,
    ) -> Result<()> {
        let smart = self.options.extensions.contains(Extension::Smart);
        let (open, body) = match inline {
            Inline::Emph(xs) => ("#emph[", xs),
            Inline::Strong(xs) => ("#strong[", xs),
            Inline::Underline(xs) => ("#underline[", xs),
            Inline::Strikeout(xs) => ("#strike[", xs),
            Inline::Superscript(xs) => ("#super[", xs),
            Inline::Subscript(xs) => ("#sub[", xs),
            Inline::SmallCaps(xs) => ("#smallcaps[", xs),
            Inline::Str(_) | Inline::Space | Inline::SoftBreak | Inline::LineBreak => {
                return Ok(());
            }
            Inline::Code(b) => return self.code(out, &b.0, &b.1, false),
            Inline::RawInline(b) => {
                if b.0.0 == FormatId::Typst {
                    out.text(&b.1);
                }
                return Ok(());
            }
            Inline::Quoted(kind, inlines) => {
                let (open, close) = match (smart, kind) {
                    (true, QuoteType::SingleQuote) => ("'", "'"),
                    (true, QuoteType::DoubleQuote) => ("\"", "\""),
                    (false, QuoteType::SingleQuote) => ("‘", "’"),
                    (false, QuoteType::DoubleQuote) => ("“", "”"),
                };
                out.text(open);
                self.inlines(out, inlines, depth)?;
                out.text(close);
                return Ok(());
            }
            Inline::Math(kind, tex) => {
                let display = *kind == MathType::DisplayMath;
                match weavon_math::to_typst(*kind, tex, self.depth) {
                    Ok(text) if display => {
                        let anchor =
                            equation_label(tex).map_or_else(String::new, |id| label(id, true));
                        out.parts(&["$ ", &text, " $", &anchor]);
                    }
                    Ok(text) => out.parts(&["$", &text, "$"]),
                    Err(error) => {
                        self.context.report(LogMessage::CouldNotConvertTexMath(
                            tex.clone(),
                            weavon_core::shared::text_owned(error.detail(tex)),
                        ));
                        let marker = if display { "$$" } else { "$" };
                        let text = weavon_data::concat3(marker, tex, marker);
                        markup(out, &text, smart, start);
                    }
                }
                return Ok(());
            }
            Inline::Link(b) => return self.link(out, &b.1, &b.2, depth),
            Inline::Image(b) => {
                out.parts(&["#box(", &self.image(&b.0, &b.1, &b.2), ")"]);
                return Ok(());
            }
            Inline::Note(blocks) => {
                out.ascii("#footnote[");
                self.blocks(out, blocks, depth)?;
                out.ascii("]");
                return Ok(());
            }
            Inline::Span(b) => return self.span(out, &b.0, &b.1, start, depth),
            Inline::Cite(b) if self.options.extensions.contains(Extension::Citations) => {
                return self.citations(out, &b.0, depth);
            }
            Inline::Cite(b) => return self.inline_run(out, &b.1, depth, Start::through(start)),
        };
        out.ascii(open);
        self.inline_run(out, body, depth, Start::Mark)?;
        out.ascii("]");
        Ok(())
    }

    fn link(
        &mut self,
        out: &mut Page,
        inlines: &[Inline],
        target: &Target,
        depth: usize,
    ) -> Result<()> {
        let url = &target.url;
        let destination = if let Some(id) = url.strip_prefix('#') {
            let id = decode_percent(id, false).unwrap_or_default();
            label(&String::from_utf8_lossy(&id), false)
        } else {
            quoted(url)
        };
        // Typst needs a body for a link to a label, so native mode keeps the body.
        if matches!(inlines, [Inline::Str(text)] if text == url)
            && (!self.native || !url.starts_with('#'))
        {
            out.parts(&["#link(", &destination, ")"]);
        } else {
            out.parts(&["#link(", &destination, ")["]);
            self.unbroken(out, inlines, depth)?;
            out.ascii("]");
        }
        Ok(())
    }

    fn span(
        &mut self,
        out: &mut Page,
        attr: &Attr,
        inlines: &[Inline],
        start: Option<Start>,
        depth: usize,
    ) -> Result<()> {
        let (params, rules) = properties(attr, attr.get("lang"), self.native);
        let text_params = rules
            .strip_prefix("#set text(")
            .and_then(|s| s.strip_suffix(");"))
            .unwrap_or("");
        let args = params
            .iter()
            .map(String::as_str)
            .chain([text_params])
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let mark = attr.has_class("mark");
        let inner = if attr.id.is_empty() && !mark && args.is_empty() {
            Start::through(start)
        } else {
            Start::Markup
        };
        // A zero-width space keeps the label on the span and not on the
        // element before it. <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes it only for the first
        // inline of a list.
        if !attr.id.is_empty() && (start.is_some() || self.options.native_features) {
            out.text("\u{200b}");
        }
        if !args.is_empty() {
            out.parts(&["#text(", &args, ")["]);
        }
        if mark {
            out.ascii("#highlight[");
        }
        self.inline_run(out, inlines, depth, inner)?;
        if mark {
            out.ascii("]");
        }
        if !args.is_empty() {
            out.ascii("]");
        }
        out.text(&label(&attr.id, true));
        Ok(())
    }

    fn citations(&mut self, out: &mut Page, citations: &[Citation], depth: usize) -> Result<()> {
        for cite in citations {
            let id = &cite.id;
            let suffix = match cite.suffix.as_slice() {
                [Inline::Str(comma), Inline::Space, tail @ ..] if comma == "," => tail,
                [Inline::Str(comma), tail @ ..] if comma == "," => tail,
                rest => rest,
            };
            let mode = match cite.mode {
                CitationMode::NormalCitation => "",
                CitationMode::AuthorInText => ", form: \"prose\"",
                CitationMode::SuppressAuthor => ", form: \"year\"",
            };
            let (open, close, empty) = if mode.is_empty() && valid_label(id) {
                out.parts(&["@", id]);
                ("[", "]", "")
            } else {
                if cite.mode == CitationMode::SuppressAuthor {
                    out.ascii("(");
                }
                out.parts(&["#cite(", &label(id, false), mode]);
                (", supplement: [", "])", ")")
            };
            let start = out.position();
            out.lead(Lead::Text(open));
            self.inlines(out, suffix, depth)?;
            out.end_body(start, close, empty);
            if cite.mode == CitationMode::SuppressAuthor {
                out.ascii(")");
            }
        }
        Ok(())
    }

    fn image(&self, attr: &Attr, alt: &[Inline], target: &Target) -> String {
        let mut args = vec![image_source(&target.url)];
        for name in ["height", "width"] {
            if let Some(value) = attr.get(name).and_then(|s| dimension(s, self.options.dpi)) {
                args.push(weavon_data::concat3(name, ": ", &value));
            }
        }
        let alt = attr
            .get("alt")
            .map(str::to_owned)
            .unwrap_or_else(|| (stringify(alt)).into_string());
        if !alt.is_empty() {
            args.push(weavon_data::concat2("alt: ", &(quoted(&alt))));
        }
        weavon_data::concat3("image(", &(args.join(", ")), ")")
    }
}

fn fragment_has_line(block: &Block) -> bool {
    match block {
        Block::Plain(_) | Block::RawBlock(..) => false,
        Block::Div(b) => {
            let (attr, _) = &**b;
            attr.get("typst-label").unwrap_or(&attr.id).is_empty()
        }
        Block::Header(b) => {
            let (_, attr, _) = &**b;
            attr.get("typst-label").unwrap_or(&attr.id).is_empty()
        }
        Block::Figure(b) => {
            let (attr, ..) = &**b;
            attr.id.is_empty()
        }
        Block::Table(table) => table.attr.id.is_empty(),
        _ => true,
    }
}

/// Pandoc writes a list without blank lines when each item is empty or
/// starts with text or with such a list.
fn tight<'a>(items: impl IntoIterator<Item = &'a Vec<Block>>) -> bool {
    let mut pending: Vec<&Vec<Block>> = items.into_iter().collect();
    while let Some(item) = pending.pop() {
        match item.first() {
            None | Some(Block::Plain(_)) => {}
            Some(Block::BulletList(items)) => pending.extend(items),
            Some(Block::OrderedList(b)) => pending.extend(&b.1),
            Some(_) => return false,
        }
    }
    true
}

fn check_depth(depth: usize) -> Result<()> {
    if depth == 0 {
        Err(crate::BoxError::from(Error::App(
            weavon_core::shared::text_from("The Typst document is nested too deeply."),
        )))
    } else {
        Ok(())
    }
}

fn line_break(out: &mut Page) {
    out.space();
    out.ascii("\\");
    out.space();
}

fn item_break(out: &mut Page, loose: bool) {
    if loose {
        out.blankline();
    } else {
        out.cr();
    }
}

fn label_line(out: &mut Page, label: &str) {
    if !label.is_empty() {
        out.cr();
        out.text(label);
    }
}

fn valid_label(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-:.".contains(&b))
}

fn label(id: &str, markup: bool) -> String {
    if id.is_empty() && markup {
        String::new()
    } else if valid_label(id) {
        weavon_data::concat3("<", id, ">")
    } else {
        weavon_data::concat4(if markup { "#" } else { "" }, "label(", &(quoted(id)), ")")
    }
}

fn block_label(attr: &Attr) -> String {
    label(attr.get("typst-label").unwrap_or(&attr.id), true)
}

fn equation_label(tex: &str) -> Option<&str> {
    // The math parser skips labels. Recover the first label for the anchor.
    let (_, group) = tex.split_once("\\label{")?;
    let (id, _) = group.split_once('}')?;
    Some(id)
}

fn quoted(text: &str) -> String {
    weavon_data::concat3(
        "\"",
        &(text.replace('\\', "\\\\").replace('"', "\\\"")),
        "\"",
    )
}

fn typst_direction(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "rtl" => Some("rtl"),
        "ltr" => Some("ltr"),
        _ => None,
    }
}

fn properties(attr: &Attr, lang: Option<&str>, native: bool) -> (Vec<String>, String) {
    let mut params = Vec::new();
    let mut text = Vec::new();
    let mut has_explicit_dir = false;
    if let Some(lang) = lang
        .and_then(|lang| lang.split('-').next())
        .filter(|lang| !lang.is_empty())
    {
        text.push(weavon_data::concat2("lang: ", &(quoted(lang))));
    }
    for (key, value) in &attr.attributes {
        if let Some(name) = key.strip_prefix("typst:text:") {
            if name == "dir" {
                has_explicit_dir = true;
            }
            text.push(weavon_data::concat3(name, ": ", value));
        } else if !key.starts_with("typst:figure:")
            && let Some(name) = key.strip_prefix("typst:")
        {
            params.push(weavon_data::concat3(name, ": ", value));
        }
    }
    if native
        && !has_explicit_dir
        && let Some(dir) = attr.get("dir").and_then(typst_direction)
    {
        text.push(weavon_data::concat2("dir: ", dir));
    }
    (
        params,
        if text.is_empty() {
            String::new()
        } else {
            weavon_data::concat3("#set text(", &(text.join(", ")), ");")
        },
    )
}

fn dimension(text: &str, dpi: i64) -> Option<String> {
    let text = text.trim();
    let end = text
        .find(|c: char| c.is_ascii_alphabetic() || c == '%')
        .unwrap_or(text.len());
    let value: f64 = weavon_core::shared::str_to(text, end).trim().parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some(match weavon_core::shared::str_from(text, end) {
        "pt" | "mm" | "cm" | "in" | "em" => {
            format!("{value}{}", weavon_core::shared::str_from(text, end))
        }
        "%" => format!("{value:?}%"),
        "px" | "" if dpi > 0 => weavon_data::concat2(
            format!("{:.5}", value / dpi as f64)
                .trim_end_matches('0')
                .trim_end_matches('.'),
            "in",
        ),
        _ => return None,
    })
}

fn image_source(url: &str) -> String {
    let Some((header, data)) = url.strip_prefix("data:").and_then(|s| s.split_once(',')) else {
        return quoted(&weavon_core::shared::percent_decode(url));
    };
    let Some(mut bytes) = decode_percent(data, true) else {
        return quoted(url);
    };
    if header.ends_with(";base64") {
        let mut decoded = Vec::new();
        let mut bits = 0u32;
        let mut count = 0;
        for byte in bytes {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => break,
                b if b.is_ascii_whitespace() => continue,
                _ => return quoted(url),
            };
            bits = (bits << 6) | u32::from(value);
            count += 6;
            if count >= 8 {
                count -= 8;
                decoded.push((bits >> count) as u8);
            }
        }
        bytes = decoded;
    }
    if header.starts_with("image/svg+xml")
        && let Ok(svg) = std::str::from_utf8(&bytes)
    {
        return weavon_data::concat3("bytes(", &(quoted(svg)), ")");
    }
    let numbers = bytes
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let comma = if bytes.len() == 1 { "," } else { "" };
    weavon_data::concat4("bytes((", &numbers, comma, "))")
}

fn decode_percent(input: &str, strict: bool) -> Option<Vec<u8>> {
    let hex = |b: u8| char::from(b).to_digit(16).map(|n| n as u8);
    let mut bytes = Vec::with_capacity(input.len());
    let mut remaining = input.as_bytes();
    while let [byte, rest @ ..] = remaining {
        if let b'%' = byte {
            if let [a, b, tail @ ..] = rest
                && let (Some(a), Some(b)) = (hex(*a), hex(*b))
            {
                bytes.push(a * 16 + b);
                remaining = tail;
                continue;
            }
            if strict {
                return None;
            }
        }
        bytes.push(*byte);
        remaining = rest;
    }
    Some(bytes)
}

pub(super) fn east_asian(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}

use weavon_ast::slicing::{CellExt as _, SliceExt as _};

mod containers;
mod fb2;
mod inlines;
mod jats;
mod languages;
mod tables;

use jats::{Fields, reference_index};

use std::{cell::RefCell, slice::from_ref};

use weavon_archive::{
    media::mime_from_extension,
    xml::{XmlLimits, XmlNode, XmlOptions, parse_fragment},
};
use weavon_ast::*;
use weavon_core::{
    Context, Extension, FormatId, HtmlMathMethod, LogMessage, TextWriter, TopLevelDivision,
    WrapOption, WriterOptions,
    shared::{
        blocks_to_inlines,
        meta_context::{meta_to_context, normalize_date},
        sections::make_sections,
        stringify, stringify_meta,
    },
};
use weavon_layout::{Doc, Mark, Sink, Tape, doc_to_tape, nowrap, tape_to_doc};
use weavon_math::{MathMlFlavor, to_inlines, to_mathml_flavor};
use weavon_templates::{Template, Val};

use crate::{CrateResult as Result, Dialect, limit_error, validate::validate, xml_error};

impl Dialect {
    fn id_attribute(self) -> &'static str {
        match self {
            Self::DocBook5 | Self::Tei => "xml:id",
            _ => "id",
        }
    }

    fn inline_code(self) -> (&'static str, &'static str) {
        match self {
            Self::DocBook4 | Self::DocBook5 => ("literal", ""),
            Self::Archiving | Self::Publishing | Self::ArticleAuthoring => ("monospace", ""),
            Self::Fb2 => ("code", ""),
            Self::Tei => ("seg", " type=\"code\""),
        }
    }
}

pub(crate) struct XmlWriter(pub(crate) Dialect);

impl TextWriter for XmlWriter {
    fn renders_template(&self) -> bool {
        self.0 != Dialect::Fb2
    }

    fn write(
        &self,
        doc: &Pandoc,
        opts: &WriterOptions,
        context: &mut Context,
    ) -> weavon_core::Result<weavon_ast::Text> {
        crate::unboxed(self.document(doc, opts, context))
    }
}

impl XmlWriter {
    fn document(
        &self,
        doc: &Pandoc,
        opts: &WriterOptions,
        context: &mut Context,
    ) -> Result<weavon_ast::Text> {
        let compat = context.compat_mode().is_compat();
        let depth = context.limits.max_nesting_depth;
        let input = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
        let cells = context.limits.max_table_cells;
        let headings = validate(doc, depth, input, cells, SOURCE_MARK)?;
        let number_sections = self.0.jats() && opts.number_sections;
        let (source, blocks) = if headings == outline_headings(&doc.blocks) {
            let outline = doc.blocks.iter().enumerate().map(outline_block);
            (doc.blocks.as_slice(), outline.collect())
        } else {
            (Default::default(), doc.blocks.clone())
        };
        let blocks = make_sections(blocks, number_sections, Some(1), depth)?;
        let remaining_media =
            usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
        let figure_copies_left =
            usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
        let mut writer = Write {
            dialect: self.0,
            opts,
            context,
            depth,
            source,
            out: Sink::recorder(),
            escaped: String::new(),
            notes: Vec::new(),
            refs: Vec::new(),
            bibliography: if self.0.jats() && opts.extensions.contains(Extension::ElementCitations)
            {
                reference_index(doc)
            } else {
                Default::default()
            },
            binaries: Vec::new(),
            remaining_media,
            remaining_encoded_media: input,
            raw_table: false,
            compat,
            hard_break: false,
            demote_headers: false,
            fb2_upper: false,
            fb2_markers: String::new(),
            fb2_images: 0,
            in_note: false,
            fb2_layout_left: input,
            figure_copies_left,
        };
        if self.0 == Dialect::Fb2 {
            return writer.fb2(doc, &blocks);
        }
        let Some(template) = &opts.template else {
            let (limit, stop) = (writer.output_limit(), writer.context.layout_stop());
            writer.out = Sink::with_stop(writer.width(), limit, stop);
            writer.blocks(&blocks, 0)?;
            let text = std::mem::replace(&mut writer.out, Sink::recorder()).finish();
            crate::check_deadline(writer.context)?;
            return writer.finish(text.ok_or_else(|| limit_error("XML output size", limit))?);
        };
        writer.blocks(&blocks, 0)?;
        let mut body = std::mem::replace(&mut writer.out, Sink::recorder()).into_tape();
        let state = RefCell::new(&mut writer);
        let mut vars = meta_to_context(
            &doc.meta,
            &opts.variables,
            depth,
            &mut |blocks| {
                Ok(state
                    .write_ref()
                    .recorded(|writer| writer.blocks(blocks, 0))?)
            },
            &mut |inlines| {
                let mut writer = state.write_ref();
                Ok(writer.recorded(|writer| writer.inlines_with_breaks(inlines, true))?)
            },
        )?;
        if self.0.docbook() {
            vars.insert(
                "mathml",
                matches!(opts.html_math_method, HtmlMathMethod::MathMl),
            );
            let mut authors = Vec::new();
            if let Some(author_meta) = doc.meta.get("author") {
                for value in meta_items(author_meta) {
                    let text = stringify_meta(value);
                    let (first, last) = text.rsplit_once(' ').unwrap_or(("", &text));
                    let name = writer.recorded(|writer| {
                        writer.open_container("personname", "");
                        writer.element("firstname", "", first);
                        writer.out.cr();
                        writer.element("surname", "", last);
                        writer.close_container("personname");
                        Ok(())
                    })?;
                    authors.push(Val::Simple(name));
                }
            }
            if !authors.is_empty() {
                vars.insert("author", Val::List(authors));
            }
        }
        if self.0.jats() {
            jats::credit_roles(&mut vars);
            if let Some(date) = doc.meta.get("date")
                && !matches!(date, MetaValue::MetaMap(_))
                && let Some(iso) = normalize_date(&stringify_meta(date))
            {
                let mut date = weavon_templates::Context::new();
                date.insert("iso-8601", Val::text(&iso));
                for (key, part) in ["year", "month", "day"].into_iter().zip(iso.split('-')) {
                    date.insert(key, Val::text(part.trim_start_matches('0')));
                }
                vars.insert("date", Val::Map(date));
            }
            let groups = [
                ("fn-group", std::mem::take(&mut writer.notes)),
                ("ref-list", std::mem::take(&mut writer.refs)),
            ];
            let back = writer.recorded(|writer| {
                let start = writer.out.mark();
                for (tag, items) in &groups {
                    if !items.is_empty() {
                        writer.line(start, |writer| {
                            writer.tapes(tag, items);
                            Ok(())
                        })?;
                    }
                }
                Ok(())
            })?;
            if !back.is_empty() {
                vars.insert("back", Val::Simple(back));
            }
        }
        vars.0.remove("body");
        let unindented = (!body.is_empty())
            .then(|| without_body_indent(template, depth))
            .flatten();
        if unindented.is_some() {
            body.remove_final_newline();
            writer.out.text(BODY_INDENT);
            writer.out.open_nest(BODY_INDENT.len());
            writer.out.append(&body);
            writer.out.close();
            body = std::mem::replace(&mut writer.out, Sink::recorder()).into_tape();
        }
        let template = unindented.as_ref().unwrap_or(template);
        let text = writer
            .context
            .render_template_body(template, vars, body, writer.width())?;
        writer.finish(text)
    }
}

struct Write<'a> {
    dialect: Dialect,
    opts: &'a WriterOptions,
    context: &'a mut Context,
    depth: usize,
    /// The blocks that the marks of [`outline_block`] stand for.
    source: &'a [Block],
    out: Sink,
    /// The buffer of [`Write::esc`].
    escaped: String,
    notes: Vec<Tape>,
    refs: Vec<Tape>,
    bibliography: Vec<(weavon_ast::Text, &'a Fields)>,
    binaries: Vec<String>,
    remaining_media: usize,
    remaining_encoded_media: usize,
    raw_table: bool,
    compat: bool,
    hard_break: bool,
    demote_headers: bool,
    fb2_markers: String,
    fb2_images: usize,
    in_note: bool,
    fb2_layout_left: usize,
    figure_copies_left: usize,
    /// True inside small capitals of FB2: each `Str` shows in capitals.
    fb2_upper: bool,
}

const BODY_INDENT: &str = "  ";

/// Returns the template without the indent of its body, which is the indent of
/// the DocBook templates. The template engine must copy an indented body, and
/// it can lay out any other body directly.
fn without_body_indent(template: &Template, depth: usize) -> Option<Template> {
    let (before, after) = template.source().split_once("\n  $body$\n")?;
    let refers = |part: &str| part.contains("body") || part.contains("()") || part.contains('^');
    if refers(before) || refers(after) {
        return None;
    }
    let source = weavon_data::concat3(before, "\n$body$\n", after);
    Template::compile::<String>("", &source, depth, &mut |_| Err(String::new())).ok()
}

const SOURCE_MARK: &str = "\u{f8ff}weavon-source-block";

/// Counts the headings that can start a section.
fn outline_headings(blocks: &[Block]) -> usize {
    let headings = blocks.iter().map(|block| match block {
        Block::Header(_) => 1,
        Block::Div(b) => outline_headings(&b.1),
        _ => 0,
    });
    headings.sum()
}

/// Copies a block that can start a section or hold one. A mark with the index
/// stands for each other block, so that the sections need no copy of the text.
fn outline_block((index, block): (usize, &Block)) -> Block {
    if matches!(block, Block::Header(_) | Block::Div(_)) {
        return block.clone();
    }
    Block::raw_block(
        Format::new(SOURCE_MARK),
        weavon_data::usize_str(index).into(),
    )
}

fn is_tight<'a>(items: impl IntoIterator<Item = &'a Vec<Block>>) -> bool {
    items.into_iter().all(|item| match item.as_slice() {
        [] | [Block::Plain(_), ..] => true,
        [Block::BulletList(items)] => is_tight(items),
        [Block::OrderedList(b)] => is_tight(&b.1),
        _ => false,
    })
}

/// The `isLetter` function of GHC.
fn is_letter(ch: char) -> bool {
    weavon_core::shared::is_haskell_alphanum(ch) && !ch.is_numeric()
}

/// The bytes that each format writes as they are, at a width of one column.
static PLAIN: [bool; 256] = {
    let mut plain = [false; 256];
    let mut byte = b' ';
    while byte <= b'~' {
        plain[byte as usize] = !matches!(byte, b'&' | b'<' | b'>' | b'"' | b'\'');
        byte += 1;
    }
    plain
};

/// Appends the text with references in place of the characters of XML syntax.
/// XML 1.0 forbids some characters. FB2 keeps these, as Pandoc does.
fn escape_into(value: &str, fb2: bool, out: &mut String) {
    let mut plain = 0;
    let bytes = value.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        let (text, len) = match byte {
            b'&' => ("&amp;", 1),
            b'<' => ("&lt;", 1),
            b'>' => ("&gt;", 1),
            b'"' => ("&quot;", 1),
            b'\'' if fb2 => ("&#39;", 1),
            0..=0x8 | 0xb | 0xc | 0xe..=0x1f if !fb2 => ("", 1),
            0xef if !fb2
                && matches!(bytes.get(index + 1..index + 3), Some([0xbf, 0xbe | 0xbf])) =>
            {
                ("", 3)
            }
            _ => continue,
        };
        out.push_str(value.at(plain..index));
        out.push_str(text);
        plain = index + len;
    }
    out.push_str(value.at(plain..));
}

fn escape(value: &str, fb2: bool) -> String {
    let mut result = String::new();
    escape_into(value, fb2, &mut result);
    result
}

impl<'a> Write<'a> {
    /// Writes the output of `write` to a document for a template.
    fn recorded(&mut self, write: impl FnOnce(&mut Self) -> Result<()>) -> Result<Doc> {
        self.out.begin();
        write(self)?;
        let tape = self.out.end();
        let doc = tape_to_doc(&tape);
        self.out.recycle(tape);
        Ok(doc)
    }

    /// Starts a new line for the output of `write`, when it has output and
    /// there is output since `start`. FB2 has no line breaks between elements.
    fn line(&mut self, start: Mark, write: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        let cr = (!self.fb() && self.out.wrote_since(start)).then(|| self.out.defer_cr());
        write(self)?;
        if let Some(cr) = cr {
            self.out.end_deferred_cr(cr);
        }
        Ok(())
    }

    fn open(&mut self, tag: &str, attrs: &str) {
        self.out.text_parts(&["<", tag, attrs, ">"]);
    }

    fn close(&mut self, tag: &str) {
        self.out.text_parts(&["</", tag, ">"]);
    }

    fn empty(&mut self, tag: &str, attrs: &str) {
        self.out.text_parts(&["<", tag, attrs, " />"]);
    }

    fn element(&mut self, tag: &str, attrs: &str, text: &str) {
        self.open(tag, attrs);
        self.esc(text);
        self.close(tag);
    }

    /// Opens an element that has its content on indented lines of its own.
    fn open_container(&mut self, tag: &str, attrs: &str) -> Mark {
        self.open(tag, attrs);
        self.out.cr();
        self.out.open_nest(2);
        self.out.mark()
    }

    fn close_container(&mut self, tag: &str) {
        self.out.close();
        self.out.cr();
        self.close(tag);
    }

    fn container(
        &mut self,
        tag: &str,
        attrs: &str,
        write: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.open_container(tag, attrs);
        write(self)?;
        self.close_container(tag);
        Ok(())
    }

    /// Writes a container with each of the items on a line of its own.
    fn tapes(&mut self, tag: &str, items: &[Tape]) {
        self.open_container(tag, "");
        for item in items {
            self.out.append(item);
            self.out.cr();
        }
        self.close_container(tag);
    }

    /// Writes an element that has the empty form when it has no content.
    fn compact(
        &mut self,
        tag: &str,
        attrs: &str,
        write: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.out.begin();
        write(self)?;
        let content = self.out.end();
        self.compact_tape(tag, attrs, &content);
        self.out.recycle(content);
        Ok(())
    }

    fn compact_tape(&mut self, tag: &str, attrs: &str, content: &Tape) {
        if content.is_empty() {
            self.empty(tag, attrs);
        } else {
            self.open(tag, attrs);
            self.out.append(content);
            self.close(tag);
        }
    }

    fn compact_inlines(&mut self, tag: &str, attrs: &str, inlines: &[Inline]) -> Result<()> {
        if matches!(inlines.first(), Some(Inline::Str(text)) if !text.is_empty()) {
            self.open(tag, attrs);
            self.inlines(inlines)?;
            self.close(tag);
            return Ok(());
        }
        self.compact(tag, attrs, |writer| writer.inlines(inlines))
    }

    fn finish(&self, mut text: String) -> Result<weavon_ast::Text> {
        if self.opts.prefer_ascii && !self.fb() && self.dialect != Dialect::Tei && !text.is_ascii()
        {
            let mut escaped = String::with_capacity(text.len());
            for ch in text.chars() {
                if ch.is_ascii() {
                    escaped.push(ch);
                } else {
                    escaped.push_str("&#x");
                    weavon_data::push_hex(&mut escaped, u64::from(u32::from(ch)), 1, true);
                    escaped.push(';');
                }
            }
            text = escaped;
        }
        let limit = self.output_limit();
        if text.len() > limit {
            return Err(limit_error("XML output size", limit));
        }
        Ok(text.into())
    }

    fn output_limit(&self) -> usize {
        usize::try_from(self.context.limits.max_output_size).unwrap_or(usize::MAX)
    }

    fn width(&self) -> Option<usize> {
        (self.opts.wrap_text == WrapOption::WrapAuto && self.dialect != Dialect::Fb2)
            .then(|| usize::try_from(self.opts.columns.max(1)).unwrap_or(usize::MAX))
    }

    fn fb(&self) -> bool {
        self.dialect == Dialect::Fb2
    }

    fn esc(&mut self, value: &str) {
        if value.bytes().all(|byte| PLAIN[usize::from(byte)]) {
            if !value.is_empty() {
                self.out.text_sized(value, value.len());
            }
            return;
        }
        let mut escaped = std::mem::take(&mut self.escaped);
        escaped.clear();
        escape_into(value, self.fb(), &mut escaped);
        self.out.text(&escaped);
        self.escaped = escaped;
    }

    fn attr(&self, key: &str, value: &str) -> String {
        let mut attrs = String::new();
        self.push_attr(&mut attrs, key, value);
        attrs
    }

    fn push_attr(&self, attrs: &mut String, key: &str, value: &str) {
        attrs.push(' ');
        attrs.push_str(key);
        attrs.push_str("=\"");
        escape_into(value, self.fb(), attrs);
        attrs.push('"');
    }

    fn id(&self, id: &str) -> String {
        if id.is_empty() {
            return String::new();
        }
        self.attr(self.dialect.id_attribute(), &self.prefixed_id(id))
    }

    fn prefixed_id(&self, id: &str) -> String {
        let prefix = &self.opts.identifier_prefix;
        if self.fb() {
            id.to_owned()
        } else if self.dialect.jats() {
            weavon_data::concat2(prefix, &jats::xml_id(id))
        } else if id.chars().next().is_none_or(is_letter) {
            weavon_data::concat2(prefix, id)
        } else {
            weavon_data::concat3(prefix, "id_", id)
        }
    }

    fn language(&self, attr: &Attr) -> String {
        attr.get("lang")
            .map_or_else(String::new, |lang| self.attr("xml:lang", lang))
    }

    fn blocks(&mut self, blocks: &[Block], level: usize) -> Result<()> {
        let start = self.out.mark();
        let previous = self.raw_table;
        for block in blocks {
            let block = self.source_block(block);
            if self.dialect.docbook()
                && let Block::RawBlock(b) = block
                && b.0 == FormatId::Html
            {
                let raw = &b.1;
                if raw.trim_start().starts_with("<table>") {
                    self.raw_table = true;
                }
                if raw.trim_start().starts_with("</table>") {
                    self.raw_table = false;
                }
            }
            self.line(start, |writer| writer.block(block, level))?;
        }
        self.raw_table = previous;
        Ok(())
    }

    /// Returns the block of the document that a mark stands for.
    fn source_block<'b>(&self, block: &'b Block) -> &'b Block
    where
        'a: 'b,
    {
        match block {
            Block::RawBlock(b) if b.0.0 == SOURCE_MARK => weavon_data::parse_usize(&b.1)
                .and_then(|index| self.source.get(index))
                .unwrap_or(block),
            _ => block,
        }
    }

    fn block(&mut self, block: &Block, level: usize) -> Result<()> {
        crate::check_deadline(self.context)?;
        let docbook = self.dialect.docbook();
        let jats = self.dialect.jats();
        match block {
            Block::Plain(inlines) | Block::Para(inlines) => {
                if let [Inline::Image(b)] = inlines.as_slice()
                    && (self.fb() || jats)
                {
                    let (a, alt, target) = &**b;
                    return self.image(a, alt, target, true);
                }
                if let [Inline::Math(MathType::DisplayMath, value)] = inlines.as_slice()
                    && self.fb()
                {
                    return self.math(MathType::DisplayMath, value);
                }
                if matches!(block, Block::Plain(_)) && (self.fb() || self.dialect.docbook()) {
                    self.inlines(inlines)
                } else {
                    self.paragraph(inlines)
                }
            }
            Block::Header(b) if jats && self.demote_headers => {
                self.block(&Block::Para(b.2.clone()), level)
            }
            Block::Header(b) if jats => self.title("title", &b.2),
            // Pandoc loses a heading that starts no section.
            Block::Header(_) if self.compat => Ok(()),
            Block::Header(b) => {
                let heading = &**b;
                self.section(&heading.1, heading, &[], heading.0.unsigned_abs() as usize)
            }
            Block::Div(b) => {
                let (a, children) = &**b;
                if a.has_class("section")
                    && !self.demote_headers
                    && let Some((Block::Header(b), rest)) = children.split_first()
                {
                    return self.section(a, b, rest, level);
                }
                self.div(a, children, level)
            }
            Block::BlockQuote(blocks) => {
                let tag = if docbook {
                    "blockquote"
                } else if jats {
                    "disp-quote"
                } else if self.fb() {
                    return self.compact("cite", "", |writer| writer.blocks(blocks, level));
                } else {
                    "quote"
                };
                self.container(tag, "", |writer| {
                    if writer.dialect == Dialect::ArticleAuthoring {
                        writer.jats_blocks(blocks, level, jats::is_paragraph)
                    } else if jats {
                        writer.jats_blocks(blocks, level, |block| {
                            !matches!(block, Block::Header(_) | Block::HorizontalRule)
                        })
                    } else {
                        writer.blocks(blocks, level)
                    }
                })
            }
            Block::CodeBlock(b) => {
                let (a, code) = &**b;
                self.code(a, code)
            }
            Block::BulletList(items) => self.list(None, items, level),
            Block::OrderedList(b) => {
                let (a, items) = &**b;
                self.list(Some(*a), items, level)
            }
            Block::DefinitionList(items) => self.definitions(items, level),
            Block::HorizontalRule => {
                if self.fb() {
                    self.empty("empty-line", "");
                } else if self.dialect == Dialect::Tei {
                    self.empty(
                        "milestone",
                        " unit=\"undefined\" type=\"separator\" rend=\"line\"",
                    );
                }
                Ok(())
            }
            Block::LineBlock(lines) if self.fb() => self.fb2_poem(lines),
            Block::LineBlock(lines) if docbook => {
                self.open("literallayout", "");
                let start = self.out.mark();
                for line in lines {
                    self.line(start, |writer| writer.inlines(line))?;
                }
                self.close("literallayout");
                Ok(())
            }
            Block::LineBlock(lines) => {
                let mut joined = Vec::new();
                for (index, line) in lines.iter().enumerate() {
                    if index > 0 {
                        joined.push(Inline::LineBreak);
                    }
                    joined.extend_from_slice(line);
                }
                self.block(&Block::Para(joined), level)
            }
            Block::Table(table) => self.table(table, level),
            Block::Figure(b) => {
                let (a, caption, body) = &**b;
                self.figure(a, caption, body, level)
            }
            Block::RawBlock(b) if self.fb() && b.0 == FormatId::Fb2 => {
                let raw = &b.1;
                let mut limits =
                    XmlLimits::from_conversion_limits(&self.context.conversion_limits());
                limits.max_depth = self.depth;
                let body =
                    parse_fragment(raw, &limits, XmlOptions::default()).map_err(xml_error)?;
                let mut out = String::new();
                for item in body.nodes {
                    match item {
                        XmlNode::Element(el) => el.write_to(&mut out),
                        XmlNode::Text(text) => escape_into(&text, true, &mut out),
                    }
                }
                self.out.text(&out);
                Ok(())
            }
            Block::RawBlock(b) => {
                if self.raw(&b.0, false) {
                    self.out.text(&b.1);
                }
                Ok(())
            }
        }
    }

    fn div(&mut self, a: &Attr, children: &[Block], level: usize) -> Result<()> {
        let docbook = self.dialect.docbook();
        let jats = self.dialect.jats();
        if docbook
            && let Some(kind) = a.classes.iter().find(|class| {
                weavon_ast::is_name!(
                    class.as_str(),
                    "note" | "tip" | "caution" | "warning" | "important"
                )
            })
        {
            let start = self.open_container(kind, &self.id(&a.id));
            let mut rest = children;
            if let Some((Block::Div(b), others)) = children.split_first()
                && b.0.has_class("title")
            {
                self.open("title", "");
                self.caption(&b.1)?;
                self.close("title");
                rest = others;
            }
            self.line(start, |writer| writer.docbook_child_blocks(rest, level + 1))?;
            self.close_container(kind);
            return Ok(());
        }
        if (docbook || self.dialect == Dialect::Tei)
            && !a.id.is_empty()
            && let [Block::Para(inlines)] = children
        {
            return self.paragraph_with_id(inlines, &a.id);
        }
        if docbook {
            let start = self.out.mark();
            if !a.id.is_empty() {
                self.empty("anchor", &self.id(&a.id));
            }
            self.line(start, |writer| writer.docbook_child_blocks(children, level))
        } else if jats && a.id == "refs" {
            self.jats_references(children, level)
        } else if jats && (!a.id.is_empty() || a.get("lang").is_some()) {
            self.jats_div(a, children, level)
        } else {
            self.blocks(children, level)
        }
    }

    fn title(&mut self, tag: &str, inlines: &[Inline]) -> Result<()> {
        self.open(tag, "");
        self.inlines_with_breaks(inlines, true)?;
        self.close(tag);
        Ok(())
    }

    fn section(
        &mut self,
        a: &Attr,
        (level, heading, title): &(i64, Attr, Vec<Inline>),
        children: &[Block],
        nesting: usize,
    ) -> Result<()> {
        let level = *level;
        let unnumbered = heading.has_class("unnumbered");
        if self.dialect.jats() {
            return self.jats_section(a, unnumbered, title, children, nesting);
        }
        let docbook = self.dialect.docbook();
        let division = self.opts.top_level_division;
        let (offset, top) = match division {
            TopLevelDivision::TopLevelPart => (2, Some("part")),
            TopLevelDivision::TopLevelChapter => (1, Some("chapter")),
            _ => (0, None),
        };
        let section = level.saturating_sub(offset);
        let mut attrs = self.id(&a.id);
        if docbook {
            attrs.push_str(&self.docbook_section_attributes(a, heading));
        }
        let tag = match self.dialect {
            Dialect::Fb2 => {
                return self.compact("section", &attrs, |writer| {
                    if !title.is_empty() {
                        writer.fb2_title(title)?;
                    }
                    writer.blocks(children, nesting + 1)
                });
            }
            Dialect::Tei => {
                let kind = if section <= 0 {
                    if section == -1 { "part" } else { "chapter" }.into()
                } else if section > 5 {
                    "section".into()
                } else {
                    weavon_data::prefix_i64("level", section)
                };
                attrs = self.attr("type", &kind) + &attrs;
                "div".to_owned()
            }
            _ if level == 1 && top.is_some() => top.unwrap_or_default().into(),
            _ if section <= 0 => "chapter".into(),
            _ if section > 5 => "simplesect".into(),
            Dialect::DocBook4 => weavon_data::prefix_i64("sect", section),
            _ => "section".into(),
        };
        if self.dialect == Dialect::DocBook5 && self.opts.template.is_none() && level == 1 {
            attrs = " xmlns=\"http://docbook.org/ns/docbook\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"".to_owned() + &attrs;
        }
        self.container(&tag, &attrs, |writer| {
            let tei = writer.dialect == Dialect::Tei;
            writer.title(if tei { "head" } else { "title" }, title)?;
            writer.out.cr();
            if !children.is_empty() {
                return writer.blocks(children, nesting + 1);
            }
            if docbook {
                writer.open("para", "");
                writer.out.cr();
                writer.close("para");
            } else if tei {
                writer.element("p", "", "");
            }
            Ok(())
        })
    }

    fn docbook_section_attributes(&self, a: &Attr, heading: &Attr) -> String {
        let unnumbered = heading.has_class("unnumbered").then_some("unnumbered");
        let role: Vec<_> = unnumbered.into_iter().chain(heading.get("role")).collect();
        let mut attrs = String::new();
        if !role.is_empty() {
            attrs = self.attr("role", &role.join(" "));
        }
        let version5 = self.dialect == Dialect::DocBook5;
        let outer = a.attributes.iter();
        let outer = outer.filter(|pair| !heading.attributes.contains(pair));
        for (key, value) in heading.attributes.iter().chain(outer) {
            let known = match key.as_str() {
                "label" | "remap" | "status" | "xreflabel" => true,
                "dir" => version5 && matches!(value.as_str(), "ltr" | "rtl"),
                "annotations" | "linkend" | "linkends" | "version" | "xml:base" | "xml:lang" => {
                    version5
                }
                "arch" | "condition" | "conformance" | "lang" | "os" | "revision" | "security"
                | "vendor" => !version5,
                key => version5 && key.starts_with("xlink:"),
            };
            if known {
                self.push_attr(&mut attrs, key, value);
            }
        }
        attrs
    }

    fn paragraph(&mut self, inlines: &[Inline]) -> Result<()> {
        self.paragraph_with_id(inlines, "")
    }

    fn paragraph_with_id(&mut self, inlines: &[Inline], id: &str) -> Result<()> {
        if self.fb() {
            return self.compact_inlines("p", "", inlines);
        }
        let attrs = self.id(id);
        let saved = std::mem::take(&mut self.hard_break);
        if self.dialect.docbook() && inlines.iter().any(can_break) {
            self.out.begin();
            self.inlines(inlines)?;
            let mut contents = self.out.end();
            if self.hard_break {
                contents = doc_to_tape(&nowrap(tape_to_doc(&contents))).unwrap_or(contents);
                self.out.open_flush();
                self.open("literallayout", &attrs);
                self.out.append(&contents);
                self.close("literallayout");
                self.out.close();
            } else {
                self.open_container("para", &attrs);
                self.out.append(&contents);
                self.close_container("para");
            }
            self.out.recycle(contents);
        } else if self.dialect.docbook() {
            self.container("para", &attrs, |writer| writer.inlines(inlines))?;
        } else {
            self.open("p", &attrs);
            self.inlines(inlines)?;
            self.close("p");
        }
        self.hard_break = saved;
        Ok(())
    }

    fn caption(&mut self, blocks: &[Block]) -> Result<()> {
        let start = self.out.mark();
        for block in blocks {
            let first = !self.out.wrote_since(start);
            if !first {
                self.out.begin();
            }
            match block {
                Block::Plain(content) | Block::Para(content) => self.inlines(content)?,
                other => self.block(other, 0)?,
            }
            if !first {
                let part = self.out.end();
                if !part.is_empty() {
                    self.out.space();
                }
                self.out.append(&part);
                self.out.recycle(part);
            }
        }
        Ok(())
    }
}

/// Returns `true` when a DocBook paragraph with this inline can have a hard
/// line break.
fn can_break(inline: &Inline) -> bool {
    match inline {
        Inline::LineBreak | Inline::Math(..) => true,
        Inline::Emph(items)
        | Inline::Underline(items)
        | Inline::Strong(items)
        | Inline::Strikeout(items)
        | Inline::Superscript(items)
        | Inline::Subscript(items)
        | Inline::SmallCaps(items)
        | Inline::Quoted(_, items) => items.iter().any(can_break),
        Inline::Cite(b) => b.1.iter().any(can_break),
        Inline::Link(b) => b.1.iter().any(can_break),
        // The break can also be in a citation of the description.
        Inline::Image(b) => {
            !b.1.iter()
                .all(|item| matches!(item, Inline::Str(_) | Inline::Space | Inline::SoftBreak))
        }
        Inline::Span(b) => b.1.iter().any(can_break),
        _ => false,
    }
}

/// Returns `true` when no note number, image number or warning depends on the
/// time at which the writer reaches these inlines.
fn can_move(inlines: &[Inline]) -> bool {
    let mut movable = true;
    for inline in inlines {
        weavon_ast::walk::query_inlines(inline, |inline| {
            movable &= !matches!(
                inline,
                Inline::Note(_) | Inline::Image(_) | Inline::Math(..)
            );
        });
    }
    movable
}

fn meta_items(value: &MetaValue) -> std::slice::Iter<'_, MetaValue> {
    match value {
        MetaValue::MetaList(items) => items.iter(),
        other => from_ref(other).iter(),
    }
}

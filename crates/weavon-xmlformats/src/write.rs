use weavon_ast::slicing::CellExt as _;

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
    xml::{XmlLimits, XmlNode, XmlOptions, escape_xml_text_quot, parse_fragment},
};
use weavon_ast::*;
use weavon_core::{
    Context, Extension, FormatId, HtmlMathMethod, LogMessage, Result, TextWriter, TopLevelDivision,
    WrapOption, WriterOptions,
    shared::{
        Quotes, blocks_to_inlines, escape_html,
        meta_context::{meta_to_context, normalize_date},
        sections::make_sections,
        stringify, stringify_meta,
    },
};
use weavon_layout::{Doc, cr, flush, hcat, hsep, literal, nest, nowrap, space, vcat};
use weavon_math::{MathMlFlavor, to_inlines, to_mathml_flavor};
use weavon_templates::Val;

use crate::{Dialect, limit_error, validate::validate, xml_error};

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
    ) -> Result<weavon_ast::Text> {
        let compat = context.compat_mode().is_compat();
        let depth = context.limits.max_nesting_depth;
        let input = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
        validate(doc, depth, input, context.limits.max_table_cells)?;
        let number_sections = self.0.jats() && opts.number_sections;
        let blocks = make_sections(doc.blocks.clone(), number_sections, Some(1), depth)?;
        let remaining_media =
            usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
        let mut writer = Write {
            dialect: self.0,
            opts,
            context,
            depth,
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
        };
        if self.0 == Dialect::Fb2 {
            return writer.fb2(doc, &blocks);
        }
        let body = writer.blocks(&blocks, 0)?;
        let Some(template) = &opts.template else {
            return writer.render(&body);
        };
        let state = RefCell::new(&mut writer);
        let mut vars = meta_to_context(
            &doc.meta,
            &opts.variables,
            depth,
            &mut |blocks| state.write_ref().blocks(blocks, 0),
            &mut |inlines| state.write_ref().inlines_with_breaks(inlines, true),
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
                    authors.push(Val::Simple(vcat([
                        literal("<personname>"),
                        nest(
                            2,
                            vcat([
                                literal(weavon_data::concat3(
                                    "<firstname>",
                                    &(escape(first, false)),
                                    "</firstname>",
                                )),
                                literal(weavon_data::concat3(
                                    "<surname>",
                                    &(escape(last, false)),
                                    "</surname>",
                                )),
                            ]),
                        ),
                        literal("</personname>"),
                    ])));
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
            let mut back = Vec::new();
            for (tag, items) in [
                ("fn-group", &mut writer.notes),
                ("ref-list", &mut writer.refs),
            ] {
                if !items.is_empty() {
                    back.push(container(tag, "", vcat(std::mem::take(items))));
                }
            }
            if !back.is_empty() {
                vars.insert("back", Val::Simple(vcat(back)));
            }
        }
        vars.insert("body", Val::Simple(body));
        let text = writer
            .context
            .render_template_owned(template, vars, writer.width())?;
        writer.finish(text)
    }
}

struct Write<'a> {
    dialect: Dialect,
    opts: &'a WriterOptions,
    context: &'a mut Context,
    depth: usize,
    notes: Vec<Doc>,
    refs: Vec<Doc>,
    bibliography: Vec<(weavon_ast::Text, &'a Fields)>,
    binaries: Vec<Doc>,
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
    /// True inside small capitals of FB2: each `Str` shows in capitals.
    fb2_upper: bool,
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

fn escape(value: &str, fb2: bool) -> String {
    if fb2 {
        return escape_html(value, Quotes::Both);
    }
    let mut result = String::new();
    escape_xml_text_quot(value, &mut result);
    result
}

fn attribute(name: &str, value: &str, fb2: bool) -> String {
    weavon_data::concat5(" ", name, "=\"", &(escape(value, fb2)), "\"")
}

fn tagged(tag: &str, attrs: &str, contents: Doc) -> Doc {
    literal(weavon_data::concat4("<", tag, attrs, ">"))
        + contents
        + literal(weavon_data::concat3("</", tag, ">"))
}

fn container(tag: &str, attrs: &str, contents: Doc) -> Doc {
    vcat([
        literal(weavon_data::concat4("<", tag, attrs, ">")),
        nest(2, contents),
        literal(weavon_data::concat3("</", tag, ">")),
    ])
}

fn empty_tag(tag: &str, attrs: &str) -> Doc {
    literal(weavon_data::concat4("<", tag, attrs, " />"))
}

fn compact_tag(tag: &str, attrs: &str, contents: Doc) -> Doc {
    if contents.is_empty() {
        empty_tag(tag, attrs)
    } else {
        tagged(tag, attrs, contents)
    }
}

impl Write<'_> {
    fn render(&self, doc: &Doc) -> Result<weavon_ast::Text> {
        let (limit, stop) = (self.output_limit(), self.context.layout_stop());
        let text = doc.render_limited_with_stop(self.width(), limit, stop);
        self.context.check_deadline()?;
        self.finish(text.ok_or_else(|| limit_error("XML output size", limit))?)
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

    fn esc(&self, value: &str) -> Doc {
        literal(escape(value, self.fb()))
    }

    fn attr(&self, key: &str, value: &str) -> String {
        attribute(key, value, self.fb())
    }

    fn push_attr(&self, attrs: &mut String, key: &str, value: &str) {
        attrs.push_str(&self.attr(key, value));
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

    fn lines(&self, blocks: Vec<Doc>) -> Doc {
        if self.fb() {
            hcat(blocks)
        } else {
            vcat(blocks)
        }
    }

    fn blocks(&mut self, blocks: &[Block], level: usize) -> Result<Doc> {
        let mut result = Vec::new();
        let previous = self.raw_table;
        for block in blocks {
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
            result.push(self.block(block, level)?);
        }
        self.raw_table = previous;
        Ok(self.lines(result))
    }

    fn block(&mut self, block: &Block, level: usize) -> Result<Doc> {
        self.context.check_deadline()?;
        let docbook = self.dialect.docbook();
        let jats = self.dialect.jats();
        let output = match block {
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
                    self.inlines(inlines)?
                } else {
                    self.paragraph(inlines)?
                }
            }
            Block::Header(b) if jats && self.demote_headers => {
                self.block(&Block::Para(b.2.clone()), level)?
            }
            Block::Header(b) if jats => tagged("title", "", self.inlines_with_breaks(&b.2, true)?),
            // Pandoc loses a heading that starts no section.
            Block::Header(_) if self.compat => Doc::default(),
            Block::Header(b) => {
                let heading = &**b;
                self.section(&heading.1, heading, &[], heading.0.unsigned_abs() as usize)?
            }
            Block::Div(b) => {
                let (a, children) = &**b;
                if a.has_class("section")
                    && !self.demote_headers
                    && let Some((Block::Header(b), rest)) = children.split_first()
                {
                    return self.section(a, b, rest, level);
                }
                if docbook
                    && let Some(kind) = a.classes.iter().find(|class| {
                        weavon_ast::is_name!(
                            class.as_str(),
                            "note" | "tip" | "caution" | "warning" | "important"
                        )
                    })
                {
                    let (title, rest) = if let Some((Block::Div(b), rest)) = children.split_first()
                        && b.0.has_class("title")
                    {
                        (tagged("title", "", self.caption(&b.1)?), rest)
                    } else {
                        (Doc::default(), children.as_slice())
                    };
                    return Ok(container(
                        kind,
                        &self.id(&a.id),
                        vcat([title, self.docbook_child_blocks(rest, level + 1)?]),
                    ));
                }
                if (docbook || self.dialect == Dialect::Tei)
                    && !a.id.is_empty()
                    && let [Block::Para(inlines)] = children.as_slice()
                {
                    return self.paragraph_with_id(inlines, &a.id);
                }
                if docbook {
                    let anchor = if a.id.is_empty() {
                        Doc::default()
                    } else {
                        empty_tag("anchor", &self.id(&a.id))
                    };
                    vcat([anchor, self.docbook_child_blocks(children, level)?])
                } else if jats && a.id == "refs" {
                    self.jats_references(children, level)?
                } else if jats && (!a.id.is_empty() || a.get("lang").is_some()) {
                    self.jats_div(a, children, level)?
                } else {
                    self.blocks(children, level)?
                }
            }
            Block::BlockQuote(blocks) => {
                let tag = if docbook {
                    "blockquote"
                } else if jats {
                    "disp-quote"
                } else if self.fb() {
                    "cite"
                } else {
                    "quote"
                };
                let contents = if self.dialect == Dialect::ArticleAuthoring {
                    self.jats_blocks(blocks, level, jats::is_paragraph)?
                } else if jats {
                    self.jats_blocks(blocks, level, |block| {
                        !matches!(block, Block::Header(_) | Block::HorizontalRule)
                    })?
                } else {
                    self.blocks(blocks, level)?
                };
                if self.fb() {
                    compact_tag(tag, "", contents)
                } else {
                    container(tag, "", contents)
                }
            }
            Block::CodeBlock(b) => {
                let (a, code) = &**b;
                self.code(a, code)?
            }
            Block::BulletList(items) => self.list(None, items, level)?,
            Block::OrderedList(b) => {
                let (a, items) = &**b;
                self.list(Some(*a), items, level)?
            }
            Block::DefinitionList(items) => self.definitions(items, level)?,
            Block::HorizontalRule if self.fb() => empty_tag("empty-line", ""),
            Block::HorizontalRule if docbook || jats => Doc::default(),
            Block::HorizontalRule => empty_tag(
                "milestone",
                " unit=\"undefined\" type=\"separator\" rend=\"line\"",
            ),
            Block::LineBlock(lines) if self.fb() => {
                let mut stanzas = Vec::new();
                let poem = lines;
                let lines = match lines.split_last() {
                    Some((last, lines)) if last.is_empty() => lines,
                    _ => lines,
                };
                for stanza in lines.split(|line| line.is_empty()) {
                    let mut verses = Vec::with_capacity(stanza.len());
                    for line in stanza {
                        verses.push(compact_tag("v", "", self.inlines(line)?));
                    }
                    stanzas.push(compact_tag("stanza", "", hcat(verses)));
                }
                if poem.is_empty() {
                    stanzas.clear();
                }
                compact_tag("poem", "", hcat(stanzas))
            }
            Block::LineBlock(lines) if docbook => {
                let mut docs = Vec::with_capacity(lines.len());
                for line in lines {
                    docs.push(self.inlines(line)?);
                }
                tagged("literallayout", "", vcat(docs))
            }
            Block::LineBlock(lines) => {
                let mut joined = Vec::new();
                for (index, line) in lines.iter().enumerate() {
                    if index > 0 {
                        joined.push(Inline::LineBreak);
                    }
                    joined.extend_from_slice(line);
                }
                self.block(&Block::Para(joined), level)?
            }
            Block::Table(table) => self.table(table, level)?,
            Block::Figure(b) => {
                let (a, caption, body) = &**b;
                self.figure(a, caption, body, level)?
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
                        XmlNode::Text(text) => out.push_str(&escape(&text, true)),
                    }
                }
                literal(out)
            }
            Block::RawBlock(b) if self.raw(&b.0, false) => literal(b.1.clone()),
            Block::RawBlock(..) => Doc::default(),
        };
        Ok(output)
    }

    fn section(
        &mut self,
        a: &Attr,
        (level, heading, title): &(i64, Attr, Vec<Inline>),
        children: &[Block],
        nesting: usize,
    ) -> Result<Doc> {
        let level = *level;
        let unnumbered = heading.has_class("unnumbered");
        if self.dialect.jats() {
            return Ok(self.jats_section(a, unnumbered, title, children, nesting)?);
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
                let mut parts: Vec<&[Inline]> = title
                    .split(|item| matches!(item, Inline::LineBreak))
                    .collect();
                if parts.len() > 1 && parts.last().is_some_and(|part| part.is_empty()) {
                    parts.pop();
                }
                let mut paras = Vec::with_capacity(parts.len());
                for part in parts {
                    let content = self.inlines(part)?;
                    let formula = matches!(part, [Inline::Math(MathType::DisplayMath, _)]);
                    paras.push(if formula {
                        content
                    } else {
                        compact_tag("p", "", content)
                    });
                }
                let title = if title.is_empty() {
                    Doc::default()
                } else {
                    tagged("title", "", hcat(paras))
                };
                let body = self.blocks(children, nesting + 1)?;
                return Ok(compact_tag("section", &attrs, title + body));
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
        let title = tagged(
            if self.dialect == Dialect::Tei {
                "head"
            } else {
                "title"
            },
            "",
            self.inlines_with_breaks(title, true)?,
        );
        let body = if children.is_empty() && docbook {
            vcat([literal("<para>"), literal("</para>")])
        } else if children.is_empty() && self.dialect == Dialect::Tei {
            literal("<p></p>")
        } else {
            self.blocks(children, nesting + 1)?
        };
        Ok(container(&tag, &attrs, vcat([title, body])))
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

    fn paragraph(&mut self, inlines: &[Inline]) -> Result<Doc> {
        self.paragraph_with_id(inlines, "")
    }

    fn paragraph_with_id(&mut self, inlines: &[Inline], id: &str) -> Result<Doc> {
        let attrs = self.id(id);
        let saved = std::mem::take(&mut self.hard_break);
        let contents = self.inlines(inlines)?;
        let hard_break = std::mem::replace(&mut self.hard_break, saved);
        Ok(if self.dialect.docbook() && hard_break {
            flush(tagged("literallayout", &attrs, nowrap(contents)))
        } else if self.dialect.docbook() {
            container("para", &attrs, contents)
        } else if self.fb() {
            compact_tag("p", "", contents)
        } else {
            tagged("p", &attrs, contents)
        })
    }

    fn caption(&mut self, blocks: &[Block]) -> Result<Doc> {
        let mut result = Vec::new();
        for block in blocks {
            result.push(match block {
                Block::Plain(content) | Block::Para(content) => self.inlines(content)?,
                other => self.block(other, 0)?,
            });
        }
        Ok(weavon_layout::hsep(result))
    }
}

fn meta_items(value: &MetaValue) -> std::slice::Iter<'_, MetaValue> {
    match value {
        MetaValue::MetaList(items) => items.iter(),
        other => from_ref(other).iter(),
    }
}

fn roman_style(style: ListNumberStyle) -> (&'static str, &'static str) {
    match style {
        ListNumberStyle::LowerRoman => ("lowerroman", "roman-lower"),
        ListNumberStyle::UpperRoman => ("upperroman", "roman-upper"),
        ListNumberStyle::LowerAlpha => ("loweralpha", "alpha-lower"),
        ListNumberStyle::UpperAlpha => ("upperalpha", "alpha-upper"),
        _ => ("arabic", "order"),
    }
}

fn marker(number: i64, attr: ListAttributes) -> String {
    let label = match attr.style {
        ListNumberStyle::UpperAlpha | ListNumberStyle::LowerAlpha if (1..=26).contains(&number) => {
            let first = if attr.style == ListNumberStyle::UpperAlpha {
                b'A'
            } else {
                b'a'
            };
            char::from(first + (number as u8 - 1)).to_string()
        }
        ListNumberStyle::UpperRoman | ListNumberStyle::LowerRoman
            if (1..=3999).contains(&number) =>
        {
            let mut current = number;
            let mut text = String::new();
            for (n, ch) in [
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ] {
                while current >= n {
                    current -= n;
                    text.push_str(ch);
                }
            }
            if attr.style == ListNumberStyle::LowerRoman {
                text.make_ascii_lowercase();
            }
            text
        }
        _ => number.to_string(),
    };
    match attr.delim {
        ListNumberDelim::OneParen => weavon_data::concat2(&label, ")"),
        ListNumberDelim::TwoParens => weavon_data::concat3("(", &label, ")"),
        _ => weavon_data::concat2(&label, "."),
    }
}

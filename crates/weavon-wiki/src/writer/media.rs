//! The MediaWiki writer. It uses the layout engine, because Pandoc puts one
//! blank line at most between blocks and drops spaces at the ends of lines.

use crate::CrateResult as Result;
use weavon_ast::{
    Alignment, Attr, Block, Inline, ListAttributes, ListNumberStyle, MathType, QuoteType, Row,
    Table, Target,
};
use weavon_core::shared::{Quotes, escape_html, is_html5_attribute, stringify, text_from};
use weavon_core::{FormatId, WrapOption};
use weavon_layout::{Doc, blankline, chomp, cr, empty, literal, literal_static, space, vcat};

use super::tables::span;
use super::{Writer, output_error};
use crate::inline::url_start;

type Definitions = [(Vec<Inline>, Vec<Vec<Block>>)];

impl Writer<'_> {
    pub(super) fn media_page(&mut self, blocks: &[Block]) -> Result<String> {
        let mut page = self.media(blocks, 0)?;
        if self.media_notes {
            page = page + cr() + literal_static("<references />");
        }
        self.media_text(&page)
    }

    pub(super) fn media(&mut self, blocks: &[Block], depth: usize) -> Result<Doc> {
        self.depth(depth)?;
        if depth == 0 {
            self.media_marker_bytes = 0;
        }
        let mut docs = Vec::with_capacity(blocks.len());
        for block in blocks {
            docs.push(self.media_block(block, depth)?);
        }
        Ok(vcat(docs))
    }

    fn media_block(&mut self, block: &Block, depth: usize) -> Result<Doc> {
        Ok(match block {
            Block::Plain(items) => self.media_inlines(items, depth)?,
            Block::Para(items) => {
                if let [Inline::Image(b)] = items.as_slice()
                    && let Some(title) = b.2.title.strip_prefix("fig:")
                {
                    let image = self.media_image(&b.0, &b.1, &b.2, Some(title), depth)?;
                    return Ok(image + cr());
                }
                let text = self.media_inlines(items, depth)?;
                self.media_paragraph(starts_with_markup(items), text)
            }
            Block::LineBlock(lines) => {
                let mut text = empty();
                for (index, line) in lines.iter().enumerate() {
                    if index > 0 {
                        text += line_break();
                    }
                    text += self.media_inlines(line, depth + 1)?;
                }
                let markup = lines.first().is_some_and(|line| starts_with_markup(line));
                self.media_paragraph(markup, text)
            }
            Block::Header(b) => {
                let (level, attr, items) = &**b;
                let count = usize::try_from((*level).max(0)).unwrap_or(usize::MAX);
                self.output_size(count.saturating_mul(2))?;
                let marks = "=".repeat(count);
                let id = if attr.id.is_empty() || attr.id == stringify(items).replace(' ', "_") {
                    empty()
                } else {
                    let id = escape_html(&attr.id, Quotes::Double);
                    literal(weavon_data::concat3("<span id=\"", &id, "\"></span>")) + cr()
                };
                let text = self.media_inlines(items, depth)?;
                id + literal(marks.as_str())
                    + space()
                    + text
                    + space()
                    + literal(marks)
                    + blankline()
            }
            Block::HorizontalRule => blankline() + literal_static("-----") + blankline(),
            Block::CodeBlock(b) => literal(code(&b.0, &b.1)),
            Block::RawBlock(b) if is_raw(&b.0) => literal(b.1.as_str()),
            Block::RawBlock(_) => empty(),
            Block::BlockQuote(blocks) => {
                let body = chomp(self.media(blocks, depth + 1)?);
                literal_static("<blockquote>") + body + cr() + literal_static("</blockquote>")
            }
            Block::BulletList(items) => self.media_list(None, items, depth + 1)?,
            Block::OrderedList(b) => self.media_list(Some(&b.0), &b.1, depth + 1)?,
            Block::DefinitionList(terms) => self.media_definitions(terms, depth + 1)?,
            Block::Table(table) => self.media_table(table, depth + 1)?,
            Block::Div(b) => self.media_div(&b.0, &b.1, depth + 1)?,
            Block::Figure(b) => {
                let mut attr = b.0.clone();
                attr.classes.insert(0, text_from("figure"));
                self.media_div(&attr, &b.2, depth + 1)?
            }
        })
    }

    fn media_div(&mut self, attr: &Attr, blocks: &[Block], depth: usize) -> Result<Doc> {
        let body = self.media(blocks, depth)?;
        let start = literal(weavon_data::concat3("<div", &html_attr(attr), ">"));
        Ok(start + cr() + body + cr() + literal_static("</div>") + blankline())
    }

    fn media_paragraph(&self, markup: bool, text: Doc) -> Doc {
        if self.media_html {
            return literal_static("<p>") + text + literal_static("</p>");
        }
        let start = if markup { "<nowiki></nowiki>" } else { "" };
        let end = if self.media_markers.is_empty() {
            blankline()
        } else {
            empty()
        };
        literal_static(start) + text + end
    }

    fn media_in_list(
        &mut self,
        html: bool,
        marker: char,
        body: &mut dyn FnMut(&mut Self) -> Result<Doc>,
    ) -> Result<Doc> {
        let outer = (self.media_html, self.media_checked);
        self.media_html = html;
        self.media_checked = true;
        if !self.media_html {
            self.media_markers.push(marker);
        }
        let result = body(self);
        let end = if self.media_html || self.media_markers.len() == 1 {
            blankline()
        } else {
            empty()
        };
        if !self.media_html {
            self.media_markers.pop();
        }
        (self.media_html, self.media_checked) = outer;
        Ok(result? + end)
    }

    /// Writes an item of a list without the space at its end. A list of wiki
    /// markup has no space at its end, and a search for it reads each level below.
    fn media_item(&mut self, item: &[Block], depth: usize) -> Result<Doc> {
        self.depth(depth)?;
        let mut docs = Vec::with_capacity(item.len());
        for block in item {
            docs.push(self.media_block(block, depth)?);
        }
        for block in item.iter().rev() {
            let is_list = matches!(
                block,
                Block::BulletList(_) | Block::OrderedList(_) | Block::DefinitionList(_)
            );
            let Some(doc) = docs.pop() else { break };
            let doc = if is_list && !self.media_html {
                doc
            } else {
                chomp(doc)
            };
            if !doc.is_empty() {
                docs.push(doc);
                break;
            }
        }
        Ok(vcat(docs))
    }

    /// The markers of the outer lists and `marker`. Each level repeats the outer
    /// markers, so the size check comes before the page is complete.
    fn media_marker(&mut self, marker: &str) -> Result<Doc> {
        let outer = self.media_markers.len().saturating_sub(1);
        let outer = weavon_core::shared::str_to(&self.media_markers, outer);
        let text = weavon_data::concat2(outer, marker);
        self.media_marker_bytes += text.len();
        self.output_size(self.media_marker_bytes)?;
        Ok(literal(text))
    }

    fn media_list(
        &mut self,
        attr: Option<&ListAttributes>,
        items: &[Vec<Block>],
        depth: usize,
    ) -> Result<Doc> {
        self.depth(depth)?;
        let marker = if attr.is_some() { '#' } else { '*' };
        let html = self.media_html || !self.media_checked && needs_html(attr, items);
        self.media_in_list(html, marker, &mut |writer| {
            let mut docs = Vec::with_capacity(items.len());
            for item in items {
                docs.push(if writer.media_html {
                    let body = writer.media_item(item, depth)?;
                    literal_static("<li>") + body + literal_static("</li>")
                } else {
                    let marker = if attr.is_some() { "#" } else { "*" };
                    let marker = writer.media_marker(marker)?;
                    marker.spaced(writer.media_item(item, depth)?)
                });
            }
            let docs = vcat(docs);
            if !writer.media_html {
                return Ok(docs);
            }
            let tag = if attr.is_some() { "ol" } else { "ul" };
            let attr = attr.map(list_attr).unwrap_or_default();
            let start = weavon_data::concat4("<", tag, &attr, ">");
            Ok(literal(start) + cr() + docs + literal(weavon_data::concat3("</", tag, ">")))
        })
    }

    fn media_definitions(&mut self, terms: &Definitions, depth: usize) -> Result<Doc> {
        self.depth(depth)?;
        let html = self.media_html
            || !self.media_checked && terms.iter().any(|(_, bodies)| needs_html(None, bodies));
        self.media_in_list(html, ';', &mut |writer| {
            let mut docs = Vec::with_capacity(terms.len());
            for (term, bodies) in terms {
                writer.media_in_term = true;
                let term = chomp(writer.media_inlines(term, depth)?);
                // Pandoc keeps no outer value, so the text after a list in a
                // note of a term is not term text.
                writer.media_in_term = false;
                docs.push(if writer.media_html {
                    literal_static("<dt>") + term + literal_static("</dt>")
                } else {
                    writer.media_marker(";")?.spaced(term)
                });
                for body in bodies {
                    docs.push(if writer.media_html {
                        let body = writer.media_item(body, depth)?;
                        literal_static("<dd>") + body + literal_static("</dd>")
                    } else {
                        writer.media_marker(": ")? + writer.media_item(body, depth)?
                    });
                }
            }
            let docs = vcat(docs);
            Ok(if writer.media_html {
                literal_static("<dl>") + cr() + docs + literal_static("</dl>")
            } else {
                docs
            })
        })
    }

    fn media_table(&mut self, table: &Table, depth: usize) -> Result<Doc> {
        self.depth(depth)?;
        let width = table.col_specs.len();
        let heads = (table.head.rows.iter()).map(|row| (row, width));
        let bodies = table.bodies.iter().flat_map(|body| {
            let columns = usize::try_from(body.row_head_columns).unwrap_or(0);
            let heads = body.head.iter().map(|row| (row, width));
            heads.chain(body.body.iter().map(move |row| (row, columns)))
        });
        let foot = table.foot.rows.iter().map(|row| (row, width));
        let rows: Vec<_> = heads.chain(bodies).chain(foot).collect();
        self.charge_spans(rows.iter().map(|(row, _)| *row))?;

        let mut attr = table.attr.clone();
        attr.classes.insert(0, text_from("wikitable"));
        let mut docs = vec![literal(weavon_data::concat2("{|", &html_attr(&attr)))];
        if !table.caption.long.is_empty() {
            docs.push(literal_static("|+ ") + chomp(self.media(&table.caption.long, depth)?));
        }
        let mut occupancy = vec![0; width];
        for (index, (row, heads)) in rows.iter().enumerate() {
            docs.push(literal(weavon_data::concat2("|-", &html_attr(&row.attr))));
            self.media_row(
                &mut docs,
                table,
                (index, row, *heads),
                &mut occupancy,
                depth,
            )?;
        }
        docs.push(literal_static("|}"));
        Ok(vcat(docs) + blankline())
    }

    fn media_row(
        &mut self,
        docs: &mut Vec<Doc>,
        table: &Table,
        (index, row, head_columns): (usize, &Row, usize),
        occupancy: &mut [usize],
        depth: usize,
    ) -> Result<()> {
        let mut column = 0;
        for cell in &row.cells {
            while occupancy.get(column).is_some_and(|&end| end > index) {
                column += 1;
            }
            if column >= occupancy.len() {
                break;
            }
            let align = if cell.align == Alignment::AlignDefault {
                table
                    .col_specs
                    .get(column)
                    .map_or(cell.align, |col| col.align)
            } else {
                cell.align
            };
            let mut attr = cell.attr.clone();
            for (name, span) in [("rowspan", cell.row_span), ("colspan", cell.col_span)] {
                if span > 1 {
                    (attr.attributes).push((text_from(name), span.to_string().into()));
                }
            }
            if let Some(align) = alignment_name(align) {
                let style = weavon_data::concat3("text-align: ", align, ";");
                (attr.attributes).push((text_from("style"), style.into()));
            }
            let mut start = String::from(if column < head_columns { "!" } else { "|" });
            if !attr.is_empty() {
                weavon_data::push2(&mut start, &html_attr(&attr), "|");
            }
            let body = chomp(self.media(&cell.content, depth)?);
            docs.push(literal(start) + space() + body);
            let next = column.saturating_add(span(cell.col_span));
            let last = next.min(occupancy.len());
            occupancy
                .get_mut(column..last)
                .unwrap_or_default()
                .fill(index.saturating_add(span(cell.row_span)));
            column = next;
        }
        Ok(())
    }

    pub(super) fn media_inlines(&mut self, items: &[Inline], depth: usize) -> Result<Doc> {
        self.depth(depth)?;
        let mut out = empty();
        for (index, item) in items.iter().enumerate() {
            let before = index.checked_sub(1).and_then(|index| items.get(index));
            // A link in a link is a `<span>`.
            let bracket = match item {
                Inline::Link(..) => !self.media_in_link,
                Inline::Image(..) => true,
                _ => false,
            };
            if bracket && matches!(before, Some(Inline::Str(text)) if text.ends_with('[')) {
                out += literal_static("<nowiki/>");
            }
            out += self.media_inline(item, depth)?;
        }
        Ok(out)
    }

    fn media_text(&self, doc: &Doc) -> Result<String> {
        let limit = usize::try_from(self.output_limit).unwrap_or(usize::MAX);
        doc.render_limited(limit).ok_or_else(output_error)
    }

    fn media_inline(&mut self, item: &Inline, depth: usize) -> Result<Doc> {
        let (start, items, end) = match item {
            Inline::Str(text) if self.media_in_term => {
                let text = escape_html(text, Quotes::Double);
                return Ok(literal(text.replace(':', "<nowiki>:</nowiki>")));
            }
            Inline::Str(text) if text.contains("://") => {
                let text = escape_html(text, Quotes::Double);
                return Ok(literal(weavon_data::concat3(
                    "<nowiki>",
                    &text,
                    "</nowiki>",
                )));
            }
            Inline::Str(text) => return Ok(literal(escape_html(text, Quotes::Double))),
            Inline::SoftBreak
                if self.options.wrap_text == WrapOption::WrapPreserve
                    && self.media_markers.is_empty() =>
            {
                return Ok(cr());
            }
            Inline::Space | Inline::SoftBreak => return Ok(space()),
            Inline::LineBreak => return Ok(line_break()),
            Inline::Emph(items) => ("''", items, "''"),
            Inline::Strong(items) => ("'''", items, "'''"),
            Inline::Underline(items) => ("<u>", items, "</u>"),
            Inline::Strikeout(items) => ("<s>", items, "</s>"),
            Inline::Superscript(items) => ("<sup>", items, "</sup>"),
            Inline::Subscript(items) => ("<sub>", items, "</sub>"),
            Inline::Quoted(QuoteType::DoubleQuote, items) => ("“", items, "”"),
            Inline::Quoted(QuoteType::SingleQuote, items) => ("‘", items, "’"),
            Inline::SmallCaps(items) => ("", items, ""),
            Inline::Cite(b) => ("", &b.1, ""),
            Inline::Code(b) => {
                let text = escape_html(&b.1, Quotes::Double);
                return Ok(literal(weavon_data::concat3("<code>", &text, "</code>")));
            }
            Inline::Math(kind, text) => {
                let display = match kind {
                    MathType::DisplayMath => "block",
                    MathType::InlineMath => "inline",
                };
                return Ok(literal(weavon_data::concat5(
                    "<math display=\"",
                    display,
                    "\">",
                    text,
                    "</math>",
                )));
            }
            Inline::RawInline(b) if is_raw(&b.0) => return Ok(literal(b.1.as_str())),
            Inline::RawInline(_) => return Ok(empty()),
            Inline::Link(b) if self.media_in_link => {
                return self.media_span(&b.0, &b.1, depth + 1);
            }
            Inline::Link(b) => return self.media_link(&b.1, &b.2, depth + 1),
            Inline::Image(b) => return self.media_image(&b.0, &b.1, &b.2, None, depth + 1),
            Inline::Note(blocks) => {
                self.media_notes = true;
                let checked = std::mem::take(&mut self.media_checked);
                let body = self.media(blocks, depth + 1)?;
                self.media_checked = checked;
                let body = self.media_text(&body)?;
                return Ok(literal(weavon_data::concat3(
                    "<ref>",
                    body.trim_matches('\n'),
                    "</ref>",
                )));
            }
            Inline::Span(b) => return self.media_span(&b.0, &b.1, depth + 1),
        };
        let body = self.media_inlines(items, depth + 1)?;
        Ok(literal_static(start) + body + literal_static(end))
    }

    fn media_span(&mut self, attr: &Attr, items: &[Inline], depth: usize) -> Result<Doc> {
        let mut attr = attr.clone();
        for (key, _) in &mut attr.attributes {
            if key == "key" {
                *key = text_from("data-key");
            }
        }
        let start = weavon_data::concat3("<span", &html_attr(&attr), ">");
        let body = self.media_inlines(items, depth)?;
        Ok(literal(start) + body + literal_static("</span>"))
    }

    fn media_link(&mut self, items: &[Inline], target: &Target, depth: usize) -> Result<Doc> {
        self.media_in_link = true;
        let label = self.media_inlines(items, depth);
        self.media_in_link = false;
        let label = self.media_text(&label?)?;
        let url = target.url.strip_prefix('/').unwrap_or(&target.url);
        Ok(literal(if url_start(url) {
            if matches!(items, [Inline::Str(text)] if text == url) {
                url.to_owned()
            } else {
                weavon_data::concat5("[", url, " ", &label, "]")
            }
        } else if label == target.url {
            weavon_data::concat3("[[", url, "]]")
        } else {
            weavon_data::concat5("[[", url, "|", &label, "]]")
        }))
    }

    /// `thumb` is the title, without its prefix `fig:`, of an image that is a
    /// paragraph of its own.
    fn media_image(
        &mut self,
        attr: &Attr,
        alt: &[Inline],
        target: &Target,
        thumb: Option<&str>,
        depth: usize,
    ) -> Result<Doc> {
        // The page can have no label, so its markers do not count.
        let marker_bytes = self.media_marker_bytes;
        let label = self.media_inlines(alt, depth)?;
        self.media_marker_bytes = marker_bytes;
        let label = self.media_text(&label)?;
        let url = &target.url;
        if is_external(url) {
            let url = weavon_data::concat3("<nowiki></nowiki>", url, "<nowiki></nowiki>");
            return Ok(literal(url));
        }
        let size = self.image_size(attr, "");
        let mut out = weavon_data::concat2("[[File:", url);
        if thumb.is_some() {
            out.push_str("|thumb|none");
        }
        if !size.is_empty() {
            weavon_data::push3(&mut out, "|", &size, "px");
        }
        if !attr.classes.is_empty() {
            weavon_data::push2(&mut out, "|class=", &attr.classes.join(" "));
        }
        if let Some(title) = thumb {
            let alt = if title.is_empty() { &label } else { title };
            if !alt.is_empty() {
                weavon_data::push2(&mut out, "|alt=", alt);
            }
        }
        let label = if label.is_empty() && thumb.is_none() {
            target.title.as_str()
        } else {
            &label
        };
        if !label.is_empty() {
            weavon_data::push2(&mut out, "|", label);
        }
        out.push_str("]]");
        self.output_size(out.len())?;
        Ok(literal(out))
    }
}

fn is_external(url: &str) -> bool {
    url_start(url) || url.starts_with("data:")
}

fn is_raw(format: &weavon_ast::Format) -> bool {
    *format == FormatId::Mediawiki || *format == FormatId::Html
}

fn line_break() -> Doc {
    literal_static("<br />") + cr()
}

fn starts_with_markup(items: &[Inline]) -> bool {
    first_text(items).is_some_and(|text| text.starts_with(['*', '#', ':', ';']))
}

fn first_text(items: &[Inline]) -> Option<&str> {
    items.iter().find_map(|item| match item {
        Inline::Str(text) => Some(text.as_str()).filter(|text| !text.is_empty()),
        Inline::Space | Inline::SoftBreak => None,
        Inline::RawInline(b) => is_raw(&b.0).then_some(b.1.as_str()),
        Inline::SmallCaps(items) => first_text(items),
        Inline::Cite(b) => first_text(&b.1),
        _ => Some(""),
    })
}

fn code(attr: &Attr, code: &str) -> String {
    let mut classes = attr.classes.iter();
    let Some(lang) = classes.find(|name| super::is_highlight_language(name)) else {
        let class = if attr.classes.is_empty() {
            String::new()
        } else {
            let classes = attr.classes.join(" ");
            weavon_data::concat3(" class=\"", &escape_html(&classes, Quotes::Double), "\"")
        };
        let code = escape_html(code, Quotes::Double);
        return weavon_data::concat5("<pre", &class, ">", &code, "</pre>");
    };
    let line = if attr.has_class("numberLines") || attr.has_class("numberSource") {
        " line"
    } else {
        ""
    };
    let start = attr.get("startFrom").map_or_else(String::new, |start| {
        weavon_data::concat3(" start=\"", &escape_html(start, Quotes::Double), "\"")
    });
    weavon_data::concat_slices(&[
        "<syntaxhighlight lang=\"",
        &escape_html(lang, Quotes::Double),
        "\"",
        line,
        &start,
        ">",
        code,
        "</syntaxhighlight>",
    ])
}

fn list_attr(attr: &ListAttributes) -> String {
    let mut out = String::new();
    if attr.start != 1 {
        weavon_data::push_wrap_i64(&mut out, " start=\"", attr.start, "\"");
    }
    let style = match attr.style {
        ListNumberStyle::DefaultStyle => return out,
        ListNumberStyle::Decimal => "decimal",
        ListNumberStyle::Example => "example",
        ListNumberStyle::LowerRoman => "lower-roman",
        ListNumberStyle::UpperRoman => "upper-roman",
        ListNumberStyle::LowerAlpha => "lower-alpha",
        ListNumberStyle::UpperAlpha => "upper-alpha",
    };
    weavon_data::push3(&mut out, " style=\"list-style-type: ", style, ";\"");
    out
}

/// Tells whether MediaWiki list markup cannot hold this list, so it is
/// written as an HTML list. Wiki markup holds an item that is empty, a
/// single paragraph, or a nested list or definition list after at most
/// one paragraph, when each nested list can use wiki markup too.
fn needs_html(attr: Option<&ListAttributes>, items: &[Vec<Block>]) -> bool {
    let mut pending = vec![(attr, items)];
    while let Some((attr, items)) = pending.pop() {
        if attr.is_some_and(|attr| {
            attr.start != 1
                || !matches!(
                    attr.style,
                    ListNumberStyle::DefaultStyle | ListNumberStyle::Decimal
                )
        }) {
            return true;
        }
        for item in items {
            match item.as_slice() {
                [] | [Block::Plain(_) | Block::Para(_)] => {}
                [Block::Plain(_) | Block::Para(_), last] | [last] => match last {
                    Block::DefinitionList(terms) => {
                        pending.extend(terms.iter().map(|(_, bodies)| (None, bodies.as_slice())));
                    }
                    Block::BulletList(items) => pending.push((None, items)),
                    Block::OrderedList(b) => pending.push((Some(&b.0), &b.1)),
                    _ => return true,
                },
                _ => return true,
            }
        }
    }
    false
}

fn alignment_name(align: Alignment) -> Option<&'static str> {
    match align {
        Alignment::AlignLeft => Some("left"),
        Alignment::AlignRight => Some("right"),
        Alignment::AlignCenter => Some("center"),
        Alignment::AlignDefault => None,
    }
}

fn html_attr(attr: &Attr) -> String {
    let mut out = String::new();
    if !attr.id.is_empty() {
        weavon_data::push3(
            &mut out,
            " id=\"",
            &escape_html(&attr.id, Quotes::Double),
            "\"",
        );
    }
    if !attr.classes.is_empty() {
        weavon_data::push3(
            &mut out,
            " class=\"",
            &(escape_html(&attr.classes.join(" "), Quotes::Double)),
            "\"",
        );
    }
    for (key, value) in &attr.attributes {
        // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> applies the HTML5 writer rule, so other names get a `data-` prefix.
        let prefix = if is_html5_attribute(key) { "" } else { "data-" };
        weavon_data::push_slices(
            &mut out,
            &[
                " ",
                prefix,
                &escape_html(key, Quotes::Double),
                "=\"",
                &escape_html(value, Quotes::Double),
                "\"",
            ],
        );
    }
    out
}

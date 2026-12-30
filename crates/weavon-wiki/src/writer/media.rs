//! The MediaWiki writer. It uses the layout engine, because Pandoc puts one
//! blank line at most between blocks and drops spaces at the ends of lines.

use crate::CrateResult as Result;
use crate::gather::{Put as _, one};
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{
    Alignment, Attr, Block, Inline, ListAttributes, ListNumberStyle, MathType, QuoteType, Row,
    Table, Target,
};
use weavon_core::shared::{Quotes, escape_html, escape_html_into, is_html5_attribute, stringify};
use weavon_core::{FormatId, WrapOption};

use super::page::Page;
use super::tables::span;
use super::{Writer, output_error};
use crate::inline::url_start;

const PLAIN: u8 = 0;
/// A character that some text needs an escape for.
const SPECIAL: u8 = 1;
/// A character that is not printable ASCII.
const WIDE: u8 = 2;

static CLASSES: [u8; 256] = {
    let mut classes = [WIDE; 256];
    let mut byte = 0;
    while byte < 0x80 {
        classes[byte as usize] = match byte {
            b'"' | b'&' | b':' | b'<' | b'>' => SPECIAL,
            b' '..=b'~' => PLAIN,
            _ => WIDE,
        };
        byte += 1;
    }
    classes
};

fn class(byte: u8) -> u8 {
    CLASSES.copy_at(usize::from(byte))
}

type Definitions = [(Vec<Inline>, Vec<Vec<Block>>)];

impl Writer<'_> {
    pub(super) fn media_page(&mut self, blocks: &[Block]) -> Result<String> {
        let mut page = self.media_part();
        self.media(&mut page, blocks, 0)?;
        if self.media_notes {
            page.cr();
            page.ascii("<references />");
        }
        page.finish().ok_or_else(output_error)
    }

    fn media_part(&self) -> Page {
        Page::new(usize::try_from(self.output_limit).unwrap_or(usize::MAX))
    }

    pub(super) fn media(&mut self, out: &mut Page, blocks: &[Block], depth: usize) -> Result<()> {
        if depth == 0 {
            self.media_marker_bytes = 0;
        }
        self.depth(depth)?;
        let mut below = false;
        for block in blocks {
            let before = out.mark();
            if below {
                out.cr();
            }
            let start = out.mark();
            self.media_block(out, block, depth)?;
            if out.mark() == start {
                out.chomp(before);
            } else {
                below = true;
            }
        }
        Ok(())
    }

    fn media_block(&mut self, out: &mut Page, block: &Block, depth: usize) -> Result<()> {
        match block {
            Block::Plain(items) => self.media_inlines(out, items, depth)?,
            Block::Para(items) => {
                if let [Inline::Image(b)] = items.as_slice()
                    && let Some(title) = b.2.title.strip_prefix("fig:")
                {
                    self.media_image(out, &b.0, &b.1, &b.2, Some(title), depth)?;
                    out.cr();
                    return Ok(());
                }
                self.media_paragraph(out, starts_with_markup(items));
                self.media_inlines(out, items, depth)?;
                self.media_paragraph_end(out);
            }
            Block::LineBlock(lines) => {
                let markup = lines.first().is_some_and(|line| starts_with_markup(line));
                self.media_paragraph(out, markup);
                for (index, line) in lines.iter().enumerate() {
                    if index > 0 {
                        line_break(out);
                    }
                    self.media_inlines(out, line, depth + 1)?;
                }
                self.media_paragraph_end(out);
            }
            Block::Header(b) => {
                let (level, attr, items) = &**b;
                let count = usize::try_from((*level).max(0)).unwrap_or(usize::MAX);
                self.output_size(count.saturating_mul(2))?;
                let marks = "=".repeat(count);
                if !attr.id.is_empty() && attr.id != stringify(items).replace(' ', "_") {
                    let id = escape_html(&attr.id, Quotes::Double);
                    out.parts(&["<span id=\"", &id, "\"></span>"]);
                    out.cr();
                }
                out.text(&marks);
                out.space();
                self.media_inlines(out, items, depth)?;
                out.space();
                out.text(&marks);
                out.blankline();
            }
            Block::HorizontalRule => {
                out.blankline();
                out.ascii("-----");
                out.blankline();
            }
            Block::CodeBlock(b) => code(out, &b.0, &b.1),
            Block::RawBlock(b) if is_raw(&b.0) => out.text(&b.1),
            Block::RawBlock(_) => {}
            Block::BlockQuote(blocks) => {
                out.ascii("<blockquote>");
                let start = out.mark();
                self.media(out, blocks, depth + 1)?;
                out.chomp(start);
                out.cr();
                out.ascii("</blockquote>");
            }
            Block::BulletList(items) => self.media_list(out, None, items, depth + 1)?,
            Block::OrderedList(b) => self.media_list(out, Some(&b.0), &b.1, depth + 1)?,
            Block::DefinitionList(terms) => self.media_definitions(out, terms, depth + 1)?,
            Block::Table(table) => self.media_table(out, table, depth + 1)?,
            Block::Div(b) => self.media_div(out, "", &b.0, &b.1, depth + 1)?,
            Block::Figure(b) => self.media_div(out, "figure", &b.0, &b.2, depth + 1)?,
        }
        Ok(())
    }

    fn media_div(
        &mut self,
        out: &mut Page,
        class: &str,
        attr: &Attr,
        blocks: &[Block],
        depth: usize,
    ) -> Result<()> {
        out.parts(&["<div", &html_attr(class, attr, &[]), ">"]);
        out.cr();
        self.media(out, blocks, depth)?;
        out.cr();
        out.ascii("</div>");
        out.blankline();
        Ok(())
    }

    fn media_paragraph(&self, out: &mut Page, markup: bool) {
        if self.media_html {
            out.ascii("<p>");
        } else if markup {
            out.ascii("<nowiki></nowiki>");
        }
    }

    fn media_paragraph_end(&self, out: &mut Page) {
        if self.media_html {
            out.ascii("</p>");
        } else if self.media_markers.is_empty() {
            out.blankline();
        }
    }

    fn media_in_list(
        &mut self,
        out: &mut Page,
        html: bool,
        marker: &str,
        body: &mut dyn FnMut(&mut Self, &mut Page) -> Result<()>,
    ) -> Result<()> {
        let outer = (self.media_html, self.media_checked);
        self.media_html = html;
        self.media_checked = true;
        if !self.media_html {
            self.media_markers.push_str(marker);
        }
        let result = body(self, out);
        if self.media_html || self.media_markers.len() == 1 {
            out.blankline();
        }
        if !self.media_html {
            self.media_markers.pop();
        }
        (self.media_html, self.media_checked) = outer;
        result
    }

    fn media_item(&mut self, out: &mut Page, item: &[Block], depth: usize) -> Result<()> {
        let start = out.mark();
        self.media(out, item, depth)?;
        out.chomp(start);
        Ok(())
    }

    fn media_element(
        &mut self,
        out: &mut Page,
        [open, close]: [&str; 2],
        body: &[Block],
        depth: usize,
    ) -> Result<()> {
        out.ascii(open);
        self.media_item(out, body, depth)?;
        out.ascii(close);
        Ok(())
    }

    /// Each level repeats the outer markers, so the size check comes before the
    /// page is complete.
    fn media_marker(&mut self, out: &mut Page, marker: &str) -> Result<()> {
        let outer = self.media_markers.len().saturating_sub(1);
        let outer = weavon_core::shared::str_to(&self.media_markers, outer);
        self.media_marker_bytes += outer.len() + marker.len();
        out.parts(&[outer, marker]);
        self.output_size(self.media_marker_bytes)
    }

    fn media_list(
        &mut self,
        out: &mut Page,
        attr: Option<&ListAttributes>,
        items: &[Vec<Block>],
        depth: usize,
    ) -> Result<()> {
        self.depth(depth)?;
        let marker = if attr.is_some() { "#" } else { "*" };
        let html = self.media_html || !self.media_checked && needs_html(attr, items);
        self.media_in_list(out, html, marker, &mut |writer, out| {
            let tag = if attr.is_some() { "ol" } else { "ul" };
            if writer.media_html {
                let attr = attr.map(list_attr).unwrap_or_default();
                out.parts(&["<", tag, &attr, ">"]);
                out.cr();
            }
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.cr();
                }
                if writer.media_html {
                    writer.media_element(out, ["<li>", "</li>"], item, depth)?;
                } else {
                    writer.media_marker(out, marker)?;
                    let before = out.mark();
                    out.space();
                    let start = out.mark();
                    writer.media_item(out, item, depth)?;
                    if out.mark() == start {
                        out.chomp(before);
                    }
                }
            }
            if writer.media_html {
                out.parts(&["</", tag, ">"]);
            }
            Ok(())
        })
    }

    fn media_definitions(
        &mut self,
        out: &mut Page,
        terms: &Definitions,
        depth: usize,
    ) -> Result<()> {
        self.depth(depth)?;
        let html = self.media_html
            || !self.media_checked && terms.iter().any(|(_, bodies)| needs_html(None, bodies));
        self.media_in_list(out, html, ";", &mut |writer, out| {
            if writer.media_html {
                out.ascii("<dl>");
                out.cr();
            }
            for (index, (term, bodies)) in terms.iter().enumerate() {
                if index > 0 {
                    out.cr();
                }
                let before = if writer.media_html {
                    out.ascii("<dt>");
                    None
                } else {
                    writer.media_marker(out, ";")?;
                    let before = out.mark();
                    out.space();
                    Some(before)
                };
                let start = out.mark();
                writer.media_in_term = true;
                writer.media_inlines(out, term, depth)?;
                // Pandoc keeps no outer value, so the text after a list in a
                // note of a term is not term text.
                writer.media_in_term = false;
                out.chomp(start);
                match before {
                    None => out.ascii("</dt>"),
                    Some(before) if out.mark() == start => out.chomp(before),
                    Some(_) => {}
                }
                for body in bodies {
                    out.cr();
                    if writer.media_html {
                        writer.media_element(out, ["<dd>", "</dd>"], body, depth)?;
                    } else {
                        writer.media_marker(out, ": ")?;
                        writer.media_item(out, body, depth)?;
                    }
                }
            }
            if writer.media_html {
                out.ascii("</dl>");
            }
            Ok(())
        })
    }

    #[inline(never)]
    fn media_table(&mut self, out: &mut Page, table: &Table, depth: usize) -> Result<()> {
        self.depth(depth)?;
        let width = table.col_specs.len();
        let mut rows = Vec::new();
        let mut add = |section, columns| {
            for row in section {
                self.charge_spans(row)?;
                rows.put((row, columns));
            }
            Result::Ok(())
        };
        add(&table.head.rows, width)?;
        for body in &table.bodies {
            add(&body.head, width)?;
            add(
                &body.body,
                usize::try_from(body.row_head_columns).unwrap_or(0),
            )?;
        }
        add(&table.foot.rows, width)?;

        out.parts(&["{|", &html_attr("wikitable", &table.attr, &[])]);
        out.cr();
        if !table.caption.long.is_empty() {
            out.ascii("|+ ");
            self.media_item(out, &table.caption.long, depth)?;
            out.cr();
        }
        let mut occupancy = vec![0; width];
        for (index, (row, heads)) in rows.iter().enumerate() {
            out.parts(&["|-", &html_attr("", &row.attr, &[])]);
            out.cr();
            self.media_row(out, table, (index, row, *heads), &mut occupancy, depth)?;
        }
        out.ascii("|}");
        out.blankline();
        Ok(())
    }

    #[inline(never)]
    fn media_row(
        &mut self,
        out: &mut Page,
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
            let attr = html_attr(
                "",
                &cell.attr,
                &[
                    ("rowspan", &span_value(cell.row_span)),
                    ("colspan", &span_value(cell.col_span)),
                    ("style", alignment_style(align)),
                ],
            );
            let bar = if attr.is_empty() { "" } else { "|" };
            out.parts(&[if column < head_columns { "!" } else { "|" }, &attr, bar]);
            out.space();
            self.media_item(out, &cell.content, depth)?;
            out.cr();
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

    pub(super) fn media_inlines(
        &mut self,
        out: &mut Page,
        items: &[Inline],
        depth: usize,
    ) -> Result<()> {
        self.depth(depth)?;
        let mut bracket = false;
        for item in items {
            // A link in a link is a `<span>`.
            if bracket
                && match item {
                    Inline::Link(..) => !self.media_in_link,
                    Inline::Image(..) => true,
                    _ => false,
                }
            {
                out.ascii("<nowiki/>");
            }
            bracket = matches!(item, Inline::Str(text) if text.ends_with('['));
            self.media_inline(out, item, depth)?;
        }
        Ok(())
    }

    fn media_str(&self, out: &mut Page, text: &str) {
        let classes = text.bytes().fold(PLAIN, |all, byte| all | class(byte));
        if classes == PLAIN {
            if !text.is_empty() {
                out.ascii(text);
            }
            return;
        }
        if classes == WIDE {
            out.text(text);
            return;
        }
        let escaped = escape_html(text, Quotes::Double);
        if self.media_in_term {
            out.text(&escaped.replace(':', "<nowiki>:</nowiki>"));
        } else if text.contains("://") {
            out.parts(&["<nowiki>", &escaped, "</nowiki>"]);
        } else {
            out.text(&escaped);
        }
    }

    fn media_inline(&mut self, out: &mut Page, item: &Inline, depth: usize) -> Result<()> {
        let (start, items, end) = match item {
            Inline::Str(text) => {
                self.media_str(out, text);
                return Ok(());
            }
            Inline::SoftBreak
                if self.options.wrap_text == WrapOption::WrapPreserve
                    && self.media_markers.is_empty() =>
            {
                out.cr();
                return Ok(());
            }
            Inline::Space | Inline::SoftBreak => {
                out.space();
                return Ok(());
            }
            Inline::LineBreak => {
                line_break(out);
                return Ok(());
            }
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
                out.parts(&["<code>", &text, "</code>"]);
                return Ok(());
            }
            Inline::Math(kind, text) => {
                let display = match kind {
                    MathType::DisplayMath => "<math display=\"block\">",
                    MathType::InlineMath => "<math display=\"inline\">",
                };
                out.parts(&[display, text, "</math>"]);
                return Ok(());
            }
            Inline::RawInline(b) => {
                if is_raw(&b.0) {
                    out.text(&b.1);
                }
                return Ok(());
            }
            Inline::Link(b) if self.media_in_link => {
                return self.media_span(out, &b.0, &b.1, depth + 1);
            }
            Inline::Link(b) => return self.media_link(out, &b.1, &b.2, depth + 1),
            Inline::Image(b) => return self.media_image(out, &b.0, &b.1, &b.2, None, depth + 1),
            Inline::Note(blocks) => {
                self.media_notes = true;
                let checked = std::mem::take(&mut self.media_checked);
                let mut body = self.media_part();
                self.media(&mut body, blocks, depth + 1)?;
                self.media_checked = checked;
                let body = body.finish().ok_or_else(output_error)?;
                out.parts(&["<ref>", body.trim_matches('\n'), "</ref>"]);
                return Ok(());
            }
            Inline::Span(b) => return self.media_span(out, &b.0, &b.1, depth + 1),
        };
        out.text(start);
        self.media_inlines(out, items, depth + 1)?;
        out.text(end);
        Ok(())
    }

    fn media_span(
        &mut self,
        out: &mut Page,
        attr: &Attr,
        items: &[Inline],
        depth: usize,
    ) -> Result<()> {
        out.parts(&["<span", &html_attr("", attr, &[]), ">"]);
        self.media_inlines(out, items, depth)?;
        out.ascii("</span>");
        Ok(())
    }

    #[inline(never)]
    fn media_link(
        &mut self,
        out: &mut Page,
        items: &[Inline],
        target: &Target,
        depth: usize,
    ) -> Result<()> {
        self.media_in_link = true;
        let mut label = self.media_part();
        let result = self.media_inlines(&mut label, items, depth);
        self.media_in_link = false;
        result?;
        let label = label.finish().ok_or_else(output_error)?;
        let url = target.url.strip_prefix('/').unwrap_or(&target.url);
        if url_start(url) {
            if matches!(items, [Inline::Str(text)] if text == url) {
                out.text(url);
            } else {
                out.parts(&["[", url, " ", &label, "]"]);
            }
        } else if label == target.url {
            out.parts(&["[[", url, "]]"]);
        } else {
            out.parts(&["[[", url, "|", &label, "]]"]);
        }
        Ok(())
    }

    /// `thumb` is the title, without its prefix `fig:`, of an image that is a
    /// paragraph of its own.
    fn media_image(
        &mut self,
        out: &mut Page,
        attr: &Attr,
        alt: &[Inline],
        target: &Target,
        thumb: Option<&str>,
        depth: usize,
    ) -> Result<()> {
        // An external image drops its label, so the markers in the label do not
        // count.
        let marker_bytes = self.media_marker_bytes;
        let mut label = self.media_part();
        self.media_inlines(&mut label, alt, depth)?;
        self.media_marker_bytes = marker_bytes;
        let label = label.finish().ok_or_else(output_error)?;
        let url = &target.url;
        if is_external(url) {
            out.parts(&["<nowiki></nowiki>", url, "<nowiki></nowiki>"]);
            return Ok(());
        }
        let size = self.image_size(attr, "");
        let mut text = weavon_data::concat2("[[File:", url);
        if thumb.is_some() {
            text.push_str("|thumb|none");
        }
        if !size.is_empty() {
            weavon_data::push3(&mut text, "|", &size, "px");
        }
        if !attr.classes.is_empty() {
            weavon_data::push2(&mut text, "|class=", &attr.classes.join(" "));
        }
        if let Some(title) = thumb {
            let alt = if title.is_empty() { &label } else { title };
            if !alt.is_empty() {
                weavon_data::push2(&mut text, "|alt=", alt);
            }
        }
        let label = if label.is_empty() && thumb.is_none() {
            target.title.as_str()
        } else {
            &label
        };
        if !label.is_empty() {
            weavon_data::push2(&mut text, "|", label);
        }
        text.push_str("]]");
        self.output_size(text.len())?;
        out.text(&text);
        Ok(())
    }
}

fn is_external(url: &str) -> bool {
    url_start(url) || url.starts_with("data:")
}

fn is_raw(format: &weavon_ast::Format) -> bool {
    *format == FormatId::Mediawiki || *format == FormatId::Html
}

fn line_break(out: &mut Page) {
    out.ascii("<br />");
    out.cr();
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

fn code(out: &mut Page, attr: &Attr, code: &str) {
    let mut classes = attr.classes.iter();
    let Some(lang) = classes.find(|name| super::is_highlight_language(name)) else {
        let classes = attr.classes.join(" ");
        let (open, close) = if attr.classes.is_empty() {
            ("", "")
        } else {
            (" class=\"", "\"")
        };
        let classes = escape_html(&classes, Quotes::Double);
        let code = escape_html(code, Quotes::Double);
        out.parts(&["<pre", open, &classes, close, ">", &code, "</pre>"]);
        return;
    };
    let line = if attr.has_class("numberLines") || attr.has_class("numberSource") {
        " line"
    } else {
        ""
    };
    let start = attr.get("startFrom").map_or_else(String::new, |start| {
        weavon_data::concat3(" start=\"", &escape_html(start, Quotes::Double), "\"")
    });
    out.parts(&[
        "<syntaxhighlight lang=\"",
        &escape_html(lang, Quotes::Double),
        "\"",
        line,
        &start,
        ">",
        code,
        "</syntaxhighlight>",
    ]);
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
    let mut pending = one((attr, items));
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
                        pending.put_all(terms.iter().map(|(_, bodies)| (None, bodies.as_slice())));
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

fn alignment_style(align: Alignment) -> &'static str {
    match align {
        Alignment::AlignLeft => "text-align: left;",
        Alignment::AlignRight => "text-align: right;",
        Alignment::AlignCenter => "text-align: center;",
        Alignment::AlignDefault => "",
    }
}

fn span_value(span: i64) -> String {
    if span > 1 {
        weavon_data::i64_str(span)
    } else {
        String::new()
    }
}

/// `class` comes before the classes of `attr`, and the pairs of `extra` that
/// have a value come after its attributes.
fn html_attr(class: &str, attr: &Attr, extra: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut push = |prefix: &str, key: &str, value: &str| {
        weavon_data::push2(&mut out, " ", prefix);
        escape_html_into(key, Quotes::Double, &mut out);
        out.push_str("=\"");
        escape_html_into(value, Quotes::Double, &mut out);
        out.push('"');
    };
    if !attr.id.is_empty() {
        push("", "id", &attr.id);
    }
    let classes = attr.classes.join(" ");
    if attr.classes.is_empty() {
        if !class.is_empty() {
            push("", "class", class);
        }
    } else if class.is_empty() {
        push("", "class", &classes);
    } else {
        push("", "class", &weavon_data::concat3(class, " ", &classes));
    }
    for (key, value) in &attr.attributes {
        // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> applies the HTML5 writer rule, so other names get a `data-` prefix.
        let prefix = if is_html5_attribute(key) { "" } else { "data-" };
        push(prefix, key, value);
    }
    for (key, value) in extra {
        if !value.is_empty() {
            push("", key, value);
        }
    }
    out
}

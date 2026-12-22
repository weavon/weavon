//! The DokuWiki writer. Each block is text without knowledge of the block
//! after it, and [`Writer::doku_separator`] goes between two blocks.

use crate::CrateResult as Result;
use weavon_ast::{Alignment, Attr, Block, Format, Inline, MathType, QuoteType, Table, Target};
use weavon_core::shared::{blocks_to_inlines, stringify};
use weavon_core::{Extension, FormatId, WrapOption};
use weavon_layout::literal;

use super::Writer;
use super::tables::{expand, table_rows};
use crate::depth_error;

const HTML_BLOCK: [&str; 2] = ["<HTML>\n", "\n</HTML>"];
const WRAP: [&str; 2] = ["<WRAP>\n", "\n</WRAP>"];

type Definitions = [(Vec<Inline>, Vec<Vec<Block>>)];

#[derive(Clone, Copy)]
enum List<'a> {
    Items {
        ordered: bool,
        items: &'a [Vec<Block>],
    },
    Definitions(&'a Definitions),
}

impl Writer<'_> {
    pub(super) fn doku(&mut self, blocks: &[Block], depth: usize, out: &mut String) -> Result<()> {
        self.depth(depth)?;
        let mut rest = blocks;
        while let Some((block, after)) = rest.split_first() {
            rest = after;
            if let Block::RawBlock(raw) = block {
                // Pandoc writes raw blocks of one format as one block.
                let mut text = raw.1.to_string();
                while let Some((Block::RawBlock(next), after)) = rest.split_first()
                    && next.0 == raw.0
                {
                    weavon_data::push2(&mut text, "\n", &next.1);
                    rest = after;
                }
                self.doku_raw(&raw.0, &text, HTML_BLOCK, out);
            } else {
                let start = out.len();
                let in_doku = self.doku_block(block, depth, out)?;
                // The text of a quotation, and in a list also the text that
                // `doku` wrote, has no line end.
                let done = matches!(block, Block::BlockQuote(_)) || self.doku_in_list && in_doku;
                if self.doku_in_cell && !done {
                    drop_line_end(out, start);
                }
            }
            if !rest.is_empty() {
                out.push_str(self.doku_separator());
            }
            self.output_size(out.len())?;
        }
        Ok(())
    }

    /// Pandoc writes a bullet item that is not one div without the changes
    /// that [`Self::doku`] makes to raw blocks and in table cells. Gives the
    /// result of [`Self::doku_block`] for the last block.
    fn doku_bullet_item(&mut self, item: &[Block], depth: usize, out: &mut String) -> Result<bool> {
        self.depth(depth)?;
        // Pandoc puts no line break between the blocks of such an item.
        let glued = matches!(item, [_, Block::CodeBlock(..)]);
        let mut in_doku = false;
        for (index, block) in item.iter().enumerate() {
            if index > 0 && !glued {
                out.push('\n');
            }
            in_doku = self.doku_block(block, depth, out)?;
            self.output_size(out.len())?;
        }
        Ok(in_doku)
    }

    fn doku_separator(&self) -> &'static str {
        if self.doku_in_cell {
            "\\\\ \\\\ "
        } else {
            "\n"
        }
    }

    fn doku_raw(&self, format: &Format, text: &str, html: [&str; 2], out: &mut String) {
        if *format == FormatId::Dokuwiki {
            out.push_str(text);
        } else if *format == FormatId::Html && self.options.extensions.contains(Extension::RawHtml)
        {
            weavon_data::push3(out, html[0], text, html[1]);
        }
    }

    /// Tells whether [`Self::doku`] writes the blocks at the end of `block`.
    fn doku_block(&mut self, block: &Block, depth: usize, out: &mut String) -> Result<bool> {
        let end = if self.doku_in_list { "" } else { "\n" };
        match block {
            Block::RawBlock(b) => self.doku_raw(&b.0, &b.1, HTML_BLOCK, out),
            Block::Plain(items) => self.doku_inlines(items, depth, out)?,
            Block::Para(items) => {
                self.doku_quote_mark(out);
                self.doku_inlines(items, depth, out)?;
                out.push_str(end);
            }
            Block::LineBlock(lines) => {
                self.doku_quote_mark(out);
                for (index, line) in lines.iter().enumerate() {
                    if index > 0 {
                        out.push_str(self.doku_line_break());
                    }
                    self.doku_inlines(line, depth + 1, out)?;
                }
                out.push_str(end);
            }
            Block::Header(b) => {
                let (level, _, items) = &**b;
                let count = usize::try_from(7i64.saturating_sub(*level).max(0));
                let count = count.unwrap_or(usize::MAX);
                self.output_size(count.saturating_mul(2))?;
                let marks = "=".repeat(count);
                let text = escape(&stringify(items));
                weavon_data::push_slices(out, &[&marks, " ", &text, " ", &marks, "\n"]);
            }
            Block::HorizontalRule => out.push_str("\n----\n"),
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                self.doku_quote_mark(out);
                out.push_str("<code");
                if let Some(lang) = attr.classes.first() {
                    weavon_data::push2(out, " ", lang);
                }
                let code_end = if code.ends_with('\n') { "" } else { "\n" };
                weavon_data::push_slices(out, &[">\n", code, code_end, "</code>\n"]);
            }
            Block::BlockQuote(blocks) => {
                self.doku_quote_depth += 1;
                self.doku(blocks, depth + 1, out)?;
                self.doku_quote_depth -= 1;
                return Ok(true);
            }
            Block::BulletList(_) | Block::OrderedList(_) | Block::DefinitionList(_) => {
                let Some(list) = List::from_block(block) else {
                    return Ok(false);
                };
                let in_doku = self.doku_list(list, depth + 1, out)?;
                out.push_str(end);
                return Ok(in_doku);
            }
            Block::Table(table) => self.doku_table(table, depth + 1, out)?,
            Block::Div(b) => {
                self.doku(&b.1, depth + 1, out)?;
                out.push_str(end);
                return Ok(true);
            }
            Block::Figure(b) => {
                let (_, caption, blocks) = &**b;
                self.doku(blocks, depth + 1, out)?;
                if !caption.long.is_empty() {
                    if !blocks.is_empty() {
                        out.push_str(self.doku_separator());
                    }
                    self.doku(&caption.long, depth + 1, out)?;
                    if !self.doku_in_cell {
                        out.push_str(end);
                    }
                }
                out.push_str(end);
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn doku_quote_mark(&self, out: &mut String) {
        if self.doku_quote_depth > 0 {
            weavon_data::push2(out, &">".repeat(self.doku_quote_depth), " ");
        }
    }

    /// Gives the result of [`Self::doku_block`] for the list.
    fn doku_list(&mut self, list: List<'_>, depth: usize, out: &mut String) -> Result<bool> {
        self.depth(depth)?;
        // A list has one indent less in a cell of a table that is not in a list.
        let level = self.doku_list_depth + usize::from(!self.doku_outer_cell);
        let mut start = String::new();
        self.doku_quote_mark(&mut start);
        start.push_str(&"  ".repeat(level));
        let in_list = std::mem::replace(&mut self.doku_in_list, true);
        // Pandoc keeps the quote marks in the items of a bullet list only.
        let quote = self.doku_quote_depth;
        let mut in_doku = !matches!(list, List::Items { ordered: false, .. });
        if in_doku {
            self.doku_quote_depth = 0;
        }
        self.doku_list_depth += 1;
        match list {
            List::Items { ordered, items } => {
                let marker = if ordered { "- " } else { "* " };
                for (index, item) in items.iter().enumerate() {
                    let line_break = if index > 0 { "\n" } else { "" };
                    let wraps = self.doku_wraps(std::slice::from_ref(item), depth);
                    let open = if wraps { WRAP[0] } else { "" };
                    weavon_data::push_slices(out, &[line_break, &start, marker, open]);
                    if ordered || matches!(item.as_slice(), [Block::Div(_)]) {
                        self.doku(unwrap_div(item), depth, out)?;
                        in_doku = true;
                    } else {
                        in_doku = self.doku_bullet_item(item, depth, out)?;
                    }
                    if wraps {
                        out.push_str(WRAP[1]);
                    }
                    self.output_size(out.len())?;
                }
            }
            List::Definitions(terms) => {
                for (index, (term, bodies)) in terms.iter().enumerate() {
                    let line_break = if index > 0 { "\n" } else { "" };
                    let wraps = self.doku_wraps(bodies, depth);
                    weavon_data::push_slices(out, &[line_break, &start, "* **"]);
                    self.doku_inlines(term, depth, out)?;
                    out.push_str("** ");
                    let (open, separator, close) = if wraps {
                        (WRAP[0], "\n", WRAP[1])
                    } else {
                        ("", "; ", "")
                    };
                    out.push_str(open);
                    for (index, body) in bodies.iter().enumerate() {
                        if index > 0 {
                            out.push_str(separator);
                        }
                        self.doku(unwrap_div(body), depth, out)?;
                    }
                    out.push_str(close);
                    self.output_size(out.len())?;
                }
            }
        }
        self.doku_list_depth -= 1;
        self.doku_quote_depth = quote;
        self.doku_in_list = in_list;
        Ok(in_doku)
    }

    /// Tells whether Pandoc writes the bodies of one item in `<WRAP>` tags.
    fn doku_wraps(&mut self, bodies: &[Vec<Block>], depth: usize) -> bool {
        match (self.doku_wraps).pop_if(|(item, _)| std::ptr::eq(*item, bodies.as_ptr())) {
            Some((_, wraps)) => wraps,
            None => self.find_wraps(bodies, depth),
        }
    }

    /// Finds the result of [`Self::doku_wraps`], and adds the results for the
    /// nested items to the stack. The order is reversed, because the writer
    /// takes the last result first.
    fn find_wraps(&mut self, bodies: &[Vec<Block>], depth: usize) -> bool {
        (bodies.iter().rev()).fold(false, |wraps, body| {
            self.body_wraps(unwrap_div(body), depth) | wraps
        })
    }

    /// Text and one code block need no tags. Text or a div, followed by lists,
    /// needs no tags when no nested item needs them and each nested ordered
    /// list starts at 1.
    fn body_wraps(&mut self, blocks: &[Block], depth: usize) -> bool {
        let (div, lists) = match blocks {
            [] | [Block::Plain(_) | Block::Para(_), Block::CodeBlock(..)] => return false,
            [Block::Plain(_) | Block::Para(_), lists @ ..] => (None, lists),
            [Block::Div(b), lists @ ..] => (Some(&b.1), lists),
            _ => return true,
        };
        if depth > self.depth_limit {
            // The writer gives the depth error for this body.
            return true;
        }
        let mut wraps = false;
        for block in lists.iter().rev() {
            wraps |= matches!(block, Block::OrderedList(b) if b.0.start != 1);
            match List::from_block(block) {
                Some(List::Items { items, .. }) => {
                    for item in items.iter().rev() {
                        let nested = self.find_wraps(std::slice::from_ref(item), depth + 1);
                        self.doku_wraps.push((item, nested));
                        wraps |= nested;
                    }
                }
                Some(List::Definitions(terms)) => {
                    for (_, bodies) in terms.iter().rev() {
                        let nested = self.find_wraps(bodies, depth + 1);
                        self.doku_wraps.push((bodies.as_ptr(), nested));
                        wraps |= nested;
                    }
                }
                None => return true,
            }
        }
        div.is_some_and(|blocks| self.body_wraps(unwrap_div(blocks), depth + 1)) | wraps
    }

    fn doku_table(&mut self, table: &Table, depth: usize, out: &mut String) -> Result<()> {
        self.depth(depth)?;
        let caption =
            blocks_to_inlines(&table.caption.long, self.depth_limit).ok_or_else(depth_error)?;
        let quote = std::mem::take(&mut self.doku_quote_depth);
        self.doku_inlines(&caption, depth, out)?;
        if !caption.is_empty() {
            out.push('\n');
        }
        let width = table.col_specs.len();
        let (mut heading, rows) = table_rows(table);
        let list_depth = std::mem::take(&mut self.doku_list_depth);
        let in_cell = std::mem::replace(&mut self.doku_in_cell, true);
        let outer_cell = self.doku_outer_cell;
        self.doku_outer_cell = !self.doku_in_list;
        let rows = expand(self, &rows, width, &mut |writer, cell| {
            let mut text = String::new();
            writer.doku(&cell.content, depth, &mut text)?;
            Ok(text.replace('\n', "\\\\ "))
        })?;
        self.doku_outer_cell = outer_cell;
        self.doku_in_cell = in_cell;
        self.doku_list_depth = list_depth;
        self.doku_quote_depth = quote;

        let mut widths = vec![0; width];
        let rows: Vec<Vec<_>> = rows
            .into_iter()
            .map(|cells| {
                (cells.into_iter().zip(&table.col_specs).zip(&mut widths))
                    .map(|((text, spec), width)| {
                        let offset = literal(&text).offset();
                        let pad = match spec.align {
                            Alignment::AlignCenter => 4,
                            Alignment::AlignDefault => 0,
                            Alignment::AlignLeft | Alignment::AlignRight => 2,
                        };
                        *width = (*width).max(offset + pad);
                        (text, offset)
                    })
                    .collect()
            })
            .collect();
        for cells in rows {
            let mark = if std::mem::take(&mut heading) {
                "^"
            } else {
                "|"
            };
            out.push_str(mark);
            for ((text, offset), (width, spec)) in
                cells.iter().zip(widths.iter().zip(&table.col_specs))
            {
                let gap = width.saturating_sub(*offset);
                let left = match spec.align {
                    Alignment::AlignRight => gap,
                    Alignment::AlignCenter => gap / 2,
                    Alignment::AlignLeft | Alignment::AlignDefault => 0,
                };
                self.output_size(out.len() + text.len() + gap)?;
                out.push_str(&" ".repeat(left));
                out.push_str(text);
                out.push_str(&" ".repeat(gap - left));
                out.push_str(mark);
            }
            if cells.is_empty() {
                out.push_str(mark);
            }
            out.push('\n');
        }
        Ok(())
    }

    fn doku_line_break(&self) -> &'static str {
        if self.doku_in_cell { "\\\\ " } else { "\\\\\n" }
    }

    pub(super) fn doku_inlines(
        &mut self,
        items: &[Inline],
        depth: usize,
        out: &mut String,
    ) -> Result<()> {
        self.depth(depth)?;
        for item in items {
            self.doku_inline(item, depth, out)?;
        }
        Ok(())
    }

    fn doku_inline(&mut self, item: &Inline, depth: usize, out: &mut String) -> Result<()> {
        let (start, items, end) = match item {
            Inline::Str(text) => {
                out.push_str(&escape(text));
                return Ok(());
            }
            Inline::SoftBreak
                if self.options.wrap_text == WrapOption::WrapPreserve && !self.doku_in_list =>
            {
                out.push('\n');
                return Ok(());
            }
            Inline::Space | Inline::SoftBreak => {
                out.push(' ');
                return Ok(());
            }
            Inline::LineBreak => {
                out.push_str(self.doku_line_break());
                return Ok(());
            }
            Inline::Code(b) => {
                weavon_data::push3(out, "''%%", &b.1, "%%''");
                return Ok(());
            }
            Inline::Math(kind, text) => {
                let delim = match kind {
                    MathType::DisplayMath => "$$",
                    MathType::InlineMath => "$",
                };
                weavon_data::push3(out, delim, text, delim);
                return Ok(());
            }
            Inline::RawInline(b) => {
                self.doku_raw(&b.0, &b.1, ["<html>", "</html>"], out);
                return Ok(());
            }
            Inline::Link(b) => {
                return self.doku_link(&b.1, &b.2, depth + 1, out);
            }
            Inline::Image(b) => {
                return self.doku_image(&b.0, &b.1, &b.2, depth + 1, out);
            }
            Inline::Note(blocks) => {
                let quote = std::mem::take(&mut self.doku_quote_depth);
                out.push_str("((");
                self.doku(blocks, depth + 1, out)?;
                self.doku_quote_depth = quote;
                out.push_str("))");
                return Ok(());
            }
            Inline::Emph(items) => ("//", items, "//"),
            Inline::Strong(items) => ("**", items, "**"),
            Inline::Underline(items) => ("__", items, "__"),
            Inline::Strikeout(items) => ("<del>", items, "</del>"),
            Inline::Superscript(items) => ("<sup>", items, "</sup>"),
            Inline::Subscript(items) => ("<sub>", items, "</sub>"),
            Inline::Quoted(QuoteType::DoubleQuote, items) => ("“", items, "”"),
            Inline::Quoted(QuoteType::SingleQuote, items) => ("‘", items, "’"),
            Inline::SmallCaps(items) => ("", items, ""),
            Inline::Cite(b) => ("", &b.1, ""),
            Inline::Span(b) => ("", &b.1, ""),
        };
        out.push_str(start);
        self.doku_inlines(items, depth + 1, out)?;
        out.push_str(end);
        Ok(())
    }

    fn doku_link(
        &mut self,
        items: &[Inline],
        target: &Target,
        depth: usize,
        out: &mut String,
    ) -> Result<()> {
        self.depth(depth)?;
        match items {
            [Inline::Str(text)] if target.url.starts_with("mailto:") => {
                weavon_data::push3(out, "<", text, ">");
            }
            [Inline::Str(text)] if *text == target.url => out.push_str(text),
            _ => {
                let url = target.url.strip_prefix('/').unwrap_or(&target.url);
                weavon_data::push3(out, "[[", url, "|");
                self.doku_inlines(items, depth, out)?;
                out.push_str("]]");
            }
        }
        Ok(())
    }

    fn doku_image(
        &mut self,
        attr: &Attr,
        alt: &[Inline],
        target: &Target,
        depth: usize,
        out: &mut String,
    ) -> Result<()> {
        weavon_data::push2(out, "{{", &target.url);
        let size = self.image_size(attr, "0");
        if !size.is_empty() {
            weavon_data::push2(out, "?", &size);
        }
        if !target.title.is_empty() || !alt.is_empty() {
            out.push('|');
        }
        let start = out.len();
        self.doku_inlines(alt, depth, out)?;
        if !target.title.is_empty() {
            out.truncate(start);
            out.push_str(&target.title);
        }
        out.push_str("}}");
        Ok(())
    }
}

impl<'a> List<'a> {
    fn from_block(block: &'a Block) -> Option<Self> {
        match block {
            Block::BulletList(items) => Some(Self::Items {
                ordered: false,
                items,
            }),
            Block::OrderedList(b) => Some(Self::Items {
                ordered: true,
                items: &b.1,
            }),
            Block::DefinitionList(terms) => Some(Self::Definitions(terms)),
            _ => None,
        }
    }
}

/// Removes one line end from the end of the text from `start`.
fn drop_line_end(out: &mut String, start: usize) {
    let text = out.get(start..).unwrap_or_default();
    let line_end = ["\n", "\\\\ "].iter().find(|end| text.ends_with(**end));
    out.truncate(out.len() - line_end.map_or(0, |end| end.len()));
}

/// Pandoc writes an item that is one div as the blocks of the div.
fn unwrap_div(mut blocks: &[Block]) -> &[Block] {
    while let [Block::Div(b)] = blocks {
        blocks = &b.1;
    }
    blocks
}

fn escape(text: &str) -> String {
    text.replace("**", "%%**%%")
        .replace("__", "%%__%%")
        .replace("//", "%%//%%")
}

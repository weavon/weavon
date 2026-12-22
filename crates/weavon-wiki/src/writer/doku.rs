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
    pub(super) fn doku(&mut self, blocks: &[Block], depth: usize) -> Result<String> {
        self.depth(depth)?;
        let mut out = String::new();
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
                out.push_str(&self.doku_raw(&raw.0, text, HTML_BLOCK));
            } else {
                let text = self.doku_block(block, depth)?;
                // The text of a quotation, and in a list also the text that
                // `doku` wrote, has no line end.
                let done = matches!(block, Block::BlockQuote(_))
                    || self.doku_in_list && ends_in_doku(block);
                out.push_str(if self.doku_in_cell && !done {
                    without_line_end(&text)
                } else {
                    &text
                });
            }
            if !rest.is_empty() {
                out.push_str(self.doku_separator());
            }
            self.output_size(out.len())?;
        }
        Ok(out)
    }

    /// Pandoc writes a bullet item that is not one div without the changes
    /// that [`Self::doku`] makes to raw blocks and in table cells.
    fn doku_bullet_item(&mut self, item: &[Block], depth: usize) -> Result<String> {
        self.depth(depth)?;
        let mut texts = Vec::with_capacity(item.len());
        for block in item {
            texts.push(self.doku_block(block, depth)?);
        }
        // Pandoc puts no line break between the blocks of such an item.
        let glued = matches!(item, [_, Block::CodeBlock(..)]);
        Ok(texts.join(if glued { "" } else { "\n" }))
    }

    fn doku_separator(&self) -> &'static str {
        if self.doku_in_cell {
            "\\\\ \\\\ "
        } else {
            "\n"
        }
    }

    fn doku_raw(&self, format: &Format, text: String, html: [&str; 2]) -> String {
        if *format == FormatId::Dokuwiki {
            text
        } else if *format == FormatId::Html && self.options.extensions.contains(Extension::RawHtml)
        {
            weavon_data::concat3(html[0], &text, html[1])
        } else {
            String::new()
        }
    }

    fn doku_block(&mut self, block: &Block, depth: usize) -> Result<String> {
        let mark = self.doku_quote_mark();
        let end = if self.doku_in_list { "" } else { "\n" };
        Ok(match block {
            Block::RawBlock(b) => self.doku_raw(&b.0, b.1.to_string(), HTML_BLOCK),
            Block::Plain(items) => self.doku_inlines(items, depth)?,
            Block::Para(items) => {
                weavon_data::concat3(&mark, &self.doku_inlines(items, depth)?, end)
            }
            Block::LineBlock(lines) => {
                let mut rendered = Vec::with_capacity(lines.len());
                for line in lines {
                    rendered.push(self.doku_inlines(line, depth + 1)?);
                }
                let text = rendered.join(self.doku_line_break());
                weavon_data::concat3(&mark, &text, end)
            }
            Block::Header(b) => {
                let (level, _, items) = &**b;
                let count = usize::try_from(7i64.saturating_sub(*level).max(0));
                let count = count.unwrap_or(usize::MAX);
                self.output_size(count.saturating_mul(2))?;
                let marks = "=".repeat(count);
                let text = escape(&stringify(items));
                weavon_data::concat_slices(&[&marks, " ", &text, " ", &marks, "\n"])
            }
            Block::HorizontalRule => "\n----\n".into(),
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                let lang = (attr.classes.first())
                    .map(|lang| weavon_data::concat2(" ", lang))
                    .unwrap_or_default();
                let code_end = if code.ends_with('\n') { "" } else { "\n" };
                weavon_data::concat_slices(&[
                    &mark,
                    "<code",
                    &lang,
                    ">\n",
                    code,
                    code_end,
                    "</code>\n",
                ])
            }
            Block::BlockQuote(blocks) => {
                self.doku_quote_depth += 1;
                let body = self.doku(blocks, depth + 1);
                self.doku_quote_depth -= 1;
                body?
            }
            Block::BulletList(_) | Block::OrderedList(_) | Block::DefinitionList(_) => {
                match List::from_block(block) {
                    Some(list) => self.doku_list(list, depth + 1)? + end,
                    None => String::new(),
                }
            }
            Block::Table(table) => self.doku_table(table, depth + 1)?,
            Block::Div(b) => self.doku(&b.1, depth + 1)? + end,
            Block::Figure(b) => {
                let (_, caption, blocks) = &**b;
                let mut text = self.doku(blocks, depth + 1)?;
                if !caption.long.is_empty() {
                    if !blocks.is_empty() {
                        text.push_str(self.doku_separator());
                    }
                    text.push_str(&self.doku(&caption.long, depth + 1)?);
                    if !self.doku_in_cell {
                        text.push_str(end);
                    }
                }
                text + end
            }
        })
    }

    fn doku_quote_mark(&self) -> String {
        if self.doku_quote_depth == 0 {
            String::new()
        } else {
            weavon_data::concat2(&">".repeat(self.doku_quote_depth), " ")
        }
    }

    fn doku_list(&mut self, list: List<'_>, depth: usize) -> Result<String> {
        self.depth(depth)?;
        // A list has one indent less in a cell of a table that is not in a list.
        let level = self.doku_list_depth + usize::from(!self.doku_outer_cell);
        let start = weavon_data::concat2(&self.doku_quote_mark(), &"  ".repeat(level));
        let in_list = std::mem::replace(&mut self.doku_in_list, true);
        // Pandoc keeps the quote marks in the items of a bullet list only.
        let quote = self.doku_quote_depth;
        if !matches!(list, List::Items { ordered: false, .. }) {
            self.doku_quote_depth = 0;
        }
        self.doku_list_depth += 1;
        let mut lines = Vec::new();
        match list {
            List::Items { ordered, items } => {
                let marker = if ordered { "- " } else { "* " };
                for item in items {
                    let blocks = unwrap_div(item);
                    let text = if ordered || matches!(item.as_slice(), [Block::Div(_)]) {
                        self.doku(blocks, depth)?
                    } else {
                        self.doku_bullet_item(item, depth)?
                    };
                    let text = wrap(text, needs_wrap(blocks));
                    lines.push(weavon_data::concat3(&start, marker, &text));
                }
            }
            List::Definitions(terms) => {
                for (term, bodies) in terms {
                    let term = self.doku_inlines(term, depth)?;
                    let mut texts = Vec::with_capacity(bodies.len());
                    for body in bodies {
                        texts.push(self.doku(unwrap_div(body), depth)?);
                    }
                    let wraps = bodies.iter().any(|body| needs_wrap(unwrap_div(body)));
                    let text = wrap(texts.join(if wraps { "\n" } else { "; " }), wraps);
                    lines.push(weavon_data::concat5(&start, "* **", &term, "** ", &text));
                }
            }
        }
        self.doku_list_depth -= 1;
        self.doku_quote_depth = quote;
        self.doku_in_list = in_list;
        Ok(lines.join("\n"))
    }

    fn doku_table(&mut self, table: &Table, depth: usize) -> Result<String> {
        self.depth(depth)?;
        let caption =
            blocks_to_inlines(&table.caption.long, self.depth_limit).ok_or_else(depth_error)?;
        let quote = std::mem::take(&mut self.doku_quote_depth);
        let mut out = self.doku_inlines(&caption, depth)?;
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
            let text = writer.doku(&cell.content, depth)?;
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
        Ok(out)
    }

    fn doku_line_break(&self) -> &'static str {
        if self.doku_in_cell { "\\\\ " } else { "\\\\\n" }
    }

    pub(super) fn doku_inlines(&mut self, items: &[Inline], depth: usize) -> Result<String> {
        self.depth(depth)?;
        let mut out = String::new();
        for item in items {
            self.doku_inline(item, depth, &mut out)?;
        }
        Ok(out)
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
                let text = b.1.to_string();
                out.push_str(&self.doku_raw(&b.0, text, ["<html>", "</html>"]));
                return Ok(());
            }
            Inline::Link(b) => {
                out.push_str(&self.doku_link(&b.1, &b.2, depth + 1)?);
                return Ok(());
            }
            Inline::Image(b) => {
                out.push_str(&self.doku_image(&b.0, &b.1, &b.2, depth + 1)?);
                return Ok(());
            }
            Inline::Note(blocks) => {
                let quote = std::mem::take(&mut self.doku_quote_depth);
                let body = self.doku(blocks, depth + 1);
                self.doku_quote_depth = quote;
                weavon_data::push3(out, "((", &body?, "))");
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
        weavon_data::push3(out, start, &self.doku_inlines(items, depth + 1)?, end);
        Ok(())
    }

    fn doku_link(&mut self, items: &[Inline], target: &Target, depth: usize) -> Result<String> {
        let label = self.doku_inlines(items, depth)?;
        Ok(match items {
            [Inline::Str(text)] if target.url.starts_with("mailto:") => {
                weavon_data::concat3("<", text, ">")
            }
            [Inline::Str(text)] if *text == target.url => target.url.to_string(),
            _ => {
                let url = target.url.strip_prefix('/').unwrap_or(&target.url);
                weavon_data::concat5("[[", url, "|", &label, "]]")
            }
        })
    }

    fn doku_image(
        &mut self,
        attr: &Attr,
        alt: &[Inline],
        target: &Target,
        depth: usize,
    ) -> Result<String> {
        let has_alt = !alt.is_empty();
        let alt = self.doku_inlines(alt, depth)?;
        let size = self.image_size(attr, "0");
        let query = if size.is_empty() { "" } else { "?" };
        let label = if target.title.is_empty() {
            alt.as_str()
        } else {
            target.title.as_str()
        };
        let separator = if target.title.is_empty() && !has_alt {
            ""
        } else {
            "|"
        };
        Ok(weavon_data::concat_slices(&[
            "{{",
            &target.url,
            query,
            &size,
            separator,
            label,
            "}}",
        ]))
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

fn without_line_end(text: &str) -> &str {
    (text.strip_suffix('\n'))
        .or_else(|| text.strip_suffix("\\\\ "))
        .unwrap_or(text)
}

/// Tells whether [`Writer::doku`] writes the blocks at the end of `block`.
fn ends_in_doku(mut block: &Block) -> bool {
    loop {
        block = match block {
            Block::BlockQuote(_)
            | Block::Div(_)
            | Block::Figure(_)
            | Block::OrderedList(_)
            | Block::DefinitionList(_) => return true,
            Block::BulletList(items) => match items.last().map(Vec::as_slice) {
                Some([.., last]) => last,
                _ => return false,
            },
            _ => return false,
        };
    }
}

fn wrap(text: String, needed: bool) -> String {
    if needed {
        weavon_data::concat3("<WRAP>\n", &text, "\n</WRAP>")
    } else {
        text
    }
}

/// Pandoc writes an item that is one div as the blocks of the div.
fn unwrap_div(mut blocks: &[Block]) -> &[Block] {
    while let [Block::Div(b)] = blocks {
        blocks = &b.1;
    }
    blocks
}

/// Tells whether Pandoc writes the item in `<WRAP>` tags. Text and one code
/// block need no tags. Text or a div, followed by lists, needs no tags when no
/// nested item needs them and each nested ordered list starts at 1.
fn needs_wrap(item: &[Block]) -> bool {
    let mut pending = vec![item];
    while let Some(blocks) = pending.pop() {
        let lists = match blocks {
            [] | [Block::Plain(_) | Block::Para(_), Block::CodeBlock(..)] => continue,
            [Block::Plain(_) | Block::Para(_), lists @ ..] => lists,
            [Block::Div(b), lists @ ..] => {
                pending.push(unwrap_div(&b.1));
                lists
            }
            _ => return true,
        };
        for list in lists {
            match list {
                Block::BulletList(items) => pending.extend(items.iter().map(|i| unwrap_div(i))),
                Block::OrderedList(b) if b.0.start == 1 => {
                    pending.extend(b.1.iter().map(|i| unwrap_div(i)));
                }
                Block::DefinitionList(terms) => pending.extend(
                    terms
                        .iter()
                        .flat_map(|(_, bodies)| bodies)
                        .map(|body| unwrap_div(body)),
                ),
                _ => return true,
            }
        }
    }
    false
}

fn escape(text: &str) -> String {
    text.replace("**", "%%**%%")
        .replace("__", "%%__%%")
        .replace("//", "%%//%%")
}

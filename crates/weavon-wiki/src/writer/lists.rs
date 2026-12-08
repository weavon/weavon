use crate::CrateResult as Result;
use weavon_ast::{Block, Inline, ListAttributes, MathType};

use super::{Writer, ensure_newline};
use crate::Wiki;

impl Writer<'_> {
    pub(super) fn definitions(
        &mut self,
        terms: &[(Vec<Inline>, Vec<Vec<Block>>)],
        depth: usize,
    ) -> Result<String> {
        self.depth(depth)?;
        let html = self.wiki == Wiki::Media
            && terms.iter().any(|(_, definitions)| {
                definitions.iter().any(|body| {
                    body.iter()
                        .filter(|block| WikiList::from_block(block).is_none())
                        .nth(1)
                        .is_some()
                })
            });
        let indent = self.doku_list_indent();
        let mut out = if html {
            "<dl>\n".to_owned()
        } else {
            String::new()
        };
        for (term, definitions) in terms {
            let term = self.inlines(term, depth)?;
            if html {
                weavon_data::push3(&mut out, "<dt>", &term, "</dt>\n");
                for body in definitions {
                    let content = self.html_blocks(body, depth)?;
                    weavon_data::push3(&mut out, "<dd>", content.trim_end_matches('\n'), "</dd>\n");
                }
                continue;
            }
            let mut rendered = Vec::new();
            if self.wiki == Wiki::Doku && definitions.iter().any(|body| doku_wrap_item(body)) {
                weavon_data::push_slices(&mut out, &[indent, "* **", &term, "** <WRAP>\n"]);
                for block in definitions.iter().flatten() {
                    if let Some(list) = WikiList::from_block(block) {
                        let nested = weavon_data::concat2(indent, "  ");
                        out.push_str(&self.list(list, &nested, depth + 1)?);
                    } else {
                        let text = self.block(block, depth)?;
                        out.push_str(&doku_item_block(block, text));
                    }
                }
                out.push_str("</WRAP>\n");
                continue;
            }
            for body in definitions {
                let text = self.definition_body(body, depth)?;
                let trimmed = if matches!(self.wiki, Wiki::Doku | Wiki::Jira) {
                    text.strip_suffix('\n').unwrap_or(&text)
                } else {
                    text.trim_end_matches('\n')
                };
                rendered.push(trimmed.to_owned());
            }
            match self.wiki {
                Wiki::Doku => {
                    weavon_data::push_slices(
                        &mut out,
                        &[indent, "* **", &term, "** ", &(rendered.join("; ")), "\n"],
                    );
                }
                Wiki::Jira => {
                    weavon_data::push_slices(
                        &mut out,
                        &["* *", &term, "*\n", &rendered.join("\n"), "\n"],
                    );
                }
                _ => {
                    let term_end = if term.ends_with('\n') { "" } else { "\n" };
                    weavon_data::push3(
                        &mut out,
                        "; ",
                        &(term.replace(':', "<nowiki>:</nowiki>")),
                        term_end,
                    );
                    for definition in rendered {
                        weavon_data::push3(&mut out, ": ", &definition, "\n");
                    }
                }
            }
        }
        if html {
            out.truncate(out.trim_end_matches('\n').len());
            out.push_str("</dl>\n");
        }
        out.push('\n');
        Ok(out)
    }

    fn definition_body(&mut self, blocks: &[Block], depth: usize) -> Result<String> {
        self.depth(depth)?;
        if self.wiki == Wiki::Media {
            let mut text = String::new();
            for (index, block) in blocks.iter().enumerate() {
                if let Some(list) = WikiList::from_block(block) {
                    text.push_str(&self.list(list, ";", depth + 1)?);
                } else {
                    let prev = self.media_trim_start;
                    if index == 0 {
                        self.media_trim_start = false;
                    }
                    let rendered = self.block(block, depth);
                    self.media_trim_start = prev;
                    text.push_str(&ensure_newline(rendered?.trim_end_matches('\n').into()));
                }
            }
            return Ok(text);
        }
        let nested = if self.wiki == Wiki::Doku {
            weavon_data::concat2(self.doku_list_indent(), "  ")
        } else {
            "*".to_owned()
        };
        let mut text = String::new();
        for block in blocks {
            if let Some(list) = WikiList::from_block(block) {
                text.push_str(&self.list(list, &nested, depth + 1)?);
            } else {
                let rendered = self.block(block, depth)?;
                if self.wiki == Wiki::Doku {
                    text.push_str(&doku_item_block(block, rendered));
                } else {
                    let stripped = self.strip_block_suffix(block, &rendered);
                    text.push_str(stripped);
                    text.push('\n');
                }
            }
        }
        Ok(text)
    }

    pub(super) fn list_block(&mut self, list: WikiList<'_>, depth: usize) -> Result<String> {
        let indent = if self.wiki == Wiki::Doku {
            self.doku_list_indent()
        } else {
            ""
        };
        let previous = std::mem::replace(&mut self.in_list, true);
        let result = if self.wiki == Wiki::Media && list.needs_html() {
            self.html_list(list, depth)
        } else {
            self.list(list, indent, depth)
        };
        self.in_list = previous;
        let mut output = result?;
        if !output.is_empty()
            && (matches!(self.wiki, Wiki::Doku | Wiki::Jira) || !output.ends_with("\n\n"))
        {
            output.push('\n');
        }
        Ok(output)
    }

    /// Returns the indent of a top-level DokuWiki list item. Pandoc removes
    /// one level of indent from lists in a table cell that is not in a list.
    fn doku_list_indent(&self) -> &'static str {
        if self.in_doku_cell && !self.in_list {
            ""
        } else {
            "  "
        }
    }

    /// Renders `list`. For DokuWiki, `prefix` is the full indent of the items.
    fn list(&mut self, list: WikiList<'_>, prefix: &str, depth: usize) -> Result<String> {
        self.depth(depth)?;
        let ordered = list.ordered.is_some();
        let items = list.items;
        let marker = match (self.wiki, ordered) {
            (Wiki::Doku, true) => "-",
            (_, true) => "#",
            _ => "*",
        };
        let (line_prefix, nested_prefix) = if self.wiki == Wiki::Doku {
            (
                weavon_data::concat3(prefix, marker, " "),
                weavon_data::concat2(prefix, "  "),
            )
        } else {
            (
                weavon_data::concat3(prefix, marker, " "),
                weavon_data::concat2(prefix, marker),
            )
        };
        let mut out = String::new();
        for item in items {
            let start = out.len();
            out.push_str(&line_prefix);
            let mut first = true;
            if self.wiki == Wiki::Doku && doku_wrap_item(item) {
                out.push_str("<WRAP>\n");
                for child in item {
                    if let Some(list) = WikiList::from_block(child) {
                        out.push_str(&self.list(list, &nested_prefix, depth + 1)?);
                    } else {
                        if matches!(child, Block::HorizontalRule) {
                            out.push('\n');
                        }
                        let text = self.block(child, depth)?;
                        out.push_str(&doku_item_block(child, text));
                    }
                }
                out.push_str("</WRAP>\n");
                continue;
            }
            // A nested list and a raw code block end the item line themselves.
            let mut item_line_ended = false;
            for child in item {
                if let Some(list) = WikiList::from_block(child) {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                    out.push_str(&self.list(list, &nested_prefix, depth + 1)?);
                    item_line_ended = true;
                } else {
                    item_line_ended = false;
                    let text = self.block(child, depth)?;
                    if !first && self.wiki != Wiki::Doku && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    if self.wiki == Wiki::Doku && !first && matches!(child, Block::CodeBlock(_)) {
                        if ordered && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        out.push_str(&text);
                        item_line_ended = true;
                    } else if self.wiki == Wiki::Media && !first {
                        weavon_data::push3(
                            &mut out,
                            &nested_prefix,
                            ": ",
                            text.trim_end_matches('\n'),
                        );
                    } else if self.wiki == Wiki::Jira && ends_with_display_math(child) {
                        out.push_str(&text);
                    } else if matches!(self.wiki, Wiki::Doku | Wiki::Jira) {
                        out.push_str(self.strip_block_suffix(child, &text));
                    } else {
                        out.push_str(text.trim_end_matches('\n'));
                    }
                }
                first = false;
            }
            if self.wiki == Wiki::Media && out.len() == start + line_prefix.len() {
                out.pop();
            }
            if (!item_line_ended && matches!(self.wiki, Wiki::Doku | Wiki::Jira))
                || !out.ends_with('\n')
            {
                out.push('\n');
            }
        }
        Ok(out)
    }

    fn html_list(&mut self, list: WikiList<'_>, depth: usize) -> Result<String> {
        self.depth(depth)?;
        let items = list.items;
        let tag = if list.ordered.is_some() { "ol" } else { "ul" };
        let mut out = weavon_data::concat2("<", tag);
        if let Some(attr) = list.ordered {
            if attr.start != 1 {
                weavon_data::push_wrap_i64(&mut out, " start=\"", attr.start, "\"");
            }
            let style = match attr.style {
                weavon_ast::ListNumberStyle::Decimal => Some("decimal"),
                weavon_ast::ListNumberStyle::Example => Some("example"),
                weavon_ast::ListNumberStyle::LowerRoman => Some("lower-roman"),
                weavon_ast::ListNumberStyle::UpperRoman => Some("upper-roman"),
                weavon_ast::ListNumberStyle::LowerAlpha => Some("lower-alpha"),
                weavon_ast::ListNumberStyle::UpperAlpha => Some("upper-alpha"),
                weavon_ast::ListNumberStyle::DefaultStyle if list_has_table_or_code(items) => {
                    Some("decimal")
                }
                _ => None,
            };
            if let Some(style) = style {
                weavon_data::push3(&mut out, " style=\"list-style-type: ", style, ";\"");
            }
        }
        out.push_str(">\n");
        for item in items {
            out.push_str("<li>");
            let content = self.html_blocks(item, depth)?;
            out.push_str(content.trim_end_matches('\n'));
            out.push_str("</li>\n");
        }
        out.truncate(out.trim_end_matches('\n').len());
        weavon_data::push3(&mut out, "</", tag, ">\n");
        Ok(out)
    }

    fn html_blocks(&mut self, blocks: &[Block], depth: usize) -> Result<String> {
        self.depth(depth)?;
        let mut out = String::new();
        for block in blocks {
            match block {
                Block::Para(items) => {
                    weavon_data::push3(
                        &mut out,
                        "<p>",
                        &(self.inlines_with_edges(items, depth, false, false)?),
                        "</p>\n",
                    );
                }
                Block::BlockQuote(children) => {
                    weavon_data::push3(
                        &mut out,
                        "<blockquote>",
                        &(self.html_blocks(children, depth + 1)?),
                        "</blockquote>\n",
                    );
                }
                Block::BulletList(items) => {
                    out.push_str(&self.html_list(
                        WikiList {
                            ordered: None,
                            items,
                        },
                        depth + 1,
                    )?);
                }
                Block::OrderedList(b) => {
                    let (attr, items) = &**b;
                    out.push_str(&self.html_list(
                        WikiList {
                            ordered: Some(attr),
                            items,
                        },
                        depth + 1,
                    )?);
                }
                _ => out.push_str(&ensure_newline(
                    self.block(block, depth)?.trim_end_matches('\n').into(),
                )),
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Copy)]
pub(super) struct WikiList<'a> {
    pub(super) ordered: Option<&'a ListAttributes>,
    pub(super) items: &'a [Vec<Block>],
}

impl<'a> WikiList<'a> {
    fn from_block(block: &'a Block) -> Option<Self> {
        match block {
            Block::BulletList(items) => Some(Self {
                ordered: None,
                items,
            }),
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                Some(Self {
                    ordered: Some(attr),
                    items,
                })
            }
            _ => None,
        }
    }

    fn needs_html(self) -> bool {
        self.ordered.is_some_and(|attr| {
            attr.start != 1
                || attr.style != weavon_ast::ListNumberStyle::DefaultStyle
                    && attr.style != weavon_ast::ListNumberStyle::Decimal
                || list_has_table_or_code(self.items)
        }) || self.items.iter().any(|item| {
            item.iter()
                .filter(|block| Self::from_block(block).is_some())
                .count()
                > 1
                || item
                    .iter()
                    .filter(|block| matches!(block, Block::Para(_)))
                    .count()
                    > 1
        })
    }
}
fn doku_wrap_item(blocks: &[Block]) -> bool {
    match blocks {
        [] | [Block::Plain(_) | Block::Para(_), Block::CodeBlock(..)] => false,
        [Block::Plain(_) | Block::Para(_), rest @ ..] => rest
            .iter()
            .any(|block| WikiList::from_block(block).is_none()),
        _ => true,
    }
}

fn doku_item_block(block: &Block, text: String) -> String {
    if matches!(
        block,
        Block::CodeBlock(..) | Block::Table(_) | Block::HorizontalRule
    ) {
        ensure_newline(text)
    } else if matches!(
        block,
        Block::Plain(_) | Block::Para(_) | Block::LineBlock(_)
    ) {
        let stripped = match block {
            Block::Plain(_) => text.strip_suffix('\n').unwrap_or(&text),
            _ => text
                .strip_suffix("\n\n")
                .or_else(|| text.strip_suffix('\n'))
                .unwrap_or(&text),
        };
        weavon_data::concat2(stripped, "\n")
    } else {
        ensure_newline(text.trim_end_matches('\n').into())
    }
}

pub(super) fn ends_with_display_math(mut block: &Block) -> bool {
    while let Some(WikiList { items, .. }) = WikiList::from_block(block) {
        let Some(last) = items.last().and_then(|item| item.last()) else {
            return false;
        };
        block = last;
    }
    matches!(block, Block::Plain(items) | Block::Para(items)
        if matches!(items.last(), Some(Inline::Math(MathType::DisplayMath, _))))
}

fn list_has_table_or_code(items: &[Vec<Block>]) -> bool {
    items
        .iter()
        .flatten()
        .any(|block| matches!(block, Block::Table(_) | Block::CodeBlock(..)))
}

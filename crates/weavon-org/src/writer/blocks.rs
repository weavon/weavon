use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Inline, ListAttributes, ListNumberDelim, Text};
use weavon_core::shared::blocks_to_inlines;
use weavon_core::{Error, Extension, FormatId, LogMessage};
use weavon_layout::{Doc, Parts, blankline, chomp, cr, hang, literal, nest, nowrap, real_length};

use super::{Render, too_deep};
use crate::shared::{STACK_LIMIT, code_line, raw_format};

impl Render<'_> {
    pub(super) fn blocks(&mut self, blocks: &[Block], depth: usize) -> Result<Doc> {
        let mut output = Doc::default();
        self.blocks_into(blocks, depth, &mut output)?;
        Ok(output)
    }

    pub(super) fn blocks_into(
        &mut self,
        blocks: &[Block],
        depth: usize,
        out: &mut impl Parts,
    ) -> Result<()> {
        self.depth(depth)?;
        for block in blocks {
            let doc = self.block(block, depth)?;
            if !doc.is_empty() {
                self.ends_open = is_open(block);
            }
            out.push(doc);
        }
        Ok(())
    }

    fn block(&mut self, block: &Block, depth: usize) -> Result<Doc> {
        Ok(match block {
            Block::Plain(text) => {
                let text = self.inlines(text, depth + 1)?;
                if text.is_empty() { text } else { text + cr() }
            }
            Block::Para(text) => self.inlines(text, depth + 1)? + blankline(),
            Block::Header(b) => {
                let (level, attr, content) = &**b;
                self.header(*level, attr, content, depth)? + cr()
            }
            Block::HorizontalRule => blankline() + literal("--------------") + blankline(),
            Block::BlockQuote(body) => {
                blankline() + fenced("quote", &chomp(self.blocks(body, depth + 1)?)) + blankline()
            }
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                code_block(attr, code, "") + blankline()
            }
            Block::RawBlock(b) if raw_format(&b.0) => literal(&b.1) + cr(),
            Block::RawBlock(b) if b.0 == FormatId::Html => {
                blankline()
                    + literal("#+begin_export html")
                    + cr()
                    + nest(2, literal(b.1.trim_end_matches('\n')))
                    + cr()
                    + literal("#+end_export")
                    + blankline()
            }
            Block::RawBlock(_) => {
                self.context
                    .report(LogMessage::BlockNotRendered(weavon_native::show_block(
                        block,
                        self.context
                            .limits
                            .max_nesting_depth
                            .min(crate::shared::STACK_LIMIT),
                    )));
                Doc::default()
            }
            Block::LineBlock(lines) => {
                let mut body = String::new();
                let end = lines.iter().rposition(|line| !line.is_empty());
                for line in lines
                    .get(..end.map_or(0, |index| index + 1))
                    .unwrap_or_default()
                {
                    let text = nest(2, nowrap(self.inlines(line, depth + 1)?)).render(None);
                    body.push_str(text.strip_suffix('\n').unwrap_or(&text));
                    if line.is_empty() || !text.is_empty() {
                        body.push('\n');
                    }
                }
                blankline()
                    + literal(weavon_data::concat3(
                        "#+begin_verse\n",
                        &body,
                        "#+end_verse",
                    ))
                    + blankline()
            }
            Block::BulletList(items) => self.list(items, None, depth)? + blankline(),
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                self.list(items, Some(*attr), depth)? + blankline()
            }
            Block::DefinitionList(items) => self.definitions(items, depth)? + blankline(),
            Block::Div(b) => {
                let (attr, body) = &**b;
                self.div(attr, body, depth)?
            }
            Block::Figure(b) => {
                let (attr, caption, body) = &**b;
                let caption = self.caption(&caption.long, !caption.long.is_empty(), depth)?;
                caption + anchor(attr) + self.blocks(body, depth + 1)? + blankline()
            }
            Block::Table(table) => self.table(table, depth)? + blankline(),
        })
    }

    fn header(&mut self, level: i64, attr: &Attr, content: &[Inline], depth: usize) -> Result<Doc> {
        let level = usize::try_from(level.max(1)).unwrap_or(usize::MAX);
        if level as u64 > self.context.limits.max_input_size || level > 1_000_000 {
            return Err(crate::BoxError::from(Error::Parse(
                weavon_core::shared::text_from("The Org heading exceeds the size limit."),
            )));
        }
        let mut end = content.len();
        let mut tags = Vec::new();
        while let Some(Inline::Span(b)) = end.checked_sub(1).and_then(|pos| content.get(pos)) {
            let (attr, _) = &**b;
            let Some(tag) = attr.get("tag-name").filter(|_| attr.has_class("tag")) else {
                break;
            };
            tags.push(tag);
            end -= 1;
            if end > 0 && matches!(&content[end - 1], Inline::Str(space) if space == "\u{a0}") {
                end -= 1;
            }
        }
        while end > 0 && matches!(content[end - 1], Inline::Space) {
            end -= 1;
        }
        // Pandoc drops the spaces at the end of a heading. It keeps each
        // other space and soft break, also at either end.
        let text = self.inlines(content.get(..end).unwrap_or_default(), depth + 1)?;
        let mut title =
            nowrap(literal(weavon_data::concat2(&"*".repeat(level), " ")) + text).render(None);
        if !tags.is_empty() {
            tags.reverse();
            let tags = weavon_data::concat3(":", &tags.join(":"), ":");
            let widest = title.lines().map(real_length).max().unwrap_or(0);
            let width = widest.saturating_add(real_length(&tags));
            let columns = usize::try_from(self.options.columns).unwrap_or(0);
            title.push_str(&" ".repeat(columns.saturating_sub(width).max(1)));
            title.push_str(&tags);
        }
        if !attr.is_empty() {
            if !title.ends_with('\n') {
                title.push('\n');
            }
            title.push_str(":PROPERTIES:");
            if !attr.id.is_empty() {
                title.push_str(&weavon_data::concat2("\n:CUSTOM_ID: ", &attr.id));
            }
            if !attr.classes.is_empty() {
                title.push_str(&weavon_data::concat2(
                    "\n:CLASS: ",
                    &(attr.classes.join(" ")),
                ));
            }
            for (key, value) in &attr.attributes {
                title.push_str(&weavon_data::concat4("\n:", key, ": ", value));
            }
            title.push_str("\n:END:");
        }
        Ok(literal(title))
    }

    pub(super) fn caption(
        &mut self,
        caption: &[Block],
        keep_empty: bool,
        depth: usize,
    ) -> Result<Doc> {
        let text = blocks_to_inlines(caption, STACK_LIMIT).ok_or_else(too_deep)?;
        if text.is_empty() && !keep_empty {
            return Ok(Doc::default());
        }
        Ok(literal("#+caption: ") + self.inlines(&text, depth + 1)? + cr())
    }

    fn list(
        &mut self,
        items: &[Vec<Block>],
        attr: Option<ListAttributes>,
        depth: usize,
    ) -> Result<Doc> {
        let loose = !items.iter().all(|item| starts_with_plain(item));
        let mut output = Doc::default();
        for (i, blocks) in items.iter().enumerate() {
            let marker = if let Some(attr) = attr {
                let mark = if matches!(
                    attr.delim,
                    ListNumberDelim::OneParen | ListNumberDelim::TwoParens
                ) {
                    ')'
                } else {
                    '.'
                };
                weavon_data::concat3(
                    &weavon_data::i64_str(attr.start.saturating_add(i as i64)),
                    (mark).encode_utf8(&mut [0; 4]),
                    " ",
                )
            } else {
                "- ".into()
            };
            let indent = marker.len();
            let mut prefix = marker;
            if let Some(attr) = attr.filter(|attr| i == 0 && attr.start != 1) {
                prefix.push_str(&weavon_data::wrap_i64("[@", attr.start, "] "));
            }
            let mut item = blocks.as_slice();
            let mut text = Doc::default();
            if let Some(Block::Plain(first) | Block::Para(first)) = item.first() {
                if self.enabled(Extension::TaskLists)
                    && let [Inline::Str(mark), Inline::Space, ..] = first.as_slice()
                    && matches!(mark.as_str(), "☐" | "☒")
                {
                    text += literal(if mark == "☐" { "[ ]" } else { "[X]" });
                    text += self.inlines(first.at(1..), depth + 1)?;
                    text += if matches!(item.first(), Some(Block::Para(_))) {
                        blankline()
                    } else {
                        cr()
                    };
                    item = item.at(1..);
                }
            } else if !item.is_empty() {
                // The first block starts on the line after the marker.
                text += cr();
            }
            let content = chomp(text + self.blocks(item, depth + 1)?);
            // A number loses its space before text that is empty.
            if attr.is_some()
                && matches!(blocks.first(), Some(Block::Plain(_) | Block::Para(_)))
                && content.is_empty()
            {
                prefix.pop();
            }
            output += hang(indent, literal(prefix), content);
            output += if loose || !blocks.is_empty() && !ends_with_plain(blocks) {
                blankline()
            } else {
                cr()
            };
        }
        Ok(chomp(output))
    }

    fn definitions(
        &mut self,
        items: &[(Vec<Inline>, Vec<Vec<Block>>)],
        depth: usize,
    ) -> Result<Doc> {
        let mut output = Doc::default();
        for (term, definitions) in items {
            let term = self.inlines(term, depth + 1)?;
            let mut content = Doc::default();
            for definition in definitions {
                content += self.blocks(definition, depth + 1)?;
            }
            output += hang(2, literal("- "), term + literal(" :: ") + chomp(content));
            output += if definitions.iter().all(|item| starts_with_plain(item)) {
                cr()
            } else {
                blankline()
            };
        }
        Ok(chomp(output))
    }

    fn div(&mut self, attr: &Attr, blocks: &[Block], depth: usize) -> Result<Doc> {
        if let Some(((code_attr, text), rest)) = notebook_cell(attr, blocks) {
            return Ok(code_block(code_attr, text, "jupyter-")
                + blankline()
                + self.blocks(rest, depth + 1)?);
        }
        if let [Block::CodeBlock(b)] = blocks
            && is_result(attr, blocks)
        {
            let mut lines = String::from("#+RESULTS:");
            for line in b.1.lines().filter(|line| !line.is_empty()) {
                lines.push_str("\n: ");
                lines.push_str(line);
            }
            return Ok(literal(lines) + cr());
        }
        if let Some(name) = drawer(attr) {
            let mut start = weavon_data::concat3(":", name, ":");
            for (key, value) in &attr.attributes {
                start.push_str(&weavon_data::concat4("\n:", key, ": ", value));
                start.truncate(start.trim_end_matches(' ').len());
            }
            return Ok(literal(start)
                + blankline()
                + chomp(self.blocks(blocks, depth + 1)?)
                + blankline()
                + literal(":END:")
                + blankline());
        }
        let Some(class) = attr.classes.iter().find(|class| is_block_class(class)) else {
            return Ok(blankline() + anchor(attr) + self.blocks(blocks, depth + 1)? + blankline());
        };
        let admonition = weavon_ast::is_name!(
            class.as_str(),
            "note" | "tip" | "important" | "caution" | "warning"
        );
        let blocks = if admonition
            && matches!(blocks.first(), Some(Block::Div(b)) if b.0.classes == ["title"])
        {
            blocks.at(1..)
        } else {
            blocks
        };
        let mut prefix = Doc::default();
        if !attr.id.is_empty() {
            prefix += literal(weavon_data::concat2("#+name: ", &attr.id)) + cr();
        }
        let (mut others, named): (Vec<&str>, Vec<&str>) = (attr.classes.iter())
            .map(Text::as_str)
            .partition(|class| !is_block_class(class));
        others.extend(named.iter().skip(1));
        let others = others.join(" ");
        let attributes = attr.attributes.iter();
        let pairs = (attr.classes.len() > 1)
            .then_some(("class", others.as_str()))
            .into_iter()
            .chain(attributes.map(|(key, value)| (key.as_str(), value.as_str())))
            .map(|(key, value)| weavon_data::concat4(":", key, " ", value))
            .collect::<Vec<_>>();
        if !pairs.is_empty() {
            prefix += literal(weavon_data::concat2("#+attr_html: ", &pairs.join(" "))) + cr();
        }
        Ok(blankline()
            + prefix
            + fenced(class, &chomp(self.blocks(blocks, depth + 1)?))
            + blankline())
    }
}

/// Reports whether Pandoc writes the class as an Org block.
fn is_block_class(class: &str) -> bool {
    weavon_ast::is_name!(
        class.to_ascii_lowercase().as_str(),
        "note" | "tip" | "important" | "caution" | "warning" | "center" | "quote"
    )
}

/// Reports whether Pandoc writes no line end after the block.
fn is_open(block: &Block) -> bool {
    match block {
        Block::Plain(text) => match (text.iter())
            .rfind(|inline| !matches!(inline, Inline::Space | Inline::SoftBreak))
        {
            None | Some(Inline::LineBreak) => false,
            Some(Inline::RawInline(b)) => !b.1.ends_with('\n'),
            _ => true,
        },
        Block::RawBlock(b) => raw_format(&b.0) && !b.1.ends_with('\n'),
        Block::Div(b) => {
            let (attr, blocks) = &**b;
            if is_result(attr, blocks) {
                return true;
            }
            notebook_cell(attr, blocks).is_some_and(|(_, rest)| rest.last().is_some_and(is_open))
        }
        _ => false,
    }
}

/// The name of a drawer is its first class that is not `drawer`.
fn drawer(attr: &Attr) -> Option<&Text> {
    ((attr.classes.iter().filter(|class| *class == "drawer")).count() == 1)
        .then(|| attr.classes.iter().find(|class| *class != "drawer"))
        .flatten()
}

/// The source of a Jupyter notebook code cell and the blocks after it.
fn notebook_cell<'a>(attr: &Attr, blocks: &'a [Block]) -> Option<(&'a (Attr, Text), &'a [Block])> {
    match (attr.classes.as_slice(), blocks) {
        ([cell, code], [Block::CodeBlock(b), rest @ ..])
            if cell == "cell" && code == "code" && !b.0.classes.is_empty() =>
        {
            Some((b, rest))
        }
        _ => None,
    }
}

fn is_result(attr: &Attr, blocks: &[Block]) -> bool {
    matches!(blocks, [Block::CodeBlock(_)])
        && matches!(attr.classes.as_slice(), [output, result]
            if output == "output" && result == "execute_result")
}

/// Reports whether a list item starts with plain text or is only a list of
/// such items.
fn starts_with_plain(item: &[Block]) -> bool {
    match item {
        [] | [Block::Plain(_), ..] => true,
        [Block::BulletList(items)] => items.iter().all(|item| starts_with_plain(item)),
        [Block::OrderedList(b)] => b.1.iter().all(|item| starts_with_plain(item)),
        _ => false,
    }
}

/// Reports whether the last text of a list item is plain text, so that the
/// next item can follow without a blank line.
fn ends_with_plain(item: &[Block]) -> bool {
    match item.last() {
        Some(Block::Plain(_)) => true,
        Some(Block::BulletList(items)) => items.last().is_some_and(|item| ends_with_plain(item)),
        Some(Block::OrderedList(b)) => b.1.last().is_some_and(|item| ends_with_plain(item)),
        Some(Block::DefinitionList(items)) => items
            .last()
            .and_then(|(_, definitions)| definitions.last())
            .is_some_and(|item| ends_with_plain(item)),
        _ => false,
    }
}

fn anchor(attr: &Attr) -> Doc {
    if attr.id.is_empty() {
        Doc::default()
    } else {
        literal(weavon_data::concat3("<<", &attr.id, ">>")) + cr()
    }
}

fn fenced(class: &str, body: &Doc) -> Doc {
    literal(weavon_data::concat2("#+begin_", class))
        + cr()
        + body.clone()
        + cr()
        + literal(weavon_data::concat2("#+end_", class))
}

fn code_block(attr: &Attr, code: &str, language_prefix: &str) -> Doc {
    let mut head = if attr.id.is_empty() {
        String::new()
    } else {
        weavon_data::concat3("#+name: ", &attr.id, "\n")
    };
    let lang = attr.classes.iter().find(|name| name.as_str() != "example");
    let kind = if let Some(lang) = lang {
        let lang = match lang.as_str() {
            "c" => "C",
            "r" => "R",
            "commonlisp" => "lisp",
            "bash" => "sh",
            lang => lang,
        };
        head.push_str(&weavon_data::concat3("#+begin_src ", language_prefix, lang));
        "src"
    } else {
        head.push_str("#+begin_example");
        "example"
    };
    if kind == "src" {
        if attr.has_class("numberLines") {
            head.push_str(if attr.has_class("continuedSourceBlock") {
                " +n"
            } else {
                " -n"
            });
            if let Some(start) = attr.get("startFrom").filter(|start| !start.is_empty()) {
                head.push(' ');
                head.push_str(start);
            }
        }
        for (key, value) in &attr.attributes {
            if !matches!(key.as_str(), "startFrom" | "org-language") {
                head.push_str(&weavon_data::concat4(" :", key, " ", value));
            }
        }
    }
    head.push('\n');
    for line in code.lines() {
        head.push_str(&code_line(line, true));
        head.push('\n');
    }
    head.push_str(&weavon_data::concat2("#+end_", kind));
    literal(head)
}

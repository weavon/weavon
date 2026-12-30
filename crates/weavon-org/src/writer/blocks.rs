use crate::CrateResult as Result;
use crate::gather::Gather as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Inline, ListAttributes, ListNumberDelim, Text};
use weavon_core::shared::blocks_to_inlines;
use weavon_core::{Error, Extension, FormatId, LogMessage};
use weavon_layout::real_length;

use super::{Render, too_deep};
use crate::shared::{STACK_LIMIT, code_line, raw_format};

impl Render<'_> {
    pub(super) fn blocks(&mut self, blocks: &[Block], depth: usize) -> Result<()> {
        self.depth(depth)?;
        for block in blocks {
            let start = self.out.start();
            self.block(block, depth)?;
            if self.out.wrote_since(start) {
                self.ends_open = is_open(block);
            }
        }
        Ok(())
    }

    fn block(&mut self, block: &Block, depth: usize) -> Result<()> {
        match block {
            Block::Plain(text) => {
                let start = self.out.start();
                self.inlines(text, depth + 1)?;
                if self.out.wrote_since(start) {
                    self.out.cr();
                }
                return Ok(());
            }
            Block::Para(text) => self.inlines(text, depth + 1)?,
            Block::Header(b) => {
                let (level, attr, content) = &**b;
                self.header(*level, attr, content, depth)?;
                self.out.cr();
                return Ok(());
            }
            Block::HorizontalRule => {
                self.out.blankline();
                self.out.text("--------------");
            }
            Block::BlockQuote(body) => {
                self.out.blankline();
                self.fenced("quote", body, depth)?;
            }
            Block::CodeBlock(b) => self.out.text(&code_block(&b.0, &b.1, "")),
            Block::RawBlock(b) if raw_format(&b.0) => {
                self.out.text(&b.1);
                self.out.cr();
                return Ok(());
            }
            Block::RawBlock(b) if b.0 == FormatId::Html => {
                self.out.blankline();
                self.out.text("#+begin_export html");
                self.out.cr();
                self.out.open(2);
                self.out.text(b.1.trim_end_matches('\n'));
                self.out.close();
                self.out.cr();
                self.out.text("#+end_export");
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
                return Ok(());
            }
            Block::LineBlock(lines) => {
                let mut body = String::from("#+begin_verse\n");
                let end = lines.iter().rposition(|line| !line.is_empty());
                for line in lines
                    .get(..end.map_or(0, |index| index + 1))
                    .unwrap_or_default()
                {
                    let outer = self.out.begin();
                    self.out.open(2);
                    self.unwrapped(line, depth)?;
                    self.out.close();
                    let text = self.out.end_text(outer);
                    body.push_str(text.strip_suffix('\n').unwrap_or(&text));
                    if line.is_empty() || !text.is_empty() {
                        body.push('\n');
                    }
                }
                body.push_str("#+end_verse");
                self.out.blankline();
                self.out.text(&body);
            }
            Block::BulletList(items) => self.list(items, None, depth)?,
            Block::OrderedList(b) => self.list(&b.1, Some(b.0), depth)?,
            Block::DefinitionList(items) => self.definitions(items, depth)?,
            Block::Div(b) => return self.div(&b.0, &b.1, depth),
            Block::Figure(b) => {
                let (attr, caption, body) = &**b;
                self.caption(&caption.long, !caption.long.is_empty(), depth)?;
                self.anchor(attr);
                self.blocks(body, depth + 1)?;
            }
            Block::Table(table) => self.table(table, depth)?,
        }
        self.out.blankline();
        Ok(())
    }

    fn unwrapped(&mut self, text: &[Inline], depth: usize) -> Result<()> {
        let outer = std::mem::replace(&mut self.nowrap, true);
        self.inlines(text, depth + 1)?;
        self.nowrap = outer;
        Ok(())
    }

    fn anchor(&mut self, attr: &Attr) {
        if !attr.id.is_empty() {
            self.out.text(&weavon_data::concat3("<<", &attr.id, ">>"));
            self.out.cr();
        }
    }

    fn fenced(&mut self, class: &str, body: &[Block], depth: usize) -> Result<()> {
        self.out.text(&weavon_data::concat2("#+begin_", class));
        self.out.cr();
        let start = self.out.start();
        self.blocks(body, depth + 1)?;
        self.out.chomp(start);
        self.out.cr();
        self.out.text(&weavon_data::concat2("#+end_", class));
        Ok(())
    }

    fn header(&mut self, level: i64, attr: &Attr, content: &[Inline], depth: usize) -> Result<()> {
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
        let outer = self.out.begin();
        self.out
            .text(&weavon_data::concat2(&"*".repeat(level), " "));
        self.unwrapped(content.get(..end).unwrap_or_default(), depth)?;
        let mut title = self.out.end_text(outer);
        if !tags.is_empty() {
            tags.reverse();
            let mut tag_str = String::from(":");
            for tag in &tags {
                tag_str.push_str(tag);
                tag_str.push(':');
            }
            let widest = title.lines().map(real_length).max().unwrap_or(0);
            let width = widest.saturating_add(real_length(&tag_str));
            let columns = usize::try_from(self.options.columns).unwrap_or(0);
            title.extend(std::iter::repeat_n(
                ' ',
                columns.saturating_sub(width).max(1),
            ));
            title.push_str(&tag_str);
        }
        if !attr.is_empty() {
            if !title.ends_with('\n') {
                title.push('\n');
            }
            title.push_str(":PROPERTIES:");
            if !attr.id.is_empty() {
                weavon_data::push2(&mut title, "\n:CUSTOM_ID: ", &attr.id);
            }
            if !attr.classes.is_empty() {
                title.push_str("\n:CLASS: ");
                for (index, class) in attr.classes.iter().enumerate() {
                    if index > 0 {
                        title.push(' ');
                    }
                    title.push_str(class);
                }
            }
            for (key, value) in &attr.attributes {
                weavon_data::push3(&mut title, "\n:", key, ": ");
                title.push_str(value);
            }
            title.push_str("\n:END:");
        }
        self.out.text(&title);
        Ok(())
    }

    pub(super) fn caption(
        &mut self,
        caption: &[Block],
        keep_empty: bool,
        depth: usize,
    ) -> Result<()> {
        let text = blocks_to_inlines(caption, STACK_LIMIT).ok_or_else(too_deep)?;
        if text.is_empty() && !keep_empty {
            return Ok(());
        }
        self.out.text("#+caption: ");
        self.inlines(&text, depth + 1)?;
        self.out.cr();
        Ok(())
    }

    fn list(
        &mut self,
        items: &[Vec<Block>],
        attr: Option<ListAttributes>,
        depth: usize,
    ) -> Result<()> {
        let loose = !items.iter().all(|item| starts_with_plain(item));
        let list = self.out.start();
        for (i, blocks) in items.iter().enumerate() {
            let marker = if let Some(attr) = attr {
                let mark = if matches!(
                    attr.delim,
                    ListNumberDelim::OneParen | ListNumberDelim::TwoParens
                ) {
                    ") "
                } else {
                    ". "
                };
                weavon_data::concat2(
                    &weavon_data::i64_str(attr.start.saturating_add(i as i64)),
                    mark,
                )
            } else {
                "- ".into()
            };
            let indent = marker.len();
            let mut prefix = marker;
            if let Some(attr) = attr.filter(|attr| i == 0 && attr.start != 1) {
                prefix.push_str(&weavon_data::wrap_i64("[@", attr.start, "] "));
            }
            // A number loses its space before text that is empty.
            let numbered =
                attr.is_some() && matches!(blocks.first(), Some(Block::Plain(_) | Block::Para(_)));
            if numbered {
                self.out.marker(&prefix);
            } else {
                self.out.text(&prefix);
            }
            self.out.open(indent);
            let content = self.out.start();
            let mut item = blocks.as_slice();
            if let Some(Block::Plain(first) | Block::Para(first)) = item.first() {
                if self.enabled(Extension::TaskLists)
                    && let [Inline::Str(mark), Inline::Space, ..] = first.as_slice()
                    && matches!(mark.as_str(), "☐" | "☒")
                {
                    self.out.text(if mark == "☐" { "[ ]" } else { "[X]" });
                    self.inlines(first.at(1..), depth + 1)?;
                    if matches!(item.first(), Some(Block::Para(_))) {
                        self.out.blankline();
                    } else {
                        self.out.cr();
                    }
                    item = item.at(1..);
                }
            } else if !item.is_empty() {
                // The first block starts on the line after the marker.
                self.out.cr();
            }
            self.blocks(item, depth + 1)?;
            self.out.chomp(content);
            self.out.close();
            if numbered {
                self.out.end_marker();
            }
            if loose || !blocks.is_empty() && !ends_with_plain(blocks) {
                self.out.blankline();
            } else {
                self.out.cr();
            }
        }
        self.out.chomp(list);
        Ok(())
    }

    fn definitions(
        &mut self,
        items: &[(Vec<Inline>, Vec<Vec<Block>>)],
        depth: usize,
    ) -> Result<()> {
        let list = self.out.start();
        for (term, definitions) in items {
            self.out.text("- ");
            self.out.open(2);
            self.inlines(term, depth + 1)?;
            self.out.text(" :: ");
            let content = self.out.start();
            for definition in definitions {
                self.blocks(definition, depth + 1)?;
            }
            self.out.chomp(content);
            self.out.close();
            if definitions.iter().all(|item| starts_with_plain(item)) {
                self.out.cr();
            } else {
                self.out.blankline();
            }
        }
        self.out.chomp(list);
        Ok(())
    }

    fn div(&mut self, attr: &Attr, blocks: &[Block], depth: usize) -> Result<()> {
        if let Some(((code_attr, text), rest)) = notebook_cell(attr, blocks) {
            self.out.text(&code_block(code_attr, text, "jupyter-"));
            self.out.blankline();
            return self.blocks(rest, depth + 1);
        }
        if let [Block::CodeBlock(b)] = blocks
            && is_result(attr, blocks)
        {
            let mut lines = String::from("#+RESULTS:");
            for line in b.1.lines().filter(|line| !line.is_empty()) {
                lines.push_str("\n: ");
                lines.push_str(line);
            }
            self.out.text(&lines);
            self.out.cr();
            return Ok(());
        }
        if let Some(name) = drawer(attr) {
            let mut start = weavon_data::concat3(":", name, ":");
            for (key, value) in &attr.attributes {
                start.push_str(&weavon_data::concat4("\n:", key, ": ", value));
                start.truncate(start.trim_end_matches(' ').len());
            }
            self.out.text(&start);
            self.out.blankline();
            let start = self.out.start();
            self.blocks(blocks, depth + 1)?;
            self.out.chomp(start);
            self.out.blankline();
            self.out.text(":END:");
            self.out.blankline();
            return Ok(());
        }
        let Some(class) = attr.classes.iter().find(|class| is_block_class(class)) else {
            self.out.blankline();
            self.anchor(attr);
            self.blocks(blocks, depth + 1)?;
            self.out.blankline();
            return Ok(());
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
        self.out.blankline();
        if !attr.id.is_empty() {
            self.out.text(&weavon_data::concat2("#+name: ", &attr.id));
            self.out.cr();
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
            .gather();
        if !pairs.is_empty() {
            self.out
                .text(&weavon_data::concat2("#+attr_html: ", &pairs.join(" ")));
            self.out.cr();
        }
        self.fenced(class, blocks, depth)?;
        self.out.blankline();
        Ok(())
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

fn code_block(attr: &Attr, code: &str, language_prefix: &str) -> String {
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
    head
}

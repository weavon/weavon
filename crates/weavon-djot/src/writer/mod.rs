mod tables;

use weavon_ast::{
    Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Pandoc,
    QuoteType, Target,
};
use weavon_core::{
    Context, Result, WrapOption, WriterOptions,
    shared::{meta_context::meta_to_context, stringify},
};
use weavon_layout::{self as layout, Doc};
use weavon_templates::Val;

use crate::{depth_error, identifier, size_error};

pub(crate) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<String> {
    let mut render = Render::new(options, context);
    let body = render.blocks(&doc.blocks, 0)?;
    let mut notes = Vec::new();
    let mut index = 0;
    while let Some(&(blocks, depth)) = render.notes.get(index) {
        index += 1;
        let label = weavon_data::wrap_u64("[^", (index) as u64, "]: ");
        let saved = render.allow_section_div;
        render.allow_section_div = false;
        let note_doc = render.blocks(blocks, depth)?;
        render.allow_section_div = saved;
        notes.push(layout::hang(4, layout::literal(label), note_doc));
    }
    let references = layout::vcat(std::mem::take(&mut render.references));
    let body = layout::vsep([body, references, layout::vsep(notes)]);
    let width = if options.wrap_text == WrapOption::WrapAuto {
        usize::try_from(options.columns)
            .ok()
            .filter(|&width| width > 0)
    } else {
        None
    };
    let doc = if let Some(template) = &options.template {
        let mut fields = meta_to_context(
            &doc.meta,
            &options.variables,
            context.limits.max_nesting_depth,
            &mut |blocks| Render::new(options, context).blocks(blocks, 0),
            &mut |inlines| Render::new(options, context).inlines(inlines, 0),
        )?;
        if fields.get("body").is_none() {
            fields.insert("body", Val::Simple(layout::literal(body.render(width))));
        }
        let budget = render.budget;
        return template
            .render_limited(&fields, budget, budget)
            .ok_or_else(size_error);
    } else {
        body
    };
    if doc.estimated_size() > render.budget {
        return Err(size_error());
    }
    let mut text = doc.render(width);
    if !text.is_empty() {
        text.push('\n');
    }
    if text.len() > render.budget {
        return Err(size_error());
    }
    Ok(text)
}

struct Render<'a> {
    options: &'a WriterOptions,
    limit: usize,
    table_cells: usize,
    budget: usize,
    notes: Vec<(&'a [Block], usize)>,
    references: Vec<Doc>,
    fence: usize,
    /// The marker for the next bullet list: `-` after any block but a
    /// bullet list, which switches it between `-` and `+`.
    bullet: char,
    /// Whether a div starting with a heading can unwrap as a Djot section
    /// (true at document top level and inside divs, false inside quotes, lists,
    /// figures, and notes).
    allow_section_div: bool,
}

const fn other_bullet(bullet: char) -> char {
    if bullet == '-' { '+' } else { '-' }
}

impl<'a> Render<'a> {
    fn new(options: &'a WriterOptions, context: &Context) -> Self {
        Self {
            options,
            limit: context.limits.max_nesting_depth,
            table_cells: context.limits.max_table_cells,
            budget: usize::try_from(
                context
                    .limits
                    .max_input_size
                    .min(context.limits.max_archive_size),
            )
            .unwrap_or(usize::MAX),
            notes: Vec::new(),
            references: Vec::new(),
            fence: 2,
            bullet: '-',
            allow_section_div: true,
        }
    }

    fn depth(&self, depth: usize) -> Result<()> {
        if depth > self.limit {
            Err(depth_error())
        } else {
            Ok(())
        }
    }

    fn blocks(&mut self, blocks: &'a [Block], depth: usize) -> Result<Doc> {
        self.depth(depth)?;
        let mut out = Doc::default();
        for block in blocks {
            out = out.above_blank(self.block(block, depth)?);
        }
        Ok(out)
    }

    fn block(&mut self, block: &'a Block, depth: usize) -> Result<Doc> {
        let doc = self.block_doc(block, depth)?;
        match block {
            Block::BulletList(_) => self.bullet = other_bullet(self.bullet),
            // `table` sets the marker that follows it, and a wrapper div
            // keeps the marker that its only child leaves.
            Block::Table(_) => {}
            Block::Div(b) if b.0.get("wrapper") == Some("1") && b.1.len() == 1 => {}
            _ => self.bullet = '-',
        }
        Ok(doc)
    }

    fn block_doc(&mut self, block: &'a Block, depth: usize) -> Result<Doc> {
        self.depth(depth)?;
        let next = depth + 1;
        Ok(match block {
            Block::Plain(nodes) | Block::Para(nodes) => self.inlines(nodes, next)?,
            Block::LineBlock(lines) => {
                let mut out = Vec::with_capacity(lines.len());
                for (index, line) in lines.iter().enumerate() {
                    let doc = self.inlines(line, next)?;
                    out.push(if index + 1 < lines.len() {
                        doc + layout::literal("\\")
                    } else {
                        doc
                    });
                }
                layout::vcat(out)
            }
            Block::CodeBlock(b) => {
                let (attr, content) = &**b;
                block_attr(attr).above(code_block(content, ""))
            }
            Block::RawBlock(b) => {
                let (format, content) = &**b;
                if format.0 == "djot" {
                    layout::literal(content.trim_end_matches('\n'))
                } else {
                    code_block(content, &weavon_data::concat2("=", &format.0))
                }
            }
            Block::Header(b) => {
                let (level, attr, nodes) = &**b;
                self.heading(*level, attr, nodes, next)?
            }
            Block::HorizontalRule => layout::literal("* * * *"),
            Block::BlockQuote(blocks) if blocks.is_empty() => layout::literal(">"),
            Block::BlockQuote(blocks) => {
                let saved = self.fence;
                let saved_sec = self.allow_section_div;
                self.fence = 2;
                self.allow_section_div = false;
                let inner = self.blocks(blocks, next)?;
                self.fence = saved;
                self.allow_section_div = saved_sec;
                layout::prefixed("> ", inner)
            }
            Block::BulletList(items) => self.list(items, None, next)?,
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                self.list(items, Some(*attr), next)?
            }
            Block::DefinitionList(items) => {
                let saved = self.fence;
                let saved_sec = self.allow_section_div;
                self.fence = 2;
                self.allow_section_div = false;
                let remaining_depth = self.limit.saturating_sub(next);
                let tight = items
                    .iter()
                    .flat_map(|(_, defs)| defs)
                    .all(|def| is_tight_item(def, remaining_depth));
                let mut out = Vec::new();
                for (term, defs) in items {
                    let term = layout::hang(2, layout::literal(": "), self.inlines(term, next)?);
                    let mut defs_out = Vec::with_capacity(defs.len());
                    for def in defs {
                        defs_out.push(self.blocks(def, next)?);
                    }
                    out.push(term.above_blank(layout::nest(2, layout::vsep(defs_out))));
                }
                self.fence = saved;
                self.allow_section_div = saved_sec;
                if tight {
                    layout::vcat(out)
                } else {
                    layout::vsep(out)
                }
            }
            Block::Table(table) => self.table(table, next)?,
            Block::Div(b) => {
                let (attr, children) = &**b;
                if attr.get("wrapper") == Some("1") && children.len() == 1 {
                    let mut attr = attr.clone();
                    attr.attributes.retain(|(k, _)| k != "wrapper");
                    block_attr(&attr).above(self.blocks(children, next)?)
                } else if self.allow_section_div
                    && !attr
                        .classes
                        .iter()
                        .any(|c| matches!(c.as_str(), "cell" | "column" | "columns"))
                    && let Some((Block::Header(b), rest)) = children.split_first()
                    && !rest.iter().any(|block| has_heading_at_most(block, b.0))
                {
                    let (level, head_attr, nodes) = &**b;
                    let mut div_attr = attr.clone();
                    div_attr.classes.retain(|class| class != "section");
                    let mut merged = head_attr.clone();
                    crate::attrs::merge(&mut merged, div_attr);
                    let header = self.heading(*level, &merged, nodes, next)?;
                    self.bullet = '-';
                    header.above_blank(self.blocks(rest, next)?)
                } else {
                    let saved = self.fence;
                    self.fence = 2;
                    let contents = if children.is_empty() {
                        None
                    } else {
                        Some(self.blocks(children, next)?)
                    };
                    self.div(attr, contents, saved)
                }
            }
            Block::Figure(b) => {
                let (attr, caption, children) = &**b;
                let saved = self.fence;
                self.fence = 2;
                let body = self.blocks(children, next)?;
                let inner = self.fence;
                self.fence = 2;
                let caption = if caption.long.is_empty() {
                    None
                } else {
                    Some(self.blocks(&caption.long, next)?)
                };
                let caption = self.div(
                    &Attr::new("", vec![weavon_core::shared::text_from("caption")], vec![]),
                    caption,
                    inner,
                );
                self.div(attr, Some(body.above_blank(caption)), saved)
            }
        })
    }

    /// Writes a fenced div. `contents` is `None` for a div without blocks,
    /// whose fences Pandoc writes on adjacent lines.
    fn div(&mut self, attr: &Attr, contents: Option<Doc>, old: usize) -> Doc {
        let width = self.fence + 1;
        self.fence = old.saturating_add(width.saturating_sub(2));
        let fence = layout::literal(":".repeat(width));
        let Some(contents) = contents else {
            return block_attr(attr).above(fence.clone()).above(fence);
        };
        block_attr(attr)
            .above(fence.clone())
            .above(contents)
            .above_blank(fence)
    }

    fn heading(
        &mut self,
        level: i64,
        attr: &Attr,
        nodes: &'a [Inline],
        depth: usize,
    ) -> Result<Doc> {
        let mut attr = attr.clone();
        if attr.id == identifier(&stringify(nodes)) {
            attr.id.clear();
        }
        let level = usize::try_from(level.max(1)).map_err(|_| size_error())?;
        if level > self.budget {
            return Err(size_error());
        }
        let body = self.inlines(nodes, depth)?;
        let hashes = layout::literal("#".repeat(level));
        let heading = if body.is_empty() {
            hashes
        } else {
            hashes + layout::literal(" ") + layout::nowrap(body)
        };
        Ok(block_attr(&attr).above(heading))
    }

    fn list(
        &mut self,
        items: &'a [Vec<Block>],
        attrs: Option<ListAttributes>,
        depth: usize,
    ) -> Result<Doc> {
        let saved_fence = self.fence;
        let saved_sec = self.allow_section_div;
        self.fence = 2;
        self.allow_section_div = false;
        let bullet = self.bullet;
        let mut rendered = Vec::new();
        let remaining_depth = self.limit.saturating_sub(depth);
        let tight = is_tight_list(items, remaining_depth);
        let bare_when_blank = tight;
        for (i, item) in items.iter().enumerate() {
            let mark = attrs.map_or_else(
                || bullet.to_string(),
                |attr| number_marker(attr, attr.start.saturating_add(i as i64)),
            );
            let contents = self.blocks(item, depth)?;
            if item.is_empty()
                || bare_when_blank && contents.is_empty() && bare_item(item, remaining_depth)
            {
                rendered.push(layout::literal(mark));
                continue;
            }
            let start = weavon_data::concat2(&mark, " ");
            rendered.push(layout::hang(start.len(), layout::literal(start), contents));
        }
        self.fence = saved_fence;
        self.allow_section_div = saved_sec;
        Ok(if tight {
            layout::vcat(rendered)
        } else {
            layout::vsep(rendered)
        })
    }

    fn inlines(&mut self, nodes: &'a [Inline], depth: usize) -> Result<Doc> {
        self.depth(depth)?;
        let mut docs = Vec::with_capacity(nodes.len());
        let mut after_markup = false;
        let mut groups = nodes
            .chunk_by(|a, b| matches!((a, b), (Inline::Str(_), Inline::Str(_))))
            .peekable();
        while let Some(group) = groups.next() {
            let Some(node) = group.first() else { continue };
            let trailing_dollar = !matches!(
                groups.peek().and_then(|group| group.first()),
                Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
            );
            let doc = if group.len() > 1 {
                let text = group
                    .iter()
                    .filter_map(|node| match node {
                        Inline::Str(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<String>();
                layout::literal(escape(&text, after_markup, trailing_dollar))
            } else {
                self.inline(node, depth, after_markup, trailing_dollar)?
            };
            docs.push(doc);
            after_markup = matches!(
                node,
                Inline::Code(..) | Inline::Link(..) | Inline::Image(..)
            );
        }
        Ok(layout::hcat(docs))
    }

    fn inline(
        &mut self,
        node: &'a Inline,
        depth: usize,
        after_markup: bool,
        trailing_dollar: bool,
    ) -> Result<Doc> {
        let next = depth + 1;
        let wrapped = |start: &str, end: &str, text: Doc| {
            layout::literal(start) + text + layout::literal(end)
        };
        Ok(match node {
            Inline::Str(text) => layout::literal(escape(text, after_markup, trailing_dollar)),
            Inline::Space => layout::space(),
            Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => layout::cr(),
            Inline::SoftBreak => layout::space(),
            Inline::LineBreak => layout::literal("\\") + layout::cr(),
            Inline::Emph(nodes) => wrapped("_", "_", self.inlines(nodes, next)?),
            Inline::Strong(nodes) => wrapped("*", "*", self.inlines(nodes, next)?),
            Inline::Strikeout(nodes) => wrapped("{-", "-}", self.inlines(nodes, next)?),
            Inline::Superscript(nodes) => wrapped("^", "^", self.inlines(nodes, next)?),
            Inline::Subscript(nodes) => wrapped("~", "~", self.inlines(nodes, next)?),
            Inline::SmallCaps(nodes) => wrapped("[", "]{.smallcaps}", self.inlines(nodes, next)?),
            Inline::Underline(nodes) => wrapped("[", "]{.underline}", self.inlines(nodes, next)?),
            Inline::Quoted(kind, nodes) => {
                let q = if *kind == QuoteType::SingleQuote {
                    "'"
                } else {
                    "\""
                };
                wrapped(q, q, self.inlines(nodes, next)?)
            }
            Inline::Cite(b) => {
                let (_, nodes) = &**b;
                self.inlines(nodes, next)?
            }
            Inline::Code(b) => {
                let (attr, text) = &**b;
                code_inline(text) + layout::literal(attributes(attr))
            }
            Inline::Math(kind, text) => {
                layout::literal(if *kind == MathType::InlineMath {
                    "$"
                } else {
                    "$$"
                }) + code_inline(text)
            }
            Inline::RawInline(b) => {
                let (format, text) = &**b;
                code_inline(text) + layout::literal(weavon_data::concat3("{=", &format.0, "}"))
            }
            Inline::Span(b) => {
                let (attr, nodes) = &**b;
                let contents = self.inlines(nodes, next)?;
                if attr.get("wrapper") == Some("1") {
                    let mut attr = attr.clone();
                    attr.attributes.retain(|(key, _)| key != "wrapper");
                    contents + layout::literal(attributes(&attr))
                } else if attr.id.is_empty()
                    && attr.attributes.is_empty()
                    && attr.classes.as_slice() == ["mark"]
                {
                    wrapped("{=", "=}", contents)
                } else if attr.is_empty() {
                    contents
                } else {
                    wrapped("[", &weavon_data::concat2("]", &attributes(attr)), contents)
                }
            }
            Inline::Link(b) => {
                let (attr, nodes, target) = &**b;
                self.link(false, attr, nodes, target, next)?
            }
            Inline::Image(b) => {
                let (attr, nodes, target) = &**b;
                self.link(true, attr, nodes, target, next)?
            }
            Inline::Note(blocks) => {
                self.depth(next)?;
                self.notes.push((blocks, next));
                layout::literal(weavon_data::wrap_u64("[^", (self.notes.len()) as u64, "]"))
            }
        })
    }

    fn link(
        &mut self,
        image: bool,
        attr: &Attr,
        nodes: &'a [Inline],
        target: &Target,
        depth: usize,
    ) -> Result<Doc> {
        let mut attr = attr.clone();
        let url = target.url.replace('\\', "\\\\");
        if !image && attr.has_class("uri") && stringify(nodes) == target.url {
            attr.classes.retain(|class| class != "uri");
            return Ok(layout::literal(weavon_data::concat3("<", &target.url, ">"))
                + link_attributes(&attr, &target.title));
        }
        if !image
            && attr.has_class("email")
            && target
                .url
                .strip_prefix("mailto:")
                .is_some_and(|mail| stringify(nodes) == mail)
        {
            attr.classes.retain(|class| class != "email");
            return Ok(layout::literal(weavon_data::concat3(
                "<",
                weavon_core::shared::str_from(&target.url, 7),
                ">",
            )) + link_attributes(&attr, &target.title));
        }
        let attr = link_attributes(&attr, &target.title);
        let start = if image { "![" } else { "[" };
        let label = self.inlines(nodes, depth)?;
        let tail = if self.options.reference_links {
            let index = self.references.len() + 1;
            self.references.push(layout::literal(weavon_data::concat4(
                "[",
                &weavon_data::usize_str(index),
                "]: ",
                &url,
            )));
            weavon_data::wrap_u64("][", (index) as u64, "]")
        } else {
            weavon_data::concat3("](", &url, ")")
        };
        Ok(layout::literal(start) + label + layout::literal(tail) + attr)
    }
}

fn block_attr(attr: &Attr) -> Doc {
    layout::literal(attributes(attr))
}

fn link_attributes(attr: &Attr, title: &str) -> Doc {
    let mut parts = attribute_parts(attr);
    if !title.is_empty() {
        parts.insert(
            0,
            weavon_data::concat3("title=\"", &escape_attribute(title), "\""),
        );
    }
    if parts.is_empty() {
        layout::empty()
    } else {
        layout::literal("{")
            + layout::hsep(parts.into_iter().map(layout::literal))
            + layout::literal("}")
    }
}

fn attributes(attr: &Attr) -> String {
    if attr.is_empty() {
        String::new()
    } else {
        weavon_data::concat3("{", &(attribute_parts(attr).join(" ")), "}")
    }
}

fn attribute_parts(attr: &Attr) -> Vec<String> {
    let mut parts = Vec::new();
    if !attr.id.is_empty() {
        parts.push(weavon_data::concat2("#", &attr.id));
    }
    parts.extend(
        attr.classes
            .iter()
            .map(|class| weavon_data::concat2(".", class)),
    );
    parts.extend(
        attr.attributes
            .iter()
            .map(|(k, v)| weavon_data::concat4(k, "=\"", &escape_attribute(v), "\"")),
    );
    parts
}

fn escape_attribute(text: &str) -> String {
    let mut result = String::new();
    for c in text.chars() {
        if matches!(c, '\\' | '"' | ':') {
            result.push('\\');
        }
        result.push(c);
    }
    result
}

fn escape(text: &str, after_markup: bool, trailing_dollar: bool) -> String {
    let mut result = String::new();
    let mut after_bracket = after_markup;
    for (offset, c) in text.char_indices() {
        let rest = weavon_core::shared::str_from(text, offset + c.len_utf8());
        match c {
            '…' => result.push_str("..."),
            '–' => result.push_str("--"),
            '—' => result.push_str("---"),
            '’' => result.push('\''),
            '“' => result.push('"'),
            '\\' | '`' | '*' | '_' | '^' | '~' | '[' | ']' | '{' | '}' | '<' | '>' | '|' | '\''
            | '"' => {
                result.push('\\');
                result.push(c);
            }
            '!' if rest.starts_with('[') || text == "!" => result.push_str("\\!"),
            '$' if (trailing_dollar && rest.is_empty()) || rest.starts_with('`') => {
                result.push_str("\\$")
            }
            '-' if rest.starts_with('-') => result.push_str("\\-"),
            '.' if rest.starts_with("..") => result.push_str("\\."),
            ':' if after_bracket || rest.chars().next().is_some_and(|c| !c.is_whitespace()) => {
                result.push_str("\\:");
            }
            _ => result.push(c),
        }
        after_bracket = c == ']';
    }
    result
}

fn max_ticks(text: &str) -> usize {
    let mut longest = 0;
    let mut ticks = 0;
    for b in text.bytes() {
        if b == b'`' {
            ticks += 1;
            longest = longest.max(ticks);
        } else {
            ticks = 0;
        }
    }
    longest
}

fn code_inline(text: &str) -> Doc {
    let fence = "`".repeat(max_ticks(text) + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    layout::literal(weavon_data::concat5(&fence, pad, text, pad, &fence))
}

fn has_heading_at_most(block: &Block, level: i64) -> bool {
    match block {
        Block::Header(child) => child.0 <= level,
        Block::Div(b) => matches!(b.1.first(), Some(Block::Header(child)) if child.0 <= level),
        _ => false,
    }
}

/// Whether Pandoc treats `items` as a tight list: each item is empty, starts
/// with plain text, or is a lone nested tight list.
fn is_tight_list(items: &[Vec<Block>], remaining_depth: usize) -> bool {
    items
        .iter()
        .all(|item| is_tight_item(item, remaining_depth))
}

fn is_tight_item(item: &[Block], remaining_depth: usize) -> bool {
    match item {
        [] | [Block::Plain(_), ..] => true,
        [Block::BulletList(inner)] => {
            remaining_depth > 0 && is_tight_list(inner, remaining_depth - 1)
        }
        [Block::OrderedList(b)] => remaining_depth > 0 && is_tight_list(&b.1, remaining_depth - 1),
        _ => false,
    }
}

/// Whether a list item whose blocks write nothing gets a bare marker: it is a
/// lone list, or plain text followed by blocks other than block quotes
/// (including block quotes inside wrapper divs).
fn bare_item(item: &[Block], remaining_depth: usize) -> bool {
    match item {
        [Block::BulletList(_) | Block::OrderedList(..)] => true,
        [Block::Plain(_), rest @ ..] => !rest
            .iter()
            .any(|block| unwraps_to_blockquote(block, remaining_depth)),
        _ => false,
    }
}

fn unwraps_to_blockquote(mut block: &Block, mut remaining_depth: usize) -> bool {
    loop {
        match block {
            Block::BlockQuote(_) => return true,
            Block::Div(b) if b.0.get("wrapper") == Some("1") && b.1.len() == 1 => {
                if remaining_depth == 0 {
                    return false;
                }
                remaining_depth -= 1;
                block = &b.1[0];
            }
            _ => return false,
        }
    }
}
fn code_block(text: &str, info: &str) -> Doc {
    let fence = "`".repeat((max_ticks(text) + 1).max(3));
    let trailing = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    layout::literal(weavon_data::concat_slices(&[
        &fence, info, "\n", text, trailing, &fence,
    ]))
}

fn number_marker(attr: ListAttributes, number: i64) -> String {
    let value = match attr.style {
        ListNumberStyle::LowerAlpha | ListNumberStyle::UpperAlpha if (1..=26).contains(&number) => {
            let a = if attr.style == ListNumberStyle::LowerAlpha {
                b'a'
            } else {
                b'A'
            };
            char::from(a + number as u8 - 1).to_string()
        }
        ListNumberStyle::LowerRoman | ListNumberStyle::UpperRoman
            if (1..=3999).contains(&number) =>
        {
            let mut number = number;
            let mut roman = String::new();
            for (value, symbol) in [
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
                while number >= value {
                    roman.push_str(symbol);
                    number -= value;
                }
            }
            if attr.style == ListNumberStyle::LowerRoman {
                roman.make_ascii_lowercase();
            }
            roman
        }
        _ => number.to_string(),
    };
    match attr.delim {
        ListNumberDelim::OneParen => weavon_data::concat2(&value, ")"),
        ListNumberDelim::TwoParens => weavon_data::concat3("(", &value, ")"),
        _ => weavon_data::concat2(&value, "."),
    }
}

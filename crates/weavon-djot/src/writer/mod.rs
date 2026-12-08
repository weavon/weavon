mod captions;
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
    let limit = context.limits.max_nesting_depth;
    if captions::any_to_flatten(&doc.blocks, limit) {
        let mut doc = doc.clone();
        captions::flatten(&mut doc.blocks, limit);
        return write_doc(&doc, options, context);
    }
    write_doc(doc, options, context)
}

fn write_doc(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<String> {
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
    let references = if references.is_empty() {
        references
    } else {
        references + layout::blankline()
    };
    let body = layout::vcat([body, references, layout::vsep(notes)]);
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
            &mut |blocks| {
                Ok(layout::chomp(
                    Render::new(options, context).blocks(blocks, 0)?,
                ))
            },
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
    // A trailing hard line break already ends its line.
    if !text.is_empty() && !text.ends_with('\n') {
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
    /// Whether the current block is at the trailing edge of an enclosing tight
    /// list item, where trailing blank lines and an empty marker space are
    /// chomped.
    in_tight_tail: bool,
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
            in_tight_tail: false,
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
        let saved_tail = self.in_tight_tail;
        let mut out = Vec::with_capacity(blocks.len());
        let last = blocks.len().saturating_sub(1);
        for (index, block) in blocks.iter().enumerate() {
            self.in_tight_tail = saved_tail && index == last;
            out.push(self.block(block, depth)?);
        }
        self.in_tight_tail = saved_tail;
        Ok(layout::vcat(out))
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
            Block::Plain(nodes) | Block::Para(nodes) => {
                self.inlines(nodes, next)? + layout::blankline()
            }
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
                layout::vcat(out) + layout::blankline()
            }
            Block::CodeBlock(b) => {
                let (attr, content) = &**b;
                block_attr(attr).above(code_block(content, "")) + layout::blankline()
            }
            Block::RawBlock(b) => {
                let (format, content) = &**b;
                let raw = if is_raw_djot(format) {
                    layout::literal(content.trim_end_matches('\n'))
                } else {
                    code_block(content, &weavon_data::concat2("=", &format.0))
                };
                raw + layout::blankline()
            }
            Block::Header(b) => {
                let (level, attr, nodes) = &**b;
                self.heading(*level, attr, nodes, next)? + layout::blankline()
            }
            Block::HorizontalRule => layout::literal("* * * *") + layout::blankline(),
            Block::BlockQuote(blocks) if blocks.is_empty() => {
                layout::literal(">") + layout::blankline()
            }
            Block::BlockQuote(blocks) => {
                let saved = self.fence;
                let saved_sec = self.allow_section_div;
                let saved_tail = self.in_tight_tail;
                self.fence = 2;
                self.allow_section_div = false;
                self.in_tight_tail = false;
                let inner = self.blocks(blocks, next)?;
                self.fence = saved;
                self.allow_section_div = saved_sec;
                self.in_tight_tail = saved_tail;
                layout::prefixed("> ", inner) + layout::blankline()
            }
            Block::BulletList(items) => self.list(items, None, next)?,
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                self.list(items, Some(*attr), next)?
            }
            Block::DefinitionList(items) => {
                let saved = self.fence;
                let saved_sec = self.allow_section_div;
                let saved_tail = self.in_tight_tail;
                self.fence = 2;
                self.allow_section_div = false;
                self.in_tight_tail = false;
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
                        let d = self.blocks(def, next)?;
                        let chomped = layout::chomp(d.clone());
                        if chomped.is_empty() {
                            continue;
                        }
                        defs_out.push(if tight { chomped } else { d });
                    }
                    let body = layout::nest(2, layout::vsep(defs_out));
                    let item = term.above_blank(body);
                    out.push(if tight {
                        item
                    } else {
                        item + layout::blankline()
                    });
                }
                self.fence = saved;
                self.allow_section_div = saved_sec;
                self.in_tight_tail = saved_tail;
                layout::vcat(out) + layout::blankline()
            }
            Block::Table(table) => self.table(table, next)? + layout::blankline(),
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
                    let header = self.heading(*level, &merged, nodes, next)? + layout::blankline();
                    self.bullet = '-';
                    header.above(self.blocks(rest, next)?)
                } else {
                    let saved = self.fence;
                    let saved_tail = self.in_tight_tail;
                    self.fence = 2;
                    self.in_tight_tail = false;
                    let contents = if children.is_empty() {
                        None
                    } else {
                        Some(self.blocks(children, next)?)
                    };
                    self.in_tight_tail = saved_tail;
                    self.div(attr, contents, saved)
                }
            }
            Block::Figure(b) => {
                let (attr, caption, children) = &**b;
                let saved = self.fence;
                let saved_tail = self.in_tight_tail;
                self.fence = 2;
                self.in_tight_tail = false;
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
                self.in_tight_tail = saved_tail;
                self.div(attr, Some(body.above(caption)), saved)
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
            return block_attr(attr).above(fence.clone()).above(fence) + layout::blankline();
        };
        block_attr(attr)
            .above(fence.clone())
            .above(contents)
            .above(fence)
            + layout::blankline()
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
            hashes + layout::literal(" ") + layout::nowrap(layout::chomp(body))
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
        let saved_tail = self.in_tight_tail;
        self.fence = 2;
        self.allow_section_div = false;
        let bullet = self.bullet;
        let mut rendered = Vec::new();
        let remaining_depth = self.limit.saturating_sub(depth);
        let tight = is_tight_list(items, remaining_depth);
        let last_index = items.len().saturating_sub(1);
        for (i, item) in items.iter().enumerate() {
            let mark = attrs.map_or_else(
                || bullet.to_string(),
                |attr| number_marker(attr, attr.start.saturating_add(i as i64)),
            );
            let width = mark.len() + 1;
            let chomp_tail = saved_tail && i == last_index;
            self.in_tight_tail = tight || chomp_tail;
            let contents = self.blocks(item, depth)?;
            let contents = if tight || chomp_tail {
                layout::chomp(contents)
            } else {
                contents
            };
            let bare = contents.is_empty()
                || (chomp_tail
                    && !item
                        .get(1..)
                        .unwrap_or_default()
                        .iter()
                        .any(|b| matches!(b, Block::BlockQuote(_)))
                    && contents.render(None).is_empty());
            let item_doc = if bare {
                layout::literal(mark)
            } else {
                let start = weavon_data::concat2(&mark, " ");
                layout::hang(width, layout::literal(start), contents)
            };
            rendered.push(if tight {
                item_doc
            } else {
                item_doc + layout::blankline()
            });
        }
        self.fence = saved_fence;
        self.allow_section_div = saved_sec;
        self.in_tight_tail = saved_tail;
        Ok(layout::vcat(rendered) + layout::blankline())
    }

    fn inlines(&mut self, nodes: &'a [Inline], depth: usize) -> Result<Doc> {
        self.depth(depth)?;
        let mut docs = Vec::with_capacity(nodes.len());
        let mut after_markup = false;
        let mut after_linebreak = false;
        let mut groups = nodes
            .chunk_by(|a, b| matches!((a, b), (Inline::Str(_), Inline::Str(_))))
            .peekable();
        while let Some(group) = groups.next() {
            let Some(node) = group.first() else { continue };
            let next_node = groups.peek().and_then(|group| group.first());
            if matches!(node, Inline::Space) && matches!(next_node, Some(Inline::LineBreak)) {
                continue;
            }
            if after_linebreak && matches!(node, Inline::SoftBreak) {
                continue;
            }
            if after_linebreak && matches!(node, Inline::Space) {
                docs.push(layout::literal("{}"));
                after_linebreak = false;
            }
            let trailing_dollar = !matches!(
                next_node,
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
            let empty_str = matches!(node, Inline::Str(s) if s.is_empty()) && group.len() == 1;
            docs.push(doc);
            after_markup = matches!(
                node,
                Inline::Code(..) | Inline::Link(..) | Inline::Image(..)
            );
            if !empty_str {
                after_linebreak = matches!(node, Inline::LineBreak);
            }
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
        let delimited = |mark: &str, nodes: &'a [Inline], text: Doc| {
            if needs_braced_delims(nodes) {
                layout::literal(weavon_data::concat2("{", mark))
                    + text
                    + layout::literal(weavon_data::concat2(mark, "}"))
            } else {
                wrapped(mark, mark, text)
            }
        };
        Ok(match node {
            Inline::Str(text) => layout::literal(escape(text, after_markup, trailing_dollar)),
            Inline::Space => layout::space(),
            Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => layout::cr(),
            Inline::SoftBreak => layout::space(),
            Inline::LineBreak => layout::literal("\\") + layout::cr(),
            Inline::Emph(nodes) => delimited("_", nodes, self.inlines(nodes, next)?),
            Inline::Strong(nodes) => delimited("*", nodes, self.inlines(nodes, next)?),
            Inline::Strikeout(nodes) => wrapped("{-", "-}", self.inlines(nodes, next)?),
            Inline::Superscript(nodes) => delimited("^", nodes, self.inlines(nodes, next)?),
            Inline::Subscript(nodes) => delimited("~", nodes, self.inlines(nodes, next)?),
            Inline::SmallCaps(nodes) => wrapped("[", "]{.smallcaps}", self.inlines(nodes, next)?),
            Inline::Underline(nodes) => wrapped("[", "]{.underline}", self.inlines(nodes, next)?),
            Inline::Quoted(kind, nodes) => {
                let q = if *kind == QuoteType::SingleQuote {
                    "'"
                } else {
                    "\""
                };
                delimited(q, nodes, self.inlines(nodes, next)?)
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
                if is_raw_djot(format) {
                    layout::literal(text.as_str())
                } else {
                    code_inline(text) + layout::literal(weavon_data::concat3("{=", &format.0, "}"))
                }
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

fn needs_braced_delims(nodes: &[Inline]) -> bool {
    let Some((first, rest)) = nodes.split_first() else {
        return true;
    };
    let last = rest.last().unwrap_or(first);
    let leading_space = matches!(first, Inline::Space)
        || matches!(first, Inline::Str(s) if s.starts_with(char::is_whitespace));
    let trailing_space = matches!(last, Inline::Space | Inline::SoftBreak | Inline::LineBreak)
        || matches!(last, Inline::Str(s) if s.ends_with(char::is_whitespace));
    leading_space || trailing_space
}

fn is_raw_djot(format: &weavon_ast::Format) -> bool {
    format.0 == "djot"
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

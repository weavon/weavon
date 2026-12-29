mod attributes;
mod captions;
mod escape;
mod notes;
mod out;
mod tables;

use weavon_ast::walk::query_inlines;
use weavon_ast::{
    Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Pandoc,
    QuoteType, Target,
};
use weavon_core::{
    Context, FormatId, WrapOption, WriterOptions,
    shared::{meta_context::meta_to_context, str_to, stringify},
};
use weavon_layout::{self as layout, Tape, tape_to_doc};
use weavon_templates::Val;

use crate::{CrateResult as Result, depth_error, heading_text, identifier, size_error};
use attributes::section_attr;
use escape::TextContext;
use notes::Note;
use out::{Held, Out};

pub(crate) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<String> {
    let flat = captions::flatten(doc, context.limits.max_nesting_depth);
    let doc = flat.as_ref().unwrap_or(doc);
    let context = &*context;
    let width = if options.wrap_text == WrapOption::WrapAuto {
        usize::try_from(options.columns)
            .ok()
            .filter(|&width| width > 0)
    } else {
        None
    };
    let budget = budget(context);
    let out = Out::new(width, budget, context.layout_stop());
    let mut render = Render::new(options, context, out);
    render.blocks(&doc.blocks, 0)?;
    render.references_and_notes(!doc.blocks.is_empty())?;
    let text = render.out.finish();
    crate::check_deadline(context)?;
    let mut text = text.ok_or_else(size_error)?;
    if let Some(template) = &options.template {
        let mut fields = meta_to_context(
            &doc.meta,
            &options.variables,
            context.limits.max_nesting_depth,
            &mut |blocks| {
                let mut render = Render::new(options, context, Out::recorder());
                render.blocks(blocks, 0)?;
                Ok(layout::chomp(tape_to_doc(&render.out.into_tape())))
            },
            &mut |inlines| {
                let mut render = Render::new(options, context, Out::recorder());
                render.inlines(inlines, 0)?;
                Ok(tape_to_doc(&render.out.into_tape()))
            },
        )?;
        if fields.get("body").is_none() {
            fields.insert("body", Val::from(layout::literal(text)));
        }
        return Ok(context.render_template(template, &fields, None)?);
    }
    // A trailing hard line break already ends its line.
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    if text.len() > budget {
        return Err(size_error());
    }
    Ok(text)
}

fn budget(context: &Context) -> usize {
    let limits = &context.limits;
    let budget = limits
        .max_input_size
        .min(limits.max_archive_size)
        .min(limits.max_output_size);
    usize::try_from(budget).unwrap_or(usize::MAX)
}

struct Render<'a> {
    out: Out,
    escaped_word: String,
    options: &'a WriterOptions,
    context: &'a Context,
    table_cells: usize,
    budget: usize,
    notes: Vec<Note<'a>>,
    notes_before: Option<usize>,
    references: Vec<String>,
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
    /// How many of each brace-able delimiter are open around the current
    /// inline, in the order of `DELIMITERS`.
    open: [usize; 6],
}

const fn other_bullet(bullet: char) -> char {
    if bullet == '-' { '+' } else { '-' }
}

/// The hard break that ends each line of a line block but the last.
static HARD_BREAK: Inline = Inline::LineBreak;

/// Tells whether `node` writes nothing but space at the end of a line.
fn is_blank(node: &Inline) -> bool {
    match node {
        Inline::Space => true,
        Inline::Str(text) => text.is_empty(),
        _ => false,
    }
}

impl<'a> Render<'a> {
    fn new(options: &'a WriterOptions, context: &'a Context, out: Out) -> Self {
        Self {
            out,
            escaped_word: String::new(),
            options,
            context,
            table_cells: context.limits.max_table_cells,
            budget: budget(context),
            notes: Vec::new(),
            notes_before: None,
            references: Vec::new(),
            fence: 2,
            bullet: '-',
            allow_section_div: true,
            in_tight_tail: false,
            open: [0; 6],
        }
    }

    fn depth(&self, depth: usize) -> Result<()> {
        crate::check_deadline(self.context)?;
        if depth > self.context.limits.max_nesting_depth {
            return Err(depth_error());
        }
        Ok(())
    }

    #[inline(never)]
    fn blocks(&mut self, blocks: &'a [Block], depth: usize) -> Result<()> {
        self.depth(depth)?;
        let saved_tail = self.in_tight_tail;
        let last = blocks.len().saturating_sub(1);
        for (index, block) in blocks.iter().enumerate() {
            self.in_tight_tail = saved_tail && index == last;
            if index > 0 {
                self.out.put(Held::Cr);
            }
            self.block(block, depth)?;
        }
        self.in_tight_tail = saved_tail;
        Ok(())
    }

    fn block(&mut self, block: &'a Block, depth: usize) -> Result<()> {
        self.depth(depth)?;
        self.block_body(block, depth + 1)?;
        match block {
            Block::BulletList(_) => self.bullet = other_bullet(self.bullet),
            // `table` sets the marker that follows it, and a wrapper div
            // keeps the marker that its only child leaves.
            Block::Table(_) => {}
            Block::Div(b) if b.0.get("wrapper") == Some("1") && b.1.len() == 1 => {}
            _ => self.bullet = '-',
        }
        Ok(())
    }

    #[inline(never)]
    fn block_body(&mut self, block: &'a Block, next: usize) -> Result<()> {
        match block {
            Block::Plain(nodes) | Block::Para(nodes) => self.inlines(nodes, next)?,
            Block::LineBlock(lines) => {
                if let Some((last, lines)) = lines.split_last() {
                    for (index, line) in lines.iter().enumerate() {
                        if index > 0 {
                            self.out.put(Held::Cr);
                        }
                        let end = line
                            .iter()
                            .rposition(|node| !is_blank(node))
                            .map_or(0, |last| last + 1);
                        let line = line.get(..end).unwrap_or_default();
                        self.inlines_then(line, next, Some(&HARD_BREAK))?;
                        self.out.text("\\");
                    }
                    let lead: &[Held] = if lines.is_empty() { &[] } else { &[Held::Cr] };
                    let scope = self.out.open(lead);
                    self.inlines(last, next)?;
                    let keep = self.out.has_items(&scope);
                    self.out.close(&scope, keep);
                }
            }
            Block::CodeBlock(b) => {
                let (attr, content) = &**b;
                if self.block_attr(attr) {
                    self.out.put(Held::Cr);
                }
                let lang = attr.get("lang").unwrap_or_default();
                let space = if lang.is_empty() { "" } else { " " };
                self.code_block(content, [space, lang]);
            }
            Block::RawBlock(b) => {
                let (format, content) = &**b;
                if is_raw_djot(format) {
                    self.out.text(content);
                } else {
                    self.code_block(content, ["=", &format.0]);
                }
            }
            Block::Header(b) => {
                let (level, attr, nodes) = &**b;
                self.heading(*level, attr, nodes, next)?;
            }
            Block::HorizontalRule => self.out.text("* * * *"),
            Block::BlockQuote(blocks) if blocks.is_empty() => self.out.text(">"),
            Block::BlockQuote(blocks) => {
                let saved = self.enter();
                self.out.put(Held::Quote);
                self.blocks(blocks, next)?;
                self.out.put(Held::Close);
                self.leave(saved);
            }
            Block::BulletList(items) => self.list(items, None, next)?,
            Block::OrderedList(b) => {
                let (attr, items) = &**b;
                self.list(items, Some(*attr), next)?;
            }
            Block::DefinitionList(items) => {
                let saved = self.enter();
                let remaining_depth = self.context.limits.max_nesting_depth.saturating_sub(next);
                let tight = items
                    .iter()
                    .flat_map(|(_, defs)| defs)
                    .all(|def| is_tight_item(def, remaining_depth));
                for (index, (term, defs)) in items.iter().enumerate() {
                    if index > 0 {
                        self.out.put(Held::Cr);
                    }
                    self.out.text(":");
                    let item = self.out.open(&[Held::MarkerSpace, Held::Nest(2)]);
                    self.inlines(term, next)?;
                    for def in defs {
                        let blank: &[Held] = if self.out.has_items(&item) {
                            &[Held::Blank]
                        } else {
                            &[]
                        };
                        let scope = self.out.open(blank);
                        self.blocks(def, next)?;
                        let keep = !self.out.is_blank(&scope);
                        if keep && tight {
                            self.out.chomp(&scope);
                        }
                        self.out.close(&scope, keep);
                    }
                    let keep = self.out.has_items(&item);
                    self.out.put(Held::Close);
                    self.out.close(&item, keep);
                    if !tight {
                        self.out.put(Held::Blank);
                    }
                }
                self.leave(saved);
            }
            Block::Table(table) => self.table(table, next)?,
            Block::Div(b) => {
                let (attr, children) = &**b;
                if attr.get("wrapper") == Some("1") && children.len() == 1 {
                    if self.braces(&attr.id, attr, "", Some(1), Some("wrapper")) {
                        self.out.put(Held::Cr);
                    }
                    return self.blocks(children, next);
                }
                if (self.allow_section_div || attr.has_class("section"))
                    && !attr
                        .classes
                        .iter()
                        .any(|c| weavon_ast::is_name!(c.as_str(), "cell" | "column" | "columns"))
                    && let Some((Block::Header(b), rest)) = children.split_first()
                    && !rest.iter().any(|block| has_heading_at_most(block, b.0))
                {
                    let (level, head_attr, nodes) = &**b;
                    let merged = section_attr(attr, head_attr);
                    self.heading(*level, &merged, nodes, next)?;
                    self.out.put(Held::Blank);
                    self.bullet = '-';
                    if !rest.is_empty() {
                        self.out.put(Held::Cr);
                    }
                    return self.blocks(rest, next);
                }
                let saved = self.fence;
                let saved_tail = self.in_tight_tail;
                self.fence = 2;
                self.in_tight_tail = false;
                let recording = self.out.begin_tape();
                if !children.is_empty() {
                    self.blocks(children, next)?;
                }
                let contents = self.out.end_tape(recording);
                self.in_tight_tail = saved_tail;
                self.div(attr, contents, saved);
            }
            Block::Figure(b) => {
                let (attr, caption, children) = &**b;
                let saved = self.enter();
                let recording = self.out.begin_tape();
                self.blocks(children, next)?;
                if !children.is_empty() {
                    self.out.put(Held::Cr);
                }
                let inner = self.fence;
                self.fence = 2;
                let lines = self.out.begin_tape();
                if !caption.long.is_empty() {
                    self.blocks(&caption.long, next)?;
                }
                let caption = self.out.end_tape(lines);
                let class = vec![weavon_core::shared::text_from("caption")];
                self.div(&Attr::new("", class, vec![]), caption, inner);
                self.out.put(Held::Blank);
                let contents = self.out.end_tape(recording);
                self.allow_section_div = saved.1;
                self.in_tight_tail = saved.2;
                self.div(attr, contents, saved.0);
            }
        }
        self.out.put(Held::Blank);
        Ok(())
    }

    const fn enter(&mut self) -> (usize, bool, bool) {
        let saved = (self.fence, self.allow_section_div, self.in_tight_tail);
        self.leave((2, false, false));
        saved
    }

    const fn leave(&mut self, saved: (usize, bool, bool)) {
        (self.fence, self.allow_section_div, self.in_tight_tail) = saved;
    }

    fn div(&mut self, attr: &Attr, contents: Tape, old: usize) {
        let width = self.fence + 1;
        self.fence = old.saturating_add(width.saturating_sub(2));
        let fence = ":".repeat(width);
        if self.block_attr(attr) {
            self.out.put(Held::Cr);
        }
        self.out.text(&fence);
        self.out.put(Held::Cr);
        self.out.append(contents);
        self.out.put(Held::Cr);
        self.out.text(&fence);
    }

    #[inline(never)]
    fn heading(
        &mut self,
        level: i64,
        attr: &Attr,
        nodes: &'a [Inline],
        depth: usize,
    ) -> Result<()> {
        let automatic = !attr.id.is_empty() && attr.id == identifier(&heading_text(nodes));
        let id = if automatic { "" } else { attr.id.as_str() };
        let level = usize::try_from(level.max(1)).map_err(|_| size_error())?;
        if level > self.budget {
            return Err(size_error());
        }
        if self.context.compat_mode().is_compat()
            && self.allow_section_div
            && has_note_link_or_image(nodes)
        {
            let (notes, references) = (self.notes.len(), self.references.len());
            let recording = self.out.begin_tape();
            self.inlines(nodes, depth)?;
            let first = self.out.end_tape(recording);
            self.out.recycle(first);
            if (self.notes.len(), self.references.len()) != (notes, references) {
                for note in self.notes.iter_mut().skip(notes) {
                    note.heading = Some(weavon_data::usize_str(note.number));
                }
            }
        }
        if self.braces(id, attr, "", Some(1), None) {
            self.out.put(Held::Cr);
        }
        self.out.text(&"#".repeat(level));
        let space: &[Held] = if matches!(nodes.first(), Some(Inline::SoftBreak)) {
            &[]
        } else {
            &[Held::Space]
        };
        let scope = self.out.open(space);
        self.inlines(nodes, depth)?;
        let keep = self.out.has_items(&scope);
        if keep {
            self.out.chomp(&scope);
        }
        self.out.close(&scope, keep);
        Ok(())
    }

    #[inline(never)]
    fn list(
        &mut self,
        items: &'a [Vec<Block>],
        attrs: Option<ListAttributes>,
        depth: usize,
    ) -> Result<()> {
        let saved = self.enter();
        let bullet = self.bullet;
        let remaining_depth = self.context.limits.max_nesting_depth.saturating_sub(depth);
        let tight = is_tight_list(items, remaining_depth);
        let last_index = items.len().saturating_sub(1);
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                self.out.put(Held::Cr);
            }
            let mut mark = attrs.map_or_else(
                || bullet.to_string(),
                |attr| number_marker(attr, attr.start.saturating_add(i as i64)),
            );
            let nest = Held::Nest(mark.len() + 1);
            let chomp_tail = saved.2 && i == last_index;
            self.in_tight_tail = tight || chomp_tail;
            if chomp_tail {
                let recording = self.out.begin_tape();
                let scope = self.out.open(&[]);
                self.blocks(item, depth)?;
                let blank = self.out.is_blank(&scope);
                self.out.chomp(&scope);
                self.out.close(&scope, true);
                let contents = self.out.end_tape(recording);
                let quoted = |block: &Block| matches!(block, Block::BlockQuote(_));
                let bare =
                    blank || !item.iter().skip(1).any(quoted) && contents.render(None).is_empty();
                self.out.text(&mark);
                if !bare {
                    self.out.text(" ");
                    self.out.put(nest);
                    self.out.append(contents);
                    self.out.put(Held::Close);
                }
            } else if tight {
                self.out.text(&mark);
                let scope = self.out.open(&[Held::MarkerSpace, nest]);
                self.blocks(item, depth)?;
                let keep = !self.out.is_blank(&scope);
                self.out.chomp(&scope);
                self.out.put(Held::Close);
                self.out.close(&scope, keep);
            } else if item.is_empty() {
                self.out.text(&mark);
            } else {
                mark.push(' ');
                self.out.text(&mark);
                self.out.put(nest);
                self.blocks(item, depth)?;
                self.out.put(Held::Close);
            }
            if !tight {
                self.out.put(Held::Blank);
            }
        }
        self.leave(saved);
        Ok(())
    }

    fn inlines(&mut self, nodes: &'a [Inline], depth: usize) -> Result<()> {
        self.inlines_then(nodes, depth, None)
    }

    /// Renders `nodes`, which `then` follows in the output.
    #[inline(never)]
    fn inlines_then(
        &mut self,
        nodes: &'a [Inline],
        depth: usize,
        then: Option<&'a Inline>,
    ) -> Result<()> {
        self.depth(depth)?;
        let mut after_markup = false;
        let mut after_linebreak = false;
        let mut after_newline = false;
        // Pandoc writes a space right after a space node or a string that
        // ends with a space as a literal space.
        let mut after_space = false;
        let mut prev: Option<&Inline> = None;
        let mut groups = nodes
            .chunk_by(|a, b| matches!((a, b), (Inline::Str(_), Inline::Str(_))))
            .peekable();
        while let Some(group) = groups.next() {
            let Some(node) = group.first() else { continue };
            let next_node = groups.peek().and_then(|group| group.first()).or(then);
            if matches!(node, Inline::Space) && matches!(next_node, Some(Inline::LineBreak)) {
                continue;
            }
            if after_linebreak && matches!(node, Inline::SoftBreak) {
                continue;
            }
            if (after_linebreak || after_newline) && matches!(node, Inline::Space) {
                self.out.text("{}");
                after_linebreak = false;
            } else if matches!(prev, None | Some(Inline::SoftBreak)) && starts_with_space(group) {
                self.out.after_break("{}");
            }
            let trailing_dollar = !matches!(next_node, Some(Inline::Space));
            let mut ends_with_space = matches!(node, Inline::Space);
            let mut empty_str = false;
            if let Inline::Str(first) = node {
                let joined;
                let mut text = if group.len() == 1 {
                    first.as_str()
                } else {
                    joined = join(group);
                    &joined
                };
                empty_str = text.is_empty();
                if matches!(next_node, Some(Inline::LineBreak)) {
                    // Pandoc drops the spaces and tabs that end the last
                    // string before a hard break.
                    if let Some(Inline::Str(last)) = group.last() {
                        let kept = last.trim_end_matches([' ', '\t']).len();
                        text = str_to(text, text.len() - (last.len() - kept));
                    }
                }
                let line_start = after_linebreak || after_newline;
                if !text.is_empty() {
                    after_newline = text.ends_with('\n');
                }
                ends_with_space = text.ends_with(' ');
                let around = TextContext {
                    after_markup,
                    trailing_dollar,
                    line_start,
                    after_space,
                };
                self.escape(text, around);
            } else if matches!(node, Inline::Space) && after_space {
                after_newline = false;
                self.out.text(" ");
            } else {
                after_newline = false;
                self.inline(node, depth)?;
            }
            after_markup = matches!(
                node,
                Inline::Code(..) | Inline::Link(..) | Inline::Image(..)
            );
            if !empty_str {
                after_linebreak = matches!(node, Inline::LineBreak);
                after_space = ends_with_space;
                prev = group.last();
            }
        }
        Ok(())
    }

    fn wrapped(&mut self, start: &str, end: &str, nodes: &'a [Inline], depth: usize) -> Result<()> {
        self.out.text(start);
        self.inlines(nodes, depth)?;
        self.out.text(end);
        Ok(())
    }

    #[inline(never)]
    fn inline(&mut self, node: &'a Inline, depth: usize) -> Result<()> {
        let next = depth + 1;
        match node {
            Inline::Str(_) => {}
            Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => {
                self.out.put(Held::Cr);
            }
            Inline::Space | Inline::SoftBreak => self.out.put(Held::Space),
            Inline::LineBreak => {
                self.out.text("\\");
                self.out.put(Held::Cr);
            }
            Inline::Emph(nodes) => self.delimited(0, nodes, next)?,
            Inline::Strong(nodes) => self.delimited(1, nodes, next)?,
            Inline::Superscript(nodes) => self.delimited(2, nodes, next)?,
            Inline::Subscript(nodes) => self.delimited(3, nodes, next)?,
            Inline::Quoted(QuoteType::DoubleQuote, nodes) => self.delimited(4, nodes, next)?,
            Inline::Quoted(QuoteType::SingleQuote, nodes) => self.delimited(5, nodes, next)?,
            Inline::Strikeout(nodes) => self.wrapped("{-", "-}", nodes, next)?,
            Inline::SmallCaps(nodes) => self.wrapped("[", "]{.smallcaps}", nodes, next)?,
            Inline::Underline(nodes) => self.wrapped("[", "]{.underline}", nodes, next)?,
            Inline::Cite(b) => self.inlines(&b.1, next)?,
            Inline::Code(b) => {
                let (attr, text) = &**b;
                self.code("", text, "");
                self.attributes(attr, "");
            }
            Inline::Math(MathType::InlineMath, text) => self.code("$", text, ""),
            Inline::Math(MathType::DisplayMath, text) => self.code("$$", text, ""),
            Inline::RawInline(b) => {
                let (format, text) = &**b;
                if is_raw_djot(format) {
                    self.out.text(text);
                } else {
                    self.code("", text, &weavon_data::concat3("{=", &format.0, "}"));
                }
            }
            Inline::Span(b) => {
                let (attr, nodes) = &**b;
                if attr.get("wrapper") == Some("1") {
                    self.inlines(nodes, next)?;
                    self.braces(&attr.id, attr, "", None, Some("wrapper"));
                } else if attr.id.is_empty()
                    && attr.attributes.is_empty()
                    && attr.classes.as_slice() == ["mark"]
                {
                    self.wrapped("{=", "=}", nodes, next)?;
                } else if attr.is_empty() {
                    // Pandoc keeps a span without attributes as `[x]{}`.
                    self.wrapped("[", "]{}", nodes, next)?;
                } else {
                    self.wrapped("[", "]", nodes, next)?;
                    self.attributes(attr, "");
                }
            }
            Inline::Link(b) => {
                let (attr, nodes, target) = &**b;
                self.link(false, attr, nodes, target, next)?;
            }
            Inline::Image(b) => {
                let (attr, nodes, target) = &**b;
                self.link(true, attr, nodes, target, next)?;
            }
            Inline::Note(blocks) => {
                self.depth(next)?;
                let number = self.notes.len() + 1;
                self.notes.push(Note {
                    number,
                    heading: None,
                    blocks,
                    depth: next,
                });
                let number = number - self.notes_before.unwrap_or_default();
                self.out
                    .text(&weavon_data::wrap_u64("[^", number as u64, "]"));
            }
        }
        Ok(())
    }

    /// Writes inlines between a delimiter that Djot only recognizes in some
    /// positions, adding braces (`{_ x_}`) where Pandoc does: when the content
    /// is empty or has whitespace at its edges, or when the same delimiter is
    /// already open.
    #[inline(never)]
    fn delimited(&mut self, slot: usize, nodes: &'a [Inline], depth: usize) -> Result<()> {
        const MARKS: [u8; 6] = *b"_*^~\"'";
        let ch = MARKS[slot];
        let braces = self.open[slot] > 0 || needs_braces(nodes);
        self.open[slot] += 1;
        let open_buf = [b'{', ch];
        let close_buf = [ch, b'}'];
        let (start, end) = if braces {
            (&open_buf[..], &close_buf[..])
        } else {
            (&open_buf[1..], &close_buf[..1])
        };
        let start = std::str::from_utf8(start).unwrap_or_default();
        let end = std::str::from_utf8(end).unwrap_or_default();
        self.wrapped(start, end, nodes, depth)?;
        self.open[slot] -= 1;
        Ok(())
    }

    #[inline(never)]
    fn link(
        &mut self,
        image: bool,
        attr: &Attr,
        nodes: &'a [Inline],
        target: &Target,
        depth: usize,
    ) -> Result<()> {
        if !image {
            let auto = if attr.has_class("uri") {
                Some(("uri", target.url.as_str()))
            } else if attr.has_class("email") {
                target
                    .url
                    .strip_prefix("mailto:")
                    .map(|addr| ("email", addr))
            } else {
                None
            };
            if let Some((class, address)) = auto
                && stringify(nodes) == address
            {
                self.out.text(&weavon_data::concat3("<", address, ">"));
                let mut attr = attr.clone();
                attr.classes.retain(|name| name != class);
                self.attributes(&attr, &target.title);
                return Ok(());
            }
        }
        self.wrapped(if image { "![" } else { "[" }, "]", nodes, depth)?;
        let url = target.url.replace('\\', "\\\\");
        let tail = if self.options.reference_links {
            let index = weavon_data::usize_str(self.references.len() + 1);
            let line = weavon_data::concat4("[", &index, "]: ", &url);
            self.references.push(line);
            weavon_data::concat3("[", &index, "]")
        } else {
            weavon_data::concat3("(", &url, ")")
        };
        self.out.text(&tail);
        self.attributes(attr, &target.title);
        Ok(())
    }

    fn code(&mut self, before: &str, text: &str, after: &str) {
        let fence = "`".repeat(max_ticks(text) + 1);
        let pad = if text.starts_with('`') || text.ends_with('`') {
            " "
        } else {
            ""
        };
        self.out.text(&weavon_data::concat_slices(&[
            before, &fence, pad, text, pad, &fence, after,
        ]));
    }

    fn code_block(&mut self, text: &str, info: [&str; 2]) {
        let fence = "`".repeat((max_ticks(text) + 1).max(3));
        let end = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let [space, info] = info;
        self.out.text(&weavon_data::concat_slices(&[
            &fence, space, info, "\n", text, end, &fence,
        ]));
    }
}

fn join(group: &[Inline]) -> String {
    let texts = group.iter().filter_map(|node| match node {
        Inline::Str(text) => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

fn has_note_link_or_image(nodes: &[Inline]) -> bool {
    let mut found = false;
    for node in nodes {
        query_inlines(node, |node| {
            found |= matches!(node, Inline::Note(_) | Inline::Link(_) | Inline::Image(_));
        });
    }
    found
}

fn starts_with_space(group: &[Inline]) -> bool {
    let first = group.iter().find_map(|node| match node {
        Inline::Str(text) => text.chars().next(),
        _ => None,
    });
    matches!(group.first(), Some(Inline::Space)) || first == Some(' ')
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

/// Walks inline nodes forwards or backwards, looking through citations,
/// whose text is written without markup of its own.
fn atoms(nodes: &[Inline], reverse: bool) -> impl Iterator<Item = &Inline> {
    let mut stack = vec![nodes.iter()];
    std::iter::from_fn(move || {
        loop {
            let iter = stack.last_mut()?;
            match if reverse {
                iter.next_back()
            } else {
                iter.next()
            } {
                None => {
                    stack.pop();
                }
                Some(Inline::Cite(b)) => stack.push(b.1.iter()),
                Some(node) => return Some(node),
            }
        }
    })
}

/// Whether delimited content needs braces to be read back: it is empty,
/// starts with a space or tab, or ends with a space, tab or break.
fn needs_braces(nodes: &[Inline]) -> bool {
    let edge = |reverse: bool| {
        let mut atoms = atoms(nodes, reverse);
        let mut first = true;
        while let Some(node) = atoms.next() {
            match node {
                // The writer drops a space before a hard break.
                Inline::Space => {
                    return reverse || !matches!(atoms.next(), Some(Inline::LineBreak));
                }
                Inline::SoftBreak | Inline::LineBreak => return reverse && first,
                Inline::Str(text) => {
                    let c = if reverse {
                        text.chars().next_back()
                    } else {
                        text.chars().next()
                    };
                    if let Some(c) = c {
                        return matches!(c, ' ' | '\t');
                    }
                }
                _ => return false,
            }
            first = false;
        }
        first
    };
    edge(false) || edge(true)
}

fn is_raw_djot(format: &weavon_ast::Format) -> bool {
    format.0 == FormatId::Djot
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

#[inline(never)]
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
            const VALUES: [u16; 13] = [1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
            const SYMBOLS: &str = "M CM D CD C XC L XL X IX V IV I";
            let mut number = number;
            let mut roman = String::new();
            for (value, symbol) in VALUES.into_iter().zip(SYMBOLS.split(' ')) {
                let value = i64::from(value);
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
        _ => weavon_data::i64_str(number),
    };
    match attr.delim {
        ListNumberDelim::OneParen => weavon_data::concat2(&value, ")"),
        ListNumberDelim::TwoParens => weavon_data::concat3("(", &value, ")"),
        _ => weavon_data::concat2(&value, "."),
    }
}

//! Block elements.

use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};
mod code;
mod lists;
#[cfg(test)]
mod tests;

use code::CodeForm;
use lists::list_kind;

use crate::Result;
use std::borrow::Cow;
use weavon_ast::callout::{CALLOUT_CLASS, Callout};
use weavon_ast::{
    Attr, Block, Caption, Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Text,
};
use weavon_core::{Extension, FormatId, LogMessage};
use weavon_layout::{Tape, tape_to_doc};

use crate::inlines::{alt_inlines, longest_run};
use crate::{Variant, W};
use weavon_core::shared::is_haskell_space;

/// Returns `true` for two ordered lists with different number styles or
/// delimiters in the output. The reader starts a new list at such a change,
/// so the two lists need no separator.
fn other_number_style(previous: &Block, block: &Block) -> bool {
    let shown = |attributes: &ListAttributes| {
        let style = match attributes.style {
            ListNumberStyle::DefaultStyle => ListNumberStyle::Decimal,
            style => style,
        };
        let delim = match attributes.delim {
            ListNumberDelim::DefaultDelim => ListNumberDelim::Period,
            delim => delim,
        };
        (style, delim)
    };
    match (previous, block) {
        (Block::OrderedList(previous), Block::OrderedList(next)) => {
            let (previous, next) = (shown(&previous.0), shown(&next.0));
            previous != next && ![previous.0, next.0].contains(&ListNumberStyle::Example)
        }
        _ => false,
    }
}

enum BlockSpacing {
    Default,
    ListSeparator,
    BlankAfterPlain,
    TightRaw,
}

enum RawForm {
    /// The text with its own newlines. `own` is `true` for text in the
    /// output format, whose last newlines do not join the next break.
    Verbatim { own: bool },
    /// The text without its final newlines.
    Trimmed,
    /// A fenced block with the `raw_attribute` form.
    Fence,
}

/// Reads the callout parts of a div other than its content, or `None` for
/// a div that is not a callout. The box keeps the recursive frame of `div` small.
#[inline(never)]
fn callout_view(attr: &Attr) -> Option<Box<Callout>> {
    if !attr.has_class(CALLOUT_CLASS) {
        return None;
    }
    Callout::from_block(&Block::div(attr.clone(), Vec::new())).map(Box::new)
}

/// Returns `true` when `inlines` contains a `LineBreak` at any inline depth
/// (outside `Note` bodies).
fn has_line_break(inlines: &[Inline]) -> bool {
    let mut stack: Vec<&[Inline]> = vec![inlines];
    while let Some(list) = stack.pop() {
        for inline in list {
            match inline {
                Inline::LineBreak => return true,
                Inline::Emph(c)
                | Inline::Underline(c)
                | Inline::Strong(c)
                | Inline::Strikeout(c)
                | Inline::Superscript(c)
                | Inline::Subscript(c)
                | Inline::SmallCaps(c)
                | Inline::Quoted(_, c) => stack.push(c),
                Inline::Link(b) | Inline::Image(b) => stack.push(&b.1),
                Inline::Span(b) => stack.push(&b.1),
                Inline::Cite(b) => stack.push(&b.1),
                _ => {}
            }
        }
    }
    false
}

/// The marker of a GitHub alert for the first class of a div.
fn alert_kind(class: &str) -> Option<&'static str> {
    Some(weavon_ast::match_name! { class,
        "note" => "NOTE",
        "tip" => "TIP",
        "important" => "IMPORTANT",
        "warning" => "WARNING",
        "caution" => "CAUTION",
        _ => return None,
    })
}

/// The HTML writer puts a `sourceCode` div around highlighted code.
fn highlighted_code<'b>(attr: &Attr, blocks: &'b [Block]) -> Option<(&'b Attr, &'b Text)> {
    let source = |attr: &Attr| attr.classes.first().is_some_and(|c| c == "sourceCode");
    match blocks {
        [Block::CodeBlock(b)] if source(attr) && source(&b.0) => Some((&b.0, &b.1)),
        _ => None,
    }
}

/// Ends each blank line of HTML text with `&#10;` in place of its line
/// break, because a blank line would end the HTML block in CommonMark.
pub(crate) fn mark_blank_lines(text: &str) -> Text {
    let mut out = Text::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('\n') {
        let (before, after) = rest.split_at(start + 1);
        out.push_str(before);
        let trimmed = after.trim_start_matches(|c| c != '\n' && is_haskell_space(c));
        let (blank, line) = after.split_at(after.len() - trimmed.len());
        out.push_str(blank);
        rest = match line.strip_prefix('\n') {
            Some(next) => {
                out.push_str("&#10;");
                next
            }
            None => line,
        };
    }
    out.push_str(rest);
    out
}

impl W<'_> {
    pub(crate) fn write_blocks(&mut self, blocks: &[Block]) -> Result<()> {
        self.write_blocks_before(blocks, None)
    }

    /// Writes a list of blocks. The spacing after the last block is the
    /// spacing before `after`.
    #[cfg_attr(weavon_dist, optimize(speed))]
    fn write_blocks_before(&mut self, blocks: &[Block], after: Option<&Block>) -> Result<()> {
        self.enter()?;
        for (index, block) in blocks.iter().enumerate() {
            self.step()?;
            let previous = index.checked_sub(1).and_then(|i| blocks.get(i));
            let next = blocks.get(index + 1).or(after);
            self.block_with_spacing(previous, block, next)?;
        }
        self.leave();
        Ok(())
    }

    pub(crate) fn block_with_spacing(
        &mut self,
        previous: Option<&Block>,
        block: &Block,
        next: Option<&Block>,
    ) -> Result<()> {
        match (block, self.block_spacing(previous, block, next)) {
            (_, BlockSpacing::ListSeparator) => {
                self.out.text(if self.has(Extension::XMdxSafe) {
                    "{/* */}"
                } else if self.has(Extension::RawHtml) {
                    "<!-- -->"
                } else {
                    "&nbsp;"
                });
                if self.variant == Variant::Commonmark {
                    self.out.blankline();
                } else {
                    self.out.text("\n\n");
                }
                self.write_block(block)
            }
            (Block::Plain(inlines), BlockSpacing::BlankAfterPlain) => {
                self.write_inlines(inlines, true)?;
                self.out.blankline();
                Ok(())
            }
            (Block::RawBlock(b), BlockSpacing::TightRaw) => {
                self.raw_block(block, &b.0, &b.1, true);
                Ok(())
            }
            (Block::RawBlock(b), _)
                if !b.1.is_empty()
                    && !b.1.ends_with('\n')
                    && next.is_some_and(|next| {
                        !matches!(next, Block::RawBlock(..) | Block::Plain(_))
                    }) =>
            {
                // Pandoc adds a line end to a raw block before another
                // block, and the message about a dropped block shows it.
                let with_nl = weavon_ast::join_text!(b.1, "\n");
                let shown = Block::raw_block(b.0.clone(), with_nl.clone().into_text());
                self.raw_block(&shown, &b.0, &with_nl, false);
                Ok(())
            }
            _ => self.write_block(block),
        }
    }

    fn block_spacing(
        &self,
        previous: Option<&Block>,
        block: &Block,
        next: Option<&Block>,
    ) -> BlockSpacing {
        match block {
            Block::Plain(_)
                if (self.out.list_level == 0 && !matches!(next, Some(Block::RawBlock(..))))
                    || next.is_some_and(|next| {
                        !matches!(next, Block::RawBlock(..))
                            && (self.round_trip && matches!(next, Block::Plain(_))
                                || matches!(next, Block::DefinitionList(_))
                                    && (self.has(Extension::DefinitionLists)
                                        || self.variant == Variant::Markua)
                                || matches!(next, Block::Div(..))
                                    && self.has(Extension::FencedDivs))
                    }) =>
            {
                BlockSpacing::BlankAfterPlain
            }
            Block::RawBlock(..)
                if self.variant != Variant::Commonmark
                    && matches!(next, Some(Block::RawBlock(..) | Block::Plain(_))) =>
            {
                BlockSpacing::TightRaw
            }
            _ => {
                if !matches!(self.variant, Variant::Plain | Variant::Markua)
                    && let Some(previous_block) = previous
                    && let Some(previous) = list_kind(previous_block)
                    && !(self.round_trip && other_number_style(previous_block, block))
                    && (list_kind(block) == Some(previous)
                        || matches!(block, Block::CodeBlock(b) if matches!(self.code_form(&b.0), CodeForm::Indented)))
                {
                    BlockSpacing::ListSeparator
                } else {
                    BlockSpacing::Default
                }
            }
        }
    }

    pub(crate) fn write_block(&mut self, block: &Block) -> Result<()> {
        match block {
            Block::Plain(inlines) => {
                self.write_inlines(inlines, true)?;
                self.out.cr();
            }
            Block::Para(inlines) => {
                self.write_inlines(inlines, true)?;
                self.out.blankline();
            }
            Block::LineBlock(lines) => self.line_block(lines)?,
            Block::CodeBlock(b) => self.code_block(&b.0, &b.1),
            Block::RawBlock(b) => self.raw_block(block, &b.0, &b.1, false),
            Block::BlockQuote(blocks) => self.block_quote(blocks)?,
            Block::OrderedList(b) => self.ordered_list(&b.0, &b.1)?,
            Block::BulletList(items) => self.bullet_list(items)?,
            Block::DefinitionList(items) => self.definition_list(items)?,
            Block::Header(b) => {
                let (level, attr, inlines) = &**b;
                self.header(*level, attr, inlines)?;
            }
            Block::HorizontalRule => self.horizontal_rule(),
            Block::Table(table) => {
                let cell_room = self.cell_room;
                self.table(block, table)?;
                self.cell_room = cell_room;
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                self.figure(block, attr, caption, blocks)?;
            }
            Block::Div(b) => self.div(&b.0, &b.1, None)?,
        }
        Ok(())
    }

    fn prefixed_blocks(&mut self, prefix: &str, blocks: &[Block]) -> Result<()> {
        self.out.open_prefix(prefix);
        self.write_blocks(blocks)?;
        self.out.close();
        self.out.blankline();
        Ok(())
    }

    fn block_quote(&mut self, blocks: &[Block]) -> Result<()> {
        let prefix = if self.has(Extension::LiterateHaskell) {
            " > "
        } else if self.plain() {
            "  "
        } else {
            "> "
        };
        self.out.text(prefix);
        self.prefixed_blocks(prefix, blocks)
    }

    fn horizontal_rule(&mut self) {
        self.out.blankline();
        if self.variant == Variant::Markua {
            self.out.text("* * *");
        } else {
            let width = crate::run_length(self.opts.columns);
            self.out.text(&"-".repeat(width));
        }
        self.out.blankline();
    }

    fn line_block(&mut self, lines: &[Vec<Inline>]) -> Result<()> {
        let bars = !self.plain() && self.has(Extension::LineBlocks);
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                if self.plain() || bars {
                    self.out.cr();
                } else {
                    self.write_line_break();
                }
            }
            if bars {
                self.out.text("| ");
                self.out.open_nest(2);
            }
            let start = self.out.mark();
            self.write_inlines(line, !bars)?;
            if bars {
                self.out.close();
            } else if self.plain() && !self.out.wrote_since(start) {
                self.out.blankline();
            }
        }
        self.out.blankline();
        Ok(())
    }

    /// Writes a raw block. The message about a dropped block shows `block`.
    fn raw_block(&mut self, block: &Block, format: &Format, text: &str, tight: bool) {
        let format = format.as_str().to_lowercase();
        let html = matches!(
            FormatId::from_name(&format),
            Some(FormatId::Html | FormatId::Html4 | FormatId::Html5)
        );
        let Some(form) = self.raw_form(&format, html) else {
            self.messages
                .push(LogMessage::BlockNotRendered(weavon_native::show_block(
                    block,
                    self.max_depth,
                )));
            return;
        };
        let empty = text.is_empty();
        let own_end = text.ends_with('\n');
        let mut text = Cow::Borrowed(text);
        if html && self.has(Extension::XMdxSafe) {
            text = Cow::Owned(crate::mdx::sanitize_html(&text).into());
        }
        if html
            && self.has(Extension::MarkdownAttribute)
            && let Some(marked) = crate::html::mark_last_open_tag(&text)
        {
            text = Cow::Owned(marked.into());
        }
        match form {
            RawForm::Fence => {
                let ticks = "`".repeat((longest_run(&text, '`') + 1).max(3));
                self.write_fenced(&format!("{ticks}{{={format}}}"), &text, &ticks);
                self.out.cr();
            }
            _ if empty && self.variant != Variant::Commonmark => self.out.newline(),
            RawForm::Trimmed => {
                let marked;
                let text = if html {
                    marked = mark_blank_lines(&text);
                    marked.as_str()
                } else {
                    &text
                };
                self.out.text(text.trim_end_matches('\n'));
                self.out.blankline();
            }
            RawForm::Verbatim { own } => {
                if own {
                    self.out.open_prefix("");
                }
                self.out.text(&text);
                if own {
                    self.out.close();
                }
                if tight || own_end {
                    self.out.newline();
                } else {
                    self.out.cr();
                }
            }
        }
    }

    fn raw_form(&self, format: &str, html: bool) -> Option<RawForm> {
        let own = match self.variant {
            Variant::Plain => format == FormatId::Plain,
            Variant::Markdown => format.starts_with("markdown"),
            Variant::Markua => false,
            Variant::Commonmark => {
                html && self.dialect != crate::Dialect::Llm
                    || matches!(
                        FormatId::from_name(format),
                        Some(
                            FormatId::Markdown
                                | FormatId::Commonmark
                                | FormatId::Gfm
                                | FormatId::CommonmarkX
                        )
                    )
            }
        };
        let tex = format == FormatId::Latex || format == "tex";
        if own && self.variant == Variant::Commonmark {
            return Some(RawForm::Trimmed);
        }
        if own
            || self.variant != Variant::Commonmark
                && (html
                    && (self.has(Extension::RawHtml) || self.has(Extension::MarkdownAttribute))
                    || tex && self.has(Extension::RawTex))
        {
            return Some(RawForm::Verbatim { own });
        }
        self.has(Extension::RawAttribute).then_some(RawForm::Fence)
    }

    #[cfg_attr(weavon_dist, optimize(speed))]
    fn heading_text(&mut self, inlines: &[Inline]) -> Result<()> {
        self.in_heading = true;
        self.write_inlines(inlines, true)?;
        self.in_heading = false;
        Ok(())
    }

    fn header(&mut self, level: i64, attr: &Attr, inlines: &[Inline]) -> Result<()> {
        let has_lb = !self.breaks_as_spaces
            && self.variant == Variant::Commonmark
            && (1..=2).contains(&level)
            && has_line_break(inlines);
        let setext = self.opts.setext_headers && (1..=2).contains(&level);
        let gutenberg = self.plain() && self.has(Extension::Gutenberg);
        self.heading_has_breaks = has_lb || setext && self.variant == Variant::Commonmark;
        let upper = self.upper;
        self.upper = upper || gutenberg && level == 1;
        let underlined = !self.plain() && (setext || has_lb);
        let literate = self.has(Extension::LiterateHaskell);
        let markua = self.variant == Variant::Markua;
        let recorded = if underlined || literate {
            Some(self.tape(&mut |w| w.heading_text(inlines))?)
        } else {
            None
        };
        // Literate Haskell does not allow `#` in column 1.
        if literate && !markua && !(self.plain() && setext) && !underlined {
            let text = recorded.as_ref().map(|tape| tape.render(None));
            self.messages.push(LogMessage::AtxHeadingInLhs(
                level,
                text.unwrap_or_default().into_text(),
            ));
        }
        let (above, below) = match (gutenberg, level) {
            (true, 1) => (3, 2),
            (true, 2) => (2, 1),
            _ => (0, 1),
        };
        if above > 0 {
            self.out.blanklines(above);
        }
        if markua && !underlined {
            if let Some(attrs) = self.markua_attrs(attr, "", "") {
                self.out.text(&attrs);
            }
            self.out.cr();
        }
        let bare = self.plain() || underlined || literate && !markua;
        if !bare {
            let marks = "#".repeat(crate::run_length(level));
            self.out.parts(&[&marks, " "]);
        }
        self.out.nowrap = true;
        match &recorded {
            Some(tape) => self.out.append(tape),
            None => self.heading_text(inlines)?,
        }
        self.out.nowrap = false;
        self.upper = upper;
        self.heading_has_breaks = false;
        if markua {
            if underlined && let Some(attrs) = self.markua_attrs(attr, "", "") {
                self.out.text(&attrs);
            }
        } else if !self.plain() {
            let suffix = self.header_suffix(attr, inlines);
            if !bare || underlined {
                self.out.text(&suffix);
            }
        }
        if underlined && let Some(tape) = &recorded {
            let mark = if level == 1 { "=" } else { "-" };
            self.out.cr();
            self.out.text(&mark.repeat(tape_to_doc(tape).offset()));
        }
        self.out.blanklines(below);
        Ok(())
    }

    fn header_suffix(&mut self, attr: &Attr, inlines: &[Inline]) -> String {
        let auto = (self.has(Extension::AutoIdentifiers)
            || self.has(Extension::GfmAutoIdentifiers))
        .then(|| {
            let base = weavon_core::shared::auto_identifier(inlines, self.ext);
            self.heading_ids.unique(&base)
        });
        let bare = attr.classes.is_empty() && attr.attributes.is_empty();
        let show_id = !attr.id.is_empty() && (!bare || auto.as_deref() != Some(attr.id.as_str()));
        if bare && !show_id {
            return String::new();
        }
        if self.has(Extension::MmdHeaderIdentifiers) {
            return weavon_ast::join_text!(" [", attr.id, "]");
        }
        if !self.has(Extension::HeaderAttributes) && !self.has(Extension::Attributes) {
            return String::new();
        }
        let mut shown = attr.clone();
        if show_id {
            shown.id = weavon_ast::join_text!(self.opts.identifier_prefix, attr.id).into_text();
        }
        weavon_ast::join_text!(" ", self.attr_text(&shown))
    }

    fn write_div_tag(&mut self, attr: &Attr, markdown_attr: bool) {
        let mut parts = self.html_attr_parts(attr);
        if markdown_attr {
            let names = usize::from(!attr.id.is_empty()) + usize::from(!attr.classes.is_empty());
            parts.insert_at(names.min(parts.len()), "markdown=\"1\"".to_owned());
        }
        self.write_html_tag("div", &parts);
    }

    /// Writes a GitHub alert for a div with a title, or returns `false` for
    /// another div.
    fn alert_div(&mut self, attr: &Attr, blocks: &[Block]) -> Result<bool> {
        let Some((kind, rest)) = self.alert_parts(attr, blocks) else {
            return Ok(false);
        };
        self.out.text(&weavon_ast::join_text!("> [!", kind, "]"));
        let gap = self.out.begin_gap(false);
        self.out.open_prefix("> ");
        self.write_blocks(rest)?;
        self.out.close();
        self.out.end_gap(gap);
        self.out.blankline();
        Ok(true)
    }

    fn alert_parts<'b>(
        &self,
        attr: &Attr,
        blocks: &'b [Block],
    ) -> Option<(&'static str, &'b [Block])> {
        if !self.has(Extension::Alerts) {
            return None;
        }
        let kind = alert_kind(attr.classes.first()?)?;
        match blocks {
            [Block::Div(b), rest @ ..]
                if b.0.id.is_empty() && b.0.attributes.is_empty() && b.0.classes == ["title"] =>
            {
                Some((kind, rest))
            }
            _ => None,
        }
    }

    /// A div in a list or in a quote does not count.
    fn nested_divs(&self, blocks: &[Block]) -> usize {
        let mut count = 0;
        let mut stack = vec![blocks];
        while let Some(list) = stack.pop() {
            for block in list {
                if let Block::Div(b) = block {
                    count += 1;
                    if highlighted_code(&b.0, &b.1).is_some() {
                        continue;
                    }
                    if let Some((_, rest)) = self.alert_parts(&b.0, &b.1) {
                        count += 1;
                        stack.push(rest);
                    } else {
                        stack.push(&b.1);
                    }
                }
            }
        }
        count
    }

    fn fenced_div(
        &mut self,
        attr: &Attr,
        blocks: &[Block],
        caption: Option<&[Block]>,
    ) -> Result<()> {
        let nested =
            self.nested_divs(blocks) + caption.map_or(0, |caption| 1 + self.nested_divs(caption));
        let fence = ":".repeat(3 + nested);
        let info = if self.variant != Variant::Commonmark
            && attr.id.is_empty()
            && attr.attributes.is_empty()
            && attr.classes.len() == 1
        {
            attr.classes.at(0).clone()
        } else {
            self.attr_text(&self.prefixed(attr))
        };
        if info.is_empty() {
            self.out.text(&fence);
        } else {
            self.out.text(&weavon_ast::join_text!(fence, " ", info));
        }
        self.out.cr();
        let start = self.out.mark();
        self.div_contents(blocks, caption)?;
        self.out.chomp(start);
        self.out.cr();
        self.out.text(&fence);
        self.out.blankline();
        Ok(())
    }

    fn div(&mut self, attr: &Attr, blocks: &[Block], caption: Option<&[Block]>) -> Result<()> {
        if self.variant == Variant::Markua {
            let prefix = if attr.has_class("blurb") {
                "B> "
            } else if attr.has_class("aside") {
                "A> "
            } else {
                self.div_contents(blocks, caption)?;
                self.out.blankline();
                return Ok(());
            };
            self.out.open_prefix(prefix);
            self.div_contents(blocks, caption)?;
            self.out.close();
            self.out.blankline();
            return Ok(());
        }
        if self.dialect != crate::Dialect::Standard
            && let Some(callout) = callout_view(attr)
        {
            return self.callout(&callout, blocks);
        }
        if let Some((code, text)) = highlighted_code(attr, blocks) {
            self.code_block(code, text);
            return Ok(());
        }
        if self.alert_div(attr, blocks)? {
            return Ok(());
        }
        if self.has(Extension::FencedDivs) {
            return self.fenced_div(attr, blocks, caption);
        }
        let raw_html = self.has(Extension::RawHtml);
        let native = self.has(Extension::NativeDivs);
        let in_html = self.has(Extension::MarkdownInHtmlBlocks);
        let markdown_attr =
            raw_html && !native && !in_html && self.has(Extension::MarkdownAttribute);
        if markdown_attr || native || raw_html && (in_html || self.variant == Variant::Commonmark) {
            self.write_div_tag(attr, markdown_attr);
            self.out.blankline();
            self.div_contents(blocks, caption)?;
            self.out.blankline();
            self.out.text("</div>");
        } else {
            self.div_contents(blocks, caption)?;
        }
        self.out.blankline();
        Ok(())
    }

    fn div_contents(&mut self, blocks: &[Block], caption: Option<&[Block]>) -> Result<()> {
        let Some(caption) = caption else {
            return self.write_blocks(blocks);
        };
        let attr = Attr::new("", vec!["caption".into_text()], Vec::new());
        // The spacing before the caption is the spacing before a div.
        let marker = Block::div(attr.clone(), Vec::new());
        self.write_blocks_before(blocks, Some(&marker))?;
        self.enter()?;
        self.div(&attr, caption, None)?;
        self.leave();
        Ok(())
    }

    fn figure(
        &mut self,
        figure: &Block,
        attr: &Attr,
        caption: &Caption,
        blocks: &[Block],
    ) -> Result<()> {
        if self.has(Extension::ImplicitFigures)
            && attr.classes.is_empty()
            && attr.attributes.is_empty()
            && let [Block::Plain(inlines)] = blocks
            && let [Inline::Image(b)] = inlines.as_slice()
            && b.0.id.is_empty()
            && self.implicit_figure(attr, caption, &b.0, &b.1, &b.2)?
        {
            self.out.blankline();
            return Ok(());
        }
        if self.has(Extension::RawHtml) {
            self.write_html(std::slice::from_ref(figure))?;
            self.out.blankline();
            return Ok(());
        }
        if self.has(Extension::FencedDivs)
            || self.has(Extension::NativeDivs)
            || !self.has(Extension::ImplicitFigures)
        {
            let mut attr = attr.clone();
            attr.classes.retain(|c| c != "figure");
            attr.classes.insert(0, "figure".into_text());
            let caption = (!caption.long.is_empty()).then_some(caption.long.as_slice());
            return self.div(&attr, blocks, caption);
        }
        self.write_blocks(blocks)
    }

    /// Writes a figure as an image alone in its paragraph, or returns
    /// `false` when this form cannot show the figure.
    #[inline(never)]
    fn implicit_figure(
        &mut self,
        attr: &Attr,
        caption: &Caption,
        image_attr: &Attr,
        alt: &[Inline],
        target: &weavon_ast::Target,
    ) -> Result<bool> {
        let mut new_attr = image_attr.clone();
        new_attr
            .attributes
            .retain(|(k, v)| !(k == "alt" && v.is_empty()));
        // Without `link_attributes`, the figure identifier and image
        // attributes cannot use implicit-figure Markdown syntax in Pandoc.
        if !self.has(Extension::LinkAttributes) && (!attr.id.is_empty() || !new_attr.is_empty()) {
            return Ok(false);
        }
        let mut target = target.clone();
        if let Some(title) = target.title.strip_prefix("fig:") {
            target.title = text_from(title);
        }
        let target = &target;
        new_attr.id = attr.id.clone();
        let alt_text = self.shown_text(alt);
        let has_alt = new_attr.attributes.iter().any(|(k, _)| k == "alt");
        if !has_alt && !alt.is_empty() && alt_text != self.caption_text(&caption.long)? {
            new_attr
                .attributes
                .insert_at(0, (text_from("alt"), alt_text.clone()));
        }
        if !new_attr.is_empty() && !self.link_attributes() && self.has(Extension::RawHtml) {
            // The alternative text needs an attribute: Pandoc writes the
            // image alone in HTML. The HTML writer uses only the text of
            // the alternative text, and a copy of a deep tree would
            // overflow the stack.
            let mut html_attr = image_attr.clone();
            html_attr
                .attributes
                .retain(|(k, v)| !(k == "alt" && v.is_empty()));
            let image = Inline::image(html_attr, alt_inlines(alt_text, alt), target.clone());
            self.write_html(&[Block::Plain(vec![image])])?;
            return Ok(true);
        }
        let same_as_url = match caption.long.as_slice() {
            [Block::Plain(inlines) | Block::Para(inlines)] => match inlines.as_slice() {
                [Inline::Str(text)] => {
                    if self.upper {
                        text.to_uppercase() == target.url
                    } else {
                        *text == target.url
                    }
                }
                _ => false,
            },
            _ => false,
        };
        let images = self.images;
        let links = self.links;
        let inner = if same_as_url {
            Tape::default()
        } else {
            self.repeated(true, &mut |w| {
                w.caption_lines(&caption.long, (false, true)).map(|_| ())
            })?
            .0
        };
        let has_nested = self.images != images || self.links != links;
        if self.is_wikilink_image(&new_attr) {
            let text = if same_as_url {
                String::new()
            } else {
                self.caption_text(&caption.long)?
            };
            self.wikilink_image(&new_attr, &inner, &text, target);
        } else {
            self.write_image(&new_attr, &inner, has_nested, target);
        }
        Ok(true)
    }
}

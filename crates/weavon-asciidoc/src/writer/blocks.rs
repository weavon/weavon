use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Caption, Inline, ListAttributes, ListNumberStyle, MathType};
use weavon_core::{Extension, FormatId, shared};
use weavon_layout::sink::DeferredCr;
use weavon_layout::{Mark, Sink};

use super::ordered::{asciidoctor_list, may_start_ordered, starts_ordered};
use super::{Dialect, Renderer, append_chomped, append_nowrap};

/// Where a paragraph stands, which decides whether it gets `{empty}` when its
/// text starts like an ordered list item.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// A `Para` block on its own lines.
    Para,
    /// A `Plain` block on its own lines.
    Plain,
    /// A paragraph on the marker line of a list item or in a simple table
    /// cell, where Asciidoctor reads no list.
    Inline,
}

/// The block that a caption belongs to. Pandoc writes the spaces of a figure
/// caption as they are and lays a table caption out like a paragraph.
#[derive(Clone, Copy)]
pub(super) enum Captioned {
    Figure,
    Table,
}

/// Number of enclosing lists of each kind.
#[derive(Clone, Copy, Default)]
pub(super) struct ListDepth {
    bullet: usize,
    ordered: usize,
    definition: usize,
    held: bool,
}

impl ListDepth {
    const fn is_nested(self) -> bool {
        self.held || self.is_open()
    }

    const fn is_open(self) -> bool {
        self.bullet + self.ordered + self.definition > 0
    }
}

pub(super) struct Vcat(pub(super) bool);

impl Vcat {
    pub(super) fn begin(&self, out: &mut Sink) -> (Mark, Option<DeferredCr>) {
        if self.0 {
            (out.mark(), Some(out.defer_cr()))
        } else {
            (out.mark(), None)
        }
    }

    pub(super) fn end(&mut self, out: &mut Sink, state: (Mark, Option<DeferredCr>)) {
        match state.1 {
            Some(deferred) => {
                out.end_deferred_cr(deferred);
            }
            None => {
                self.0 = out.wrote_since(state.0);
            }
        }
    }
}

fn starts_with_class(attr: &Attr, class: &str) -> bool {
    attr.classes.first().is_some_and(|first| first == class)
}

/// Whether Pandoc reads a division as the section of its first heading. At the
/// top level the division must hold no heading of the same or a higher rank.
fn opens_section(attr: &Attr, level: i64, rest: &[Block], top: bool) -> bool {
    fn is_below(level: i64, blocks: &[Block]) -> bool {
        blocks.iter().all(|block| match block {
            Block::Header(b) => b.0 > level,
            Block::Div(b) => is_below(level, &b.1),
            _ => true,
        })
    }
    starts_with_class(attr, "section")
        || top
            && !["column", "columns", "cell"]
                .iter()
                .any(|class| attr.has_class(class))
            && is_below(level, rest)
}

fn is_blank(block: &Block) -> bool {
    matches!(block, Block::Plain(inlines) | Block::Para(inlines)
        if inlines.iter().all(|inline| matches!(inline, Inline::Space | Inline::SoftBreak)))
}

const fn is_formula(inline: Option<&Inline>) -> bool {
    matches!(inline, Some(Inline::Math(MathType::DisplayMath, _)))
}

impl Renderer<'_> {
    pub(super) fn blocks_into(
        &mut self,
        blocks: &[Block],
        list: ListDepth,
        table: usize,
        out: &mut Sink,
    ) {
        let mut any = false;
        for block in blocks {
            if crate::check_deadline(self.context).is_err() {
                return;
            }
            if !any {
                let mark = out.mark();
                self.block_into(block, list, table, out);
                any = out.wrote_since(mark);
            } else {
                out.begin();
                self.block_into(block, list, table, out);
                let tape = out.end();
                if !tape.is_empty() {
                    out.blankline();
                    out.append(&tape);
                }
                out.recycle(tape);
            }
        }
    }

    pub(super) fn paragraph_block_into(
        &mut self,
        inlines: &[Inline],
        place: Place,
        list: ListDepth,
        table: usize,
        out: &mut Sink,
    ) {
        self.in_list = list.is_open();
        let needs = self.needs_guard_check(place, inlines);
        if !needs {
            self.lead_into(inlines, table > 0, out);
            return;
        }
        out.begin();
        self.lead_into(inlines, table > 0, out);
        let tape = out.end();
        self.emit_guarded(place, inlines, tape, out);
    }

    fn needs_guard_check(&self, place: Place, inlines: &[Inline]) -> bool {
        let escapes = match place {
            Place::Para => true,
            Place::Plain => self.options.native_features,
            Place::Inline => false,
        };
        let ordered = escapes && may_start_ordered(inlines);
        let str_escapes_bracket = matches!(inlines.first(), Some(Inline::Str(_)));
        let may_be_bracketed = place == Place::Para && !str_escapes_bracket;
        ordered || may_be_bracketed
    }

    /// Puts `{empty}` before a paragraph whose text starts like an ordered
    /// list item. Compat mode escapes a `Para` as Pandoc does. Native mode
    /// also escapes a `Plain` block on its own lines, and any text that
    /// Asciidoctor reads as a list, such as `A. x` or `- x`. Both modes
    /// escape a `Para` that starts with `[` and ends with `]`, which
    /// Asciidoctor reads as a block attribute line.
    fn emit_guarded(
        &self,
        place: Place,
        inlines: &[Inline],
        tape: weavon_layout::Tape,
        out: &mut Sink,
    ) {
        let native = self.options.native_features;
        let escapes = match place {
            Place::Para => true,
            Place::Plain => native,
            Place::Inline => false,
        };
        let ordered = escapes && may_start_ordered(inlines);
        let str_escapes_bracket = matches!(inlines.first(), Some(Inline::Str(_)));
        let may_be_bracketed = place == Place::Para && !str_escapes_bracket;
        if ordered || may_be_bracketed {
            let text = tape.render(None);
            if ordered && (starts_ordered(&text) || native && asciidoctor_list(&text))
                || may_be_bracketed && text.starts_with('[') && text.ends_with(']')
            {
                out.text("{empty}");
            }
        }
        out.append(&tape);
        out.recycle(tape);
    }

    pub(super) fn block_into(
        &mut self,
        block: &Block,
        list: ListDepth,
        table: usize,
        out: &mut Sink,
    ) {
        self.in_list = list.is_open();
        match block {
            Block::Plain(inlines) => {
                self.paragraph_block_into(inlines, Place::Plain, list, table, out);
            }
            Block::Para(inlines) => {
                self.paragraph_block_into(inlines, Place::Para, list, table, out);
            }
            Block::LineBlock(lines) => {
                out.text("[verse]\n--\n");
                for line in lines {
                    out.begin();
                    self.inlines_into(line, false, table > 0, out);
                    let mut tape = out.end();
                    tape.remove_final_newline();
                    if !tape.is_empty() || self.options.native_features {
                        append_nowrap(out, &tape);
                        out.newline();
                    } else if line.is_empty() {
                        out.blankline();
                    }
                    out.recycle(tape);
                }
                out.text("--");
            }
            Block::Header(b) => {
                let (level, attr, title) = &**b;
                self.heading_into(*level, &attr.id, title, table, out);
            }
            Block::HorizontalRule => {
                out.blankline();
                out.text("'''''");
            }
            Block::RawBlock(b) if b.0.0.eq_ignore_ascii_case(FormatId::Asciidoc.as_str()) => {
                out.text(&b.1);
            }
            Block::RawBlock(..) => {}
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                let has_numbers = attr.has_class("numberLines");
                let has_lang = attr.classes.iter().any(|c| c.as_str() != "numberLines");
                let listing = has_lang || has_numbers;
                let marker = if listing { "----" } else { "...." };
                out.open_flush();
                if listing {
                    out.text("[source");
                    if has_numbers {
                        out.text("%linesnum");
                    }
                    for class in &attr.classes {
                        if class.as_str() != "numberLines" {
                            out.text_parts(&[",", class]);
                        }
                    }
                    out.text("]\n");
                }
                out.text(marker);
                out.newline();
                if !code.is_empty() {
                    out.text(code.strip_suffix('\n').unwrap_or(code));
                    out.newline();
                }
                out.text(marker);
                out.close();
            }
            Block::BlockQuote(blocks) => {
                let nested = blocks
                    .iter()
                    .any(|block| matches!(block, Block::BlockQuote(_)));
                let held = ListDepth { held: true, ..list };
                out.begin();
                self.blocks_into(blocks, held, table, out);
                let body = out.end();
                out.text("____");
                if nested {
                    out.cr();
                    out.text("--");
                    let deferred = out.defer_cr();
                    append_chomped(out, body);
                    out.end_deferred_cr(deferred);
                    out.cr();
                    out.blankline();
                    out.cr();
                    out.text("--");
                } else {
                    let deferred = out.defer_cr();
                    append_chomped(out, body);
                    out.end_deferred_cr(deferred);
                }
                out.cr();
                out.text("____");
            }
            Block::Div(b) => {
                let (attr, blocks) = &**b;
                self.division_into(attr, blocks, list, table, out);
            }
            Block::BulletList(items) => self.list_into(items, None, list, table, out),
            Block::OrderedList(b) => {
                let (options, items) = &**b;
                self.list_into(items, Some(options), list, table, out);
            }
            Block::DefinitionList(items) => {
                let marker = ["::", ";;"][list.definition % 2];
                let mut outer = Vcat(false);
                for (term, definitions) in items {
                    let state = outer.begin(out);
                    self.in_list = true;
                    self.inlines_into(term, false, table > 0, out);
                    out.text(marker);
                    let depth = ListDepth {
                        definition: list.definition + 1,
                        ..list
                    };
                    let mut inner = Vcat(true);
                    for (index, definition) in definitions.iter().enumerate() {
                        if index > 0 {
                            let s = inner.begin(out);
                            out.text("  +");
                            inner.end(out, s);
                        }
                        let s = inner.begin(out);
                        self.definition_into(definition, depth, table, out);
                        inner.end(out, s);
                    }
                    outer.end(out, state);
                }
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                if let [Block::Plain(inlines) | Block::Para(inlines)] = blocks.as_slice()
                    && let [Inline::Image(b)] = inlines.as_slice()
                {
                    let (image_attr, label, target) = &**b;
                    let mut v = Vcat(false);
                    let s = v.begin(out);
                    self.caption_into(caption, table, Captioned::Figure, out);
                    v.end(out, s);
                    if !attr.id.is_empty() {
                        let s = v.begin(out);
                        out.text_parts(&["[#", &attr.id, "]"]);
                        v.end(out, s);
                    }
                    let s = v.begin(out);
                    self.image_into(
                        image_attr,
                        label,
                        target,
                        true,
                        super::marks::Edges {
                            in_link: false,
                            in_table: false,
                        },
                        out,
                    );
                    v.end(out, s);
                } else {
                    self.blocks_into(blocks, ListDepth { held: true, ..list }, table, out);
                }
            }
            Block::Table(value) => self.table_into(value, list, table, out),
        }
    }

    fn heading_into(
        &mut self,
        level: i64,
        own_id: &str,
        title: &[Inline],
        table: usize,
        out: &mut Sink,
    ) {
        let extension = self.options.extensions;
        let id = if (extension.contains(Extension::AutoIdentifiers)
            || self.dialect != Dialect::Modern)
            && !extension.contains(Extension::AsciiIdentifiers)
        {
            let mut extensions = extension;
            extensions.disable(Extension::GfmAutoIdentifiers);
            let candidate = shared::auto_identifier(title, extensions);
            self.ids.unique(&candidate)
        } else {
            weavon_ast::Text::default()
        };
        let mut v = Vcat(false);
        if own_id != id && !own_id.is_empty() {
            let s = v.begin(out);
            emit_anchor(own_id, out);
            v.end(out, s);
        }
        let s = v.begin(out);
        let markers = "=".repeat((level.saturating_add(1)).clamp(1, 64) as usize);
        out.text_parts(&[&markers, " "]);
        out.begin();
        self.inlines_into(title, false, table > 0, out);
        let title_tape = out.end();
        append_nowrap(out, &title_tape);
        out.recycle(title_tape);
        v.end(out, s);
    }

    /// Writes a caption as a block title. Native mode writes one line without
    /// hard breaks, because Asciidoctor reads only the first line as the title.
    pub(super) fn caption_into(
        &self,
        caption: &Caption,
        table: usize,
        of: Captioned,
        out: &mut Sink,
    ) {
        let mut paragraphs = caption
            .long
            .iter()
            .filter_map(|block| match block {
                Block::Plain(inlines) | Block::Para(inlines) => Some(inlines.as_slice()),
                _ => None,
            })
            .collect::<Vec<_>>();
        if paragraphs.is_empty()
            && let Some(short) = &caption.short
        {
            paragraphs.push(short);
        }
        if paragraphs.is_empty() {
            return;
        }
        let inlines = joined(&paragraphs);
        let in_table = table > 0;
        if self.options.native_features {
            let inlines = inlines
                .into_iter()
                .map(|inline| match inline {
                    Inline::LineBreak => Inline::Space,
                    other => other,
                })
                .collect::<Vec<_>>();
            out.begin();
            self.inlines_into(&inlines, false, in_table, out);
            let tape = out.end();
            let title = tape.render(None);
            out.recycle(tape);
            if !title.is_empty() {
                out.text_parts(&[".", &title.replace('\n', " ")]);
            }
            return;
        }
        match of {
            Captioned::Table if inlines.is_empty() => {}
            Captioned::Table => {
                out.text(".");
                self.inlines_into(&inlines, false, in_table, out);
            }
            Captioned::Figure => {
                out.text(".");
                out.begin();
                self.spaced_as_they_are_into(&inlines, in_table, out);
                let tape = out.end();
                append_nowrap(out, &tape);
                out.recycle(tape);
            }
        }
    }

    /// Writes each space and soft break as one space that the layout keeps.
    fn spaced_as_they_are_into(&self, inlines: &[Inline], in_table: bool, out: &mut Sink) {
        let mut start = 0;
        for (index, inline) in inlines.iter().enumerate() {
            match inline {
                Inline::Space | Inline::SoftBreak => {
                    self.inlines_into(inlines.at(start..index), false, in_table, out);
                    out.text(" ");
                    start = index + 1;
                }
                Inline::LineBreak => {
                    self.inlines_into(inlines.at(start..index), false, in_table, out);
                    out.text(" +");
                    out.cr();
                    start = index + 1;
                }
                _ => {}
            }
        }
        self.inlines_into(inlines.at(start..), false, in_table, out);
    }

    fn division_into(
        &mut self,
        attr: &Attr,
        blocks: &[Block],
        list: ListDepth,
        table: usize,
        out: &mut Sink,
    ) {
        let native = self.options.native_features;
        let top = !list.is_nested() && table == 0;
        if !native
            && let Some((Block::Header(heading), rest)) = blocks.split_first()
            && opens_section(attr, heading.0, rest, top)
        {
            let (level, own, title) = &**heading;
            let id = if attr.id.is_empty() && top {
                &own.id
            } else {
                &attr.id
            };
            out.begin();
            self.heading_into(*level, id, title, table, out);
            out.begin();
            self.blocks_into(rest, list, table, out);
            let rest_tape = out.end();
            if !rest_tape.is_empty() {
                out.blankline();
                out.append(&rest_tape);
            }
            out.recycle(rest_tape);
            let full = out.end();
            append_chomped(out, full);
            return;
        }
        let is_style = |class: &weavon_ast::Text| {
            weavon_ast::is_name!(
                class.as_str(),
                "note" | "tip" | "important" | "warning" | "caution" | "sidebar"
            ) || native && class == "example"
        };
        let count = if native { usize::MAX } else { 1 };
        let Some(style) = attr
            .classes
            .iter()
            .take(count)
            .find(|class| is_style(class))
        else {
            let mut v = Vcat(false);
            if !attr.id.is_empty() {
                let s = v.begin(out);
                emit_anchor(&attr.id, out);
                v.end(out, s);
            }
            let s = v.begin(out);
            out.begin();
            self.blocks_into(blocks, list, table, out);
            let body = out.end();
            append_chomped(out, body);
            v.end(out, s);
            return;
        };
        let mut body = blocks;
        let mut title_blocks_opt = None;
        let mut title_text = None;
        if let Some((Block::Div(b), rest)) = blocks.split_first()
            && b.0.has_class("title")
            && (native || b.0.classes.len() == 1)
        {
            let (_, title_blocks) = &**b;
            body = rest;
            let value = shared::stringify_blocks(title_blocks);
            if !value.eq_ignore_ascii_case(style) {
                if native {
                    title_text = Some(value);
                } else {
                    title_blocks_opt = Some(title_blocks.as_slice());
                }
            }
        }
        let marker = if style == "sidebar" { "****" } else { "====" };
        let mut v = Vcat(false);
        if !attr.id.is_empty() {
            let s = v.begin(out);
            emit_anchor(&attr.id, out);
            v.end(out, s);
        }
        if style != "example" {
            let s = v.begin(out);
            out.text_parts(&["[", &style.to_ascii_uppercase(), "]"]);
            v.end(out, s);
        }
        if let Some(value) = title_text {
            let s = v.begin(out);
            out.text_parts(&[".", &value]);
            v.end(out, s);
        } else if let Some(title_blocks) = title_blocks_opt {
            let s = v.begin(out);
            out.text(".");
            self.blocks_into(title_blocks, list, table, out);
            v.end(out, s);
        }
        let s = v.begin(out);
        out.text(marker);
        v.end(out, s);
        let s = v.begin(out);
        self.blocks_into(body, list, table, out);
        v.end(out, s);
        let s = v.begin(out);
        out.text(marker);
        v.end(out, s);
    }

    fn list_into(
        &mut self,
        items: &[Vec<Block>],
        options: Option<&ListAttributes>,
        mut depth: ListDepth,
        table: usize,
        out: &mut Sink,
    ) {
        let (marker, level) = if options.is_some() {
            depth.ordered += 1;
            (".", depth.ordered)
        } else {
            depth.bullet += 1;
            ("*", depth.bullet)
        };
        let mark = weavon_data::concat2(&(marker.repeat(level)), " ");
        let mut outer = Vcat(false);
        if let Some(options) = options {
            let s = outer.begin(out);
            emit_list_style(options, out);
            outer.end(out, s);
        }
        let s = outer.begin(out);
        let mut list_v = Vcat(false);
        for item in items {
            let item_s = list_v.begin(out);
            out.text(&mark);
            self.item_into(item, depth, table, out);
            list_v.end(out, item_s);
        }
        outer.end(out, s);
    }

    fn definition_into(
        &mut self,
        blocks: &[Block],
        level: ListDepth,
        table: usize,
        out: &mut Sink,
    ) {
        out.open_nest(2);
        let mut v = Vcat(false);
        for (index, block) in blocks.iter().enumerate() {
            let s = v.begin(out);
            let mut item_v = Vcat(false);
            if index > 0 {
                let s2 = item_v.begin(out);
                out.text("+");
                item_v.end(out, s2);
            }
            let s2 = item_v.begin(out);
            self.block_into(block, level, table, out);
            item_v.end(out, s2);
            v.end(out, s);
        }
        out.close();
    }

    fn item_into(&mut self, blocks: &[Block], level: ListDepth, table: usize, out: &mut Sink) {
        let opens_item = |block: &Block| {
            matches!(
                block,
                Block::Plain(inlines) | Block::Para(inlines)
                    if !is_formula(inlines.first())
            )
        };
        let starts_inline = blocks.first().is_some_and(opens_item);
        let offset = usize::from(!starts_inline);
        if !starts_inline {
            out.text("{blank}");
        }
        let mut written = offset;
        for (index, block) in blocks.iter().enumerate() {
            self.in_list = true;
            let opens = written == 0 && opens_item(block);
            if opens && is_blank(block) {
                continue;
            }
            if opens && let Block::Plain(inlines) | Block::Para(inlines) = block {
                let place = if matches!(block, Block::Para(_)) {
                    Place::Para
                } else {
                    Place::Inline
                };
                let mark = out.mark();
                let checkbox = index == 0
                    && self.dialect != Dialect::Legacy
                    && matches!(inlines.first(), Some(Inline::Str(m)) if matches!(m.as_str(), "☒" | "☐"));
                if self.needs_guard_check(place, inlines) {
                    out.begin();
                    if checkbox && let Some(Inline::Str(m)) = inlines.first() {
                        out.text(if m == "☒" { "[x]" } else { "[ ]" });
                        self.inlines_into(
                            inlines.get(1..).unwrap_or_default(),
                            false,
                            table > 0,
                            out,
                        );
                    } else {
                        self.inlines_into(inlines, false, table > 0, out);
                    }
                    let tape = out.end();
                    self.emit_guarded(place, inlines, tape, out);
                } else if checkbox && let Some(Inline::Str(m)) = inlines.first() {
                    out.text(if m == "☒" { "[x]" } else { "[ ]" });
                    self.inlines_into(inlines.get(1..).unwrap_or_default(), false, table > 0, out);
                } else {
                    self.inlines_into(inlines, false, table > 0, out);
                }
                written += usize::from(out.wrote_since(mark));
                continue;
            }
            match block {
                Block::BulletList(_) | Block::OrderedList(..) => {
                    let plain = match block {
                        Block::OrderedList(b) => {
                            let (options, _) = &**b;
                            options.start == 1 && options.style == ListNumberStyle::DefaultStyle
                        }
                        _ => true,
                    };
                    let follows_list = matches!(
                        blocks.get(index.wrapping_sub(1)),
                        Some(Block::BulletList(_) | Block::OrderedList(_))
                    );
                    if written > 1 && plain && !follows_list {
                        out.blankline();
                    } else {
                        out.cr();
                    }
                    self.block_into(block, level, table, out);
                }
                Block::Plain(inlines) | Block::Para(inlines) if is_formula(inlines.first()) => {
                    out.cr();
                    self.block_into(block, level, table, out);
                }
                Block::HorizontalRule => {
                    out.cr();
                    out.text("+");
                    self.block_into(block, level, table, out);
                }
                Block::Plain(_) | Block::Para(_) => {
                    out.cr();
                    out.text("+");
                    out.cr();
                    self.block_into(block, level, table, out);
                }
                // Asciidoctor prints a second `+` before a paragraph as text, so
                // native mode adds a blank line.
                _ if self.options.native_features => {
                    out.begin();
                    self.block_into(block, level, table, out);
                    let tape = out.end();
                    out.cr();
                    out.text("+");
                    if tape.is_empty() {
                        out.blankline();
                    } else {
                        out.cr();
                        out.append(&tape);
                    }
                    out.recycle(tape);
                }
                _ => {
                    out.cr();
                    out.text("+");
                    out.cr();
                    self.block_into(block, level, table, out);
                }
            }
            written += 1;
        }
    }
}

fn emit_list_style(options: &ListAttributes, out: &mut Sink) {
    let style = match options.style {
        ListNumberStyle::LowerAlpha => "loweralpha",
        ListNumberStyle::UpperAlpha => "upperalpha",
        ListNumberStyle::LowerRoman => "lowerroman",
        ListNumberStyle::UpperRoman => "upperroman",
        ListNumberStyle::DefaultStyle | ListNumberStyle::Example => {
            if options.start != 1 {
                out.text_parts(&["[start=", &weavon_data::i64_str(options.start), "]"]);
            }
            return;
        }
        _ => "arabic",
    };
    if options.start == 1 {
        out.text_parts(&["[", style, "]"]);
    } else {
        out.text_parts(&[
            "[",
            style,
            ", start=",
            &weavon_data::i64_str(options.start),
            "]",
        ]);
    }
}

fn emit_anchor(id: &str, out: &mut Sink) {
    out.text_parts(&["[[", id, "]]"]);
}

/// Joins the paragraphs of a caption with a hard break, as Pandoc does.
/// One space or soft break on each side of the hard break goes.
fn joined(paragraphs: &[&[Inline]]) -> Vec<Inline> {
    let mut out = Vec::new();
    for (index, mut paragraph) in paragraphs.iter().copied().enumerate() {
        if index > 0 {
            if matches!(out.last(), Some(Inline::Space | Inline::SoftBreak)) {
                out.pop();
            }
            out.push(Inline::LineBreak);
            if let [Inline::Space | Inline::SoftBreak, rest @ ..] = paragraph {
                paragraph = rest;
            }
        }
        out.extend_from_slice(paragraph);
    }
    out
}

use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Caption, Inline, ListAttributes, ListNumberStyle, MathType};
use weavon_core::{Extension, FormatId, shared};
use weavon_layout::{
    Doc, Parts, blankline, chomp, cr, empty, flush, hcat, literal, nest, nowrap,
    remove_final_newline, vcat,
};

use super::ordered::{asciidoctor_list, may_start_ordered, starts_ordered};
use super::{Dialect, Renderer};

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
    /// Whether a quotation or a figure holds the block.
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
    pub(super) fn blocks(&mut self, blocks: &[Block], list: ListDepth, table: usize) -> Doc {
        let mut out = empty();
        self.blocks_into(blocks, list, table, &mut out);
        out
    }

    pub(super) fn blocks_into(
        &mut self,
        blocks: &[Block],
        list: ListDepth,
        table: usize,
        out: &mut impl Parts,
    ) {
        for block in blocks {
            out.push_below_blank(self.block(block, list, table));
        }
    }

    pub(super) fn paragraph_block(
        &mut self,
        inlines: &[Inline],
        place: Place,
        list: ListDepth,
        table: usize,
    ) -> Doc {
        self.in_list = list.is_open();
        self.guard_paragraph(place, inlines, self.lead(inlines, table > 0))
    }

    /// Puts `{empty}` before a paragraph whose text starts like an ordered
    /// list item. Compat mode escapes a `Para` as Pandoc does. Native mode
    /// also escapes a `Plain` block on its own lines, and any text that
    /// Asciidoctor reads as a list, such as `A. x` or `- x`. Both modes
    /// escape a `Para` that starts with `[` and ends with `]`, which
    /// Asciidoctor reads as a block attribute line.
    fn guard_paragraph(&self, place: Place, inlines: &[Inline], body: Doc) -> Doc {
        let native = self.options.native_features;
        let escapes = match place {
            Place::Para => true,
            Place::Plain => native,
            Place::Inline => false,
        };
        let ordered = escapes && may_start_ordered(inlines);
        let str_escapes_bracket = matches!(inlines.first(), Some(Inline::Str(_)));
        let may_be_bracketed = place == Place::Para && !str_escapes_bracket;
        if (ordered || may_be_bracketed) && {
            let text = body.render(None);
            ordered && (starts_ordered(&text) || native && asciidoctor_list(&text))
                || may_be_bracketed && text.starts_with('[') && text.ends_with(']')
        } {
            hcat([literal("{empty}"), body])
        } else {
            body
        }
    }

    fn block(&mut self, block: &Block, list: ListDepth, table: usize) -> Doc {
        self.in_list = list.is_open();
        match block {
            Block::Plain(inlines) => self.paragraph_block(inlines, Place::Plain, list, table),
            Block::Para(inlines) => self.paragraph_block(inlines, Place::Para, list, table),
            Block::LineBlock(lines) => {
                let mut verse = literal("[verse]\n--\n");
                for line in lines {
                    let text = remove_final_newline(self.inlines(line, false, table > 0));
                    verse += if !text.is_empty() || self.options.native_features {
                        nowrap(text) + literal("\n")
                    } else if line.is_empty() {
                        blankline()
                    } else {
                        empty()
                    };
                }
                verse + literal("--")
            }
            Block::Header(b) => {
                let (level, attr, title) = &**b;
                self.heading(*level, &attr.id, title, table)
            }
            Block::HorizontalRule => hcat([blankline(), literal("'''''")]),
            Block::RawBlock(b) if b.0.0.eq_ignore_ascii_case(FormatId::Asciidoc.as_str()) => {
                let (_, value) = &**b;
                literal(value)
            }
            Block::RawBlock(..) => empty(),
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                let classes = attr
                    .classes
                    .iter()
                    .filter(|class| class.as_str() != "numberLines")
                    .cloned()
                    .collect::<Vec<_>>();
                let listing = !classes.is_empty() || attr.has_class("numberLines");
                let marker = if listing { "----" } else { "...." };
                let mut output = String::new();
                if listing {
                    let numbers = if attr.has_class("numberLines") {
                        "%linesnum"
                    } else {
                        ""
                    };
                    let languages = if classes.is_empty() {
                        String::new()
                    } else {
                        weavon_data::concat2(",", &(classes.join(",")))
                    };
                    output.push_str(&weavon_data::concat4("[source", numbers, &languages, "]\n"));
                }
                weavon_data::push2(&mut output, marker, "\n");
                if !code.is_empty() {
                    let code = code.strip_suffix('\n').unwrap_or(code);
                    weavon_data::push2(&mut output, code, "\n");
                }
                output.push_str(marker);
                flush(literal(output))
            }
            Block::BlockQuote(blocks) => {
                let nested = blocks
                    .iter()
                    .any(|block| matches!(block, Block::BlockQuote(_)));
                let held = ListDepth { held: true, ..list };
                let body = chomp(self.blocks(blocks, held, table));
                let body = if nested {
                    vcat([literal("--"), body, blankline(), literal("--")])
                } else {
                    body
                };
                vcat([literal("____"), body, literal("____")])
            }
            Block::Div(b) => {
                let (attr, blocks) = &**b;
                self.division(attr, blocks, list, table)
            }
            Block::BulletList(items) => self.list(items, None, list, table),
            Block::OrderedList(b) => {
                let (options, items) = &**b;
                self.list(items, Some(options), list, table)
            }
            Block::DefinitionList(items) => {
                let marker = ["::", ";;"][list.definition % 2];
                vcat(items.iter().map(|(term, definitions)| {
                    self.in_list = true;
                    let label = hcat([self.inlines(term, false, table > 0), literal(marker)]);
                    let depth = ListDepth {
                        definition: list.definition + 1,
                        ..list
                    };
                    let definitions = definitions
                        .iter()
                        .map(|definition| self.definition(definition, depth, table));
                    let mut docs = vec![label];
                    for (index, definition) in definitions.enumerate() {
                        if index > 0 {
                            docs.push(literal("  +"));
                        }
                        docs.push(definition);
                    }
                    vcat(docs)
                }))
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                if let [Block::Plain(inlines) | Block::Para(inlines)] = blocks.as_slice()
                    && let [Inline::Image(b)] = inlines.as_slice()
                {
                    let (image_attr, label, target) = &**b;
                    let caption = self.caption(caption, table, Captioned::Figure);
                    let image = self.image(image_attr, label, target, true, false, false);
                    let id = if attr.id.is_empty() {
                        empty()
                    } else {
                        literal(weavon_data::concat3("[#", &(attr.id), "]"))
                    };
                    vcat([caption, id, image])
                } else {
                    self.blocks(blocks, ListDepth { held: true, ..list }, table)
                }
            }
            Block::Table(value) => self.table(value, list, table),
        }
    }

    fn heading(&mut self, level: i64, own_id: &str, title: &[Inline], table: usize) -> Doc {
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
        let markers = "=".repeat((level.saturating_add(1)).clamp(1, 64) as usize);
        vcat([
            anchor(if own_id != id { own_id } else { "" }),
            nowrap(hcat([
                literal(weavon_data::concat2(&markers, " ")),
                self.inlines(title, false, table > 0),
            ])),
        ])
    }

    /// Writes a caption as a block title. Native mode writes one line without
    /// hard breaks, because Asciidoctor reads only the first line as the title.
    pub(super) fn caption(&self, caption: &Caption, table: usize, of: Captioned) -> Doc {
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
            return empty();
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
            let title = self.inlines(&inlines, false, in_table).render(None);
            return if title.is_empty() {
                empty()
            } else {
                literal(weavon_data::concat2(".", &title.replace('\n', " ")))
            };
        }
        match of {
            Captioned::Table if inlines.is_empty() => empty(),
            Captioned::Table => literal(".") + self.inlines(&inlines, false, in_table),
            Captioned::Figure => nowrap(literal(".") + self.spaced_as_they_are(&inlines, in_table)),
        }
    }

    /// Writes each space and soft break as one space that the layout keeps.
    fn spaced_as_they_are(&self, inlines: &[Inline], in_table: bool) -> Doc {
        let mut out = empty();
        let mut start = 0;
        for (index, inline) in inlines.iter().enumerate() {
            let gap = match inline {
                Inline::Space | Inline::SoftBreak => literal(" "),
                Inline::LineBreak => literal(" +") + cr(),
                _ => continue,
            };
            out = out + self.inlines(inlines.at(start..index), false, in_table) + gap;
            start = index + 1;
        }
        out + self.inlines(inlines.at(start..), false, in_table)
    }

    fn division(&mut self, attr: &Attr, blocks: &[Block], list: ListDepth, table: usize) -> Doc {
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
            let heading = self.heading(*level, id, title, table);
            return chomp(heading.above_blank(self.blocks(rest, list, table)));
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
            return vcat([anchor(&attr.id), chomp(self.blocks(blocks, list, table))]);
        };
        let mut body = blocks;
        let mut title = empty();
        if let Some((Block::Div(b), rest)) = blocks.split_first()
            && b.0.has_class("title")
            && (native || b.0.classes.len() == 1)
        {
            let (_, title_blocks) = &**b;
            body = rest;
            let value = shared::stringify_blocks(title_blocks);
            if !value.eq_ignore_ascii_case(style) {
                title = literal(".")
                    + if native {
                        literal(value)
                    } else {
                        self.blocks(title_blocks, list, table)
                    };
            }
        }
        let marker = if style == "sidebar" { "****" } else { "====" };
        let style = if style == "example" {
            empty()
        } else {
            literal(weavon_data::concat3(
                "[",
                &(style.to_ascii_uppercase()),
                "]",
            ))
        };
        vcat([
            anchor(&attr.id),
            style,
            title,
            literal(marker),
            self.blocks(body, list, table),
            literal(marker),
        ])
    }

    fn list(
        &mut self,
        items: &[Vec<Block>],
        options: Option<&ListAttributes>,
        mut depth: ListDepth,
        table: usize,
    ) -> Doc {
        let (marker, level) = if options.is_some() {
            depth.ordered += 1;
            (".", depth.ordered)
        } else {
            depth.bullet += 1;
            ("*", depth.bullet)
        };
        let mark = weavon_data::concat2(&(marker.repeat(level)), " ");
        let style = options.map_or_else(empty, |options| {
            let style = match options.style {
                ListNumberStyle::LowerAlpha => "loweralpha",
                ListNumberStyle::UpperAlpha => "upperalpha",
                ListNumberStyle::LowerRoman => "lowerroman",
                ListNumberStyle::UpperRoman => "upperroman",
                ListNumberStyle::DefaultStyle | ListNumberStyle::Example => {
                    return if options.start == 1 {
                        empty()
                    } else {
                        literal(weavon_data::wrap_i64("[start=", options.start, "]"))
                    };
                }
                _ => "arabic",
            };
            literal(if options.start == 1 {
                weavon_data::concat3("[", style, "]")
            } else {
                weavon_data::concat5(
                    "[",
                    style,
                    ", start=",
                    &weavon_data::i64_str(options.start),
                    "]",
                )
            })
        });
        let items = vcat(items.iter().map(|item| {
            let body = self.item(item, depth, table);
            hcat([literal(&mark), body])
        }));
        vcat([style, items])
    }

    fn definition(&mut self, blocks: &[Block], level: ListDepth, table: usize) -> Doc {
        let blocks = blocks.iter().enumerate().map(|(index, block)| {
            let join = if index == 0 { empty() } else { literal("+") };
            vcat([join, self.block(block, level, table)])
        });
        nest(2, vcat(blocks))
    }

    fn item(&mut self, blocks: &[Block], level: ListDepth, table: usize) -> Doc {
        let opens_item = |block: &Block| {
            matches!(
                block,
                Block::Plain(inlines) | Block::Para(inlines)
                    if !is_formula(inlines.first())
            )
        };
        let starts_inline = blocks.first().is_some_and(opens_item);
        let offset = usize::from(!starts_inline);
        let mut docs = Vec::with_capacity(blocks.len() + offset);
        if !starts_inline {
            docs.push(literal("{blank}"));
        }
        let mut written = offset;
        for (index, block) in blocks.iter().enumerate() {
            self.in_list = true;
            let opens = written == 0 && opens_item(block);
            if opens && is_blank(block) {
                continue;
            }
            let block_doc = match block {
                Block::Plain(inlines) | Block::Para(inlines) if opens => self.guard_paragraph(
                    if matches!(block, Block::Para(_)) {
                        Place::Para
                    } else {
                        Place::Inline
                    },
                    inlines,
                    if index == 0
                        && self.dialect != Dialect::Legacy
                        && let Some(Inline::Str(mark)) = inlines.first()
                        && matches!(mark.as_str(), "☒" | "☐")
                    {
                        hcat([
                            literal(if mark == "☒" { "[x]" } else { "[ ]" }),
                            self.inlines(inlines.get(1..).unwrap_or_default(), false, table > 0),
                        ])
                    } else {
                        self.inlines(inlines, false, table > 0)
                    },
                ),
                Block::BulletList(items) => self.list(items, None, level, table),
                Block::OrderedList(b) => {
                    let (options, items) = &**b;
                    self.list(items, Some(options), level, table)
                }
                _ => self.block(block, level, table),
            };
            if opens {
                written += usize::from(!block_doc.is_empty());
                docs.push(block_doc);
                continue;
            }
            docs.push(match block {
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
                    hcat([
                        if written > 1 && plain && !follows_list {
                            blankline()
                        } else {
                            cr()
                        },
                        block_doc,
                    ])
                }
                Block::Plain(inlines) | Block::Para(inlines) if is_formula(inlines.first()) => {
                    hcat([cr(), block_doc])
                }
                Block::HorizontalRule => hcat([cr(), literal("+"), block_doc]),
                Block::Plain(_) | Block::Para(_) => hcat([cr(), literal("+"), cr(), block_doc]),
                // Asciidoctor prints a second `+` before a paragraph as text, so
                // native mode adds a blank line.
                _ => hcat([
                    cr(),
                    literal("+"),
                    if block_doc.is_empty() && self.options.native_features {
                        blankline()
                    } else {
                        cr()
                    },
                    block_doc,
                ]),
            });
            written += 1;
        }
        hcat(docs)
    }
}

fn anchor(id: &str) -> Doc {
    if id.is_empty() {
        empty()
    } else {
        literal(weavon_data::concat3("[[", id, "]]"))
    }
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

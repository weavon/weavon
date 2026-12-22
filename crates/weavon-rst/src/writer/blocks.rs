use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Target};
use weavon_core::shared::auto_identifier;
use weavon_core::{Extension, FormatId};
use weavon_layout::{
    Doc, Parts, blankline, cr, hang, literal, nest, nestle, nowrap, prefixed, space, split_edges,
    vcat, vsep,
};

use super::Writer;
use super::inlines::image_options;

const ADMONITIONS: &[&str] = &[
    "attention",
    "caution",
    "danger",
    "error",
    "hint",
    "important",
    "note",
    "tip",
    "warning",
    "admonition",
];

/// A comment that keeps a block quote out of the block before it.
fn comment() -> Doc {
    literal("..") + blankline()
}

impl Writer<'_> {
    pub(super) fn blocks(&mut self, blocks: &[Block], depth: usize) -> Result<Doc> {
        let mut out = Doc::default();
        self.blocks_into(blocks, depth, false, &mut out)?;
        Ok(out)
    }

    pub(super) fn blocks_into(
        &mut self,
        blocks: &[Block],
        depth: usize,
        compact_headings: bool,
        out: &mut dyn Parts,
    ) -> Result<()> {
        self.check_limits(depth)?;
        let mut indented = false;
        let mut section_levels = Vec::new();
        for block in blocks {
            let level = if compact_headings && let Block::Header(b) = block {
                while section_levels.last().is_some_and(|last| *last >= b.0) {
                    section_levels.pop();
                }
                section_levels.push(b.0);
                Some(section_levels.len() as i64)
            } else {
                None
            };
            let separate = indented && matches!(block, Block::BlockQuote(_));
            if separate {
                out.push_below(comment());
            }
            out.push_below(self.block(block, depth + 1, level)?);
            indented = !separate && takes_indent(block);
        }
        Ok(())
    }

    fn block(&mut self, block: &Block, depth: usize, heading_level: Option<i64>) -> Result<Doc> {
        Ok(match block {
            Block::Plain(text) => self.inlines(text, depth)?,
            Block::Para(text) if text.iter().any(|i| matches!(i, Inline::LineBreak)) => {
                let lines = text.split(|i| matches!(i, Inline::LineBreak)).enumerate();
                let lines = lines.filter(|(index, line)| *index == 0 || !line.is_empty());
                self.line_block(&mut lines.map(|(_, line)| line), depth)?
            }
            Block::Para(text) => self.inlines(text, depth)? + blankline(),
            Block::LineBlock(lines) => {
                self.line_block(&mut lines.iter().map(Vec::as_slice), depth)?
            }
            Block::Header(b) => self.header(b, depth, heading_level)?,
            Block::HorizontalRule => blankline() + literal("--------------") + blankline(),
            Block::BlockQuote(blocks) => nest(3, self.blocks(blocks, depth)?) + blankline(),
            Block::CodeBlock(b) => self.code(&b.0, &b.1),
            Block::RawBlock(b) if b.0 == FormatId::Rst => literal(&b.1),
            Block::RawBlock(b) => {
                let format = if b.0 == "tex" { "latex" } else { b.0.as_str() };
                directive(
                    literal(crate::concat_slices(&[".. raw:: ", format])),
                    literal(&b.1),
                )
            }
            Block::BulletList(items) => {
                self.list(items, vec!["-".to_owned(); items.len()], depth)?
            }
            Block::OrderedList(b) => {
                let markers = (0..b.1.len()).map(|index| number_marker(b.0, index));
                self.list(&b.1, markers.collect(), depth)?
            }
            Block::DefinitionList(items) => {
                let mut out = blankline();
                for (term, definitions) in items {
                    let term = nowrap(self.inlines(term, depth)?);
                    let mut body = Doc::default();
                    for (index, blocks) in definitions.iter().enumerate() {
                        body.push_below(if index == 0 {
                            self.indented_blocks(blocks, depth)?
                        } else {
                            self.blocks(blocks, depth)?
                        });
                    }
                    let end = if is_tight(definitions) {
                        cr()
                    } else {
                        blankline()
                    };
                    out += term.above(nest(3, nestle(body))) + end;
                }
                out + blankline()
            }
            Block::Div(b) => {
                let (attr, mut content) = (&b.0, b.1.as_slice());
                let name = attr.classes.first().map_or("", |class| class.as_str());
                let head = if ADMONITIONS.contains(&name) {
                    if let Some((Block::Div(title), rest)) = content.split_first()
                        && title.0.has_class("title")
                    {
                        content = rest;
                    }
                    literal(crate::concat_slices(&[".. ", name, "::"]))
                } else {
                    literal(".. container::") + space() + literal(classes(attr))
                };
                let body = self.indented_blocks(content, depth)?;
                directive(head.above(name_field(&attr.id)), body)
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                if let Some((image, label, target)) = figure_image(blocks) {
                    let title = if label.is_empty() {
                        literal(&target.title)
                    } else {
                        self.inlines(label, depth)?
                    };
                    let head = hang(3, literal(".. figure::"), space() + literal(&target.url))
                        .above(image_options(image, Some((attr, title)), None));
                    let caption = split_edges(self.blocks(&caption.long, depth)?).1;
                    head.above_blank(nest(3, caption)) + blankline()
                } else {
                    let head = literal(".. container:: float") + space() + literal(classes(attr));
                    let body = self.blocks(blocks, depth)?;
                    directive(head.above(name_field(&attr.id)), body)
                }
            }
            Block::Table(table) => blankline() + self.table(table, depth)? + blankline(),
        })
    }

    fn line_block(
        &mut self,
        lines: &mut dyn Iterator<Item = &[Inline]>,
        depth: usize,
    ) -> Result<Doc> {
        let mut out = Doc::default();
        for line in lines {
            out.push_below(hang(2, literal("| "), self.inlines(line, depth)?));
        }
        Ok(out + blankline())
    }

    fn header(
        &mut self,
        (level, attr, text): &(i64, Attr, Vec<Inline>),
        depth: usize,
        compact_level: Option<i64>,
    ) -> Result<Doc> {
        let title = nowrap(self.inlines(text, depth)?);
        if depth > 1 {
            let mut body = literal("rubric:: ") + title;
            for (name, value) in [
                (":name: ", &*attr.id),
                (":class: ", &attr.classes.join(" ")),
            ] {
                if !value.is_empty() {
                    body = body.above(literal(crate::concat_slices(&[name, value])));
                }
            }
            return Ok(hang(3, literal(".. "), body) + blankline());
        }
        let mark = match compact_level.unwrap_or(*level) {
            1 => "=",
            2 => "-",
            3 => "~",
            4 => "^",
            5 => "'",
            _ => " ",
        };
        let mut out = Doc::default();
        let auto = auto_identifier(text, self.options.extensions);
        let auto = if auto.is_empty() { "section" } else { &auto };
        if !attr.id.is_empty() && attr.id != auto {
            out = literal(crate::concat_slices(&[".. _", &attr.id, ":"])) + blankline();
        }
        let under = literal(mark.repeat(title.offset()));
        Ok(out + title.above(under) + blankline())
    }

    fn code(&self, attr: &Attr, body: &str) -> Doc {
        if self.options.extensions.contains(Extension::LiterateHaskell)
            && attr.has_class("haskell")
            && attr.has_class("literate")
        {
            return prefixed("> ", literal(body)) + blankline();
        }
        let Some(language) = code_language(attr) else {
            return literal("::") + blankline() + nest(3, literal(body)) + blankline();
        };
        let mut head = literal(crate::concat_slices(&[".. code:: ", language]));
        if attr.has_class("numberLines") {
            let start = attr.get("startFrom");
            let start = start.map_or_else(String::new, |start| crate::concat_slices(&[" ", start]));
            head = head.above(literal(crate::concat_slices(&[
                "   :number-lines:",
                &start,
            ])));
        }
        directive(head, literal(body))
    }

    pub(super) fn indented_blocks(&mut self, blocks: &[Block], depth: usize) -> Result<Doc> {
        let body = self.blocks(blocks, depth)?;
        Ok(if matches!(blocks.first(), Some(Block::BlockQuote(_))) {
            comment() + body
        } else {
            body
        })
    }

    pub(super) fn item(&mut self, marker: String, item: &[Block], depth: usize) -> Result<Doc> {
        let body = hang(
            marker.len(),
            literal(marker),
            self.indented_blocks(item, depth)?,
        );
        let tight = item.is_empty() || ends_plain(item);
        Ok(body + if tight { cr() } else { blankline() })
    }

    fn list(&mut self, items: &[Vec<Block>], markers: Vec<String>, depth: usize) -> Result<Doc> {
        let width = markers.iter().map(String::len).max().unwrap_or(0) + 1;
        let mut docs = Vec::with_capacity(items.len());
        for (item, marker) in items.iter().zip(markers) {
            docs.push(self.item(format!("{marker:<width$}"), item, depth)?);
        }
        let items = if is_tight(items) {
            vcat(docs)
        } else {
            vsep(docs)
        };
        Ok(blankline() + items + blankline())
    }
}

fn directive(head: Doc, body: Doc) -> Doc {
    blankline() + head + blankline() + nest(3, body) + blankline()
}

fn name_field(id: &str) -> Doc {
    if id.is_empty() {
        return Doc::default();
    }
    literal(crate::concat_slices(&["   :name: ", id]))
}

fn classes(attr: &Attr) -> String {
    let classes = attr.classes.iter().map(weavon_ast::Text::as_str);
    classes
        .filter(|class| *class != "container")
        .collect::<Vec<_>>()
        .join(" ")
}

fn code_language(attr: &Attr) -> Option<&str> {
    attr.classes
        .iter()
        .map(weavon_ast::Text::as_str)
        .find(|class| {
            !weavon_ast::is_name!(
                *class,
                "numberLines" | "number-lines" | "number" | "literate"
            )
        })
}

fn is_tight(items: &[Vec<Block>]) -> bool {
    items.iter().all(|item| match item.as_slice() {
        [] | [Block::Plain(_), ..] => true,
        [Block::BulletList(items)] => is_tight(items),
        [Block::OrderedList(b)] => is_tight(&b.1),
        _ => false,
    })
}

fn ends_plain(blocks: &[Block]) -> bool {
    match blocks.last() {
        Some(Block::Plain(_)) => true,
        Some(Block::DefinitionList(items)) => {
            let last = items.last().and_then(|(_, definitions)| definitions.last());
            last.is_some_and(|blocks| ends_plain(blocks))
        }
        _ => false,
    }
}

fn figure_image(blocks: &[Block]) -> Option<&(Attr, Vec<Inline>, Target)> {
    if let [Block::Plain(ils) | Block::Para(ils)] = blocks
        && let [Inline::Image(b)] = ils.as_slice()
    {
        Some(b)
    } else {
        None
    }
}

fn takes_indent(block: &Block) -> bool {
    matches!(
        block,
        Block::BulletList(_)
            | Block::OrderedList(..)
            | Block::DefinitionList(_)
            | Block::CodeBlock(..)
            | Block::BlockQuote(_)
            | Block::Div(..)
            | Block::Table(_)
            | Block::RawBlock(..)
            | Block::Figure(..)
    )
}

fn number_marker(
    ListAttributes {
        start,
        style,
        delim,
    }: ListAttributes,
    index: usize,
) -> String {
    use ListNumberStyle::{DefaultStyle, LowerAlpha, LowerRoman, UpperAlpha, UpperRoman};
    if (start, style, delim) == (1, DefaultStyle, ListNumberDelim::DefaultDelim) {
        return "#.".into();
    }
    let index = i64::try_from(index).unwrap_or(i64::MAX);
    let number = start.saturating_add(index);
    let mut text = match style {
        LowerAlpha | UpperAlpha => {
            let letter = (start.saturating_sub(1).max(0) % 26 + index % 26) % 26;
            char::from(b'a' + letter as u8).to_string()
        }
        LowerRoman | UpperRoman if (0..4000).contains(&number) => {
            let mut n = number;
            let mut roman = String::new();
            for (value, digit) in [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ] {
                while n >= value {
                    roman.push_str(digit);
                    n -= value;
                }
            }
            roman
        }
        LowerRoman | UpperRoman => "?".to_owned(),
        _ => number.to_string(),
    };
    if matches!(style, UpperAlpha | UpperRoman) {
        text.make_ascii_uppercase();
    }
    match delim {
        ListNumberDelim::OneParen => crate::concat_slices(&[&text, ")"]),
        ListNumberDelim::TwoParens => crate::concat_slices(&["(", &text, ")"]),
        _ => crate::concat_slices(&[&text, "."]),
    }
}

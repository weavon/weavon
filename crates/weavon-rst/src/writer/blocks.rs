use crate::CrateResult as Result;
use crate::gather::Put as _;
use weavon_ast::{Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Target};
use weavon_core::shared::auto_identifier;
use weavon_core::{Extension, FormatId};
use weavon_layout::{split_edges, tape_to_doc};

use super::Writer;
use super::page::{Lead, Page};

fn is_admonition(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "attention"
            | "caution"
            | "danger"
            | "error"
            | "hint"
            | "important"
            | "note"
            | "tip"
            | "warning"
            | "admonition"
    )
}

/// The longest marker is a 64-bit number between parentheses.
const MARKER_FILL: &str = "                                ";

/// A comment that keeps a block quote out of the block before it.
fn comment(out: &mut Page) {
    out.ascii("..");
    out.blankline();
}

impl Writer<'_> {
    pub(super) fn blocks(&mut self, out: &mut Page, blocks: &[Block], depth: usize) -> Result<()> {
        self.sections(out, blocks, depth, false)
    }

    pub(super) fn sections(
        &mut self,
        out: &mut Page,
        blocks: &[Block],
        depth: usize,
        compact_headings: bool,
    ) -> Result<()> {
        self.check_limits(depth)?;
        let start = out.position();
        let mut indented = false;
        let mut section_levels = Vec::new();
        for block in blocks {
            let level = if compact_headings && let Block::Header(b) = block {
                while section_levels.last().is_some_and(|last| *last >= b.0) {
                    section_levels.pop();
                }
                section_levels.put(b.0);
                Some(section_levels.len() as i64)
            } else {
                None
            };
            let separate = indented && matches!(block, Block::BlockQuote(_));
            if separate {
                out.line_below(start);
                comment(out);
            }
            let above = out.line_below(start);
            self.block(out, block, depth + 1, level)?;
            out.wrote_since(above);
            indented = !separate && takes_indent(block);
        }
        Ok(())
    }

    #[inline(never)]
    fn block(
        &mut self,
        out: &mut Page,
        block: &Block,
        depth: usize,
        heading_level: Option<i64>,
    ) -> Result<()> {
        match block {
            Block::Plain(text) => self.inlines(out, text, depth)?,
            Block::Para(text) if text.iter().any(|i| matches!(i, Inline::LineBreak)) => {
                let lines = text.split(|i| matches!(i, Inline::LineBreak)).enumerate();
                let lines = lines.filter(|(index, line)| *index == 0 || !line.is_empty());
                self.line_block(out, &mut lines.map(|(_, line)| line), depth)?;
            }
            Block::Para(text) => {
                self.inlines(out, text, depth)?;
                out.blankline();
            }
            Block::LineBlock(lines) => {
                self.line_block(out, &mut lines.iter().map(Vec::as_slice), depth)?;
            }
            Block::Header(b) => self.header(out, b, depth, heading_level)?,
            Block::HorizontalRule => {
                out.blankline();
                out.ascii("--------------");
                out.blankline();
            }
            Block::BlockQuote(blocks) => {
                let nest = out.open_nest(3);
                self.blocks(out, blocks, depth)?;
                out.close(nest);
                out.blankline();
            }
            Block::CodeBlock(b) => self.code(out, &b.0, &b.1),
            Block::RawBlock(b) if b.0 == FormatId::Rst => out.text(&b.1),
            Block::RawBlock(b) => {
                let format = if b.0 == "tex" { "latex" } else { b.0.as_str() };
                out.blankline();
                out.parts(&[".. raw:: ", format]);
                body_text(out, &b.1);
            }
            Block::BulletList(items) => self.list(out, items, &[], depth)?,
            Block::OrderedList(b) => {
                let markers = (0..b.1.len()).map(|index| number_marker(b.0, index));
                self.list(out, &b.1, &markers.collect::<Vec<_>>(), depth)?;
            }
            Block::DefinitionList(items) => {
                out.blankline();
                for (term, definitions) in items {
                    self.definition(out, term, definitions, depth)?;
                }
                out.blankline();
            }
            Block::Div(b) => {
                let (attr, mut content) = (&b.0, b.1.as_slice());
                let name = attr.classes.first().map_or("", |class| class.as_str());
                out.blankline();
                if is_admonition(name) {
                    if let Some((Block::Div(title), rest)) = content.split_first()
                        && title.0.has_class("title")
                    {
                        content = rest;
                    }
                    out.parts(&[".. ", name, "::"]);
                } else {
                    out.ascii(".. container::");
                    out.space();
                    out.text(&classes(attr));
                }
                name_field(out, &attr.id);
                out.blankline();
                let nest = out.open_nest(3);
                self.indented_blocks(out, content, depth)?;
                out.close(nest);
                out.blankline();
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                if let Some((image, label, target)) = figure_image(blocks) {
                    out.ascii(".. figure::");
                    let nest = out.open_nest(3);
                    out.space();
                    out.text(&target.url);
                    out.close(nest);
                    self.figure_options(out, image, attr, (label, target), depth)?;
                    let caption = out.record(&mut |out| self.blocks(out, &caption.long, depth))?;
                    let caption = split_edges(tape_to_doc(&caption.tape)).1;
                    let below = out.position();
                    out.lead(Lead::Blank);
                    let nest = out.open_nest(3);
                    out.doc(&caption);
                    out.close(nest);
                    out.wrote_since(below);
                    out.blankline();
                } else {
                    out.blankline();
                    out.ascii(".. container:: float");
                    out.space();
                    out.text(&classes(attr));
                    name_field(out, &attr.id);
                    out.blankline();
                    let nest = out.open_nest(3);
                    self.blocks(out, blocks, depth)?;
                    out.close(nest);
                    out.blankline();
                }
            }
            Block::Table(table) => {
                out.blankline();
                self.table(out, table, depth)?;
                out.blankline();
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn definition(
        &mut self,
        out: &mut Page,
        term: &[Inline],
        definitions: &[Vec<Block>],
        depth: usize,
    ) -> Result<()> {
        let start = out.position();
        self.unbroken(out, &mut |out, writer| writer.inlines(out, term, depth))?;
        let above = out.line_below(start);
        let nest = out.open_nest(3);
        let body = out.position();
        let outer = out.open_nestle();
        for (index, blocks) in definitions.iter().enumerate() {
            let below = out.line_below(body);
            if index == 0 {
                self.indented_blocks(out, blocks, depth)?;
            } else {
                self.blocks(out, blocks, depth)?;
            }
            out.wrote_since(below);
        }
        out.close_nestle(body, outer);
        out.close(nest);
        out.wrote_since(above);
        if is_tight(definitions) {
            out.cr();
        } else {
            out.blankline();
        }
        Ok(())
    }

    /// Writes content without a break at a space.
    pub(super) fn unbroken(
        &mut self,
        out: &mut Page,
        write: &mut dyn FnMut(&mut Page, &mut Self) -> Result<()>,
    ) -> Result<()> {
        let outer = std::mem::replace(&mut out.nowrap, true);
        write(out, self)?;
        out.nowrap = outer;
        Ok(())
    }

    fn line_block(
        &mut self,
        out: &mut Page,
        lines: &mut dyn Iterator<Item = &[Inline]>,
        depth: usize,
    ) -> Result<()> {
        let start = out.position();
        for line in lines {
            out.line_below(start);
            out.ascii("| ");
            let nest = out.open_nest(2);
            self.inlines(out, line, depth)?;
            out.close(nest);
        }
        out.blankline();
        Ok(())
    }

    #[inline(never)]
    fn header(
        &mut self,
        out: &mut Page,
        (level, attr, text): &(i64, Attr, Vec<Inline>),
        depth: usize,
        compact_level: Option<i64>,
    ) -> Result<()> {
        if depth > 1 {
            out.ascii(".. ");
            let nest = out.open_nest(3);
            out.ascii("rubric:: ");
            self.unbroken(out, &mut |out, writer| writer.inlines(out, text, depth))?;
            for (name, value) in [
                (":name: ", &*attr.id),
                (":class: ", &attr.classes.join(" ")),
            ] {
                if !value.is_empty() {
                    out.cr();
                    out.parts(&[name, value]);
                }
            }
            out.close(nest);
            out.blankline();
            return Ok(());
        }
        let title = out.record(&mut |out| {
            self.unbroken(out, &mut |out, writer| writer.inlines(out, text, depth))
        })?;
        let mark = match compact_level.unwrap_or(*level) {
            1 => "=",
            2 => "-",
            3 => "~",
            4 => "^",
            5 => "'",
            _ => " ",
        };
        if !attr.id.is_empty() {
            let auto = auto_identifier(text, self.options.extensions);
            if attr.id != if auto.is_empty() { "section" } else { &auto } {
                out.parts(&[".. _", &attr.id, ":"]);
                out.blankline();
            }
        }
        let start = out.position();
        out.append(&title.tape);
        let above = out.line_below(start);
        out.text(&mark.repeat(title.width));
        out.wrote_since(above);
        out.recycle(title.tape);
        out.blankline();
        Ok(())
    }

    fn code(&self, out: &mut Page, attr: &Attr, body: &str) {
        if self.options.extensions.contains(Extension::LiterateHaskell)
            && attr.has_class("haskell")
            && attr.has_class("literate")
        {
            let start = out.position();
            out.lead(Lead::Prefix("> "));
            out.text(body);
            out.close(start);
            out.blankline();
            return;
        }
        if let Some(language) = code_language(attr) {
            out.blankline();
            out.parts(&[".. code:: ", language]);
            if attr.has_class("numberLines") {
                out.cr();
                out.ascii("   :number-lines:");
                if let Some(start) = attr.get("startFrom") {
                    out.parts(&[" ", start]);
                }
            }
        } else {
            out.ascii("::");
        }
        body_text(out, body);
    }

    pub(super) fn indented_blocks(
        &mut self,
        out: &mut Page,
        blocks: &[Block],
        depth: usize,
    ) -> Result<()> {
        if matches!(blocks.first(), Some(Block::BlockQuote(_))) {
            comment(out);
        }
        self.blocks(out, blocks, depth)
    }

    /// Writes an item with a marker that `spaces` fills up to the indent.
    pub(super) fn item(
        &mut self,
        out: &mut Page,
        [marker, spaces]: [&str; 2],
        item: &[Block],
        depth: usize,
    ) -> Result<()> {
        out.parts(&[marker, spaces]);
        let nest = out.open_nest(marker.len() + spaces.len());
        self.indented_blocks(out, item, depth)?;
        out.close(nest);
        if item.is_empty() || ends_plain(item) {
            out.cr();
        } else {
            out.blankline();
        }
        Ok(())
    }

    /// Writes a bullet list when `markers` is empty.
    fn list(
        &mut self,
        out: &mut Page,
        items: &[Vec<Block>],
        markers: &[String],
        depth: usize,
    ) -> Result<()> {
        let width = markers.iter().map(String::len).max().unwrap_or(1) + 1;
        let tight = is_tight(items);
        out.blankline();
        for (index, item) in items.iter().enumerate() {
            if index > 0 && tight {
                out.cr();
            } else if index > 0 {
                out.blankline();
            }
            let marker = markers.get(index).map_or("-", String::as_str);
            let fill = MARKER_FILL.get(..width - marker.len());
            self.item(out, [marker, fill.unwrap_or_default()], item, depth)?;
        }
        out.blankline();
        Ok(())
    }
}

fn body_text(out: &mut Page, text: &str) {
    out.blankline();
    let nest = out.open_nest(3);
    out.text(text);
    out.close(nest);
    out.blankline();
}

fn name_field(out: &mut Page, id: &str) {
    if !id.is_empty() {
        out.cr();
        out.parts(&["   :name: ", id]);
    }
}

fn classes(attr: &Attr) -> String {
    let mut out = String::new();
    for class in &attr.classes {
        if class != "container" {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(class);
        }
    }
    out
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

#[inline(never)]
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
            String::from(char::from(b'a' + letter as u8))
        }
        LowerRoman | UpperRoman if (0..4000).contains(&number) => {
            const VALS: [i64; 13] = [1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
            const DIGITS: &str = "m\0cm\0d\0cd\0c\0xc\0l\0xl\0x\0ix\0v\0iv\0i";
            let mut n = number;
            let mut roman = String::new();
            for (&value, digit) in VALS.iter().zip(DIGITS.split('\0')) {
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
        ListNumberDelim::OneParen => [&text, ")"].concat(),
        ListNumberDelim::TwoParens => ["(", &text, ")"].concat(),
        _ => [&text, "."].concat(),
    }
}

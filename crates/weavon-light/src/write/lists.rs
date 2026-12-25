use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Block, Inline};
use weavon_layout::sink::TapeEvent;
use weavon_layout::{Sink, Tape, doc_to_tape, strip_suffix, tape_to_doc};

use super::blocks::{ends_plain, muse_blank_before, textile_native_code};
use super::{Gap, State};
use crate::Format;

impl<'a, 'd> State<'a, 'd> {
    pub(super) fn list(
        &mut self,
        items: &'d [Vec<Block>],
        ordered: Option<weavon_ast::ListAttributes>,
        out: &mut Sink,
    ) -> Result<()> {
        use Format::*;
        self.list.push(if ordered.is_some() { "#" } else { "*" });
        let loose = match self.format {
            Haddock => !items.iter().all(|item| starts_plain(item)),
            Vimdoc => items
                .iter()
                .any(|item| matches!(item.first(), Some(Block::Para(_)))),
            _ => false,
        };
        let start = out.mark();
        let last = items.len().saturating_sub(1);
        for (index, blocks) in items.iter().enumerate() {
            let prefix = self.list_prefix(ordered, index)?;
            let gap = Gap::after(start, loose, out);
            if self.format == T2t
                && index == last
                && self.list.len() > 1
                && !t2t_ends_without_space(blocks)
            {
                // A txt2tags list in an item ends without the space of an empty item.
                gap.write(out);
                out.begin();
                self.item(blocks, &prefix, Gap::None, out)?;
                let item = out.end();
                let mut final_space = false;
                item.for_each_event(|event| {
                    final_space = matches!(event, TapeEvent::Text(text, _) if text.ends_with(' '));
                });
                if final_space
                    && let Some(item) = doc_to_tape(&strip_suffix(tape_to_doc(&item), " ").0)
                {
                    out.append(&item);
                } else {
                    out.append(&item);
                }
                out.recycle(item);
            } else if self.format == Haddock {
                gap.write(out);
                self.charge_generated(prefix.len())?;
                out.text(&prefix);
                out.open_nest(prefix.len());
                self.blocks(blocks, out)?;
                out.close();
                if !haddock_ends_plain(blocks) {
                    out.blankline();
                }
            } else {
                self.item(blocks, &prefix, gap, out)?;
            }
        }
        self.list.pop();
        Ok(())
    }

    /// Returns the marker of a list item with the spaces around the marker.
    fn list_prefix(
        &mut self,
        ordered: Option<weavon_ast::ListAttributes>,
        index: usize,
    ) -> Result<String> {
        use Format::*;
        Ok(match self.format {
            Textile => match ordered {
                Some(attr) if index == 0 && attr.start > 1 => {
                    weavon_data::wrap_i64(&self.list.concat(), attr.start, " ")
                }
                _ => weavon_data::concat2(&(self.list.concat()), " "),
            },
            Muse | Haddock | Vimdoc => {
                let pad = if self.format == Muse && self.list.len() == 1 {
                    " "
                } else {
                    ""
                };
                if let Some(attr) = ordered {
                    let n = attr.start.saturating_add(index as i64);
                    let marker = list_marker(attr, n, self.format);
                    if self.format == Haddock {
                        let gap = 4usize.saturating_sub(marker.chars().count());
                        weavon_data::concat2(&marker, &" ".repeat(gap))
                    } else {
                        weavon_data::concat3(pad, &marker, " ")
                    }
                } else if self.format == Haddock {
                    "-   ".into()
                } else {
                    weavon_data::concat2(pad, "- ")
                }
            }
            T2t => {
                let indent = 2 * (self.list.len() - 1);
                self.charge_generated(indent + 2)?;
                let marker = if ordered.is_some() { "+ " } else { "- " };
                weavon_data::concat2(&" ".repeat(indent), marker)
            }
            Opml => "- ".into(),
        })
    }

    /// Writes one item of a list that is not a Haddock list.
    fn item(&mut self, blocks: &'d [Block], prefix: &str, gap: Gap, out: &mut Sink) -> Result<()> {
        use Format::*;
        if blocks.is_empty() {
            gap.write(out);
            // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> keeps the space after the marker of an empty
            // Textile or txt2tags item.
            out.text(if matches!(self.format, Textile | T2t) {
                prefix
            } else {
                prefix.trim_end()
            });
            return Ok(());
        }
        let mut started = false;
        let mut blank_before = false;
        for (i, block) in blocks.iter().enumerate() {
            let part = if self.writes(block) {
                None
            } else {
                out.begin();
                self.block(block, out)?;
                Some(out.end())
            };
            let empty = part.as_ref().is_some_and(Tape::is_empty);
            if self.format == Vimdoc
                && empty
                && !writes_blank_line_when_empty(block)
                && (started
                    || blocks[i + 1..]
                        .first()
                        .is_some_and(|next| !matches!(next, Block::Table(_))))
            {
                continue;
            }
            let first = !std::mem::replace(&mut started, true);
            let nested = matches!(block, Block::BulletList(_) | Block::OrderedList(..));
            let rule = matches!(block, Block::HorizontalRule);
            let mut indent = None;
            if first {
                gap.write(out);
                if self.format == T2t && !nested && !rule {
                    out.text(prefix);
                    let text = match part {
                        Some(part) => self.render_tape(&part, self.budget)?,
                        None => {
                            self.rendered(self.budget, &mut |state, out| state.block(block, out))?
                        }
                    };
                    out.text(text.trim_end_matches([' ', '\n']));
                    continue;
                }
                if nested && matches!(self.format, Textile | Opml) {
                    out.text(prefix.trim_end());
                    if !empty {
                        out.cr();
                    }
                } else {
                    out.text(prefix);
                    if self.format == T2t && rule {
                        // A txt2tags rule needs a line of its own.
                        out.cr();
                    } else if !matches!(self.format, Textile | T2t) {
                        self.charge_generated(prefix.len())?;
                        indent = Some(prefix.len());
                    }
                }
            } else {
                let width = if matches!(self.format, Textile | T2t) {
                    0
                } else {
                    prefix.len()
                };
                self.charge_generated(width)?;
                indent = Some(width);
                // As between top level blocks, a Muse block follows a
                // plain block without an empty line. So does a Vimdoc
                // block other than a table, since a Vimdoc header brings
                // its own.
                let after_plain = match self.format {
                    Muse => !muse_blank_before(block) && ends_plain(blocks.at(i - 1)),
                    Vimdoc => !matches!(block, Block::Table(_)) && !blank_before,
                    _ => false,
                };
                if empty {
                    if self.format == Vimdoc && blank_before && matches!(block, Block::Table(_)) {
                        // Pandoc writes the blank line before a table without
                        // rows.
                        super::bare_table(out);
                    }
                } else if self.format == T2t && !rule
                    || after_plain
                    || nested
                        && !(matches!(self.format, Muse | Vimdoc)
                            && matches!(blocks.first(), Some(Block::Para(_))))
                {
                    out.cr();
                } else {
                    out.blankline();
                }
            }
            let blank = first && self.format == Muse && !nested && muse_blank_before(block);
            if !empty || blank {
                if let Some(indent) = indent {
                    out.open_nest(indent);
                }
                if blank {
                    out.blankline();
                }
                match &part {
                    Some(part) => out.append(part),
                    None => self.block(block, out)?,
                }
                if indent.is_some() {
                    out.close();
                }
            }
            if let Some(part) = part {
                out.recycle(part);
            }
            blank_before = vimdoc_blank_after(block, blank_before);
        }
        Ok(())
    }

    pub(super) fn definitions(
        &mut self,
        items: &'d [(Vec<Inline>, Vec<Vec<Block>>)],
        out: &mut Sink,
    ) -> Result<()> {
        let mut definitions = items.iter().flat_map(|(_, definitions)| definitions);
        let loose = match self.format {
            Format::Haddock => !definitions.all(|blocks| starts_plain(blocks)),
            Format::Vimdoc => {
                definitions.any(|blocks| matches!(blocks.first(), Some(Block::Para(_))))
            }
            _ => false,
        };
        let textile = self.format == Format::Textile;
        if textile {
            out.text("<dl>");
        }
        let start = out.mark();
        for item in items {
            let gap = if textile {
                Gap::Line
            } else {
                Gap::after(start, loose, out)
            };
            let certain = self.format != Format::Vimdoc;
            self.below(out, gap, None, certain, &mut |state, out| {
                state.definition(item, loose, out)
            })?;
        }
        if textile {
            out.cr();
            out.text("</dl>");
        }
        Ok(())
    }

    fn definition(
        &mut self,
        (term, definitions): &'d (Vec<Inline>, Vec<Vec<Block>>),
        loose: bool,
        out: &mut Sink,
    ) -> Result<()> {
        let start = out.mark();
        let mut muse_indent = 0;
        match self.format {
            Format::Textile => {
                out.text("<dt>");
                self.inlines(term, out)?;
                out.text("</dt>");
            }
            Format::T2t => {
                let indent = 2 * self.list.len();
                self.charge_generated(indent)?;
                out.text_parts(&[&" ".repeat(indent), ": **"]);
                self.inlines(term, out)?;
                out.text("**");
            }
            Format::Haddock => {
                out.text("[");
                self.inlines(term, out)?;
                out.text("]");
            }
            Format::Muse => {
                out.begin();
                out.text(" ");
                let single_line = std::mem::replace(&mut self.muse_single_line, true);
                let nowrap = std::mem::replace(&mut self.nowrap, true);
                self.inlines(term, out)?;
                self.nowrap = nowrap;
                self.muse_single_line = single_line;
                out.text(" :: ");
                let lead = out.end();
                muse_indent = tape_to_doc(&lead).offset();
                out.append(&lead);
                out.recycle(lead);
            }
            Format::Vimdoc => self.vimdoc_term(term, out)?,
            Format::Opml => self.inlines(term, out)?,
        }
        for (index, blocks) in definitions.iter().enumerate() {
            match self.format {
                Format::T2t => self.t2t_definition(blocks, out)?,
                Format::Textile => {
                    let prior = std::mem::replace(&mut self.textile_definition, true);
                    out.cr();
                    out.text("<dd>");
                    self.blocks(blocks, out)?;
                    match blocks.last() {
                        Some(Block::BlockQuote(_) | Block::CodeBlock(..)) => out.blankline(),
                        Some(Block::OrderedList(..) | Block::BulletList(_)) => out.cr(),
                        _ => {}
                    }
                    out.text("</dd>");
                    self.textile_definition = prior;
                }
                Format::Muse => {
                    self.charge_generated(muse_indent)?;
                    if index > 0 {
                        out.cr();
                        out.text_parts(&[&" ".repeat(muse_indent.saturating_sub(3)), ":: "]);
                    }
                    self.list.push("");
                    out.open_nest(muse_indent);
                    self.blocks(blocks, out)?;
                    out.close();
                    self.list.pop();
                }
                _ => {
                    self.charge_generated(4)?;
                    let gap = Gap::after(start, loose && index > 0, out);
                    self.blocks_below(blocks, gap, Some(4), out)?;
                }
            }
        }
        Ok(())
    }

    fn vimdoc_term(&mut self, term: &'d [Inline], out: &mut Sink) -> Result<()> {
        let label;
        let (label, id) = match term {
            [Inline::Code(b)] if !b.0.id.is_empty() => (b.1.as_str(), &b.0.id),
            [Inline::Span(b)] if !b.0.id.is_empty() => {
                label = self.rendered(self.budget, &mut |state, out| state.inlines(&b.1, out))?;
                (label.as_str(), &b.0.id)
            }
            _ => {
                let nowrap = std::mem::replace(&mut self.nowrap, true);
                self.inlines(term, out)?;
                self.nowrap = nowrap;
                return Ok(());
            }
        };
        self.charge_generated(self.columns)?;
        out.text(&self.vim_tag(label, id, true));
        Ok(())
    }

    fn t2t_definition(&mut self, blocks: &'d [Block], out: &mut Sink) -> Result<()> {
        let lead = 2 * self.list.len() + 2;
        for (i, block) in blocks.iter().enumerate() {
            let list = matches!(block, Block::OrderedList(..) | Block::BulletList(_));
            if i > 0 {
                let gap = if matches!(block, Block::BlockQuote(_)) {
                    Gap::Blank(1)
                } else {
                    Gap::Line
                };
                let certain = self.writes(block);
                self.below(out, gap, list.then_some(2), certain, &mut |state, out| {
                    state.block(block, out)
                })?;
                continue;
            }
            self.charge_generated(lead)?;
            out.cr();
            if list {
                out.open_nest(2);
                out.text(&" ".repeat(lead));
                self.block(block, out)?;
                out.close();
            } else {
                let text = self.rendered(self.budget, &mut |state, out| state.block(block, out))?;
                out.text(&" ".repeat(lead));
                out.text(text.trim_end_matches([' ', '\n']));
            }
        }
        Ok(())
    }

    pub(super) fn html_list(&mut self, block: &Block, out: &mut Sink) -> Result<()> {
        let mut block = block.clone();
        weavon_ast::walk::walk_inlines_mut(&mut block, |inline| {
            if let Inline::Str(text) = inline {
                *text = weavon_core::shared::text_owned(text.replace('’', "'"));
            }
        });
        weavon_ast::walk::walk_blocks_mut(&mut block, |block| {
            if let Block::CodeBlock(b) = block
                && textile_native_code(&b.1)
            {
                let (attr, code) = &**b;
                let mut raw = Sink::new(None, usize::MAX);
                self.code_block(attr, code, &mut raw);
                let raw = raw.finish().unwrap_or_default();
                *block = Block::raw_block(
                    weavon_ast::Format::new("html"),
                    weavon_core::shared::text_owned(weavon_data::concat2(&raw, "\n\n")),
                );
            }
        });
        let raw_html = self.html(&block)?;
        let mut html = String::with_capacity(raw_html.len());
        for (index, line) in raw_html.lines().enumerate() {
            if index > 0 {
                html.push('\n');
            }
            let line = line.trim_start();
            if line.starts_with("<ol ") {
                html.push_str(
                    &line
                        .replace("type=\"1\"", "style=\"list-style-type: decimal;\"")
                        .replace("type=\"i\"", "style=\"list-style-type: lower-roman;\"")
                        .replace("type=\"I\"", "style=\"list-style-type: upper-roman;\"")
                        .replace("type=\"a\"", "style=\"list-style-type: lower-alpha;\"")
                        .replace("type=\"A\"", "style=\"list-style-type: upper-alpha;\""),
                );
            } else {
                html.push_str(line);
            }
        }
        let html = html
            .replace("</ol></li>", "</ol>\n</li>")
            .replace("</ul></li>", "</ul>\n</li>");
        // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes a blank line after a nested list when another
        // block of the same item follows it.
        let lines: Vec<&str> = html.split('\n').collect();
        let mut spaced = String::with_capacity(html.len());
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                spaced.push('\n');
            }
            spaced.push_str(line);
            if matches!(*line, "</ul>" | "</ol>")
                && lines
                    .get(index + 1)
                    .is_some_and(|next| !next.is_empty() && *next != "</li>")
            {
                spaced.push('\n');
            }
        }
        out.text(&spaced);
        Ok(())
    }
}

fn list_marker(attr: weavon_ast::ListAttributes, value: i64, format: Format) -> String {
    use weavon_ast::{ListNumberDelim as Delim, ListNumberStyle as Style};
    let label = match (format, attr.style) {
        (Format::Muse | Format::Vimdoc, Style::LowerAlpha | Style::UpperAlpha)
            if (1..=26).contains(&value) =>
        {
            let first = if attr.style == Style::LowerAlpha {
                b'a'
            } else {
                b'A'
            };
            String::from(char::from(first + value as u8 - 1))
        }
        (Format::Muse | Format::Vimdoc, Style::LowerRoman | Style::UpperRoman)
            if (1..=3999).contains(&value) =>
        {
            const VALS: [i64; 13] = [1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1];
            const DIGITS: &str = "M\0CM\0D\0CD\0C\0XC\0L\0XL\0X\0IX\0V\0IV\0I";
            let mut value = value;
            let mut roman = String::new();
            for (&number, letters) in VALS.iter().zip(DIGITS.split('\0')) {
                while value >= number {
                    roman.push_str(letters);
                    value -= number;
                }
            }
            if attr.style == Style::LowerRoman {
                roman.make_ascii_lowercase();
            }
            roman
        }
        _ => weavon_data::i64_str(value),
    };
    match (format, attr.delim) {
        (Format::Muse, _) => weavon_data::concat2(&label, "."),
        (_, Delim::TwoParens) => weavon_data::concat3("(", &label, ")"),
        (_, Delim::OneParen) => weavon_data::concat2(&label, ")"),
        _ => weavon_data::concat2(&label, "."),
    }
}

/// Returns true when <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes the list as HTML and not as Textile
/// list markup. Each item of a Textile list is empty, one paragraph, one
/// list, or one paragraph and one list, and each nested list at any depth
/// must be a Textile list too.
pub(super) fn complex_list(items: &[Vec<Block>]) -> bool {
    let mut lists = vec![items];
    while let Some(items) = lists.pop() {
        for item in items {
            let nested = match item.as_slice() {
                [] | [Block::Plain(_) | Block::Para(_)] => continue,
                [list] | [Block::Plain(_) | Block::Para(_), list] => list,
                _ => return true,
            };
            match nested {
                Block::BulletList(nested) => lists.push(nested),
                Block::OrderedList(b) if !textile_list_style(b.0) => return true,
                Block::OrderedList(b) => lists.push(&b.1),
                _ => return true,
            }
        }
    }
    false
}

/// Returns true when Textile list markup can show the numbers of the
/// ordered list: decimal numbers. A start number above 1 follows the
/// markers of the first item, for example `##2`.
pub(super) fn textile_list_style(attr: weavon_ast::ListAttributes) -> bool {
    use weavon_ast::ListNumberStyle as Style;
    matches!(attr.style, Style::DefaultStyle | Style::Decimal)
}

/// Pandoc writes a Haddock list without blank lines between its items when
/// each item is empty or starts with a `Plain` block or a list.
fn starts_plain(blocks: &[Block]) -> bool {
    matches!(
        blocks.first(),
        None | Some(Block::Plain(_) | Block::BulletList(_) | Block::OrderedList(_))
    )
}

/// Pandoc puts a blank line after a Haddock list item unless the item ends
/// with a `Plain` block, or with a list whose last item ends that way.
fn haddock_ends_plain(blocks: &[Block]) -> bool {
    match blocks.last() {
        Some(Block::Plain(_)) => true,
        Some(Block::BulletList(items)) => items.last().is_some_and(|item| haddock_ends_plain(item)),
        Some(Block::OrderedList(b)) => b.1.last().is_some_and(|item| haddock_ends_plain(item)),
        Some(Block::DefinitionList(items)) => items
            .last()
            .and_then(|(_, definitions)| definitions.last())
            .is_some_and(|blocks| haddock_ends_plain(blocks)),
        _ => false,
    }
}

/// Whether it is certain that the txt2tags text of the blocks does not end in
/// a space.
fn t2t_ends_without_space(blocks: &[Block]) -> bool {
    match blocks.last() {
        Some(Block::Plain(xs) | Block::Para(xs)) => match xs.last() {
            Some(Inline::Str(text)) => !text.is_empty() && !text.ends_with([' ', '\n']),
            Some(Inline::Emph(_) | Inline::Strong(_) | Inline::Code(_)) => true,
            _ => false,
        },
        Some(Block::BulletList(items)) => items
            .last()
            .is_some_and(|item| t2t_ends_without_space(item)),
        Some(Block::OrderedList(b)) => b.1.last().is_some_and(|item| t2t_ends_without_space(item)),
        _ => false,
    }
}

fn vimdoc_blank_after(block: &Block, blank_before: bool) -> bool {
    let mut levels = vec![std::slice::from_ref(block).iter()];
    while let Some(level) = levels.last_mut() {
        let Some(block) = level.next_back() else {
            levels.pop();
            continue;
        };
        match block {
            Block::Div(b) => levels.push(b.1.iter()),
            Block::Plain(items) if items.is_empty() => {}
            Block::Plain(_) | Block::CodeBlock(..) | Block::LineBlock(_) => return false,
            Block::Figure(b) if matches!(b.1.long.last(), Some(Block::Plain(_))) => return false,
            _ => return true,
        }
    }
    blank_before
}

fn writes_blank_line_when_empty(block: &Block) -> bool {
    let mut pending = vec![block];
    while let Some(block) = pending.pop() {
        match block {
            Block::Para(_)
            | Block::BlockQuote(_)
            | Block::BulletList(_)
            | Block::OrderedList(..)
            | Block::DefinitionList(_)
            | Block::Table(_) => return true,
            Block::Div(b) => pending.extend(&b.1),
            Block::Figure(b) => pending.extend(&b.2),
            _ => {}
        }
    }
    false
}

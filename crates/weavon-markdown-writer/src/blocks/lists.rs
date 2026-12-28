use super::*;
use weavon_core::shared::text_from;

/// The kind of a list, for the separator between two adjacent lists.
#[derive(PartialEq, Eq, Clone, Copy)]
pub(super) enum ListKind {
    Bullet,
    Ordered,
    Definition,
}

pub(super) fn list_kind(block: &Block) -> Option<ListKind> {
    match block {
        Block::BulletList(_) => Some(ListKind::Bullet),
        Block::OrderedList(..) => Some(ListKind::Ordered),
        Block::DefinitionList(_) => Some(ListKind::Definition),
        _ => None,
    }
}

/// Returns `true` when every list item is empty, starts with `Plain`, or
/// consists solely of a tight nested bullet/ordered list (iteratively, stack-safe).
fn is_tight_list(items: &[Vec<Block>]) -> bool {
    let mut stack: Vec<&[Block]> = items.iter().map(Vec::as_slice).collect();
    while let Some(item) = stack.pop() {
        match item {
            [] | [Block::Plain(_), ..] => {}
            [Block::BulletList(sub)] => stack.extend(sub.iter().map(Vec::as_slice)),
            [Block::OrderedList(b)] => stack.extend(b.1.iter().map(Vec::as_slice)),
            _ => return false,
        }
    }
    true
}

fn to_roman(mut number: i64) -> Text {
    const TABLE: &[(i64, &str)] = &[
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
    ];
    let mut out = Text::default();
    match number {
        0 => return Text::default(),
        1..4000 => {}
        _ => return text_from("?"),
    }
    for &(value, digits) in TABLE {
        while number >= value {
            out.push_str(digits);
            number -= value;
        }
    }
    out
}

/// A list that starts below 1 counts its letters from `a`.
fn alpha_number(start: i64, number: i64) -> i64 {
    if start < 1 {
        number.saturating_sub(start).saturating_add(1)
    } else {
        number
    }
}

fn to_alpha(number: i64) -> Text {
    if number < 1 {
        return text_from("a");
    }
    // Pandoc counts from `z` back to `a`: 27 is `a` again.
    let index = (number - 1) % 26;
    let mut buf = [0u8; 4];
    text_from(char::from(b'a' + u8::try_from(index).unwrap_or(0)).encode_utf8(&mut buf))
}

impl W<'_> {
    fn task_marker<'b>(
        &self,
        item: &'b [Block],
    ) -> Option<(&'static str, bool, &'b [Inline], bool)> {
        if !self.has(Extension::TaskLists) {
            return None;
        }
        let (inlines, para) = match item.first()? {
            Block::Plain(inlines) => (inlines, false),
            Block::Para(inlines) => (inlines, true),
            _ => return None,
        };
        let box_text = match inlines.first()? {
            Inline::Str(s) if s == "\u{2610}" || s == "\u{274F}" => {
                if self.plain() {
                    ""
                } else {
                    "[ ]"
                }
            }
            Inline::Str(s) if s == "\u{2612}" || s == "\u{2713}" => {
                if self.plain() {
                    ""
                } else {
                    "[x]"
                }
            }
            _ => return None,
        };
        let has_space = match inlines.get(1) {
            Some(Inline::Space) => true,
            None => false,
            Some(_) => return None,
        };
        Some((box_text, has_space, inlines.get(2..).unwrap_or(&[]), para))
    }

    fn list_item(&mut self, marker: &str, width: usize, item: &[Block]) -> Result<()> {
        self.out.list_level += 1;
        self.out.text(marker);
        self.out.open_nest(width);
        self.list_item_contents(item)?;
        self.out.close();
        self.out.list_level -= 1;
        Ok(())
    }

    fn list_item_contents(&mut self, item: &[Block]) -> Result<()> {
        let Some((task, has_space, tail, para)) = self.task_marker(item) else {
            return self.write_blocks(item);
        };
        self.out.text(task);
        if has_space {
            self.out.space();
        }
        self.write_inlines_with_breaks(tail, false, true)?;
        if para
            || matches!(
                self.block_spacing(None, &item[0], item.get(1)),
                BlockSpacing::BlankAfterPlain
            )
        {
            self.out.blankline();
        } else {
            self.out.cr();
        }
        self.write_blocks(item.get(1..).unwrap_or(&[]))
    }

    fn end_item(&mut self, tight: bool, last: bool) {
        if tight && !last {
            self.out.cr();
        } else {
            self.out.blankline();
        }
    }

    fn marker_width(&self) -> usize {
        if self.variant != Variant::Markua && self.has(Extension::FourSpaceRule) {
            crate::run_length(self.opts.tab_stop).max(2)
        } else {
            2
        }
    }

    pub(crate) fn bullet(&self) -> String {
        let mark = if self.variant == Variant::Markua {
            "*"
        } else {
            "-"
        };
        weavon_ast::join_text!(mark, " ".repeat(self.marker_width() - 1))
    }

    pub(super) fn bullet_list(&mut self, items: &[Vec<Block>]) -> Result<()> {
        let tight = is_tight_list(items);
        let marker = self.bullet();
        for (index, item) in items.iter().enumerate() {
            self.list_item(&marker, marker.len(), item)?;
            self.end_item(tight, index + 1 == items.len());
        }
        if tight && items.is_empty() {
            self.out.blankline();
        }
        Ok(())
    }

    pub(super) fn ordered_list(
        &mut self,
        attrs: &ListAttributes,
        items: &[Vec<Block>],
    ) -> Result<()> {
        let tight = is_tight_list(items);
        let markua = self.variant == Variant::Markua;
        let fancy = markua || self.has(Extension::FancyLists);
        let start =
            if markua || self.has(Extension::Startnum) || self.variant == Variant::Commonmark {
                attrs.start
            } else {
                1
            };
        let tab = crate::run_length(self.opts.tab_stop);
        for (index, item) in items.iter().enumerate() {
            let number = start.saturating_add(i64::try_from(index).unwrap_or(0));
            let mut marker = self.ordered_marker(attrs, start, number, fancy);
            // A code block at the start of an item comes one space after the marker.
            let fence_first = matches!(item.first(), Some(Block::CodeBlock(..)));
            let length = marker.len();
            let full = if markua || fence_first {
                length + 1
            } else {
                tab.max(length + 1)
            };
            marker.push_str(&" ".repeat(full - length));
            let width = if !markua && self.has(Extension::FourSpaceRule) {
                tab
            } else {
                full
            };
            self.list_item(&marker, width, item)?;
            self.end_item(tight, index + 1 == items.len());
        }
        if tight && items.is_empty() {
            self.out.blankline();
        }
        Ok(())
    }

    fn ordered_marker(
        &self,
        attrs: &ListAttributes,
        start: i64,
        number: i64,
        fancy: bool,
    ) -> String {
        if !fancy {
            let delim = match attrs.delim {
                ListNumberDelim::OneParen | ListNumberDelim::TwoParens
                    if self.variant == Variant::Commonmark =>
                {
                    ")"
                }
                _ => ".",
            };
            return weavon_ast::join_text!(number, delim);
        }
        let body: Text = match attrs.style {
            ListNumberStyle::DefaultStyle | ListNumberStyle::Decimal | ListNumberStyle::Example => {
                weavon_core::shared::text_owned(number.to_string())
            }
            ListNumberStyle::LowerRoman => to_roman(number),
            ListNumberStyle::UpperRoman => to_roman(number).to_uppercase(),
            ListNumberStyle::LowerAlpha => to_alpha(alpha_number(start, number)),
            ListNumberStyle::UpperAlpha => to_alpha(alpha_number(start, number)).to_uppercase(),
        };
        match attrs.delim {
            ListNumberDelim::OneParen => weavon_ast::join_text!(body, ")"),
            ListNumberDelim::TwoParens if self.variant == Variant::Markua => {
                weavon_ast::join_text!(body, ")")
            }
            ListNumberDelim::TwoParens => weavon_ast::join_text!("(", body, ")"),
            ListNumberDelim::Period | ListNumberDelim::DefaultDelim => {
                weavon_ast::join_text!(body, ".")
            }
        }
    }

    pub(super) fn definition_list(
        &mut self,
        items: &[(Vec<Inline>, Vec<Vec<Block>>)],
    ) -> Result<()> {
        self.out.list_level += 1;
        let fallback = self.variant != Variant::Markua && !self.has(Extension::DefinitionLists);
        if !fallback {
            // Pandoc starts a definition list with a blank line, which shows
            // at the start of a quote, a list item or a note.
            self.out.blankline();
        }
        for (term, definitions) in items {
            if fallback {
                self.fallback_definitions(term, definitions)?;
            } else {
                self.definitions(term, definitions)?;
            }
        }
        self.out.list_level -= 1;
        Ok(())
    }

    fn definitions(&mut self, term: &[Inline], definitions: &[Vec<Block>]) -> Result<()> {
        self.out.nowrap = true;
        self.write_inlines(term, true)?;
        self.out.nowrap = false;
        self.out.cr();
        let tight = definitions
            .first()
            .is_some_and(|d| matches!(d.first(), Some(Block::Plain(_))));
        let width = self.marker_width();
        let mark = if self.plain() { " " } else { ":" };
        let marker = weavon_ast::join_text!(mark, " ".repeat(width - 1));
        if !tight {
            self.out.blankline();
        }
        for (index, definition) in definitions.iter().enumerate() {
            if index > 0 {
                if tight {
                    self.out.cr();
                } else {
                    self.out.blankline();
                }
            }
            self.out.text(&marker);
            self.out.open_nest(width);
            self.definition_blocks(definition)?;
            self.out.close();
        }
        // A MultiMarkdown title block shows both blank lines.
        self.out.blankline();
        self.out.blankline();
        Ok(())
    }

    /// Pandoc adds no line end after a raw block here. `weavon fmt` needs the
    /// blank lines between `Plain` blocks to read the list back.
    fn definition_blocks(&mut self, blocks: &[Block]) -> Result<()> {
        if self.round_trip {
            self.out.list_level += 1;
            self.write_blocks(blocks)?;
            self.out.list_level -= 1;
            return Ok(());
        }
        self.enter()?;
        for block in blocks {
            match block {
                Block::RawBlock(b) if self.variant != Variant::Commonmark => {
                    self.raw_block(block, &b.0, &b.1, true);
                }
                _ => self.write_block(block)?,
            }
        }
        self.leave();
        Ok(())
    }

    fn fallback_definitions(&mut self, term: &[Inline], definitions: &[Vec<Block>]) -> Result<()> {
        let term = self.tape(&mut |w| w.write_inlines(term, true))?;
        self.out.nowrap = true;
        self.out.append_before_end_breaks(&term);
        self.out.nowrap = false;
        self.out.text("  ");
        self.out.cr();
        self.enter()?;
        self.out.list_level += 1;
        let start = self.out.mark();
        for block in definitions.iter().flatten() {
            self.below(start, true, &mut |w| w.write_block(block))?;
        }
        self.out.list_level -= 1;
        self.leave();
        self.out.blankline();
        Ok(())
    }
}

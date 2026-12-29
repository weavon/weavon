use weavon_ast::{Block, Caption, Inline, Row};

use super::Renderer;
use crate::CrateResult as Result;

impl Renderer<'_> {
    pub(super) fn check_nesting(&self, blocks: &[Block]) -> Result<()> {
        if Levels(self.limit.saturating_add(1)).hold_blocks(blocks) {
            return Ok(());
        }
        Err(super::too_deep())
    }
}

pub(super) fn check_inline_nesting(inlines: &[Inline], limit: usize) -> Result<()> {
    if Levels(limit.saturating_add(1)).hold_inlines(inlines) {
        return Ok(());
    }
    Err(super::too_deep())
}

#[derive(Clone, Copy)]
struct Levels(usize);

impl Levels {
    fn hold_blocks(self, blocks: &[Block]) -> bool {
        let Some(next) = self.0.checked_sub(1).map(Self) else {
            return false;
        };
        blocks.iter().all(|block| next.hold_block(block))
    }

    fn hold_block(self, block: &Block) -> bool {
        match block {
            Block::Plain(text) | Block::Para(text) => self.hold_inlines(text),
            Block::Header(b) => self.hold_inlines(&b.2),
            Block::LineBlock(lines) => lines.iter().all(|line| self.hold_inlines(line)),
            Block::BlockQuote(blocks) => self.hold_blocks(blocks),
            Block::Div(b) => self.hold_blocks(&b.1),
            Block::BulletList(items) => self.hold_items(items),
            Block::OrderedList(b) => self.hold_items(&b.1),
            Block::DefinitionList(items) => items
                .iter()
                .all(|(term, body)| self.hold_inlines(term) && self.hold_items(body)),
            Block::Figure(b) => self.hold_caption(&b.1) && self.hold_blocks(&b.2),
            Block::Table(table) => {
                let bodies = table.bodies.iter();
                let mut parts = bodies
                    .flat_map(|body| [&body.head, &body.body])
                    .chain([&table.head.rows, &table.foot.rows]);
                self.hold_caption(&table.caption) && parts.all(|rows| self.hold_rows(rows))
            }
            Block::CodeBlock(_) | Block::RawBlock(_) | Block::HorizontalRule => true,
        }
    }

    fn hold_items(self, items: &[Vec<Block>]) -> bool {
        items.iter().all(|blocks| self.hold_blocks(blocks))
    }

    fn hold_caption(self, caption: &Caption) -> bool {
        let mut short = caption.short.iter();
        short.all(|text| self.hold_inlines(text)) && self.hold_blocks(&caption.long)
    }

    fn hold_rows(self, rows: &[Row]) -> bool {
        let mut cells = rows.iter().flat_map(|row| &row.cells);
        cells.all(|cell| self.hold_blocks(&cell.content))
    }

    fn hold_inlines(self, text: &[Inline]) -> bool {
        let Some(next) = self.0.checked_sub(1).map(Self) else {
            return false;
        };
        text.iter().all(|inline| match inline {
            Inline::Emph(text)
            | Inline::Underline(text)
            | Inline::Strong(text)
            | Inline::Strikeout(text)
            | Inline::Superscript(text)
            | Inline::Subscript(text)
            | Inline::SmallCaps(text)
            | Inline::Quoted(_, text) => next.hold_inlines(text),
            Inline::Span(b) => next.hold_inlines(&b.1),
            Inline::Link(b) | Inline::Image(b) => next.hold_inlines(&b.1),
            Inline::Cite(b) => {
                let mut notes = b.0.iter().flat_map(|cite| [&cite.prefix, &cite.suffix]);
                notes.all(|text| next.hold_inlines(text)) && next.hold_inlines(&b.1)
            }
            Inline::Note(blocks) => next.hold_blocks(blocks),
            Inline::Str(_)
            | Inline::Code(_)
            | Inline::Space
            | Inline::SoftBreak
            | Inline::LineBreak
            | Inline::Math(..)
            | Inline::RawInline(_) => true,
        })
    }
}

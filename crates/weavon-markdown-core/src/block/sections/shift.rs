use weavon_ast::{Block, Inline};

fn shift_cites_blocks(blocks: &mut [Block], shift: i64) {
    for block in blocks {
        shift_cites_block(block, shift);
    }
}

pub(super) fn shift_cites_block(block: &mut Block, shift: i64) {
    match block {
        Block::Plain(inlines) | Block::Para(inlines) => shift_cites_inlines(inlines, shift),
        Block::Header(b) => shift_cites_inlines(&mut b.2, shift),
        Block::LineBlock(lines) => {
            for line in lines {
                shift_cites_inlines(line, shift);
            }
        }
        Block::BlockQuote(blocks) => shift_cites_blocks(blocks, shift),
        Block::Div(b) => shift_cites_blocks(&mut b.1, shift),
        Block::BulletList(items) => {
            for item in items {
                shift_cites_blocks(item, shift);
            }
        }
        Block::OrderedList(b) => {
            for item in &mut b.1 {
                shift_cites_blocks(item, shift);
            }
        }
        Block::DefinitionList(items) => {
            for (term, defs) in items {
                shift_cites_inlines(term, shift);
                for def in defs {
                    shift_cites_blocks(def, shift);
                }
            }
        }
        Block::Table(table) => {
            if let Some(short) = &mut table.caption.short {
                shift_cites_inlines(short, shift);
            }
            shift_cites_blocks(&mut table.caption.long, shift);
            for row in table
                .head
                .rows
                .iter_mut()
                .chain(
                    table
                        .bodies
                        .iter_mut()
                        .flat_map(|b| b.head.iter_mut().chain(b.body.iter_mut())),
                )
                .chain(table.foot.rows.iter_mut())
            {
                for cell in &mut row.cells {
                    shift_cites_blocks(&mut cell.content, shift);
                }
            }
        }
        Block::Figure(b) => {
            if let Some(short) = &mut b.1.short {
                shift_cites_inlines(short, shift);
            }
            shift_cites_blocks(&mut b.1.long, shift);
            shift_cites_blocks(&mut b.2, shift);
        }
        Block::CodeBlock(..) | Block::RawBlock(..) | Block::HorizontalRule => {}
    }
}

fn shift_cites_inlines(inlines: &mut [Inline], shift: i64) {
    for inline in inlines {
        match inline {
            Inline::Str(_)
            | Inline::Space
            | Inline::SoftBreak
            | Inline::LineBreak
            | Inline::Code(..)
            | Inline::Math(..)
            | Inline::RawInline(..) => {}
            Inline::Cite(b) => {
                for cite in &mut b.0 {
                    cite.note_num += shift;
                    shift_cites_inlines(&mut cite.prefix, shift);
                    shift_cites_inlines(&mut cite.suffix, shift);
                }
                shift_cites_inlines(&mut b.1, shift);
            }
            Inline::Emph(inner)
            | Inline::Underline(inner)
            | Inline::Strong(inner)
            | Inline::Strikeout(inner)
            | Inline::Superscript(inner)
            | Inline::Subscript(inner)
            | Inline::SmallCaps(inner)
            | Inline::Quoted(_, inner) => shift_cites_inlines(inner, shift),
            Inline::Link(b) | Inline::Image(b) => shift_cites_inlines(&mut b.1, shift),
            Inline::Span(b) => shift_cites_inlines(&mut b.1, shift),
            Inline::Note(blocks) => shift_cites_blocks(blocks, shift),
        }
    }
}

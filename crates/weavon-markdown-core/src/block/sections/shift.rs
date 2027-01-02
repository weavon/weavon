use weavon_ast::{Block, Inline, PartMut};

pub(super) fn shift_cites_block(block: &mut Block, shift: i64) {
    block.each_part_mut(&mut |part| shift_cites(part, shift));
}

fn shift_cites(part: PartMut<'_>, shift: i64) {
    match part {
        PartMut::Inlines(text) | PartMut::ShortCaption(text) => {
            for inline in text {
                if let Inline::Cite(b) = inline {
                    for cite in &mut b.0 {
                        cite.note_num += shift;
                    }
                }
                inline.each_part_mut(&mut |part| shift_cites(part, shift));
            }
        }
        PartMut::Blocks(blocks) | PartMut::Caption(blocks) => {
            for block in blocks {
                shift_cites_block(block, shift);
            }
        }
    }
}

use weavon_ast::{Block, Inline, Part};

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
        let mut blocks = blocks.iter();
        blocks.all(|block| block.all_parts(&mut |part| next.hold_part(part)))
    }

    fn hold_part(self, part: Part<'_>) -> bool {
        match part {
            Part::Inlines(text) | Part::ShortCaption(text) => self.hold_inlines(text),
            Part::Blocks(blocks) | Part::Caption(blocks) => self.hold_blocks(blocks),
        }
    }

    fn hold_inlines(self, text: &[Inline]) -> bool {
        let Some(next) = self.0.checked_sub(1).map(Self) else {
            return false;
        };
        let mut text = text.iter();
        text.all(|inline| inline.all_parts(&mut |part| next.hold_part(part)))
    }
}

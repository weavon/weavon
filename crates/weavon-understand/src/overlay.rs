use weavon_core::Result;
use weavon_pages::{OverlayBox, OverlayKind};

use crate::ndjson::{block_locators, locator};
use crate::{BlockKind, PageUnderstanding};

impl PageUnderstanding {
    /// The boxes of the blocks for [`weavon_pages::render_overlay_svg`], in
    /// reading order from 1. Each box has the locator that
    /// [`crate::NdjsonWriter`] writes for the block of the source `source`.
    ///
    /// # Errors
    ///
    /// [`weavon_core::Error::Option`] when `source` is empty or holds a
    /// control character, because no locator can start with it. A page
    /// without blocks gives the same error.
    pub fn overlay_boxes(&self, source: &str) -> Result<Vec<OverlayBox>> {
        locator(source, self.page, None)?;
        let locators = block_locators(source, self)?;
        let mut boxes = Vec::with_capacity(self.blocks.len());
        for ((order, block), locator) in (1u32..).zip(&self.blocks).zip(locators) {
            let kind = block.source.kind;
            let mut overlay = OverlayBox::new(locator, overlay_kind(kind), block.source.bbox);
            overlay.reading_order = Some(order);
            if matches!(kind, BlockKind::BulletList | BlockKind::OrderedList) {
                overlay.label = Some("list".to_owned());
            }
            boxes.push(overlay);
        }
        Ok(boxes)
    }
}

fn overlay_kind(kind: BlockKind) -> OverlayKind {
    match kind {
        BlockKind::Heading { .. } => OverlayKind::Heading,
        BlockKind::Paragraph => OverlayKind::Paragraph,
        BlockKind::Equation => OverlayKind::Formula,
        BlockKind::BulletList | BlockKind::OrderedList => OverlayKind::ListItem,
        BlockKind::Table => OverlayKind::Table,
        BlockKind::CodeBlock => OverlayKind::Code,
        BlockKind::Figure => OverlayKind::Figure,
        BlockKind::RunningHeader => OverlayKind::Header,
        BlockKind::RunningFooter => OverlayKind::Footer,
    }
}

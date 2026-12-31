//! The measured geometry of the pages of a source file, beside the scene.
//!
//! A PDF has boxes and font names, not styles and sections. These values are in
//! [`SceneFitTable`], so [`SceneDoc`](super::SceneDoc) has only what a Word
//! document can say. [`decompile`](crate::decompile) reads the table to fill the
//! scene. The writer never sees it.

use std::collections::BTreeMap;

use super::section::{Margins, PageSize};
use crate::units::{HeadingLevel, Twips};

/// The number of a block of the body, from 0.
///
/// The count goes through the sections in order. A table comes before the blocks
/// in its cells, and the cells are in the order of the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockIx(pub u32);

/// The measured geometry of a source file, and the fit of the document to it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SceneFitTable {
    /// The size of the source pages.
    pub page_size_twips: Option<PageSize>,
    /// The margins around the text of the source pages.
    pub margins_twips: Option<Margins>,
    /// The widths of the columns of each table.
    pub column_widths_twips: BTreeMap<BlockIx, Vec<Twips>>,
    /// The level of each block that is a heading.
    pub heading_levels: BTreeMap<BlockIx, HeadingLevel>,
    /// The font of the document for each font name of the source. The names have
    /// no subset prefix, for example `Calibri-Bold` for `ABCDEF+Calibri-Bold`.
    pub font_map: BTreeMap<String, String>,
    /// The number of source pages.
    pub source_pages: u32,
    /// The number of pages after a new layout of the document.
    pub retypeset_pages: Option<u32>,
    /// The part of the lines that end at the same word as in the source, from 0
    /// to 1.
    pub line_end_match_rate: Option<f64>,
    /// The boxes of the blocks.
    pub blocks: Vec<BlockFit>,
}

/// The box of a block in the source, and after a new layout.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockFit {
    /// The block.
    pub block: BlockIx,
    /// The place in the source, for example `report.pdf#page=3`.
    pub locator: String,
    /// The box in the source.
    pub source: PageBox,
    /// The box after a new layout.
    pub retypeset: Option<PageBox>,
    /// What the document cannot show as the source does.
    pub losses: Vec<FitLoss>,
}

impl BlockFit {
    /// The largest distance between an edge of the source box and the same edge
    /// after a new layout, in points. `None` before a new layout, and when the
    /// block is on a different page or has invalid geometry.
    pub fn error_pt(&self) -> Option<f64> {
        let new = self.retypeset?;
        if new.page != self.source.page
            || new.page == 0
            || [self.source, new].iter().any(|page| {
                !page.edges.iter().all(|v| v.is_finite())
                    || !page.page_size.iter().all(|v| v.is_finite() && *v > 0.0)
            })
        {
            return None;
        }
        let mut pairs = self.source.top_left().into_iter().zip(new.top_left());
        pairs.try_fold(0.0_f64, |max, (old, new)| {
            let distance = (old - new).abs();
            distance.is_finite().then_some(max.max(distance))
        })
    }
}

/// A box on a page, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageBox {
    /// The page, from 1.
    pub page: u32,
    /// The left, first vertical, right and second vertical edges.
    pub edges: [f64; 4],
    /// Where the vertical edges are measured from.
    pub origin: CoordOrigin,
    /// The width and the height of the page.
    pub page_size: [f64; 2],
}

impl PageBox {
    /// The left, top, right and bottom edges, measured from the top left corner.
    fn top_left(&self) -> [f64; 4] {
        let [left, first, right, second] = self.edges;
        let [_, height] = self.page_size;
        let (first, second) = match self.origin {
            CoordOrigin::TopLeft => (first, second),
            CoordOrigin::BottomLeft => (height - first, height - second),
        };
        [
            left.min(right),
            first.min(second),
            left.max(right),
            first.max(second),
        ]
    }
}

/// The corner of the page that a box is measured from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoordOrigin {
    /// The top left corner. The vertical axis goes down.
    TopLeft,
    /// The bottom left corner, as in a PDF. The vertical axis goes up.
    BottomLeft,
}

/// Something that the document cannot show as the source does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FitLoss {
    /// The font is a different one.
    FontSubstituted,
    /// A box at a fixed place is now in the text.
    FloatingBoxFlattened,
    /// The text columns are not equal to those of the source.
    MultiColumnApproximated,
    /// A vector drawing is now an image.
    VectorDrawingRasterized,
    /// The columns of a table are not equal to those of the source.
    TableGridApproximated,
}

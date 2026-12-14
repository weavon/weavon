use std::error::Error;
use std::fmt;
use std::ops::Range;

use crate::page::{Page, PageItem, StructChild, StructNode};

/// A rule of [`Page::validate`] that a page breaks.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValidationError {
    /// A float of an item that is not a coordinate, for example a font
    /// size, an opacity or a dash length, is NaN or infinite.
    NonFiniteNumber {
        /// The index of the item in [`Page::items`].
        item: usize,
    },
    /// The text range of a glyph is reversed, ends after the text of its
    /// run, or starts or ends inside a character.
    GlyphTextRange {
        /// The index of the run in [`Page::items`].
        item: usize,
        /// The index of the glyph in [`crate::GlyphRun::glyphs`].
        glyph: usize,
    },
    /// The item range of a marked-content sequence is reversed or ends
    /// after the last item.
    MarkedContentRange {
        /// The index of the sequence in [`Page::marked_content`].
        span: usize,
    },
    /// A child of a structure node names a node that the page does not
    /// have.
    MissingNode {
        /// The index of the parent in [`Page::structure`].
        node: usize,
        /// The index of the child in [`StructNode::children`].
        child: usize,
    },
    /// A structure node is its own descendant.
    StructureCycle {
        /// The index in [`Page::structure`] of a node on the cycle.
        node: usize,
    },
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NonFiniteNumber { item } => {
                write!(f, "item {item} has a number that is NaN or infinite")
            }
            Self::GlyphTextRange { item, glyph } => write!(
                f,
                "glyph {glyph} of item {item} has a text range that is not whole characters of its run"
            ),
            Self::MarkedContentRange { span } => write!(
                f,
                "marked-content sequence {span} has an item range outside the items"
            ),
            Self::MissingNode { node, child } => write!(
                f,
                "child {child} of structure node {node} names a node that the page does not have"
            ),
            Self::StructureCycle { node } => {
                write!(f, "structure node {node} is its own descendant")
            }
        }
    }
}

impl Error for ValidationError {}

impl Page {
    /// Checks the rules that the field types do not enforce:
    ///
    /// - Each float of an item that is not a coordinate, for example a font
    ///   size, an opacity or a dash length, is finite.
    /// - The text range of each glyph holds whole characters of the text of
    ///   its run.
    /// - The item range of each marked-content sequence is inside
    ///   [`Page::items`].
    /// - Each [`StructChild::Node`] names a node of [`Page::structure`], and
    ///   no node is its own descendant.
    ///
    /// [`Page::encode`] and [`Page::decode`] refuse a page that breaks a
    /// rule.
    pub fn validate(&self) -> Result<(), ValidationError> {
        for (item, entry) in self.items.iter().enumerate() {
            if !numbers_are_finite(entry) {
                return Err(ValidationError::NonFiniteNumber { item });
            }
            let PageItem::GlyphRun(run) = entry else {
                continue;
            };
            for (glyph, shown) in run.glyphs.iter().enumerate() {
                if indexes(&shown.text_range)
                    .and_then(|range| run.text.get(range))
                    .is_none()
                {
                    return Err(ValidationError::GlyphTextRange { item, glyph });
                }
            }
        }
        for (span, sequence) in self.marked_content.iter().enumerate() {
            if indexes(&sequence.item_range)
                .and_then(|range| self.items.get(range))
                .is_none()
            {
                return Err(ValidationError::MarkedContentRange { span });
            }
        }
        check_tree(&self.structure)
    }
}

fn numbers_are_finite(item: &PageItem) -> bool {
    match item {
        PageItem::GlyphRun(run) => [run.font_size, run.opacity]
            .into_iter()
            .chain(run.glyphs.iter().map(|glyph| glyph.advance))
            .all(f32::is_finite),
        PageItem::Path(path) => {
            path.fill.is_none_or(|fill| fill.opacity.is_finite())
                && path.stroke.as_ref().is_none_or(|stroke| {
                    [stroke.opacity, stroke.width, stroke.dash_phase]
                        .iter()
                        .chain(&stroke.dash)
                        .all(|value| value.is_finite())
                })
        }
        PageItem::Image(_) => true,
    }
}

fn indexes(range: &Range<u32>) -> Option<Range<usize>> {
    Some(usize::try_from(range.start).ok()?..usize::try_from(range.end).ok()?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    New,
    Open,
    Done,
}

fn check_tree(structure: &[StructNode]) -> Result<(), ValidationError> {
    let mut visits = vec![Visit::New; structure.len()];
    let mut path: Vec<(usize, usize)> = Vec::new();
    for root in 0..structure.len() {
        if visits[root] != Visit::New {
            continue;
        }
        visits[root] = Visit::Open;
        path.push((root, 0));
        while let Some(top) = path.last_mut() {
            let (node, child) = *top;
            top.1 += 1;
            let Some(next) = structure[node].children.get(child) else {
                visits[node] = Visit::Done;
                path.pop();
                continue;
            };
            let StructChild::Node(index) = *next else {
                continue;
            };
            let Some(index) = usize::try_from(index)
                .ok()
                .filter(|&index| index < structure.len())
            else {
                return Err(ValidationError::MissingNode { node, child });
            };
            match visits[index] {
                Visit::Open => return Err(ValidationError::StructureCycle { node: index }),
                Visit::New => {
                    visits[index] = Visit::Open;
                    path.push((index, 0));
                }
                Visit::Done => {}
            }
        }
    }
    Ok(())
}

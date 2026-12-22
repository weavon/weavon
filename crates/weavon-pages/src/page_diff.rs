//! The geometric difference of two lists of pages.
//!
//! [`page_diff`] pairs the pages of two versions of a document. For each
//! pair it pairs the boxes, which are lines of text, paths, images and
//! annotations. The result tells which box moved, has a new size, has a new
//! text or a new style, is new, or is gone.
//!
//! A line of text is one box, also when the two files split it in different
//! runs. Items with no ink do not count.
//!
//! ```
//! use weavon_pages::page_diff::{BoxEdit, PageDiffOptions, page_diff};
//! use weavon_pages::{GlyphRun, Page, PageBoxes, PageItem, PageNumber, Rect};
//!
//! let media = Rect::new(0.0, 0.0, 612.0, 792.0).ok_or("bad media box")?;
//! let page = |top: f32| {
//!     let mut page = Page::new(PageNumber::FIRST, PageBoxes::new(media));
//!     let bbox = Rect::new(72.0, top, 300.0, top + 12.0)?;
//!     page.items.push(PageItem::GlyphRun(GlyphRun::new("Body", 10.0, "Total due", bbox)));
//!     Some(page)
//! };
//! let (old, new) = (page(60.0).ok_or("bad box")?, page(80.0).ok_or("bad box")?);
//! let diff = page_diff(&[old], &[new], &PageDiffOptions::default())?;
//! let boxes = &diff.pages[0].boxes;
//! assert_eq!(boxes[0].edits, [BoxEdit::Moved { dx: 0.0, dy: 20.0 }]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod boxes;
mod fingerprint;
mod matching;

use std::fmt;

use self::boxes::{PageBox, page_boxes};
pub use self::fingerprint::LayoutFingerprint;
use self::matching::{Effort, pair_boxes, pair_pages};
use crate::geometry::Rect;
use crate::page::{Page, PageNumber};

/// The settings of [`page_diff`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageDiffOptions {
    /// The distance in points that an edge of a box can move with no record.
    /// A negative or non-finite value counts as 0.
    pub tolerance_pt: f32,
    /// The most pages of one list.
    pub max_pages: usize,
    /// The most items and annotations of one list of pages.
    pub max_items: usize,
    /// The most comparisons of two boxes with different content, for all
    /// pages together.
    pub max_comparisons: usize,
}

impl Default for PageDiffOptions {
    fn default() -> Self {
        Self {
            tolerance_pt: 0.5,
            max_pages: 100_000,
            max_items: 5_000_000,
            max_comparisons: 200_000_000,
        }
    }
}

impl PageDiffOptions {
    /// The default caps with a tolerance.
    pub fn with_tolerance(tolerance_pt: f32) -> Self {
        Self {
            tolerance_pt,
            ..Self::default()
        }
    }
}

/// The error of [`page_diff`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageDiffError {
    /// A list of pages is above a cap of [`PageDiffOptions`].
    TooLarge {
        /// What is too large, for example `pages`.
        what: &'static str,
        /// The cap.
        limit: usize,
    },
}

impl fmt::Display for PageDiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { what, limit } => {
                write!(f, "The page comparison accepts at most {limit} {what}.")
            }
        }
    }
}

impl std::error::Error for PageDiffError {}

/// The kind of a compared box.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BoxKind {
    /// A line of text.
    Text,
    /// A vector path.
    Path,
    /// An image.
    Image,
    /// An annotation, for example a link or a form field.
    Annotation,
}

/// A difference of a box that both pages have.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BoxEdit {
    /// The box is at a new place, with the distance in points.
    Moved {
        /// The distance to the right.
        dx: f32,
        /// The distance down.
        dy: f32,
    },
    /// The box has a new size, with the change in points.
    Resized {
        /// The change of the width.
        dw: f32,
        /// The change of the height.
        dh: f32,
    },
    /// The box has a new text, a new shape, a new image or a new target.
    Content,
    /// The box has a new font, font size, color, opacity or line form. A line
    /// with more than one style and a new text has no such edit.
    Style,
}

/// A box of one page.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct BoxSide {
    /// The place on the shown page.
    pub bbox: Rect,
    /// The text of a line, the target of a link, or the value of a field.
    pub text: Option<String>,
    /// The indices in [`Page::items`], or the index in
    /// [`Page::annotations`].
    pub items: Vec<u32>,
}

/// One difference between two pages.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct BoxDiff {
    /// The kind of the box.
    pub kind: BoxKind,
    /// The box of the old page. `None` for a new box.
    pub old: Option<BoxSide>,
    /// The box of the new page. `None` for a box that is gone.
    pub new: Option<BoxSide>,
    /// The differences of a box that both pages have. The list is empty for
    /// a box of one page.
    pub edits: Vec<BoxEdit>,
}

/// One page of the comparison.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PageSide {
    /// The number of the page.
    pub number: PageNumber,
    /// The width and the height of the shown page in points.
    pub size: (f32, f32),
    /// The fingerprint of the layout.
    pub fingerprint: LayoutFingerprint,
}

/// The differences of one pair of pages.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PagePair {
    /// The old page. `None` for a new page.
    pub old: Option<PageSide>,
    /// The new page. `None` for a page that is gone.
    pub new: Option<PageSide>,
    /// The boxes that differ, from the top of the page to the bottom. The
    /// list is empty for a page of one list only.
    pub boxes: Vec<BoxDiff>,
}

impl PagePair {
    /// `true` when both lists have the page with the same size and with no
    /// box that differs.
    pub fn is_unchanged(&self) -> bool {
        match (&self.old, &self.new) {
            (Some(old), Some(new)) => self.boxes.is_empty() && old.size == new.size,
            _ => false,
        }
    }
}

/// The result of [`page_diff`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PageDiff {
    /// All pages of both lists in order, with the pages that did not change.
    pub pages: Vec<PagePair>,
    /// `false` when [`PageDiffOptions::max_comparisons`] ended the search. A
    /// changed box is then a box that is gone and a new box.
    pub complete: bool,
}

impl PageDiff {
    /// `true` when no page changed.
    pub fn is_unchanged(&self) -> bool {
        self.pages.iter().all(PagePair::is_unchanged)
    }
}

struct Prepared {
    side: PageSide,
    boxes: Vec<PageBox>,
}

impl Prepared {
    fn new(page: &Page) -> Self {
        let boxes = page_boxes(page);
        let size = page.boxes.display_size();
        Self {
            side: PageSide {
                number: page.number,
                size,
                fingerprint: LayoutFingerprint::of(&boxes, size),
            },
            boxes,
        }
    }
}

/// Compares two versions of the pages of a document.
///
/// # Errors
///
/// A list has more pages or more items than [`PageDiffOptions`] accepts.
pub fn page_diff(
    old: &[Page],
    new: &[Page],
    options: &PageDiffOptions,
) -> Result<PageDiff, PageDiffError> {
    for pages in [old, new] {
        cap("pages", pages.len(), options.max_pages)?;
        let count = |page: &Page| page.items.len() + page.annotations.len();
        cap("items", pages.iter().map(count).sum(), options.max_items)?;
    }
    let tolerance = if options.tolerance_pt.is_finite() {
        options.tolerance_pt.max(0.0)
    } else {
        0.0
    };
    let old: Vec<Prepared> = old.iter().map(Prepared::new).collect();
    let new: Vec<Prepared> = new.iter().map(Prepared::new).collect();
    let pairs = pair_pages(&old, &new);
    let mut effort = Effort::new(options.max_comparisons);
    let pages = pairs.into_iter().map(|(a, b)| {
        let (a, b) = (a.and_then(|a| old.get(a)), b.and_then(|b| new.get(b)));
        PagePair {
            old: a.map(|page| page.side.clone()),
            new: b.map(|page| page.side.clone()),
            boxes: match (a, b) {
                (Some(a), Some(b)) => pair_boxes(&a.boxes, &b.boxes, tolerance, &mut effort),
                _ => Vec::new(),
            },
        }
    });
    let pages = pages.collect();
    Ok(PageDiff {
        pages,
        complete: effort.complete,
    })
}

fn cap(what: &'static str, size: usize, limit: usize) -> Result<(), PageDiffError> {
    if size > limit {
        return Err(PageDiffError::TooLarge { what, limit });
    }
    Ok(())
}

//! Positioned pages, the P3 plane of ADR 0005.
//!
//! A [`Page`] holds glyph runs, paths and images at their place on the
//! shown page, with the annotations, the marked content and the structure
//! nodes of the page. The crate has no dependencies, and it does no system
//! access.
//!
//! # Coordinates
//!
//! Each item is in display space, in points (1/72 inch) from the top left
//! of the shown page, with y down. [`PageBoxes`] maps PDF user space, with
//! its media box, crop box and `/Rotate` value, to display space.
//!
//! # Many pages
//!
//! A [`PageArena`] keeps the [`PageSummary`] of each page in memory and at
//! most a budget of bytes of pages. It writes the other pages in the binary
//! form of [`Page::encode`] to a [`SpillStore`] that the caller gives.
//!
//! ```
//! use std::io::Cursor;
//! use weavon_pages::{GlyphRun, Page, PageArena, PageBoxes, PageItem, PageNumber, Rect};
//!
//! let media = Rect::new(0.0, 0.0, 612.0, 792.0).ok_or("bad media box")?;
//! let mut page = Page::new(PageNumber::FIRST, PageBoxes::new(media));
//! let bbox = Rect::new(72.0, 60.0, 300.0, 74.0).ok_or("bad box")?;
//! page.items.push(PageItem::GlyphRun(GlyphRun::new("Body", 12.0, "Hello", bbox)));
//!
//! let mut arena = PageArena::with_spill(64 * 1024, Cursor::new(Vec::new()));
//! let index = arena.push(page.clone())?;
//! assert_eq!(arena.summary(index).map(|summary| summary.run_count), Some(1));
//! assert_eq!(arena.get(index)?, page);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod arena;
mod boxes;
mod codec;
mod geometry;
mod page;
mod validate;

pub use arena::{PageArena, SpillStore};
pub use boxes::PageBoxes;
pub use codec::{DecodeError, EncodeError};
pub use geometry::{Point, Rect, Rotation, Transform2D};
pub use page::{
    Annotation, AnnotationKind, Color, Fill, FillRule, Glyph, GlyphRun, MarkedContentSpan, Page,
    PageImage, PageItem, PageNumber, PageSummary, PathOp, Stroke, StructChild, StructNode,
    TextRenderMode, VectorPath, WritingDirection,
};
pub use validate::ValidationError;

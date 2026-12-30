//! Resolves a PowerPoint deck to positioned slide drawings.
//!
//! A slide of a `.pptx` file leaves out what its layout and its master already
//! say. This crate takes the parts of a deck as typed values and gives a
//! [`SlideScene`] in which each drawing has its own place, colours and text
//! formats.
//!
//! - [`source`] has the input: one type for each element of the file.
//! - [`inherit`] joins a slide to its layout and its master.
//! - [`geometry`] has the lengths, the transforms of groups and the boxes.
//! - [`color`] has the themes, the colour maps and the colour transforms.
//! - [`numbering`] writes the labels of numbered paragraphs.
//! - [`scene`] has the output, [`lower`] and the canonical JSON.
//!
//! The crate has no dependencies. It does not read files or XML, and its
//! results use integers only, so they are the same on each platform.
//!
//! ```
//! use weavon_pptx_scene::geometry::{Emu, Size};
//! use weavon_pptx_scene::source::{
//!     Deck, Element, ElementKind, Layout, Master, Paragraph, Placeholder, PlaceholderKind, Run,
//!     Shape, Slide, TextBody,
//! };
//! use weavon_pptx_scene::{Limits, lower};
//!
//! let title = Element {
//!     placeholder: Some(Placeholder { kind: PlaceholderKind::Title, index: 0 }),
//!     kind: ElementKind::Shape(Box::new(Shape {
//!         text: Some(TextBody {
//!             paragraphs: vec![Paragraph {
//!                 runs: vec![Run::text("Results")],
//!                 ..Paragraph::default()
//!             }],
//!             ..TextBody::default()
//!         }),
//!         ..Shape::default()
//!     })),
//!     ..Element::default()
//! };
//! let deck = Deck {
//!     size: Some(Size::WIDESCREEN),
//!     masters: vec![Master::default()],
//!     layouts: vec![Layout::default()],
//!     slides: vec![Slide {
//!         layout: Some(0),
//!         elements: vec![title],
//!         ..Slide::default()
//!     }],
//!     ..Deck::default()
//! };
//! let lowered = lower(&deck, &Limits::default())?;
//! let shape = &lowered.scene.slides[0].shapes[0];
//! assert_eq!(shape.offset.x, Emu::saturating(609_600));
//! # Ok::<(), weavon_pptx_scene::LowerError>(())
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![warn(missing_docs)]

pub mod color;
pub mod geometry;
mod guide;
pub mod inherit;
pub mod numbering;
pub mod scene;
pub mod source;
pub mod units;

pub use scene::{
    Limits, LowerError, Lowered, Part, SlideScene, Warning, WarningKind, lower, lower_checked,
};

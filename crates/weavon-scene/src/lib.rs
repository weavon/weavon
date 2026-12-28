//! The layout model of a source document, kept beside the document tree.
//!
//! A reader of a page format (DOCX, PPTX, XLSX) fills a [`SceneDoc`] with a
//! [`SceneBuilder`]: the sections and page setup, the stories (body,
//! headers, footers, text boxes, table cells, notes and comments), the
//! paragraphs and runs with their resolved formats, the tables, the
//! drawings, the lists and the styles. The document tree stays as Pandoc
//! gives it, so `-t native`, `-t json` and Lua filters see no layout
//! property.
//!
//! [`SceneBuilder::attach`] joins a node of the reader document to its
//! source. [`SceneBuilder::finish`] takes the reader document and builds the
//! key mirror: one [`SourceNode`] for each block, term and meta value, in the
//! preorder of [`tree::nodes`], with the key of its subtree and its source.
//! The crate `weavon-align` links the filtered document to the mirror.
//!
//! # Slides and sheets
//!
//! A [`Section`] is one Word section, one slide or one sheet. A
//! [`SlideSection`] lists its shapes, which are drawings with their text in
//! stories, so the link finds the text of a slide in the same way as the text
//! of a Word text box. A slide takes its background and its fixed shapes from
//! a [`SlideLayout`] and a [`SlideMaster`]. A [`SheetSection`] holds its cells
//! in a [`SheetGrid`], and [`Attach::Sheet`] joins them to a `Table` of the
//! tree.
//!
//! # A source file never fails
//!
//! A fact of a source file is never a [`SceneError`]. The builder corrects
//! each such fact as Word draws it, and adds a named warning to
//! [`Built::warnings`]. A [`SceneError`] is a fault of the calling code, for
//! example an id of a different builder or a run range outside its
//! paragraph. The builder also charges each object to a budget of bytes
//! (`Limits.max_scene_size` in the reader).
//!
//! # Growth
//!
//! Each public enum is `#[non_exhaustive]`, and each variant with data has
//! named fields. A record with no rule across its fields is
//! `#[non_exhaustive]` with `pub` fields and a `Default` or a `new`. A type
//! with a rule has private fields and a constructor. A renderer that must
//! match an enum in full matches its frozen projection, for example
//! [`BorderStyle::basic`].

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod builder;
mod context;
mod doc;
mod ids;
mod page;
mod para;
mod preset;
mod shape;
mod sheet;
mod slide;
mod style;
mod table;
#[cfg(test)]
mod tests;
pub mod tokens;
pub mod tree;
mod units;

pub use builder::{Built, SceneBuilder, SceneError, SceneWarning};
pub use context::SceneContext;
pub use doc::{
    Attach, Content, Family, LeafSource, ParaPiece, ParaPlace, SceneDoc, SourceNode, Story,
    StoryKind,
};
pub use ids::*;
pub use page::*;
pub use para::*;
pub use preset::PrstGeom;
pub use shape::*;
pub use sheet::*;
pub use slide::*;
pub use style::*;
pub use table::*;
pub use units::*;

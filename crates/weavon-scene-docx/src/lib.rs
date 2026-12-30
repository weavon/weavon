//! Writes a laid-out document as a DOCX file. It can apply the styles of a reference file.
//!
//! This crate sits in the workspace as the DOCX emission layer for upcoming
//! PDF-to-DOCX decompilation, reference style transfer (`--like`), and
//! scene-level DOCX output.
//!
//! - [`SceneDoc`] is the document: styles, sections, lists, blocks. It has no
//!   measured boxes.
//! - [`route`] selects the writer. In the mode for Pandoc there is no way to a
//!   scene, so a scene cannot change that output.
//! - [`SceneJob::write`] gives the parts of the file. The same scene gives the same
//!   bytes.
//! - [`StyleProfile`] is the look of a reference file, for `--like`.
//! - [`decompile()`] makes a document with styles from the pages of a PDF, with the
//!   measured values of a [`SceneFitTable`].
//!
//!
//! ```
//! use weavon_scene_docx::{
//!     Block, EmitOptions, Paragraph, Role, Route, SceneDoc, Section, WriteMode, route,
//! };
//!
//! let mut scene = SceneDoc::default();
//! scene.sections.push(Section {
//!     blocks: vec![Block::Paragraph(Paragraph::text(Role::Title, "Report"))],
//!     ..Section::default()
//! });
//! let Route::Scene(job) = route(WriteMode::NativeScene, Some(&scene), false) else {
//!     unreachable!("a requested scene goes to the scene writer");
//! };
//! let package = job.write(&EmitOptions::default())?;
//! let document = package.part("word/document.xml").unwrap_or_default();
//! assert!(String::from_utf8_lossy(document).contains(r#"<w:pgSz w:w="12240" w:h="15840" w:orient="portrait"/>"#));
//! assert!(package.part("word/comments.xml").is_none());
//! # Ok::<(), weavon_scene_docx::EmitError>(())
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![warn(missing_docs)]

mod decompile;
mod like;
mod model;
pub mod units;
mod xml_emit;
mod xml_read;
mod xml_write;

pub use decompile::decompile;
pub use like::{LikeError, LikeLoss, LikeSource, StoryPart, StyleProfile};
pub use model::*;
pub use xml_emit::{EmitError, EmitOptions, Package, Part};
pub use xml_read::XmlError;

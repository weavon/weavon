//! The vertical layout rules of Microsoft Word, computed from the metrics of
//! real font files.
//!
//! - [`sfnt`] reads the metric tables of a TrueType or OpenType file.
//! - [`word_leading`] gives the height of a line, the place of its baseline
//!   and the space between two paragraphs.
//! - [`aliases`] gives the open fonts that replace each Office font.
//! - [`runs`] splits a paragraph into pieces of one font and gives the height
//!   of each wrapped line.
//!
//! All lengths are in points, except the fields of a font, which are in font
//! units.
//!
//! ```
//! use weavon_office_metrics::{Compat, LineSpacing, office_family};
//!
//! let calibri = office_family("Calibri").map(|family| family.line);
//! let line = calibri.map(|line| line.line_box(11.0, &Compat::default()));
//! let height = line.map(|line| line.spaced(LineSpacing::Multiple(1.15)).height());
//! assert_eq!(height.map(|h| (h * 100.0).round() / 100.0), Some(15.44));
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![warn(missing_docs)]

pub mod aliases;
pub mod runs;
pub mod sfnt;
pub mod word_leading;

pub use aliases::{
    Fit, OfficeFamily, Source, Substitute, line_metrics, office_family, office_line_metrics,
    visit_office_substitutes,
};
pub use runs::{
    EastAsiaHint, Run, RunFonts, RunFormat, Segment, SlotFormat, TextStyle, line_boxes, segments,
};
pub use runs::{ParagraphMark, line_boxes_with_mark};
pub use sfnt::Faces;
pub use sfnt::{FontMetrics, Hhea, Os2, SfntError};
pub use word_leading::VerticalPosition;
pub use word_leading::{Above, Compat, LineBox, LineMetrics, LineSpacing, ParagraphSpacing, Space};
pub use word_leading::{LayoutGrid, Sp};

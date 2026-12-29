//! The vertical page rules of Microsoft Word for Windows.
//!
//! - [`spacing`] gives the space between two paragraphs and the space that a
//!   paragraph keeps at the top of a page.
//! - [`lines`] says how many lines of a paragraph go on a page.
//! - [`section`] gives the body of a page between its header and its footer.
//! - [`paginate()`] puts the measured blocks of a document on pages.
//!
//! The crate does not measure text. The caller breaks each paragraph into
//! lines and gives the height of each line.
//!
//! All lengths are in points. A length that is not finite counts as zero, and
//! so does a negative one, except a negative page margin. A sum stops at
//! [`f64::MAX`].
//!
//! ```
//! use weavon_office_pagination::{Above, Compat, ParagraphSpacing, Space};
//!
//! let body = ParagraphSpacing { after: Space::Points(8.0), ..Default::default() };
//! let heading = ParagraphSpacing { before: Space::Points(12.0), ..Default::default() };
//! let gap = Above::Paragraph(body).gap(&heading, Compat::default());
//! assert_eq!(gap.total(), 12.0);
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![warn(missing_docs)]

pub mod lines;
pub mod paginate;
pub mod section;
pub mod spacing;

mod room;

pub use lines::{KeepRules, Line, LineKind, NoteSplit, Notes};
pub use paginate::{
    Block, Document, Fragment, Page, Paragraph, Row, Table, TooManyPages, paginate,
    paginate_on_grid,
};
pub use section::{Body, PageKind, PageSetup, Section, SectionStart, StoryEnds};
pub use spacing::{Above, Compat, Gap, ListId, ParagraphSpacing, Space, StyleId, WordMode};

fn length(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

pub use weavon_office_metrics::{LayoutGrid, Sp};

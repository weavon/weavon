//! A bounded TeX and e-TeX engine that builds pages.
//!
//! [`Engine`] reads TeX input, expands macros, runs assignments and builds
//! boxes, paragraphs, formulas, alignments and pages, as the TeXbook and the
//! e-TeX manual describe. [`Engine::next_page`] gives each [`Page`] that the
//! program ships, with the position of each character and each rule. The sizes
//! and the positions are the same as those of `etex`.
//!
//! - A macro compiles to a match program and a replacement program of 32-bit
//!   words. A call puts the replacement program on the input stack and copies
//!   no token of it.
//! - One table holds the names and the operation codes of all primitives.
//! - Each step pays from one budget of [`Limits::steps`], so each run ends.
//!   Each box, list and page counts for [`Limits::live_bytes`].
//! - Files and font metrics (TFM) come from the [`Host`](weavon_core::Host)
//!   only. The files that a program writes stay in memory.
//! - [`Engine::save_format`] keeps the state after a program such as
//!   `latex.ltx`, and [`Engine::load_format`] continues from this state. A
//!   load checks the version, the digest and each value of the format.
//! - The driver `packs/latex/pgfsys-weavon.def` writes the pictures of PGF and
//!   TikZ as specials. The engine reads them and gives each path as a
//!   [`Drawing`], with a [`Matrix`], a clip and a [`Shading`] where the picture
//!   has one. The `color` specials of dvips set the [`Ink`] of the text.
//! - The packages in `packs/latex/shims` replace LaTeX packages that have only
//!   a licence of the GPL. Their CJK text is a [`Graphic::Character`].
//! - The commands of pdfTeX that work without a PDF file are available, for
//!   example `\pdfprotrudechars`, `\letterspacefont`, `\pdfmatch` and
//!   `\pdfsavepos`. The commands `\pdffontexpand` and `\pdfadjustspacing` and
//!   the codes of the space between words are correct input, but no line
//!   changes.
//! - A program that sets `\pdfoutput` to 1 before its first page selects the
//!   PDF mode of pdfTeX. Then the commands for pictures, forms, literals, color
//!   stacks, matrices, links, destinations, annotations, outlines and objects
//!   have the same results as in `pdftex`. In the DVI mode, a command that only
//!   writes a PDF file, for example `\pdfximage`, stops the run with
//!   [`Halt::PdfMode`], as in pdfTeX.
//! - [`Engine::display_pages`] gives each page as a [`DisplayPage`] for a
//!   painter. The page has a [`TextRun`] for the glyphs with one font on one
//!   baseline, an [`Image`] for each picture and a [`Form`] for each part that
//!   the program uses again. It also has a [`Link`], a [`Destination`] and an
//!   [`Annotation`] for the commands of pdfTeX. The operators of a
//!   `\pdfliteral` become a typed [`Drawing`] when the engine knows them.
//! - In the DVI mode, the display pages have the links, the pictures and the
//!   transformations of the specials of hyperref, breakurl, HyperTeX, graphics,
//!   dvips and dvipdfmx. A special that the engine does not know stays a
//!   [`DisplayItem::Special`].
//! - [`Engine::document`] gives the parts of a PDF file that belong to no page,
//!   for example the outlines, the information dictionary and the objects.
//! - [`Encoding::Utf8`] makes each character one token. The LaTeX kernel reads
//!   UTF-8 text as bytes and thus needs [`Encoding::Bytes`].
//!
//! ```
//! use weavon_core::PureHost;
//! use weavon_tex::{Config, Engine, Graphic, Item, Point, Scaled};
//!
//! let mut host = PureHost::default();
//! let mut engine = Engine::new(&mut host, Config::default())?;
//! engine.push_text(
//!     "example",
//!     r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6
//!       \def\bar#1.{\vrule width #1pt height 5pt}
//!       \shipout\hbox{\kern 1pt\bar 2.}\end",
//! )?;
//! let page = engine.next_page()?.expect("the program ships one page");
//! assert_eq!(
//!     page.items(),
//!     [Item::Graphic(Graphic::Rule {
//!         at: Point { x: Scaled(1 << 16), y: Scaled(5 << 16) },
//!         width: Scaled(2 << 16),
//!         height: Scaled(5 << 16),
//!     })]
//! );
//! assert!(engine.next_page()?.is_none());
//! # Ok::<(), weavon_tex::Halt>(())
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod align;
mod assign;
mod boxes;
mod budget;
mod canvas;
mod color;
mod command;
mod conditional;
mod display;
mod display_list;
mod drawing;
mod engine;
mod error;
mod execute;
mod expand;
mod expr;
mod files;
mod fonts;
mod format;
mod formula;
mod hyphen;
mod lines;
mod list;
mod macros;
mod matching;
mod math;
mod mlist;
mod mouth;
mod node;
mod pack;
mod page;
mod paragraph;
mod pdf;
mod postscript;
mod primitives;
mod protrusion;
mod scaled;
mod scan;
mod ship;
mod show;
mod special;
mod store;
mod stored;
#[cfg(test)]
mod termination;
mod text;
mod tfm;
mod token;
mod values;
mod word;

pub use budget::Limits;
pub use display_list::{
    Annotation, Area, Destination, DisplayItem, DisplayPage, DisplayPages, Form, Link, PlacedGlyph,
    TextRun, View,
};
pub use drawing::{
    Color, Dash, Drawing, Fill, FillRule, Gradient, Graphic, Ink, LineCap, LineJoin, Matrix, Paint,
    Segment, Shading, Stroke, Tiles,
};
pub use engine::{Config, Engine};
pub use error::{Diagnostic, Halt, Limit, Problem};
pub use fonts::FontInfo;
pub use format::FormatError;
pub use list::Mode;
pub use mouth::Encoding;
pub use pack::{BadBox, BoxFault};
pub use pdf::{Anchor, Document, Image, ImageKind, Outline, PdfObject};
pub use scaled::Scaled;
pub use ship::{Item, Page, Point};
pub use special::{Border, BorderLine, Paper, Place, Target};

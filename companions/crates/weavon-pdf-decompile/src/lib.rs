#![no_std]
#![forbid(unsafe_code)]
//! Recover editable blocks from PDF paint. Coordinates use thousandths of a
//! point, relative to the top left of each unrotated page.

extern crate alloc;
use alloc::{string::String, vec::Vec};
use weavon_base::hash::Sha256;
pub use weavon_base::{BudgetError, Fuel, hash::Digest32};

mod direction;
mod pdf;
mod unicode;
pub use pdf::extract_pdf;
/// The bounded object reader used for PDF inventory and page extraction.
pub mod cos {
    pub use crate::pdf::syntax::{Object, Objects, Value};
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Budget(BudgetError),
    Malformed(&'static str),
    Unsupported(&'static str),
    Limit,
    Coverage,
    NoFeasibleLayout,
}

impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}

pub type Result<T> = core::result::Result<T, Error>;
pub const fn default_fuel() -> Fuel {
    Fuel::new(536_870_912, 800_000_000, 96)
}

fn charge(f: &mut Fuel, count: usize, bytes: usize, steps: usize) -> Result<()> {
    f.step(count.checked_mul(steps).ok_or(Error::Limit)?)?;
    f.reserve(count.checked_mul(bytes).ok_or(Error::Limit)?)?;
    Ok(())
}

fn nested<T>(f: &mut Fuel, work: impl FnOnce(&mut Fuel) -> Result<T>) -> Result<T> {
    if f.depth() >= 64 {
        return Err(Error::Limit);
    }
    f.enter()?;
    let result = work(f);
    f.leave()?;
    result
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }
    pub fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }
    fn union(self, b: Self) -> Self {
        let x = self.x.min(b.x);
        let y = self.y.min(b.y);
        Self {
            x,
            y,
            w: self.right().max(b.right()) - x,
            h: self.bottom().max(b.bottom()) - y,
        }
    }
    /// The common area, when it is more than a line.
    fn intersect(self, b: Self) -> Option<Self> {
        let (x, y) = (self.x.max(b.x), self.y.max(b.y));
        let (w, h) = (
            self.right().min(b.right()) - x,
            self.bottom().min(b.bottom()) - y,
        );
        (w > 0 && h > 0).then_some(Self { x, y, w, h })
    }
    fn valid(self) -> bool {
        [self.x, self.y, self.w, self.h]
            .into_iter()
            .all(|n| n.unsigned_abs() <= 40_000_000)
            && self.w >= 0
            && self.h >= 0
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Run {
    pub text: String,
    pub font: String,
    pub size: i32,
    pub baseline: i32,
    pub rotated: bool,
    pub advances: Vec<i32>,
    /// The page may show this text differently, for example under a tint,
    /// a partial clip or a layer that a reader can switch.
    pub unproven: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Paint {
    Text(Run),
    Rule,
    Path,
    Clip,
    Image {
        width: u32,
        height: u32,
        data: Vec<u8>,
    },
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Atom {
    pub clip: Option<usize>,
    pub bounds: Rect,
    pub paint: Paint,
}
impl Run {
    /// Narrow a box to the characters between the outer spaces.
    fn ink(&self, bounds: Rect) -> Rect {
        let blank = |c: &char| c.is_whitespace();
        let start = self.text.chars().take_while(blank).count();
        if self.rotated || start == self.advances.len() {
            return bounds;
        }
        let end = self.advances.len() - self.text.chars().rev().take_while(blank).count();
        let width = |part: &[i32]| part.iter().fold(0i32, |a, &b| a.saturating_add(b));
        let (left, right) = (width(&self.advances[..start]), width(&self.advances[end..]));
        let w = bounds.w.saturating_sub(left.saturating_add(right)).max(1);
        Rect {
            x: bounds.x.saturating_add(left),
            w,
            ..bounds
        }
    }
}
impl Atom {
    pub fn run(&self) -> Option<&Run> {
        if let Paint::Text(r) = &self.paint {
            Some(r)
        } else {
            None
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Page {
    pub width: i32,
    pub height: i32,
    pub atoms: Vec<Atom>,
    /// Text that the file holds and the page does not show.
    pub unpainted: Vec<Atom>,
}

/// A borrowed paint inventory in page and paint order. Indices start at zero.
pub trait PagePaintPort {
    fn pages(&self) -> &[Page];
}
impl PagePaintPort for [Page] {
    fn pages(&self) -> &[Page] {
        self
    }
}
impl PagePaintPort for Vec<Page> {
    fn pages(&self) -> &[Page] {
        self
    }
}
#[derive(Clone, Debug)]
pub struct Pdf {
    pub digest: Digest32,
    pub pages: Vec<Page>,
}
impl PagePaintPort for Pdf {
    fn pages(&self) -> &[Page] {
        &self.pages
    }
}

mod chrome;
mod join;
mod lines;
mod markdown;
mod order;
mod roles;
mod structure;
mod tables;
mod witness;
pub use structure::{decompile_pdf, recover};
pub use witness::Meaning;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
    pub row_span: usize,
    pub col_span: usize,
    pub text: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub cells: Vec<Cell>,
    pub rows: usize,
    pub columns: usize,
    pub header_rows: usize,
    pub decimal_columns: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Paragraph,
    Heading(u8),
    Caption,
    Image {
        digest: Digest32,
    },
    Header,
    Footer,
    Folio,
    Item {
        marker: String,
        depth: usize,
        ordered: bool,
    },
    Footnote {
        marker: String,
        anchor: usize,
    },
    /// `bar` is the byte offset of the denominator when the whole block is one
    /// fraction.
    Equation {
        bar: Option<usize>,
    },
    Code,
    Quote,
    Sidenote,
    Table(Table),
}
impl Kind {
    pub fn chrome(&self) -> bool {
        matches!(self, Self::Header | Self::Footer | Self::Folio)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineKind {
    Note(String),
    Math,
    Superscript,
    Subscript,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inline {
    pub range: core::ops::Range<usize>,
    pub kind: InlineKind,
}
/// How the characters of an atom reached the text of its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trace {
    Kept,
    /// A line-end hyphen was dropped after the range.
    Hyphen(char),
    /// The page paints the text of atom `of` a second time at the same place.
    Overprint {
        of: usize,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceSpan {
    pub atom: usize,
    pub range: core::ops::Range<usize>,
    pub trace: Trace,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub page: usize,
    pub column: usize,
    pub kind: Kind,
    pub bounds: Rect,
    pub size: i32,
    pub font: String,
    pub text: String,
    pub inlines: Vec<Inline>,
    pub sources: Vec<SourceSpan>,
    pub advances: Vec<i32>,
    pub breaks: Vec<usize>,
    pub measure: i32,
    /// The paint supports another kind or another block boundary equally well.
    pub ambiguous_role: bool,
    /// The paint does not prove every character, for example a line-end hyphen.
    pub ambiguous_text: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveredDoc {
    pub pages: Vec<(i32, i32)>,
    pub blocks: Vec<Block>,
    pub columns: usize,
    pub ambiguous_order: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    pub input: usize,
    pub retained: usize,
    pub discretionary: usize,
    pub overprinted: usize,
    pub inferred_spaces: usize,
}

mod layout;
pub use layout::{Layout, Line, Width};

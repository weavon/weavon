use std::cell::Cell;
use std::fmt;

/// Bounds on the work of one inspection.
///
/// A file that needs more gives [`InspectError::OverLimit`] when its structure is over a limit,
/// and a gap in the facts when one page or one image is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Bytes that all compressed streams of the file can expand to.
    pub expanded_bytes: usize,
    /// Objects, XML elements and drawing operators.
    pub items: usize,
    /// Nesting of objects, XML elements, form XObjects and styles. The parser also limits
    /// XML and page trees to 128 levels, and styles and PDF forms to 64 levels.
    pub depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            expanded_bytes: 256 << 20,
            items: 10_000_000,
            depth: 128,
        }
    }
}

/// The reason that a file has no facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InspectError {
    /// The bytes are not a PDF, a DOCX, a TIFF, a PNG, a JPEG or an EPS file.
    UnknownFormat,
    /// The structure of the file is damaged. The text names the damaged part.
    Damaged(&'static str),
    /// The file is over the limit that the text names.
    OverLimit(&'static str),
}

impl fmt::Display for InspectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownFormat => {
                f.write_str("the file is not a PDF, a DOCX, a TIFF, a PNG, a JPEG or an EPS file")
            }
            Self::Damaged(part) => write!(f, "the file is damaged: {part}"),
            Self::OverLimit(limit) => write!(f, "the file is over the limit on {limit}"),
        }
    }
}

impl std::error::Error for InspectError {}

/// What is left of the limits.
#[derive(Debug)]
pub(crate) struct Budget {
    expanded: Cell<usize>,
    items: Cell<usize>,
    scanned: Cell<usize>,
    pub(crate) depth: usize,
}

impl Budget {
    pub(crate) fn new(limits: Limits) -> Self {
        Self {
            expanded: Cell::new(limits.expanded_bytes),
            items: Cell::new(limits.items),
            depth: limits.depth,
            scanned: Cell::new(limits.expanded_bytes.saturating_mul(4)),
        }
    }

    pub(crate) fn expandable(&self) -> usize {
        self.expanded.get()
    }

    pub(crate) fn expand(&self, bytes: usize) -> Result<(), InspectError> {
        spend(&self.expanded, bytes, "expanded bytes")
    }

    pub(crate) fn item(&self) -> Result<(), InspectError> {
        spend(&self.items, 1, "items")
    }

    /// Pays for a search through `bytes` bytes, so that many damaged streams cannot make the
    /// reader search the same file again and again.
    pub(crate) fn scan(&self, bytes: usize) -> Result<(), InspectError> {
        spend(&self.scanned, bytes, "searched bytes")
    }
}

fn spend(left: &Cell<usize>, amount: usize, limit: &'static str) -> Result<(), InspectError> {
    let rest = left
        .get()
        .checked_sub(amount)
        .ok_or(InspectError::OverLimit(limit))?;
    left.set(rest);
    Ok(())
}

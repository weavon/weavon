use std::fmt;
use std::io;

use weavon_core::Diagnostic;

/// The kind of a [`CosError`]. A caller decides what to do from the kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CosErrorKind {
    /// The byte source failed to read.
    Io,
    /// The bytes break the syntax of ISO 32000-1, or a value has the wrong
    /// type.
    Malformed,
    /// The input reached a value of [`CosLimits`](crate::CosLimits).
    Limit,
    /// The file is encrypted. The crate reads no encrypted file.
    Encrypted,
    /// A chain of references, of `/Prev` offsets or of page tree nodes
    /// comes back to an earlier item.
    Cycle,
    /// The document has no object with the number and the generation.
    NotFound,
    /// A stream uses a filter that the crate does not decode.
    UnsupportedFilter,
    /// The incremental writer read its output again and found a
    /// difference from the requested change.
    VerifyFailed,
    /// The source bytes have a different SHA-256 than the expected digest.
    StaleRevision,
}

/// An error of the reader or of the writer.
///
/// The error is opaque. [`CosError::kind`] gives the kind, and
/// [`CosError::code`] gives the stable diagnostic code of
/// `docs/adr/0011-errors.md`.
pub struct CosError(Box<Inner>);

struct Inner {
    kind: CosErrorKind,
    message: String,
    offset: Option<u64>,
    source: Option<io::Error>,
}

impl CosError {
    pub(crate) fn new(kind: CosErrorKind, message: impl Into<String>) -> Self {
        CosError(Box::new(Inner {
            kind,
            message: message.into(),
            offset: None,
            source: None,
        }))
    }

    pub(crate) fn malformed(message: impl Into<String>) -> Self {
        CosError::new(CosErrorKind::Malformed, message)
    }

    pub(crate) fn limit(message: impl Into<String>) -> Self {
        CosError::new(CosErrorKind::Limit, message)
    }

    pub(crate) fn cycle(message: impl Into<String>) -> Self {
        CosError::new(CosErrorKind::Cycle, message)
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        CosError::new(CosErrorKind::NotFound, message)
    }

    pub(crate) fn verify(message: impl Into<String>) -> Self {
        CosError::new(CosErrorKind::VerifyFailed, message)
    }

    pub(crate) fn at(mut self, offset: u64) -> Self {
        self.0.offset.get_or_insert(offset);
        self
    }

    /// Returns the kind.
    pub fn kind(&self) -> CosErrorKind {
        self.0.kind
    }

    /// Returns the byte offset in the source where the problem is, when it
    /// is known.
    pub fn offset(&self) -> Option<u64> {
        self.0.offset
    }

    /// Returns the stable diagnostic code. A code keeps its text in each
    /// release.
    pub fn code(&self) -> &'static str {
        match self.0.kind {
            CosErrorKind::Io => "E_IO",
            CosErrorKind::Malformed => "E_PDF_MALFORMED",
            CosErrorKind::Limit => "E_PDF_LIMIT",
            CosErrorKind::Encrypted => "E_PDF_ENCRYPTED",
            CosErrorKind::Cycle => "E_PDF_CYCLE",
            CosErrorKind::NotFound => "E_PDF_OBJECT_NOT_FOUND",
            CosErrorKind::UnsupportedFilter => "E_PDF_UNSUPPORTED_FILTER",
            CosErrorKind::VerifyFailed => "E_PDF_VERIFY_FAILED",
            CosErrorKind::StaleRevision => "E_ADDRESS_STALE",
        }
    }

    /// Returns the error diagnostic of `docs/adr/0011-errors.md`.
    pub fn to_diagnostic(&self) -> Diagnostic {
        Diagnostic::error(self.code(), self.to_string())
    }
}

impl fmt::Display for CosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)?;
        if let Some(offset) = self.0.offset {
            write!(f, " (at byte {offset})")?;
        }
        Ok(())
    }
}

impl fmt::Debug for CosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CosError")
            .field("kind", &self.0.kind)
            .field("message", &self.0.message)
            .field("offset", &self.0.offset)
            .finish()
    }
}

impl std::error::Error for CosError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.0
            .source
            .as_ref()
            .map(|error| error as &(dyn std::error::Error + 'static))
    }
}

impl From<io::Error> for CosError {
    fn from(error: io::Error) -> Self {
        let kind = match error.kind() {
            io::ErrorKind::QuotaExceeded => CosErrorKind::Limit,
            io::ErrorKind::UnexpectedEof => CosErrorKind::Malformed,
            _ => CosErrorKind::Io,
        };
        let message = match kind {
            CosErrorKind::Limit => "the reads of the source reached max_read_bytes".to_owned(),
            CosErrorKind::Malformed => "the file ends in the middle of an object".to_owned(),
            _ => format!("the source failed to read. {error}"),
        };
        let mut cos = CosError::new(kind, message);
        cos.0.source = Some(error);
        cos
    }
}

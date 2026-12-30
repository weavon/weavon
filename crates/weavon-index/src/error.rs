use std::fmt;
use std::io;

/// An error of the index.
#[derive(Debug)]
#[non_exhaustive]
pub enum IndexError {
    /// A read or a write of the file system failed.
    Io(io::Error),
    /// The file does not start with the magic number of an index.
    NotAnIndex,
    /// The file has a format version that this crate cannot read.
    UnsupportedVersion(u16),
    /// The file sets flags that this crate does not know.
    UnsupportedFlags(u16),
    /// The CRC-32 checksum of the file does not match its content.
    ChecksumMismatch,
    /// A section of the file has a value that is not valid.
    Corrupt {
        /// The section, for example `postings`.
        section: &'static str,
        /// What is wrong.
        reason: &'static str,
    },
    /// The index was made with a different CJK segmenter.
    SegmenterMismatch {
        /// The label of the segmenter of the index.
        index: String,
        /// The label of the segmenter that the caller gave.
        given: String,
    },
    /// A value is larger than its limit in [`IndexLimits`](crate::IndexLimits).
    LimitExceeded {
        /// The name of the limit, for example `max_documents`.
        limit: &'static str,
        /// The value.
        value: u64,
        /// The limit.
        max: u64,
    },
    /// The cancel token of the [`Interrupt`](crate::Interrupt) is set.
    Cancelled,
    /// The deadline of the [`Interrupt`](crate::Interrupt) passed.
    Timeout,
    /// A document path is not a relative path with `/` between its parts.
    InvalidPath(String),
    /// A block locator is empty, too long, or holds `#` or a control character.
    InvalidLocator(String),
    /// A line of a CJK word list is not valid.
    InvalidDictionary {
        /// The line number, from 1.
        line: usize,
        /// What is wrong.
        reason: &'static str,
    },
    /// A [`Corpus`](crate::Corpus) could not read or extract a document.
    Source {
        /// The path of the document.
        path: String,
        /// The message of the corpus.
        message: String,
    },
    /// A [`Corpus`](crate::Corpus) listed the same path two times.
    DuplicatePath(String),
    /// The source span of a block ends before it starts.
    InvalidSourceSpan {
        /// The start of the span.
        start: u64,
        /// The end of the span.
        end: u64,
    },
    /// The index was made with a different
    /// [`IndexLimits::max_token_bytes`](crate::IndexLimits::max_token_bytes).
    TokenLimitMismatch {
        /// The token limit of the index.
        index: u32,
        /// The token limit that the caller gave.
        given: u32,
    },
    /// A JSON Schema for [`Schema`](crate::Schema) is not valid JSON or uses
    /// a form that the extraction cannot follow.
    InvalidSchema {
        /// The JSON Pointer of the schema part, as in `/properties/total`.
        pointer: String,
        /// What is wrong.
        reason: String,
    },
    /// A ranking parameter of a [`Bm25Params`](crate::Bm25Params) is out of range.
    InvalidParameter {
        /// The name of the parameter, for example `body_weight`.
        name: &'static str,
        /// The value.
        value: f32,
    },
}

#[inline(never)]
fn write_parts(f: &mut fmt::Formatter<'_>, parts: &[&str]) -> fmt::Result {
    for part in parts {
        f.write_str(part)?;
    }
    Ok(())
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IndexError::Io(error) => {
                f.write_str("The index file could not be read or written (")?;
                fmt::Display::fmt(error, f)?;
                f.write_str(").")
            }
            IndexError::NotAnIndex => f.write_str("The file is not a Weavon index."),
            IndexError::UnsupportedVersion(version) => write_parts(
                f,
                &[
                    "The index has format version ",
                    &weavon_data::u64_str(u64::from(*version)),
                    ", and this build reads version ",
                    &weavon_data::u64_str(u64::from(crate::codec::VERSION)),
                    ".",
                ],
            ),
            IndexError::UnsupportedFlags(flags) => {
                let mut hex = String::with_capacity(4);
                weavon_data::push_hex(&mut hex, u64::from(*flags), 4, false);
                write_parts(f, &["The index sets the unknown flags 0x", &hex, "."])
            }
            IndexError::ChecksumMismatch => {
                f.write_str("The index checksum does not match, so the file is damaged.")
            }
            IndexError::Corrupt { section, reason } => write_parts(
                f,
                &[
                    "The ",
                    section,
                    " section of the index is damaged (",
                    reason,
                    ").",
                ],
            ),
            IndexError::SegmenterMismatch { index, given } => write_parts(
                f,
                &[
                    "The index uses the CJK segmenter ",
                    index,
                    ", not ",
                    given,
                    ". Rebuild the index to change it.",
                ],
            ),
            IndexError::LimitExceeded { limit, value, max } => write_parts(
                f,
                &[
                    "The value ",
                    &weavon_data::u64_str(*value),
                    " is more than the limit ",
                    limit,
                    " of ",
                    &weavon_data::u64_str(*max),
                    ".",
                ],
            ),
            IndexError::Cancelled => f.write_str("The index operation was cancelled."),
            IndexError::Timeout => f.write_str("The index operation passed its deadline."),
            IndexError::InvalidPath(path) => {
                let mut quoted = String::new();
                weavon_data::push_debug_str(&mut quoted, path);
                write_parts(f, &[&quoted, " is not a valid document path."])
            }
            IndexError::InvalidLocator(locator) => {
                let mut quoted = String::new();
                weavon_data::push_debug_str(&mut quoted, locator);
                write_parts(f, &[&quoted, " is not a valid block locator."])
            }
            IndexError::InvalidDictionary { line, reason } => write_parts(
                f,
                &[
                    "Line ",
                    &weavon_data::u64_str(*line as u64),
                    " of the CJK word list is not valid (",
                    reason,
                    ").",
                ],
            ),
            IndexError::Source { path, message } => write_parts(
                f,
                &["The corpus could not read ", path, " (", message, ")."],
            ),
            IndexError::DuplicatePath(path) => {
                write_parts(f, &["The corpus lists ", path, " two times."])
            }
            IndexError::InvalidSourceSpan { start, end } => write_parts(
                f,
                &[
                    "The source span ",
                    &weavon_data::u64_str(*start),
                    "..",
                    &weavon_data::u64_str(*end),
                    " of a block ends before it starts.",
                ],
            ),
            IndexError::TokenLimitMismatch { index, given } => write_parts(
                f,
                &[
                    "The index uses a token limit of ",
                    &weavon_data::u64_str(u64::from(*index)),
                    " bytes, not ",
                    &weavon_data::u64_str(u64::from(*given)),
                    ". Rebuild the index to change it.",
                ],
            ),
            IndexError::InvalidSchema { pointer, reason } => {
                let mut quoted = String::new();
                weavon_data::push_debug_str(&mut quoted, pointer);
                write_parts(
                    f,
                    &["The schema at ", &quoted, " is not valid (", reason, ")."],
                )
            }
            IndexError::InvalidParameter { name, value } => {
                write_parts(f, &["The ranking parameter ", name, " is out of range ("])?;
                fmt::Display::fmt(value, f)?;
                f.write_str(").")
            }
        }
    }
}

impl std::error::Error for IndexError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            IndexError::Io(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct BoxedError(Box<IndexError>);

pub(crate) type Result<T, E = BoxedError> = std::result::Result<T, E>;

impl From<IndexError> for BoxedError {
    #[cold]
    #[inline(never)]
    fn from(error: IndexError) -> Self {
        BoxedError(Box::new(error))
    }
}

impl From<BoxedError> for IndexError {
    #[cold]
    #[inline(never)]
    fn from(error: BoxedError) -> Self {
        *error.0
    }
}

impl From<io::Error> for BoxedError {
    fn from(error: io::Error) -> Self {
        IndexError::from(error).into()
    }
}

impl From<io::Error> for IndexError {
    fn from(error: io::Error) -> Self {
        IndexError::Io(error)
    }
}

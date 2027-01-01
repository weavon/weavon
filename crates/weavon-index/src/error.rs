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

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let dbg_str = |s: &str| {
            let mut out = String::new();
            weavon_data::push_debug_str(&mut out, s);
            out
        };
        let out = match self {
            IndexError::Io(error) => crate::fmt_msg(46, &[&error.to_string()]),
            IndexError::NotAnIndex => return f.write_str(crate::cold_msg(47)),
            IndexError::UnsupportedVersion(version) => crate::fmt_msg(
                48,
                &[
                    &weavon_data::u64_str(u64::from(*version)),
                    &weavon_data::u64_str(u64::from(crate::codec::VERSION)),
                ],
            ),
            IndexError::UnsupportedFlags(flags) => {
                let mut hex = String::new();
                weavon_data::push_hex(&mut hex, u64::from(*flags), 4, false);
                crate::fmt_msg(49, &[&hex])
            }
            IndexError::ChecksumMismatch => return f.write_str(crate::cold_msg(50)),
            IndexError::Corrupt { section, reason } => crate::fmt_msg(51, &[section, reason]),
            IndexError::SegmenterMismatch { index, given } => crate::fmt_msg(52, &[index, given]),
            IndexError::LimitExceeded { limit, value, max } => crate::fmt_msg(
                53,
                &[
                    &weavon_data::u64_str(*value),
                    limit,
                    &weavon_data::u64_str(*max),
                ],
            ),
            IndexError::Cancelled => return f.write_str(crate::cold_msg(54)),
            IndexError::Timeout => return f.write_str(crate::cold_msg(55)),
            IndexError::InvalidPath(path) => crate::fmt_msg(56, &[&dbg_str(path)]),
            IndexError::InvalidLocator(locator) => crate::fmt_msg(57, &[&dbg_str(locator)]),
            IndexError::InvalidDictionary { line, reason } => {
                crate::fmt_msg(58, &[&weavon_data::usize_str(*line), reason])
            }
            IndexError::Source { path, message } => crate::fmt_msg(59, &[path, message]),
            IndexError::DuplicatePath(path) => crate::fmt_msg(60, &[path]),
            IndexError::InvalidSourceSpan { start, end } => crate::fmt_msg(
                61,
                &[&weavon_data::u64_str(*start), &weavon_data::u64_str(*end)],
            ),
            IndexError::TokenLimitMismatch { index, given } => crate::fmt_msg(
                62,
                &[
                    &weavon_data::u64_str(u64::from(*index)),
                    &weavon_data::u64_str(u64::from(*given)),
                ],
            ),
            IndexError::InvalidSchema { pointer, reason } => {
                crate::fmt_msg(63, &[&dbg_str(pointer), reason])
            }
            IndexError::InvalidParameter { name, value } => {
                crate::fmt_msg(64, &[name, &value.to_string()])
            }
        };
        f.write_str(&out)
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

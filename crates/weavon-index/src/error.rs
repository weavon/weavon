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
        let mut out = String::new();
        match self {
            IndexError::Io(error) => {
                f.write_str(cold!("The index file could not be read or written ("))?;
                fmt::Display::fmt(error, f)?;
                return f.write_str(").");
            }
            IndexError::NotAnIndex => return f.write_str(cold!("The file is not a Weavon index.")),
            IndexError::UnsupportedVersion(version) => {
                weavon_data::push_wrap_u64(
                    &mut out,
                    cold!("The index has format version "),
                    u64::from(*version),
                    cold!(", and this build reads version "),
                );
                weavon_data::push_u64(&mut out, u64::from(crate::codec::VERSION));
                out.push('.');
            }
            IndexError::UnsupportedFlags(flags) => {
                out.push_str(cold!("The index sets the unknown flags 0x"));
                weavon_data::push_hex(&mut out, u64::from(*flags), 4, false);
                out.push('.');
            }
            IndexError::ChecksumMismatch => {
                return f.write_str(cold!(
                    "The index checksum does not match, so the file is damaged."
                ));
            }
            IndexError::Corrupt { section, reason } => {
                weavon_data::push3(
                    &mut out,
                    "The ",
                    section,
                    cold!(" section of the index is damaged ("),
                );
                weavon_data::push2(&mut out, reason, ").");
            }
            IndexError::SegmenterMismatch { index, given } => {
                weavon_data::push3(
                    &mut out,
                    cold!("The index uses the CJK segmenter "),
                    index,
                    ", not ",
                );
                weavon_data::push2(&mut out, given, cold!(". Rebuild the index to change it."));
            }
            IndexError::LimitExceeded { limit, value, max } => {
                weavon_data::push_wrap_u64(
                    &mut out,
                    "The value ",
                    *value,
                    " is more than the limit ",
                );
                weavon_data::push2(&mut out, limit, " of ");
                weavon_data::push_u64(&mut out, *max);
                out.push('.');
            }
            IndexError::Cancelled => {
                return f.write_str(cold!("The index operation was cancelled."));
            }
            IndexError::Timeout => {
                return f.write_str(cold!("The index operation passed its deadline."));
            }
            IndexError::InvalidPath(path) => {
                weavon_data::push_debug_str(&mut out, path);
                out.push_str(cold!(" is not a valid document path."));
            }
            IndexError::InvalidLocator(locator) => {
                weavon_data::push_debug_str(&mut out, locator);
                out.push_str(cold!(" is not a valid block locator."));
            }
            IndexError::InvalidDictionary { line, reason } => {
                weavon_data::push_wrap_u64(
                    &mut out,
                    "Line ",
                    *line as u64,
                    cold!(" of the CJK word list is not valid ("),
                );
                weavon_data::push2(&mut out, reason, ").");
            }
            IndexError::Source { path, message } => {
                weavon_data::push3(&mut out, cold!("The corpus could not read "), path, " (");
                weavon_data::push2(&mut out, message, ").");
            }
            IndexError::DuplicatePath(path) => {
                weavon_data::push3(&mut out, cold!("The corpus lists "), path, " two times.");
            }
            IndexError::InvalidSourceSpan { start, end } => {
                weavon_data::push_wrap_u64(&mut out, cold!("The source span "), *start, "..");
                weavon_data::push_u64(&mut out, *end);
                out.push_str(cold!(" of a block ends before it starts."));
            }
            IndexError::TokenLimitMismatch { index, given } => {
                weavon_data::push_wrap_u64(
                    &mut out,
                    cold!("The index uses a token limit of "),
                    u64::from(*index),
                    " bytes, not ",
                );
                weavon_data::push_u64(&mut out, u64::from(*given));
                out.push_str(cold!(". Rebuild the index to change it."));
            }
            IndexError::InvalidSchema { pointer, reason } => {
                out.push_str(cold!("The schema at "));
                weavon_data::push_debug_str(&mut out, pointer);
                weavon_data::push3(&mut out, cold!(" is not valid ("), reason, ").");
            }
            IndexError::InvalidParameter { name, value } => {
                f.write_str(cold!("The ranking parameter "))?;
                f.write_str(name)?;
                f.write_str(cold!(" is out of range ("))?;
                fmt::Display::fmt(value, f)?;
                return f.write_str(").");
            }
        }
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

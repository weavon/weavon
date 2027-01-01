use std::fmt;

use weavon_core::{Diagnostic, DiagnosticEntry};

/// An error of [`Message::parse`](super::Message::parse). Each error is a
/// limit of [`MessageLimits`](super::MessageLimits) or a failed read. A
/// fault in the input gives a [`MessageWarning`] instead.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MessageError {
    /// The input is larger than `max_input_bytes`.
    InputTooLarge {
        /// The length of the input.
        size: u64,
        /// The limit.
        limit: usize,
    },
    /// The parts have more header fields than `max_headers`.
    TooManyHeaders {
        /// The path of the part whose fields pass the limit.
        path: String,
        /// The limit.
        limit: usize,
    },
    /// A header section is larger than `max_header_bytes`.
    HeaderTooLarge {
        /// The path of the part.
        path: String,
        /// The limit.
        limit: usize,
    },
    /// The message has more parts than `max_parts`.
    TooManyParts {
        /// The limit.
        limit: usize,
    },
    /// Multiparts and encapsulated messages nest deeper than `max_depth`.
    TooDeep {
        /// The path of the part that holds the parts that are too deep.
        path: String,
        /// The limit.
        limit: usize,
    },
    /// The decoded body of one part is larger than `max_part_bytes`.
    PartTooLarge {
        /// The path of the part.
        path: String,
        /// The limit.
        limit: usize,
    },
    /// The decoded bodies of all parts are larger than `max_decoded_bytes`.
    TotalTooLarge {
        /// The limit.
        limit: usize,
    },
    /// The byte source failed to read.
    Io {
        /// The error of the source.
        detail: String,
    },
}

impl fmt::Display for MessageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MessageError::InputTooLarge { size, limit } => {
                f.write_str(cold!("the message has "))?;
                fmt::Display::fmt(size, f)?;
                f.write_str(cold!(" bytes, more than the limit of "))?;
                fmt::Display::fmt(limit, f)
            }
            MessageError::TooManyHeaders { path, limit } => {
                f.write_str(cold!("the header fields up to part "))?;
                f.write_str(path)?;
                f.write_str(cold!(" pass the limit of "))?;
                fmt::Display::fmt(limit, f)
            }
            MessageError::HeaderTooLarge { path, limit } => {
                f.write_str(cold!("the header section of part "))?;
                f.write_str(path)?;
                f.write_str(cold!(" has more bytes than the limit of "))?;
                fmt::Display::fmt(limit, f)
            }
            MessageError::TooManyParts { limit } => {
                f.write_str(cold!("the message has more parts than the limit of "))?;
                fmt::Display::fmt(limit, f)
            }
            MessageError::TooDeep { path, limit } => {
                f.write_str(cold!("the parts under part "))?;
                f.write_str(path)?;
                f.write_str(cold!(" nest deeper than the limit of "))?;
                fmt::Display::fmt(limit, f)
            }
            MessageError::PartTooLarge { path, limit } => {
                f.write_str(cold!("the decoded body of part "))?;
                f.write_str(path)?;
                f.write_str(cold!(" has more bytes than the limit of "))?;
                fmt::Display::fmt(limit, f)
            }
            MessageError::TotalTooLarge { limit } => {
                f.write_str(
                    "the decoded bodies of the message have more bytes than the limit of ",
                )?;
                fmt::Display::fmt(limit, f)
            }
            MessageError::Io { detail } => {
                f.write_str(cold!("the message cannot be read ("))?;
                f.write_str(detail)?;
                f.write_str(")")
            }
        }
    }
}

impl std::error::Error for MessageError {}

impl MessageError {
    /// Returns the stable diagnostic code of the error. Each limit error
    /// has the code `E_MESSAGE_LIMIT`, and a failed read has `E_IO`.
    pub fn code(&self) -> &'static str {
        match self {
            MessageError::Io { .. } => "E_IO",
            _ => "E_MESSAGE_LIMIT",
        }
    }

    /// Returns the error diagnostic of `docs/adr/0011-errors.md`. It has no
    /// `loc`, because the parser does not know the path of the input.
    pub fn to_diagnostic_entry(&self) -> DiagnosticEntry {
        DiagnosticEntry::from(Diagnostic::error(self.code(), self.to_string()))
    }
}

/// A fault in the input that the parser worked around. The bytes of the
/// part stay in the message.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MessageWarning {
    /// A line of the header section is not a field and does not continue a
    /// field. The body of the part starts at that line.
    MalformedHeader {
        /// The path of the part.
        path: String,
    },
    /// A multipart has no boundary, or no line of its body is a delimiter.
    /// The part keeps its body as one leaf.
    MissingBoundary {
        /// The path of the part.
        path: String,
    },
    /// The body of a multipart ends before its close delimiter. The last
    /// part runs to the end of the body.
    MissingCloseDelimiter {
        /// The path of the part.
        path: String,
    },
    /// The base64 body has a character outside the base64 alphabet, has
    /// padding other than `==` after 2 characters or `=` after 3 characters
    /// of a group, or ends with a group of 1 character.
    MalformedBase64 {
        /// The path of the part.
        path: String,
    },
    /// The quoted-printable body has an `=` that two hexadecimal digits or a
    /// line break do not follow, also at the end of the body. The `=` stays
    /// in the body.
    MalformedQuotedPrintable {
        /// The path of the part.
        path: String,
    },
    /// A body or an encoded word names a character set that the parser does
    /// not know. The parser decodes its bytes as UTF-8, with U+FFFD for each
    /// byte sequence that is not UTF-8.
    UnknownCharset {
        /// The path of the part.
        path: String,
        /// The name of the character set, as the message gives it.
        charset: String,
    },
}

impl MessageWarning {
    /// Returns the stable diagnostic code of the warning, with the prefix
    /// `W_MESSAGE_`.
    pub fn code(&self) -> &'static str {
        match self {
            MessageWarning::MalformedHeader { .. } => "W_MESSAGE_MALFORMED_HEADER",
            MessageWarning::MissingBoundary { .. } => "W_MESSAGE_MISSING_BOUNDARY",
            MessageWarning::MissingCloseDelimiter { .. } => "W_MESSAGE_MISSING_CLOSE_DELIMITER",
            MessageWarning::MalformedBase64 { .. } => "W_MESSAGE_MALFORMED_BASE64",
            MessageWarning::MalformedQuotedPrintable { .. } => {
                "W_MESSAGE_MALFORMED_QUOTED_PRINTABLE"
            }
            MessageWarning::UnknownCharset { .. } => "W_MESSAGE_UNKNOWN_CHARSET",
        }
    }

    /// Returns the warning diagnostic of `docs/adr/0011-errors.md`. It has
    /// no `loc`, because the parser does not know the path of the input.
    pub fn to_diagnostic_entry(&self) -> DiagnosticEntry {
        DiagnosticEntry::from(Diagnostic::warning(self.code(), self.to_string()))
    }

    /// Returns the path of the part.
    pub fn path(&self) -> &str {
        match self {
            MessageWarning::MalformedHeader { path }
            | MessageWarning::MissingBoundary { path }
            | MessageWarning::MissingCloseDelimiter { path }
            | MessageWarning::MalformedBase64 { path }
            | MessageWarning::MalformedQuotedPrintable { path }
            | MessageWarning::UnknownCharset { path, .. } => path,
        }
    }
}

impl fmt::Display for MessageWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path();
        match self {
            MessageWarning::MalformedHeader { .. } => {
                f.write_str(cold!("a header line of part "))?;
                f.write_str(path)?;
                f.write_str(cold!(" is not a field"))
            }
            MessageWarning::MissingBoundary { .. } => {
                f.write_str("multipart ")?;
                f.write_str(path)?;
                f.write_str(cold!(" has no usable boundary"))
            }
            MessageWarning::MissingCloseDelimiter { .. } => {
                f.write_str("multipart ")?;
                f.write_str(path)?;
                f.write_str(cold!(" ends before its close delimiter"))
            }
            MessageWarning::MalformedBase64 { .. } => {
                f.write_str(cold!("the base64 body of part "))?;
                f.write_str(path)?;
                f.write_str(" is malformed")
            }
            MessageWarning::MalformedQuotedPrintable { .. } => {
                f.write_str(cold!("the quoted-printable body of part "))?;
                f.write_str(path)?;
                f.write_str(" is malformed")
            }
            MessageWarning::UnknownCharset { charset, .. } => {
                f.write_str("part ")?;
                f.write_str(path)?;
                f.write_str(cold!(" uses the unknown character set '"))?;
                f.write_str(charset)?;
                f.write_str("'")
            }
        }
    }
}

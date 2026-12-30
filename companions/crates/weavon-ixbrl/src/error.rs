use std::fmt;

/// A document that this crate does not read.
///
/// One unreadable fact is not an error. See
/// [`Fact::reading`](crate::Fact::reading) for such a fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The name of the document.
    pub document: String,
    /// The line of the problem, from 1. It is `None` for a problem of the
    /// document as a whole.
    pub line: Option<usize>,
    /// The problem.
    pub kind: ErrorKind,
}

/// The reason why this crate does not read a document.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    /// The filing has no document.
    NoDocument,
    /// The name of a document is empty, or it holds `#` or a control character.
    DocumentName,
    /// Two documents have the same name.
    RepeatedDocument,
    /// The document is not UTF-8.
    Encoding,
    /// The document has a document type definition. A definition can expand
    /// entities without a limit and can name external files, so each one is
    /// refused. A plain `<!DOCTYPE html>` defines nothing and is accepted.
    DocumentType,
    /// The document names an entity that XML does not define.
    UndefinedEntity(String),
    /// The document is not well-formed XML.
    Malformed(&'static str),
    /// The document is larger than a fixed limit.
    Limit(&'static str),
    /// A calculation linkbase breaks a rule of XBRL 2.1.
    Linkbase(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.document)?;
        if let Some(line) = self.line {
            write!(f, ", line {line}")?;
        }
        f.write_str(": ")?;
        match &self.kind {
            ErrorKind::NoDocument => f.write_str("the filing has no document"),
            ErrorKind::DocumentName => f.write_str(
                "a document name must not be empty and must not hold # or a control character",
            ),
            ErrorKind::RepeatedDocument => f.write_str("two documents have this name"),
            ErrorKind::Encoding => f.write_str("the document is not UTF-8"),
            ErrorKind::DocumentType => {
                f.write_str("the document has a document type definition, which is not accepted")
            }
            ErrorKind::UndefinedEntity(name) => {
                write!(f, "the entity &{name}; is not defined in XML")
            }
            ErrorKind::Malformed(problem) => write!(f, "the XML is not well-formed: {problem}"),
            ErrorKind::Limit(limit) => write!(f, "the document has more than {limit}"),
            ErrorKind::Linkbase(problem) => {
                write!(f, "the calculation linkbase is not valid: {problem}")
            }
        }
    }
}

impl std::error::Error for Error {}

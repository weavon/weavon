use std::fmt;

/// The largest nesting depth that the readers accept.
///
/// A deeper formula gives [`Problem::TooDeep`], so that hostile input cannot
/// exhaust the stack.
pub const MAX_DEPTH: usize = 100;

/// The reason why a source has no MathML tree, with its position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceError {
    /// The byte offset of the problem in the source.
    pub offset: usize,
    /// The problem.
    pub problem: Problem,
}

/// A problem in a MathML, LaTeX or OMML source.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Problem {
    /// The source ends inside a construct.
    UnexpectedEnd,
    /// The source has something else where this item is necessary.
    Expected(&'static str),
    /// An end tag does not match the open element.
    MismatchedTag {
        /// The name of the open element.
        open: String,
        /// The name in the end tag.
        close: String,
    },
    /// The source has a document type declaration.
    Doctype,
    /// An entity reference with an unknown name.
    UnknownEntity(String),
    /// An element that has no meaning in this position.
    UnsupportedElement(String),
    /// An element with the wrong number of children.
    ChildCount {
        /// The name of the element.
        element: String,
        /// The number of children that the element needs.
        expected: usize,
        /// The number of children in the source.
        found: usize,
    },
    /// A LaTeX command that the lowering does not know.
    UnsupportedCommand(String),
    /// A LaTeX environment that the lowering does not know.
    UnsupportedEnvironment(String),
    /// One base has two subscripts or two superscripts.
    DoubleScript,
    /// The nesting is deeper than [`MAX_DEPTH`].
    TooDeep,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEnd => write!(f, "the source ends too early"),
            Self::Expected(item) => write!(f, "expected {item}"),
            Self::MismatchedTag { open, close } => {
                write!(f, "end tag `{close}` does not close `{open}`")
            }
            Self::Doctype => write!(f, "a document type declaration is not permitted"),
            Self::UnknownEntity(name) => write!(f, "unknown entity `&{name};`"),
            Self::UnsupportedElement(name) => write!(f, "unsupported element `{name}`"),
            Self::ChildCount {
                element,
                expected,
                found,
            } => write!(f, "`{element}` needs {expected} children, found {found}"),
            Self::UnsupportedCommand(name) => write!(f, "unsupported command `{name}`"),
            Self::UnsupportedEnvironment(name) => write!(f, "unsupported environment `{name}`"),
            Self::DoubleScript => write!(f, "a base has two scripts in the same position"),
            Self::TooDeep => write!(f, "the nesting is deeper than {MAX_DEPTH} levels"),
        }
    }
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.problem, self.offset)
    }
}

impl std::error::Error for SourceError {}

pub(crate) fn fail<T>(offset: usize, problem: Problem) -> Result<T, SourceError> {
    Err(SourceError { offset, problem })
}

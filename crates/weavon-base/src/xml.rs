//! Pull events, structured output and character rules for UTF-8 XML 1.0
//! without a document type definition, and a document tree for input with one.

use crate::{BoundedBuf, BoundedVec, BudgetError, Fuel};
use alloc::{borrow::Cow, string::String, vec::Vec};

mod document;
mod reader;
mod writer;
pub use document::{XmlElement, XmlNode, parse_document};
pub use reader::XmlReader;
pub use writer::XmlWriter;

/// A fault of an XML document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmlError {
    /// The document needs more than the budget permits.
    Budget(BudgetError),
    /// Markup that no other variant names.
    Syntax,
    /// A name does not follow the XML 1.0 rules.
    InvalidName,
    /// XML 1.0 does not permit a character at its place.
    InvalidCharacter,
    /// An entity that is not predefined, or a malformed reference.
    InvalidReference,
    /// An element has two attributes with the same name.
    DuplicateAttribute,
    /// A closing tag does not match the open element.
    MismatchedTag,
    /// A document type definition or a different `<!` declaration.
    ForbiddenDeclaration,
    /// The XML declaration is not valid or not at the start, or it does not
    /// declare XML 1.0 in UTF-8.
    InvalidDeclaration,
    /// The document has no element.
    MissingRoot,
    /// An element follows the end of the root element.
    MultipleRoots,
    /// The document ends inside an element.
    UnclosedTag,
}

impl From<BudgetError> for XmlError {
    fn from(error: BudgetError) -> Self {
        Self::Budget(error)
    }
}

type Result<T> = core::result::Result<T, XmlError>;
use XmlError::*;

/// An attribute of a start tag.
#[derive(Debug, PartialEq, Eq)]
pub struct XmlAttribute<'a> {
    /// The name, with its prefix.
    pub name: &'a str,
    /// The normalized value.
    pub value: Cow<'a, str>,
}

/// A piece of an XML document.
#[derive(Debug, PartialEq, Eq)]
pub enum XmlEvent<'a> {
    /// The XML declaration.
    Declaration {
        /// The value of `standalone`.
        standalone: Option<bool>,
    },
    /// A start tag or an empty element.
    Start {
        /// The name, with its prefix.
        name: &'a str,
        /// The attributes in the order of their names.
        attributes: Vec<XmlAttribute<'a>>,
        /// `true` for a tag that ends with `/>`. It has no [`XmlEvent::End`].
        empty: bool,
    },
    /// An end tag.
    End(&'a str),
    /// Character data with its references resolved.
    Text(Cow<'a, str>),
    /// The content of a CDATA section.
    Cdata(Cow<'a, str>),
    /// The content of a comment.
    Comment(Cow<'a, str>),
    /// A processing instruction.
    ProcessingInstruction {
        /// The name after `<?`.
        target: &'a str,
        /// The text after the name.
        data: Cow<'a, str>,
    },
}

/// Tests for a character that XML 1.0 permits (the production `Char`).
#[inline]
pub const fn is_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

/// Tests for the byte of an XML 1.0 white space character (the production `S`).
#[inline]
pub const fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// Tests for a character that can start an XML 1.0 name (the production
/// `NameStartChar`). A colon is one of them. A caller that follows XML
/// Namespaces rejects it.
#[inline]
pub const fn is_name_start(c: char) -> bool {
    matches!(c, ':' | 'A'..='Z' | '_' | 'a'..='z' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}'
        | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}'
        | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}'
        | '\u{10000}'..='\u{effff}')
}

/// Tests for a character that can continue an XML 1.0 name (the production
/// `NameChar`).
#[inline]
pub const fn is_name_char(c: char) -> bool {
    is_name_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')
}

fn check_comment(text: &str) -> Result<()> {
    if text.contains("--") || text.ends_with('-') {
        return Err(Syntax);
    }
    Ok(())
}

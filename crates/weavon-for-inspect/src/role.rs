/// The part of a document that a piece of text belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum TextRole {
    /// Body text, and each text that has no other role.
    Body,
    /// A heading.
    Heading,
    /// The document title.
    Title,
    /// The abstract.
    Abstract,
    /// A footnote.
    Footnote,
    /// An endnote.
    Endnote,
    /// A block quotation.
    BlockQuote,
    /// A caption.
    Caption,
    /// Text in a table.
    Table,
    /// Text in a figure.
    Figure,
    /// An entry of the reference list.
    Reference,
    /// A running header, a running footer or a page number.
    HeaderOrFooter,
}

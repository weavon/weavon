//! The part of a submission that a rule governs.

use crate::wire::wire_enum;

/// The document subclass of a rule that governs each submission.
pub const ALL_DOCUMENTS: &str = "all";

wire_enum! {
    /// The part of a document that a rule governs.
    Element {
        /// The whole document.
        Document => "document",
        /// The file itself.
        File => "file",
        /// Body text, the default text element.
        Body => "body",
        /// Headings.
        Heading => "heading",
        /// Footnotes.
        Footnote => "footnote",
        /// Endnotes.
        Endnote => "endnote",
        /// Block quotations.
        BlockQuote => "block_quote",
        /// Captions.
        Caption => "caption",
        /// The title sentence of a caption.
        CaptionTitle => "caption_title",
        /// The document title.
        Title => "title",
        /// The short title.
        ShortTitle => "short_title",
        /// The running head.
        RunningHead => "running_head",
        /// The abstract.
        Abstract => "abstract",
        /// Page headers.
        Header => "header",
        /// Page footers.
        Footer => "footer",
        /// Page numbers.
        PageNumber => "page_number",
        /// The cover.
        Cover => "cover",
        /// The binding.
        Binding => "binding",
        /// The interior paper.
        Paper => "paper",
        /// The block of text on a page.
        TextArea => "text_area",
        /// Tables.
        Table => "table",
        /// Figures.
        Figure => "figure",
        /// Text inside a figure.
        FigureText => "figure_text",
        /// Entries of the reference list.
        Reference => "reference",
        /// Citations.
        Citation => "citation",
        /// Names of court cases.
        CaseName => "case_name",
        /// Emphasized text.
        Emphasis => "emphasis",
        /// Appendices.
        Appendix => "appendix",
    }
}

wire_enum! {
    /// The file that a rule governs.
    FileKind {
        /// The main submission file.
        Document => "document",
        /// A cover letter.
        CoverLetter => "cover_letter",
        /// A figure file of any format.
        Figure => "figure",
        /// A TIFF figure.
        TiffFigure => "tiff_figure",
        /// An EPS figure.
        EpsFigure => "eps_figure",
        /// A separate table file.
        TableFile => "table_file",
        /// A supporting information file.
        SupportingInfo => "supporting_info",
        /// A separate appendix.
        Appendix => "appendix",
    }
}

impl FileKind {
    /// Whether a rule on this file kind governs a file of kind `other`.
    ///
    /// A rule on figures governs TIFF and EPS figures too.
    #[must_use]
    pub const fn covers(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::Figure, Self::TiffFigure | Self::EpsFigure)
        ) || self as u8 == other as u8
    }
}

/// The documents, the part and the file that a rule governs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope<'a> {
    /// The type of filing or article, or [`ALL_DOCUMENTS`].
    pub document_subclass: &'a str,
    /// The part of the document.
    pub element: Element,
    /// The file.
    pub file_kind: FileKind,
}

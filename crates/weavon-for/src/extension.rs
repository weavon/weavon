//! Checks that a destination needs and that the closed vocabulary does not have.

use crate::check::CheckSpec;
use crate::scope::{Element, FileKind};
use crate::unit::Unit;
use crate::wire::wire_enum;

wire_enum! {
    /// Checks outside the closed vocabulary.
    ///
    /// The vocabulary has no word for ink coverage, bleed, bookmarks or tracked changes. These
    /// checks are a separate type, so the vocabulary stays at 62 values.
    ExtensionCheck {
        /// Width of the trimmed page.
        TrimWidth => "trim_width",
        /// Height of the trimmed page.
        TrimHeight => "trim_height",
        /// Margin on the bound edge, also called the gutter. It alternates between left and
        /// right pages.
        MarginInside => "margin_inside",
        /// Top, bottom and outside margins, one measurement for each edge.
        MarginOutside => "margin_outside",
        /// Margins on all four edges, one measurement for each edge.
        MarginAllSides => "margin_all_sides",
        /// Whether some page has content that reaches the trimmed edge.
        BleedElements => "bleed_elements",
        /// Bleed past the top, bottom and outside trimmed edges, one measurement for each edge.
        BleedTrimEdges => "bleed_trim_edges",
        /// Bleed past the bound edge.
        BleedBindEdge => "bleed_bind_edge",
        /// Highest sum of the four ink percentages at one point.
        TotalInkCoverage => "total_ink_coverage",
        /// A spot color, or a color that an ICC profile defines.
        SpotOrIccColor => "spot_or_icc_color",
        /// Crop, trim, printer or registration marks.
        PrinterMarks => "printer_marks",
        /// Two book pages on one file page.
        PageSpreads => "page_spreads",
        /// Resolution of a 1-bit image at the printed size.
        LineArtResolution => "line_art_resolution",
        /// Transparent objects or layers.
        Transparency => "transparency",
        /// Bookmarks or an outline.
        Bookmarks => "bookmarks",
        /// Reviewer comments, and in a PDF each annotation.
        Comments => "comments",
        /// Hidden text or invisible objects.
        HiddenContent => "hidden_content",
        /// Tracked changes.
        TrackedChanges => "tracked_changes",
        /// Word content controls.
        ContentControls => "content_controls",
        /// Custom XML in a DOCX file.
        CustomXml => "custom_xml",
        /// Names of the Word fields in the file.
        FieldCodes => "field_codes",
        /// Links to files on a computer or a local network.
        LocalHyperlinks => "local_hyperlinks",
        /// An application part that appears more than once.
        DuplicateParts => "duplicate_parts",
        /// Paragraphs in an element.
        ParagraphCount => "paragraph_count",
        /// Length of a quotation that runs in the text with no indent.
        RunInQuotation => "run_in_quotation",
        /// Whether the paper is a light color, for example white, cream or buff.
        LightPaper => "light_paper",
    }
}

const LENGTH: &[Unit] = &[Unit::Inch, Unit::Millimeter];
const DOCUMENT: &[Element] = &[Element::Document];
const FILE: &[Element] = &[Element::File];
const MAIN: &[FileKind] = &[FileKind::Document];

impl ExtensionCheck {
    /// The operators, units, elements and files that this check permits.
    #[must_use]
    pub const fn spec(self) -> CheckSpec {
        match self {
            Self::TrimWidth
            | Self::TrimHeight
            | Self::MarginInside
            | Self::MarginOutside
            | Self::MarginAllSides
            | Self::BleedTrimEdges
            | Self::BleedBindEdge => CheckSpec::number(LENGTH, DOCUMENT, MAIN),
            Self::TotalInkCoverage => CheckSpec::number(&[Unit::Percent], FILE, MAIN),
            Self::LineArtResolution => CheckSpec::number(&[Unit::Dpi], FILE, MAIN),
            Self::ParagraphCount => CheckSpec::number(&[Unit::Count], &[Element::Abstract], MAIN),
            Self::RunInQuotation => {
                CheckSpec::number(&[Unit::Words, Unit::Lines], &[Element::Body], MAIN)
            }
            Self::FieldCodes => CheckSpec::set(&[], FILE, MAIN),
            Self::BleedElements => CheckSpec::flag(DOCUMENT, MAIN),
            Self::LightPaper => CheckSpec::flag(&[Element::Paper], MAIN),
            Self::SpotOrIccColor
            | Self::PrinterMarks
            | Self::PageSpreads
            | Self::Transparency
            | Self::Bookmarks
            | Self::Comments
            | Self::HiddenContent
            | Self::TrackedChanges
            | Self::ContentControls
            | Self::CustomXml
            | Self::LocalHyperlinks
            | Self::DuplicateParts => CheckSpec::flag(FILE, MAIN),
        }
    }
}

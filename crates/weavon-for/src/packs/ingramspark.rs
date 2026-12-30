use crate::check::Check::{Extension as X, Vocabulary as V};
use crate::extension::ExtensionCheck as Ext;
use crate::facts::FactKey;
use crate::pack::{DestinationPack, PackBacking, Source};
use crate::rule::{Condition, Limit, Rule};
use crate::scope::FileKind;
use crate::unit::Unit;
use crate::vocabulary::CheckType as Core;

const GUIDE: &str = "https://www.ingramspark.com/hubfs/downloads/file-creation-guide.pdf";
const HAS_BLEED: Condition<'static> =
    Condition::Measured(FactKey::new(X(Ext::BleedElements)), Limit::REQUIRED);

pub(super) const PACK: DestinationPack<'static> = DestinationPack {
    id: "ingramspark",
    title: "IngramSpark",
    sources: &[Source {
        title: "IngramSpark File Creation Guide, revision 8.24.26",
        url: GUIDE,
        publication_date: None,
        effective_date: Some("2026-08-24"),
    }],
    verified_date: "2026-12-25",
    backing: PackBacking::SpecOnly {
        rules: RULES,
        type_choices: &[],
    },
};

const RULES: &[Rule<'static>] = &[
    Rule::new(
        "IS-01",
        V(Core::FileFormat),
        Limit::one_of(&["pdf_x_1a_2001", "pdf_x_3_2002"]),
        "Files must be PDF/X-1a:2001 or PDF/X-3:2002 compliant.",
        GUIDE,
        "Export the interior as PDF/X-1a:2001 or PDF/X-3:2002.",
    ),
    Rule::new(
        "IS-02",
        V(Core::FontEmbedding),
        Limit::REQUIRED,
        "ALL FONTS must be embedded in all PDF files.",
        GUIDE,
        "Embed each font in the PDF, the base 14 fonts too.",
    ),
    Rule::new(
        "IS-03",
        X(Ext::TotalInkCoverage),
        Limit::at_most(240.0, Unit::Percent),
        "CMYK total value should not exceed 240%.",
        GUIDE,
        "Lower the sum of cyan, magenta, yellow and black to 240% or less.",
    ),
    Rule::new(
        "IS-04",
        V(Core::ColorSpace),
        Limit::one_of(&["cmyk", "grayscale", "monochrome"]),
        "All images in a text file must be CMYK.",
        GUIDE,
        "Convert each color image to CMYK, or to grayscale for a black and white book.",
    )
    .in_file(FileKind::Document),
    Rule::new(
        "IS-05",
        X(Ext::SpotOrIccColor),
        Limit::PROHIBITED,
        "Please do not include Spot colors or ICC profiles in your file",
        GUIDE,
        "Convert spot colors to CMYK and remove the ICC profiles from text and images.",
    ),
    Rule::new(
        "IS-06",
        X(Ext::BleedTrimEdges),
        Limit::exactly(0.125, Unit::Inch),
        "A file that contains bleed elements is required to be submitted with 0.125\" (3 mm) bleed added to the three trim edges (top, bottom, outside) of the document.",
        GUIDE,
        "Extend the page by 0.125 in at the top, the bottom and the outside edge.",
    )
    .when(HAS_BLEED),
    Rule::new(
        "IS-07",
        X(Ext::BleedBindEdge),
        Limit::exactly(0.0, Unit::Inch),
        "Please do not add bleed to the bind (gutter) edge as this will cause incorrect positioning.",
        GUIDE,
        "Remove the bleed from the bound edge.",
    )
    .when(HAS_BLEED),
    Rule::new(
        "IS-08",
        V(Core::ResolutionDpi),
        Limit::at_least(300.0, Unit::Dpi),
        "Resolution: 300 ppi",
        GUIDE,
        "Replace the image with one of 300 ppi or more at the printed size.",
    ),
    Rule::new(
        "IS-09",
        X(Ext::PrinterMarks),
        Limit::PROHIBITED,
        "Please do not include crop / printer / registration marks in a file.",
        GUIDE,
        "Export the PDF with no crop, printer or registration marks.",
    ),
    Rule::new(
        "IS-10",
        V(Core::FileSizeLimit),
        Limit::at_most(1536.0, Unit::Megabytes),
        "web upload for files up to 1.5 GB",
        GUIDE,
        "Compress the images until the file is 1.5 GB or less.",
    ),
    Rule::new(
        "IS-11",
        X(Ext::MarginAllSides),
        Limit::at_least(0.5, Unit::Inch),
        "It is recommended that you provide a minimum of 0.5\" (13 mm) margin on all sides of your text block.",
        GUIDE,
        "Set each margin to 0.5 in or more.",
    )
    .advisory(),
    Rule::new(
        "IS-12",
        X(Ext::LineArtResolution),
        Limit::at_least(600.0, Unit::Dpi),
        "600 ppi for 1-bit black & white line art",
        GUIDE,
        "Replace the 1-bit image with one of 600 ppi or more at the printed size.",
    ),
    Rule::new(
        "IS-13",
        X(Ext::PageSpreads),
        Limit::PROHIBITED,
        "We cannot accept files in spread format (2-up per page).",
        GUIDE,
        "Export one book page on each PDF page.",
    ),
];

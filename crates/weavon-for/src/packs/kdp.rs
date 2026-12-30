use crate::check::Check::{Extension as X, Vocabulary as V};
use crate::extension::ExtensionCheck as Ext;
use crate::facts::FactKey;
use crate::pack::{DestinationPack, PackBacking, Source};
use crate::rule::{Case, Condition, Limit, Rule};
use crate::unit::Unit;
use crate::vocabulary::CheckType as Core;

const TRIM_PAGE: &str = "https://kdp.amazon.com/en_US/help/topic/GVBQ3CMEQW3W2VL6";
const GUIDELINES: &str = "https://kdp.amazon.com/en_US/help/topic/G201857950";
const NOT_ALLOWED: &str = "Submitted files should not contain crop marks, trim marks, bookmarks, comments, invisible objects, annotations, placeholder text, or metadata.";
const HAS_BLEED: Condition<'static> =
    Condition::Measured(FactKey::new(X(Ext::BleedElements)), Limit::REQUIRED);
const HAS_NO_BLEED: Condition<'static> =
    Condition::Measured(FactKey::new(X(Ext::BleedElements)), Limit::PROHIBITED);

pub(super) const PACK: DestinationPack<'static> = DestinationPack {
    id: "kdp",
    title: "Amazon KDP paperback",
    sources: &[
        Source {
            title: "KDP Help, Set Trim Size, Bleed, and Margins",
            url: TRIM_PAGE,
            publication_date: None,
            effective_date: None,
        },
        Source {
            title: "KDP Help, Paperback Submission Guidelines",
            url: GUIDELINES,
            publication_date: None,
            effective_date: None,
        },
    ],
    verified_date: "2026-12-25",
    backing: PackBacking::SpecOnly {
        rules: RULES,
        type_choices: &[],
    },
};

const fn trim(width: f64, height: f64) -> Case<'static> {
    Case {
        when: Condition::Measured(
            FactKey::new(X(Ext::TrimWidth)),
            Limit::exactly(width, Unit::Inch),
        ),
        value: height,
    }
}

/// The largest page count for any paper and ink combination at this width.
/// Each listed height for the same width has the same maximum.
const fn page_cap(id: &'static str, width: f64, pages: f64) -> Rule<'static> {
    Rule::new(
        id,
        V(Core::PageLimit),
        Limit::at_most(pages, Unit::Pages),
        "Trim size specifications (width x height) with minimum and maximum page counts",
        TRIM_PAGE,
        "Reduce the page count or choose a trim size that permits more pages.",
    )
    .when(Condition::Measured(
        FactKey::new(X(Ext::TrimWidth)),
        Limit::exactly(width, Unit::Inch),
    ))
}

const fn gutter(first_page: f64, last_page: f64, margin: f64) -> Case<'static> {
    Case {
        when: Condition::Measured(
            FactKey::new(V(Core::PageLimit)),
            Limit::between(first_page, last_page, Unit::Pages),
        ),
        value: margin,
    }
}

/// The paperback sizes of kdp.amazon.com. The table of kdp.amazon.co.jp is different.
const TRIM_SIZES: &[Case<'static>] = &[
    trim(5.0, 8.0),
    trim(5.06, 7.81),
    trim(5.25, 8.0),
    trim(5.5, 8.5),
    trim(6.0, 9.0),
    trim(6.14, 9.21),
    trim(6.69, 9.61),
    trim(7.0, 10.0),
    trim(7.44, 9.69),
    trim(7.5, 9.25),
    trim(8.0, 10.0),
    trim(8.25, 6.0),
    trim(8.25, 8.25),
    trim(8.5, 8.5),
    trim(8.5, 11.0),
    trim(8.27, 11.69),
];

const GUTTERS: &[Case<'static>] = &[
    gutter(24.0, 150.0, 0.375),
    gutter(151.0, 300.0, 0.5),
    gutter(301.0, 500.0, 0.625),
    gutter(501.0, 700.0, 0.75),
    gutter(701.0, 828.0, 0.875),
];

const OUTSIDE_MARGINS: &[Case<'static>] = &[
    Case {
        when: HAS_NO_BLEED,
        value: 0.25,
    },
    Case {
        when: HAS_BLEED,
        value: 0.375,
    },
];

const RULES: &[Rule<'static>] = &[
    Rule::new(
        "KDP-01",
        X(Ext::TrimHeight),
        Limit::exactly_by(TRIM_SIZES, Unit::Inch),
        "Trim size specifications (width x height) with minimum and maximum page counts",
        TRIM_PAGE,
        "Choose a paperback trim size from the KDP table, for example 6 x 9 in.",
    ),
    Rule::new(
        "KDP-02",
        X(Ext::MarginInside),
        Limit::at_least_by(GUTTERS, Unit::Inch),
        "The inside margin size depends on the page count",
        TRIM_PAGE,
        "Widen the inside margin to the KDP minimum for this page count, 24 to 828 pages.",
    ),
    Rule::new(
        "KDP-03",
        X(Ext::BleedTrimEdges),
        Limit::exactly(0.125, Unit::Inch),
        "extend them 0.125\" (3.2 mm) beyond the final trim size from the top, bottom, and outer edges of your manuscript.",
        GUIDELINES,
        "Extend the page by 0.125 in at the top, the bottom and the outside edge.",
    )
    .when(HAS_BLEED),
    Rule::new(
        "KDP-04",
        X(Ext::MarginOutside),
        Limit::at_least_by(OUTSIDE_MARGINS, Unit::Inch),
        "The top, bottom, and outside margins must be a minimum of 0.25 inches for books without bleed and 0.375 inches (9.6mm) for books with bleed.",
        TRIM_PAGE,
        "Set the top, bottom and outside margins to 0.25 in, or to 0.375 in for a book with bleed.",
    ),
    Rule::new(
        "KDP-05",
        X(Ext::Bookmarks),
        Limit::PROHIBITED,
        NOT_ALLOWED,
        GUIDELINES,
        "Export the PDF with no bookmarks.",
    ),
    Rule::new(
        "KDP-06",
        V(Core::FontEmbedding),
        Limit::REQUIRED,
        "All fonts in the interior files should be embedded in the native program before publishing.",
        GUIDELINES,
        "Embed each font in the PDF.",
    ),
    Rule::new(
        "KDP-07",
        V(Core::FontSize),
        Limit::at_least(7.0, Unit::Point),
        "Minimum font size: 7 points",
        GUIDELINES,
        "Set all text to 7 pt or larger.",
    ),
    Rule::new(
        "KDP-08",
        V(Core::ResolutionDpi),
        Limit::at_least(300.0, Unit::Dpi),
        "All images (both cover and manuscript) should be at least 300 DPI.",
        GUIDELINES,
        "Replace the image with one of 300 dpi or more at the printed size.",
    ),
    Rule::new(
        "KDP-09",
        X(Ext::Transparency),
        Limit::PROHIBITED,
        "Flatten transparent objects and layers in the native file before publishing.",
        GUIDELINES,
        "Flatten transparent objects and layers.",
    ),
    Rule::new(
        "KDP-10",
        V(Core::FileProtection),
        Limit::PROHIBITED,
        "Locked or encrypted files",
        GUIDELINES,
        "Save the PDF with no password and no encryption.",
    ),
    Rule::new(
        "KDP-11",
        X(Ext::PrinterMarks),
        Limit::PROHIBITED,
        NOT_ALLOWED,
        GUIDELINES,
        "Export the PDF with no crop marks or trim marks.",
    ),
    Rule::new(
        "KDP-12",
        X(Ext::Comments),
        Limit::PROHIBITED,
        NOT_ALLOWED,
        GUIDELINES,
        "Remove the comments and the annotations.",
    ),
    Rule::new(
        "KDP-13",
        X(Ext::HiddenContent),
        Limit::PROHIBITED,
        NOT_ALLOWED,
        GUIDELINES,
        "Remove the invisible objects.",
    ),
    Rule::new(
        "KDP-14",
        V(Core::FileSizeLimit),
        Limit::at_most(650.0, Unit::Megabytes),
        "Ensure file size is not more than 650MB.",
        GUIDELINES,
        "Compress the images until the file is 650 MB or less.",
    ),
    Rule::new(
        "KDP-15",
        X(Ext::PageSpreads),
        Limit::PROHIBITED,
        "We require single page files (as opposed to spreads or 2-up files).",
        GUIDELINES,
        "Export one book page on each PDF page.",
    ),
    page_cap("KDP-16", 8.25, 800.0),
    page_cap("KDP-17", 8.5, 600.0),
    page_cap("KDP-18", 8.27, 780.0),
];

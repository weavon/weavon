use crate::check::Check::{Extension as X, Vocabulary as V};
use crate::extension::ExtensionCheck as Ext;
use crate::facts::FactKey;
use crate::pack::{DestinationPack, PackBacking, Source};
use crate::rule::{Condition, Limit, Rule};
use crate::scope::Element;
use crate::unit::Unit;
use crate::vocabulary::CheckType as Core;

const RULES_PDF: &str = "https://www.uscourts.gov/sites/default/files/document/federal-rules-of-appellate-procedure.pdf";

pub(super) const PACK: DestinationPack<'static> = DestinationPack {
    id: "frap-rule-32",
    title: "Federal Rule of Appellate Procedure 32",
    sources: &[Source {
        title: "Federal Rules of Appellate Procedure, edition of 2025-12-01, Rules 29 and 32",
        url: RULES_PDF,
        publication_date: None,
        effective_date: Some("2025-12-01"),
    }],
    verified_date: "2026-12-25",
    backing: PackBacking::SpecOnly {
        rules: RULES,
        type_choices: TYPE_CHOICES,
    },
};

/// The first list gives the length limit and the second list gives the cover color. A brief of
/// an appellant is `principal_brief` and `appellant_brief`.
const TYPE_CHOICES: &[&[&str]] = &[
    &[
        "principal_brief",
        "reply_brief",
        "supplemental_brief",
        "amicus_brief",
    ],
    &[
        "appellant_brief",
        "appellee_brief",
        "intervenor_brief",
        "amicus_brief",
        "reply_brief",
        "supplemental_brief",
    ],
];

const PROPORTIONAL: Condition<'static> = Condition::Measured(
    FactKey::new(V(Core::TypefaceSpacing)),
    Limit::one_of(&["proportional"]),
);
const MONOSPACED: Condition<'static> = Condition::Measured(
    FactKey::new(V(Core::TypefaceSpacing)),
    Limit::one_of(&["monospaced"]),
);
const ONLY_MONOSPACED: Condition<'static> = Condition::Measured(
    FactKey::new(V(Core::TypefaceSpacing)),
    Limit::none_of(&["proportional"]),
);
const REPRESENTED: Condition<'static> = Condition::NotType("unrepresented_party");
const SINGLE_OR_DOUBLE: &[&str] = &["double", "single"];
const SERIF_OR_SANS: &[&str] = &["sans_serif", "serif"];

const SPACING: &str = "The text must be double-spaced, but quotations more than two lines long may be indented and single-spaced.";
const SERIFS: &str = "A proportionally spaced face must include serifs, but sans-serif type may be used in headings and captions.";
const STYLE: &str = "A brief must be set in a plain, roman style, although italics or boldface may be used for emphasis.";
const IMAGE: &str =
    "A brief may be reproduced by any process that yields a clear black image on light paper.";
const COUNTED: &str = "In computing any length limit, headings, footnotes, and quotations count toward the limit but the following items do not";
const COVER: &str = "Except for filings by unrepresented parties, the cover of the appellant's brief must be blue; the appellee's, red; an intervenor's or amicus curiae's, green; any reply brief, gray; and any supplemental brief, tan.";
const PAGES: &str = "A principal brief may not exceed 30 pages, or a reply brief 15 pages, unless it complies with Rule 32(a)(7)(B).";
const HALF_VOLUME: &str = "A reply brief is acceptable if it contains no more than half of the type volume specified in Rule 32(a)(7)(B)(i).";
const AMICUS_HALF: &str = "an amicus brief may be no more than one-half the maximum length authorized by these rules for a party's principal brief.";
const CERTIFICATE: &str = "must include a certificate by the attorney, or an unrepresented party, that the document complies with the type-volume limitation.";

const fn from_page(pages: f64) -> Condition<'static> {
    Condition::Measured(
        FactKey::new(V(Core::PageLimit)),
        Limit::at_least(pages, Unit::Pages),
    )
}

const RULES: &[Rule<'static>] = &[
    Rule::new(
        "FRAP-01",
        V(Core::PageWidth),
        Limit::exactly(8.5, Unit::Inch),
        "The brief must be on 8 1/2 by 11 inch paper.",
        RULES_PDF,
        "Set the page to 8 1/2 by 11 in.",
    ),
    Rule::new(
        "FRAP-02",
        V(Core::PageHeight),
        Limit::exactly(11.0, Unit::Inch),
        "The brief must be on 8 1/2 by 11 inch paper.",
        RULES_PDF,
        "Set the page to 8 1/2 by 11 in.",
    ),
    Rule::new(
        "FRAP-03",
        V(Core::MarginTop),
        Limit::at_least(1.0, Unit::Inch),
        "Margins must be at least one inch on all four sides.",
        RULES_PDF,
        "Set the top margin to 1 in or more.",
    ),
    Rule::new(
        "FRAP-04",
        V(Core::MarginBottom),
        Limit::at_least(1.0, Unit::Inch),
        "Margins must be at least one inch on all four sides.",
        RULES_PDF,
        "Set the bottom margin to 1 in or more.",
    ),
    Rule::new(
        "FRAP-05",
        V(Core::MarginLeft),
        Limit::at_least(1.0, Unit::Inch),
        "Margins must be at least one inch on all four sides.",
        RULES_PDF,
        "Set the left margin to 1 in or more.",
    ),
    Rule::new(
        "FRAP-06",
        V(Core::MarginRight),
        Limit::at_least(1.0, Unit::Inch),
        "Margins must be at least one inch on all four sides.",
        RULES_PDF,
        "Set the right margin to 1 in or more.",
    ),
    Rule::new(
        "FRAP-07",
        V(Core::MarginContentPolicy),
        Limit::is("prohibited"),
        "Page numbers may be placed in the margins, but no text may appear there.",
        RULES_PDF,
        "Move the text out of the margins. Page numbers can stay.",
    ),
    Rule::new(
        "FRAP-08",
        V(Core::LineSpacing),
        Limit::one_of(&["double"]),
        SPACING,
        RULES_PDF,
        "Set the text to double spacing.",
    ),
    Rule::new(
        "FRAP-09",
        V(Core::LineSpacing),
        Limit::one_of(SINGLE_OR_DOUBLE),
        SPACING,
        RULES_PDF,
        "Set block quotations to single or double spacing.",
    )
    .on(Element::BlockQuote),
    Rule::new(
        "FRAP-10",
        V(Core::LineSpacing),
        Limit::one_of(SINGLE_OR_DOUBLE),
        "Headings and footnotes may be single-spaced.",
        RULES_PDF,
        "Set headings to single or double spacing.",
    )
    .on(Element::Heading),
    Rule::new(
        "FRAP-11",
        V(Core::LineSpacing),
        Limit::one_of(SINGLE_OR_DOUBLE),
        "Headings and footnotes may be single-spaced.",
        RULES_PDF,
        "Set footnotes to single or double spacing.",
    )
    .on(Element::Footnote),
    Rule::new(
        "FRAP-12",
        V(Core::BlockQuoteIndentThreshold),
        Limit::at_least(3.0, Unit::Lines),
        SPACING,
        RULES_PDF,
        "Indent only the quotations of more than two lines.",
    ),
    Rule::new(
        "FRAP-13",
        V(Core::FontSerifStyle),
        Limit::one_of(&["serif"]),
        SERIFS,
        RULES_PDF,
        "Use a serif face for the text, for example Century Schoolbook or Times New Roman.",
    )
    .when(PROPORTIONAL),
    Rule::new(
        "FRAP-14",
        V(Core::FontSerifStyle),
        Limit::one_of(SERIF_OR_SANS),
        SERIFS,
        RULES_PDF,
        "Use a serif or a sans-serif face for the headings.",
    )
    .on(Element::Heading)
    .when(PROPORTIONAL),
    Rule::new(
        "FRAP-15",
        V(Core::FontSerifStyle),
        Limit::one_of(SERIF_OR_SANS),
        SERIFS,
        RULES_PDF,
        "Use a serif or a sans-serif face for the captions.",
    )
    .on(Element::Caption)
    .when(PROPORTIONAL),
    Rule::new(
        "FRAP-16",
        V(Core::FontSize),
        Limit::at_least(14.0, Unit::Point),
        "A proportionally spaced face must be 14-point or larger.",
        RULES_PDF,
        "Set all text, with the footnotes, to 14 pt or larger.",
    )
    .when(PROPORTIONAL),
    Rule::new(
        "FRAP-17",
        V(Core::MonospacedPitch),
        Limit::at_most(10.5, Unit::Cpi),
        "A monospaced face may not contain more than 10 1/2 characters per inch.",
        RULES_PDF,
        "Use 12 pt Courier or another face of 10 1/2 characters per inch or fewer.",
    )
    .when(MONOSPACED),
    Rule::new(
        "FRAP-18",
        V(Core::TextStyle),
        Limit::one_of(&["plain_roman"]),
        STYLE,
        RULES_PDF,
        "Set the text in a plain, roman style.",
    ),
    Rule::new(
        "FRAP-19",
        V(Core::TextStyle),
        Limit::one_of(&["bold", "italic"]),
        STYLE,
        RULES_PDF,
        "Use italics or boldface for emphasis.",
    )
    .on(Element::Emphasis),
    Rule::new(
        "FRAP-20",
        V(Core::TextStyle),
        Limit::one_of(&["italic", "underline"]),
        "Case names must be italicized or underlined.",
        RULES_PDF,
        "Set each case name in italics or underline it.",
    )
    .on(Element::CaseName),
    Rule::new(
        "FRAP-21",
        V(Core::PaperOpaque),
        Limit::REQUIRED,
        "The paper must be opaque and unglazed.",
        RULES_PDF,
        "Print on opaque paper.",
    ),
    Rule::new(
        "FRAP-22",
        V(Core::PaperFinish),
        Limit::is("unglazed"),
        "The paper must be opaque and unglazed.",
        RULES_PDF,
        "Print on unglazed paper.",
    ),
    Rule::new(
        "FRAP-23",
        X(Ext::LightPaper),
        Limit::REQUIRED,
        IMAGE,
        RULES_PDF,
        "Print on light paper, for example white or cream.",
    ),
    Rule::new(
        "FRAP-24",
        V(Core::TextColor),
        Limit::is("black"),
        IMAGE,
        RULES_PDF,
        "Print the text in black.",
    ),
    Rule::new(
        "FRAP-25",
        V(Core::PrintSides),
        Limit::is("single"),
        "Only one side of the paper may be used.",
        RULES_PDF,
        "Print on one side of the paper.",
    ),
    Rule::new(
        "FRAP-26",
        V(Core::LengthLimitIncludes),
        Limit::REQUIRED,
        COUNTED,
        RULES_PDF,
        "Count the headings in the length.",
    )
    .on(Element::Heading),
    Rule::new(
        "FRAP-27",
        V(Core::LengthLimitIncludes),
        Limit::REQUIRED,
        COUNTED,
        RULES_PDF,
        "Count the footnotes in the length.",
    )
    .on(Element::Footnote),
    Rule::new(
        "FRAP-28",
        V(Core::LengthLimitIncludes),
        Limit::REQUIRED,
        COUNTED,
        RULES_PDF,
        "Count the quotations in the length.",
    )
    .on(Element::BlockQuote),
    Rule::new(
        "FRAP-29",
        V(Core::LengthLimitIncludes),
        Limit::PROHIBITED,
        COUNTED,
        RULES_PDF,
        "Leave the cover page out of the length.",
    )
    .on(Element::Cover),
    Rule::new(
        "FRAP-30",
        V(Core::CoverColor),
        Limit::is("blue"),
        COVER,
        RULES_PDF,
        "Use a blue cover.",
    )
    .for_type("appellant_brief")
    .when(REPRESENTED),
    Rule::new(
        "FRAP-31",
        V(Core::CoverColor),
        Limit::is("red"),
        COVER,
        RULES_PDF,
        "Use a red cover.",
    )
    .for_type("appellee_brief")
    .when(REPRESENTED),
    Rule::new(
        "FRAP-32",
        V(Core::CoverColor),
        Limit::is("green"),
        COVER,
        RULES_PDF,
        "Use a green cover.",
    )
    .for_type("intervenor_brief")
    .when(REPRESENTED),
    Rule::new(
        "FRAP-33",
        V(Core::CoverColor),
        Limit::is("green"),
        COVER,
        RULES_PDF,
        "Use a green cover.",
    )
    .for_type("amicus_brief")
    .when(REPRESENTED),
    Rule::new(
        "FRAP-34",
        V(Core::CoverColor),
        Limit::is("gray"),
        COVER,
        RULES_PDF,
        "Use a gray cover.",
    )
    .for_type("reply_brief")
    .when(REPRESENTED),
    Rule::new(
        "FRAP-35",
        V(Core::CoverColor),
        Limit::is("tan"),
        COVER,
        RULES_PDF,
        "Use a tan cover.",
    )
    .for_type("supplemental_brief")
    .when(REPRESENTED),
    Rule::new(
        "FRAP-36",
        V(Core::WordLimit),
        Limit::at_most(13000.0, Unit::Words),
        "contains no more than 13,000 words",
        RULES_PDF,
        "Shorten the brief to 13,000 words, to 30 pages, or to 1,300 lines in a monospaced face.",
    )
    .for_type("principal_brief")
    .any_of("principal_length"),
    Rule::new(
        "FRAP-37",
        V(Core::PageLimit),
        Limit::at_most(30.0, Unit::Pages),
        PAGES,
        RULES_PDF,
        "Shorten the brief to 13,000 words, to 30 pages, or to 1,300 lines in a monospaced face.",
    )
    .for_type("principal_brief")
    .any_of("principal_length"),
    Rule::new(
        "FRAP-38",
        V(Core::LineLimit),
        Limit::at_most(1300.0, Unit::Lines),
        "uses a monospaced face and contains no more than 1,300 lines of text.",
        RULES_PDF,
        "Shorten the brief to 13,000 words, to 30 pages, or to 1,300 lines in a monospaced face.",
    )
    .for_type("principal_brief")
    .when(ONLY_MONOSPACED)
    .any_of("principal_length"),
    Rule::new(
        "FRAP-39",
        V(Core::WordLimit),
        Limit::at_most(6500.0, Unit::Words),
        HALF_VOLUME,
        RULES_PDF,
        "Shorten the brief to 6,500 words, to 15 pages, or to 650 lines in a monospaced face.",
    )
    .for_type("reply_brief")
    .any_of("reply_length"),
    Rule::new(
        "FRAP-40",
        V(Core::PageLimit),
        Limit::at_most(15.0, Unit::Pages),
        PAGES,
        RULES_PDF,
        "Shorten the brief to 6,500 words, to 15 pages, or to 650 lines in a monospaced face.",
    )
    .for_type("reply_brief")
    .any_of("reply_length"),
    Rule::new(
        "FRAP-41",
        V(Core::LineLimit),
        Limit::at_most(650.0, Unit::Lines),
        HALF_VOLUME,
        RULES_PDF,
        "Shorten the brief to 6,500 words, to 15 pages, or to 650 lines in a monospaced face.",
    )
    .for_type("reply_brief")
    .when(ONLY_MONOSPACED)
    .any_of("reply_length"),
    Rule::new(
        "FRAP-42",
        V(Core::WordLimit),
        Limit::at_most(6500.0, Unit::Words),
        AMICUS_HALF,
        RULES_PDF,
        "Shorten the brief to 6,500 words, to 15 pages, or to 650 lines in a monospaced face.",
    )
    .for_type("amicus_brief")
    .any_of("amicus_length"),
    Rule::new(
        "FRAP-43",
        V(Core::PageLimit),
        Limit::at_most(15.0, Unit::Pages),
        AMICUS_HALF,
        RULES_PDF,
        "Shorten the brief to 6,500 words, to 15 pages, or to 650 lines in a monospaced face.",
    )
    .for_type("amicus_brief")
    .any_of("amicus_length"),
    Rule::new(
        "FRAP-44",
        V(Core::LineLimit),
        Limit::at_most(650.0, Unit::Lines),
        AMICUS_HALF,
        RULES_PDF,
        "Shorten the brief to 6,500 words, to 15 pages, or to 650 lines in a monospaced face.",
    )
    .for_type("amicus_brief")
    .when(ONLY_MONOSPACED)
    .any_of("amicus_length"),
    Rule::new(
        "FRAP-45",
        V(Core::CertificateOfCompliance),
        Limit::REQUIRED,
        CERTIFICATE,
        RULES_PDF,
        "Add the certificate of compliance of Form 6, with the number of words or lines.",
    )
    .for_type("principal_brief")
    .when(from_page(31.0)),
    Rule::new(
        "FRAP-46",
        V(Core::CertificateOfCompliance),
        Limit::REQUIRED,
        CERTIFICATE,
        RULES_PDF,
        "Add the certificate of compliance of Form 6, with the number of words or lines.",
    )
    .for_type("reply_brief")
    .when(from_page(16.0)),
    Rule::new(
        "FRAP-47",
        V(Core::CertificateOfCompliance),
        Limit::REQUIRED,
        "a certificate of compliance under Rule 32(g)(1), if length is computed using a word or line limit.",
        RULES_PDF,
        "Add the certificate of compliance of Form 6, with the number of words or lines.",
    )
    .for_type("amicus_brief")
    .when(from_page(16.0)),
];

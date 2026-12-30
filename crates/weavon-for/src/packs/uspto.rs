use crate::check::Check::{Extension as X, Vocabulary as V};
use crate::extension::ExtensionCheck as Ext;
use crate::facts::FactKey;
use crate::pack::{DestinationPack, PackBacking, Source};
use crate::rule::{Case, Condition, Limit, Rule};
use crate::scope::Element;
use crate::unit::Unit;
use crate::vocabulary::CheckType as Core;

const SECTION_1_52: &str =
    "https://www.ecfr.gov/api/versioner/v1/full/2026-12-22/title-37.xml?section=1.52";
const SECTION_1_72: &str =
    "https://www.ecfr.gov/api/versioner/v1/full/2026-12-22/title-37.xml?section=1.72";
const QUICK_START: &str = "https://www.uspto.gov/sites/default/files/documents/DOCX_QSG_Final.pdf";
const FONT_LIST: &str =
    "https://www.uspto.gov/sites/default/files/documents/docx-supported-fonts.zip";
const PORTAL: &str = "https://www.uspto.gov/patents/docx";
const WARNED_REVISIONS: &str = "The following items within a DOCX document will generate a warning message, viewable at the time of upload and on the acknowledgement receipt: • Track changes • Comments";

pub(super) const PACK: DestinationPack<'static> = DestinationPack {
    id: "uspto-docx",
    title: "USPTO Patent Center",
    sources: &[
        Source {
            title: "37 CFR 1.52, eCFR of 2026-12-22",
            url: SECTION_1_52,
            publication_date: None,
            effective_date: Some("2026-12-22"),
        },
        Source {
            title: "37 CFR 1.72, eCFR of 2026-12-22",
            url: SECTION_1_72,
            publication_date: None,
            effective_date: Some("2026-12-22"),
        },
        Source {
            title: "USPTO DOCX supported fonts, March 2026",
            url: FONT_LIST,
            publication_date: None,
            effective_date: Some("2026-03-26"),
        },
        Source {
            title: "USPTO DOCX quick start guide",
            url: QUICK_START,
            publication_date: None,
            effective_date: Some("2021-07-22"),
        },
        Source {
            title: "USPTO, File patent application documents in DOCX",
            url: PORTAL,
            publication_date: None,
            effective_date: Some("2024-01-17"),
        },
    ],
    verified_date: "2026-12-25",
    backing: PackBacking::SpecOnly {
        rules: RULES,
        type_choices: &[],
    },
};

const fn sheet(width: f64, height: f64) -> Case<'static> {
    Case {
        when: Condition::Measured(
            FactKey::new(V(Core::PageWidth)),
            Limit::exactly(width, Unit::Millimeter),
        ),
        value: height,
    }
}

const A4_OR_LETTER: &[Case<'static>] = &[sheet(210.0, 297.0), sheet(215.9, 279.4)];

/// The 53 names of the March 2026 font list. Two of them are `times new roman`.
const SUPPORTED_FONTS: &[&str] = &[
    "aptos",
    "aptos_black",
    "aptos_display",
    "aptos_extra",
    "aptos_light",
    "aptos_mono",
    "aptos_narrow",
    "aptos_semi",
    "arial",
    "arial_black",
    "arial_narrow",
    "arial_rounded_mt",
    "arial_unicode_ms",
    "batang",
    "batangche",
    "bierstadt",
    "bierstadt_display",
    "biz_udgothic",
    "calibri",
    "calibri_light",
    "cambria",
    "cambria_math",
    "castellar",
    "century",
    "century_gothic",
    "century_schoolbook",
    "courier_new",
    "dengxian",
    "georgia",
    "helvetica",
    "hysinmyeongjo_medium",
    "liberation",
    "liberation_sans",
    "lucida_sans",
    "mingliu_extb",
    "monaco",
    "ms_mincho",
    "ms_pmincho",
    "new_gulim",
    "pmingliu",
    "pmingliu_extb",
    "segoe_ui_symbol",
    "simsun",
    "stixgeneral",
    "symbol",
    "tahoma",
    "times",
    "times_new_roman",
    "timesnewromanpsmt",
    "trebuchet_ms",
    "verdana",
    "wide_latin",
];

const BLOCKED_FIELDS: &[&str] = &[
    "addressblock",
    "ask",
    "autonum",
    "autonumlgl",
    "autonumout",
    "compare",
    "database",
    "docvariable",
    "fillin",
    "formcheckbox",
    "formdropdown",
    "gotobutton",
    "greetingline",
    "if",
    "includepicture",
    "includetext",
    "macrobutton",
    "mergefield",
    "mergerec",
    "mergeseq",
    "next",
    "nextif",
    "noteref",
    "pageref",
    "print",
    "quote",
    "rd",
    "ref",
    "set",
    "skipif",
    "styleref",
    "useraddress",
    "userinitials",
    "username",
];

const RULES: &[Rule<'static>] = &[
    Rule::new(
        "USPTO-01",
        V(Core::PageHeight),
        Limit::exactly_by(A4_OR_LETTER, Unit::Millimeter),
        "Either 21.0 cm by 29.7 cm (DIN size A4) or 21.6 cm by 27.9 cm (8 1/2 by 11 inches)",
        SECTION_1_52,
        "Set each page to US Letter or to A4, in portrait orientation.",
    ),
    Rule::new(
        "USPTO-02",
        V(Core::MarginTop),
        Limit::at_least(20.0, Unit::Millimeter),
        "a top margin of at least 2.0 cm ( 3/4 inch)",
        SECTION_1_52,
        "Set the top margin to 2.0 cm or more.",
    ),
    Rule::new(
        "USPTO-03",
        V(Core::MarginLeft),
        Limit::at_least(25.0, Unit::Millimeter),
        "a left side margin of at least 2.5 cm (1 inch)",
        SECTION_1_52,
        "Set the left margin to 2.5 cm or more.",
    ),
    Rule::new(
        "USPTO-04",
        V(Core::MarginRight),
        Limit::at_least(20.0, Unit::Millimeter),
        "a right side margin of at least 2.0 cm ( 3/4 inch)",
        SECTION_1_52,
        "Set the right margin to 2.0 cm or more.",
    ),
    Rule::new(
        "USPTO-05",
        V(Core::MarginBottom),
        Limit::at_least(20.0, Unit::Millimeter),
        "a bottom margin of at least 2.0 cm ( 3/4 inch)",
        SECTION_1_52,
        "Set the bottom margin to 2.0 cm or more.",
    ),
    Rule::new(
        "USPTO-06",
        V(Core::FontFamily),
        Limit::one_of(SUPPORTED_FONTS),
        "Invalid font",
        QUICK_START,
        "Use a font of the USPTO list, for example Times New Roman, or Courier New for code.",
    ),
    Rule::new(
        "USPTO-07",
        V(Core::LineSpacing),
        Limit::one_of(&["double", "one_and_half"]),
        "Lines that are 1 1/2 or double spaced",
        SECTION_1_52,
        "Set the line spacing to 1.5 lines or to double.",
    ),
    Rule::new(
        "USPTO-08",
        X(Ext::Comments),
        Limit::PROHIBITED,
        WARNED_REVISIONS,
        QUICK_START,
        "Delete the comments.",
    )
    .advisory(),
    Rule::new(
        "USPTO-09",
        X(Ext::TrackedChanges),
        Limit::PROHIBITED,
        WARNED_REVISIONS,
        QUICK_START,
        "Accept or reject each tracked change.",
    )
    .advisory(),
    Rule::new(
        "USPTO-10",
        X(Ext::ContentControls),
        Limit::PROHIBITED,
        "Contains content control",
        QUICK_START,
        "Remove the content controls and keep their text.",
    ),
    Rule::new(
        "USPTO-11",
        X(Ext::CustomXml),
        Limit::PROHIBITED,
        "Contains custom XML",
        QUICK_START,
        "Remove the custom XML parts.",
    ),
    Rule::new(
        "USPTO-12",
        X(Ext::FieldCodes),
        Limit::none_of(BLOCKED_FIELDS),
        "Automation fields",
        QUICK_START,
        "Replace each blocked field with its text.",
    ),
    Rule::new(
        "USPTO-13",
        X(Ext::LocalHyperlinks),
        Limit::PROHIBITED,
        "Hyperlink fields to local resources",
        QUICK_START,
        "Remove the links to files on your computer.",
    ),
    Rule::new(
        "USPTO-14",
        X(Ext::DuplicateParts),
        Limit::PROHIBITED,
        "Duplicate application parts",
        QUICK_START,
        "Keep one specification, one set of claims and one abstract.",
    ),
    Rule::new(
        "USPTO-15",
        X(Ext::HiddenContent),
        Limit::PROHIBITED,
        "Hidden Items",
        QUICK_START,
        "Delete the hidden text.",
    )
    .advisory(),
    Rule::new(
        "USPTO-16",
        X(Ext::Bookmarks),
        Limit::PROHIBITED,
        "Bookmarks",
        QUICK_START,
        "Delete the bookmarks.",
    )
    .advisory(),
    Rule::new(
        "USPTO-17",
        V(Core::WordLimit),
        Limit::at_most(150.0, Unit::Words),
        "preferably not exceeding 150 words in length",
        SECTION_1_72,
        "Shorten the abstract to 150 words or fewer.",
    )
    .on(Element::Abstract)
    .advisory(),
    Rule::new(
        "USPTO-18",
        X(Ext::ParagraphCount),
        Limit::exactly(1.0, Unit::Count),
        "Abstract more than on paragraph",
        QUICK_START,
        "Join the abstract into one paragraph.",
    )
    .advisory(),
    Rule::new(
        "USPTO-19",
        V(Core::ColumnCount),
        Limit::exactly(1.0, Unit::Count),
        "Only a single column of text.",
        SECTION_1_52,
        "Set the text in one column.",
    ),
    Rule::new(
        "USPTO-20",
        V(Core::PageNumbers),
        Limit::REQUIRED,
        "the pages of the specification including claims and abstract must be numbered consecutively, starting with 1",
        SECTION_1_52,
        "Number the pages from 1.",
    ),
    Rule::new(
        "USPTO-21",
        V(Core::CharLimit),
        Limit::at_most(500.0, Unit::Count),
        "The title of the invention may not exceed 500 characters in length",
        SECTION_1_72,
        "Shorten the title to 500 characters or fewer.",
    )
    .on(Element::Title),
    Rule::new(
        "USPTO-22",
        V(Core::FontSize),
        Limit::at_least(6.0, Unit::Point),
        "may be no smaller than 0.21 cm. (0.08 inch) high (e.g., a font size of 6)",
        SECTION_1_52,
        "Set all text to 6 pt or larger. The rule prefers 12 pt.",
    ),
    Rule::new(
        "USPTO-23",
        V(Core::FileFormat),
        Limit::one_of(&["docx"]),
        "specification, claims and abstracts not filed in DOCX format, including preliminary amendments filed on the same day as the application, will incur a non-DOCX surcharge.",
        PORTAL,
        "File the specification, the claims and the abstract as DOCX.",
    )
    .advisory(),
];

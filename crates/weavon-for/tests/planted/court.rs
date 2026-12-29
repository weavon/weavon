use weavon_for::CheckType as V;
use weavon_for::Element::{
    Appendix, BlockQuote, Caption, CaseName, Cover, Emphasis, Footnote, Heading, Paper,
};
use weavon_for::ExtensionCheck as X;
use weavon_for::{FactKey, Unit};

use super::{Plant, plant_each};
use crate::support::Value::{Flag, Name, Number};
use crate::support::{Doc, v, x};

const COVER: FactKey = v(V::CoverColor);

/// The chart of Rule 33.1(g): type, word limit, its rule, cover color, its rule.
pub(crate) const CHART: &[(&str, f64, &str, &str, &str)] = &[
    (
        "petition_for_a_writ_of_certiorari",
        9000.0,
        "SCOTUS-29",
        "white",
        "SCOTUS-30",
    ),
    (
        "brief_in_opposition",
        9000.0,
        "SCOTUS-31",
        "orange",
        "SCOTUS-32",
    ),
    (
        "reply_to_brief_in_opposition",
        3000.0,
        "SCOTUS-33",
        "tan",
        "SCOTUS-34",
    ),
    (
        "supplemental_brief",
        3000.0,
        "SCOTUS-35",
        "tan",
        "SCOTUS-36",
    ),
    (
        "brief_on_the_merits_for_petitioner_or_appellant",
        13000.0,
        "SCOTUS-37",
        "light blue",
        "SCOTUS-38",
    ),
    (
        "brief_on_the_merits_for_respondent_or_appellee",
        13000.0,
        "SCOTUS-39",
        "light red",
        "SCOTUS-40",
    ),
    (
        "reply_brief_on_the_merits",
        6000.0,
        "SCOTUS-41",
        "yellow",
        "SCOTUS-42",
    ),
    (
        "reply_to_plaintiff_exceptions",
        13000.0,
        "SCOTUS-43",
        "orange",
        "SCOTUS-44",
    ),
    (
        "reply_to_exceptions_by_other_party",
        13000.0,
        "SCOTUS-45",
        "yellow",
        "SCOTUS-46",
    ),
    (
        "amicus_petition_stage",
        6000.0,
        "SCOTUS-47",
        "cream",
        "SCOTUS-48",
    ),
    (
        "amicus_rule_37_6_for_petitioner_or_neither",
        9000.0,
        "SCOTUS-49",
        "light green",
        "SCOTUS-50",
    ),
    (
        "other_amicus_for_petitioner_or_neither",
        8000.0,
        "SCOTUS-51",
        "light green",
        "SCOTUS-52",
    ),
    (
        "amicus_rule_37_6_for_respondent",
        9000.0,
        "SCOTUS-53",
        "dark green",
        "SCOTUS-54",
    ),
    (
        "other_amicus_for_respondent",
        8000.0,
        "SCOTUS-55",
        "dark green",
        "SCOTUS-56",
    ),
    (
        "petition_for_rehearing",
        3000.0,
        "SCOTUS-57",
        "tan",
        "SCOTUS-58",
    ),
];

pub(crate) fn scotus(types: &[&'static str], words: f64, cover: &'static str) -> Doc {
    Doc::new(&[
        (v(V::PageWidth), Number(6.125, Unit::Inch)),
        (v(V::PageHeight), Number(9.25, Unit::Inch)),
        (v(V::TextAreaWidth), Number(4.125, Unit::Inch)),
        (v(V::TextAreaHeight), Number(7.125, Unit::Inch)),
        (v(V::MarginTop), Number(0.75, Unit::Inch)),
        (v(V::MarginBottom), Number(0.75, Unit::Inch)),
        (v(V::MarginLeft), Number(0.75, Unit::Inch)),
        (v(V::MarginRight), Number(0.75, Unit::Inch)),
        (v(V::FontFamily), Name("Century Schoolbook")),
        (v(V::FontSize), Number(12.0, Unit::Point)),
        (v(V::FontSize).on(Footnote), Number(10.0, Unit::Point)),
        (v(V::LineLeading), Number(2.0, Unit::Point)),
        (v(V::LineLeading).on(Footnote), Number(2.0, Unit::Point)),
        (x(X::RunInQuotation), Number(50.0, Unit::Words)),
        (v(V::PrintSides), Name("both")),
        (v(V::TextColor), Name("black")),
        (v(V::PaperColor), Name("white")),
        (v(V::PaperOpaque), Flag(true)),
        (v(V::PaperFinish), Name("unglazed")),
        (v(V::PaperWeight).on(Paper), Number(60.0, Unit::Pounds)),
        (v(V::PaperWeight).on(Cover), Number(65.0, Unit::Pounds)),
        (v(V::BindingEdge), Name("left")),
        (v(V::BindingPoints), Number(2.0, Unit::Count)),
        (v(V::BindingType), Name("saddle stitch")),
        (v(V::CopyCount), Number(40.0, Unit::Copies)),
        (v(V::CertificateOfCompliance), Flag(true)),
        (v(V::LengthLimitIncludes).on(Footnote), Flag(true)),
        (v(V::LengthLimitIncludes).on(Appendix), Flag(false)),
        (v(V::WordLimit), Number(words, Unit::Words)),
        (COVER, Name(cover)),
    ])
    .typed(types)
}

pub(crate) fn scotus_petition() -> Doc {
    scotus(&["petition_for_a_writ_of_certiorari"], 9000.0, "white")
}

pub(crate) fn scotus_united_states() -> Doc {
    scotus(
        &["brief_in_opposition", "document_filed_by_the_united_states"],
        9000.0,
        "gray",
    )
}

pub(crate) fn scotus_plants() -> Vec<Plant> {
    let mut plants = plant_each(
        "scotus-rule-33",
        &scotus_petition(),
        &[
            ("SCOTUS-01", v(V::PageWidth), Number(6.135, Unit::Inch)),
            ("SCOTUS-02", v(V::PageHeight), Number(9.24, Unit::Inch)),
            ("SCOTUS-03", v(V::TextAreaWidth), Number(4.135, Unit::Inch)),
            ("SCOTUS-04", v(V::TextAreaHeight), Number(7.135, Unit::Inch)),
            ("SCOTUS-05", v(V::MarginTop), Number(0.74, Unit::Inch)),
            ("SCOTUS-06", v(V::MarginBottom), Number(0.74, Unit::Inch)),
            ("SCOTUS-07", v(V::MarginLeft), Number(0.74, Unit::Inch)),
            ("SCOTUS-08", v(V::MarginRight), Number(0.74, Unit::Inch)),
            ("SCOTUS-09", v(V::FontFamily), Name("Times New Roman")),
            ("SCOTUS-10", v(V::FontSize), Number(11.9, Unit::Point)),
            (
                "SCOTUS-11",
                v(V::FontSize).on(Footnote),
                Number(9.9, Unit::Point),
            ),
            ("SCOTUS-12", v(V::LineLeading), Number(1.9, Unit::Point)),
            (
                "SCOTUS-13",
                v(V::LineLeading).on(Footnote),
                Number(1.9, Unit::Point),
            ),
            ("SCOTUS-14", x(X::RunInQuotation), Number(51.0, Unit::Words)),
            ("SCOTUS-15", v(V::PrintSides), Name("single")),
            ("SCOTUS-16", v(V::TextColor), Name("blue")),
            ("SCOTUS-17", v(V::PaperColor), Name("cream")),
            ("SCOTUS-18", v(V::PaperOpaque), Flag(false)),
            ("SCOTUS-19", v(V::PaperFinish), Name("glossy")),
            (
                "SCOTUS-20",
                v(V::PaperWeight).on(Paper),
                Number(59.0, Unit::Pounds),
            ),
            (
                "SCOTUS-21",
                v(V::PaperWeight).on(Cover),
                Number(66.0, Unit::Pounds),
            ),
            ("SCOTUS-22", v(V::BindingEdge), Name("top")),
            ("SCOTUS-23", v(V::BindingPoints), Number(1.0, Unit::Count)),
            ("SCOTUS-24", v(V::BindingType), Name("spiral")),
            ("SCOTUS-25", v(V::CopyCount), Number(39.0, Unit::Copies)),
            ("SCOTUS-26", v(V::CertificateOfCompliance), Flag(false)),
            (
                "SCOTUS-27",
                v(V::LengthLimitIncludes).on(Footnote),
                Flag(false),
            ),
            (
                "SCOTUS-28",
                v(V::LengthLimitIncludes).on(Appendix),
                Flag(true),
            ),
        ],
    );
    for (name, words, word_rule, cover, cover_rule) in CHART {
        plants.extend(plant_each(
            "scotus-rule-33",
            &scotus(&[name], *words, cover),
            &[
                (word_rule, v(V::WordLimit), Number(words + 1.0, Unit::Words)),
                (cover_rule, COVER, Name("purple")),
            ],
        ));
    }
    plants.extend(plant_each(
        "scotus-rule-33",
        &scotus(&["other"], 20000.0, "tan"),
        &[("SCOTUS-59", COVER, Name("white"))],
    ));
    plants.extend(plant_each(
        "scotus-rule-33",
        &scotus_united_states(),
        &[("SCOTUS-60", COVER, Name("orange"))],
    ));
    plants
}

pub(crate) fn frap(types: &[&'static str], pages: f64, cover: &'static str) -> Doc {
    Doc::new(&[
        (v(V::PageWidth), Number(8.5, Unit::Inch)),
        (v(V::PageHeight), Number(11.0, Unit::Inch)),
        (v(V::MarginTop), Number(1.0, Unit::Inch)),
        (v(V::MarginBottom), Number(1.0, Unit::Inch)),
        (v(V::MarginLeft), Number(1.0, Unit::Inch)),
        (v(V::MarginRight), Number(1.0, Unit::Inch)),
        (v(V::MarginContentPolicy), Flag(false)),
        (v(V::LineSpacing), Name("double")),
        (v(V::LineSpacing).on(BlockQuote), Name("single")),
        (v(V::LineSpacing).on(Heading), Name("single")),
        (v(V::LineSpacing).on(Footnote), Name("single")),
        (v(V::BlockQuoteIndentThreshold), Number(3.0, Unit::Lines)),
        (v(V::TypefaceSpacing), Name("proportional")),
        (v(V::FontSerifStyle), Name("serif")),
        (v(V::FontSerifStyle).on(Heading), Name("sans-serif")),
        (v(V::FontSerifStyle).on(Caption), Name("sans-serif")),
        (v(V::FontSize), Number(14.0, Unit::Point)),
        (v(V::FontSize).on(Footnote), Number(14.0, Unit::Point)),
        (v(V::TextStyle), Name("plain roman")),
        (v(V::TextStyle).on(Emphasis), Name("bold")),
        (v(V::TextStyle).on(CaseName), Name("italic")),
        (v(V::PaperOpaque), Flag(true)),
        (v(V::PaperFinish), Name("unglazed")),
        (x(X::LightPaper), Flag(true)),
        (v(V::TextColor), Name("black")),
        (v(V::PrintSides), Name("single")),
        (v(V::LengthLimitIncludes).on(Heading), Flag(true)),
        (v(V::LengthLimitIncludes).on(Footnote), Flag(true)),
        (v(V::LengthLimitIncludes).on(BlockQuote), Flag(true)),
        (v(V::LengthLimitIncludes).on(Cover), Flag(false)),
        (v(V::PageLimit), Number(pages, Unit::Pages)),
        (v(V::WordLimit), Number(260.0 * pages, Unit::Words)),
        (v(V::CertificateOfCompliance), Flag(false)),
        (COVER, Name(cover)),
    ])
    .typed(types)
}

pub(crate) fn frap_appellant() -> Doc {
    frap(&["principal_brief", "appellant_brief"], 30.0, "blue")
}

pub(crate) fn frap_monospaced() -> Doc {
    frap_appellant()
        .with(v(V::TypefaceSpacing), Name("monospaced"))
        .with(v(V::MonospacedPitch), Number(10.5, Unit::Cpi))
        .with(v(V::FontSize), Number(12.0, Unit::Point))
        .with(v(V::FontSize).on(Footnote), Number(12.0, Unit::Point))
        .with(v(V::FontSerifStyle), Name("sans-serif"))
        .with(v(V::LineLimit), Number(1300.0, Unit::Lines))
}

/// The cover rule, the types of the brief and its cover color.
pub(crate) const FRAP_COVERS: &[(&str, &[&str], &str)] = &[
    ("FRAP-30", &["principal_brief", "appellant_brief"], "blue"),
    ("FRAP-31", &["principal_brief", "appellee_brief"], "red"),
    ("FRAP-32", &["principal_brief", "intervenor_brief"], "green"),
    ("FRAP-33", &["amicus_brief"], "green"),
    ("FRAP-34", &["reply_brief"], "gray"),
    ("FRAP-35", &["supplemental_brief"], "tan"),
];

pub(crate) fn frap_plants() -> Vec<Plant> {
    let mut plants = plant_each(
        "frap-rule-32",
        &frap_appellant(),
        &[
            ("FRAP-01", v(V::PageWidth), Number(8.49, Unit::Inch)),
            ("FRAP-02", v(V::PageHeight), Number(11.01, Unit::Inch)),
            ("FRAP-03", v(V::MarginTop), Number(0.99, Unit::Inch)),
            ("FRAP-04", v(V::MarginBottom), Number(0.99, Unit::Inch)),
            ("FRAP-05", v(V::MarginLeft), Number(0.99, Unit::Inch)),
            ("FRAP-06", v(V::MarginRight), Number(0.99, Unit::Inch)),
            ("FRAP-07", v(V::MarginContentPolicy), Flag(true)),
            ("FRAP-08", v(V::LineSpacing), Name("single")),
            ("FRAP-09", v(V::LineSpacing).on(BlockQuote), Name("triple")),
            ("FRAP-10", v(V::LineSpacing).on(Heading), Name("triple")),
            ("FRAP-11", v(V::LineSpacing).on(Footnote), Name("triple")),
            (
                "FRAP-12",
                v(V::BlockQuoteIndentThreshold),
                Number(2.0, Unit::Lines),
            ),
            ("FRAP-13", v(V::FontSerifStyle), Name("sans-serif")),
            ("FRAP-14", v(V::FontSerifStyle).on(Heading), Name("script")),
            ("FRAP-15", v(V::FontSerifStyle).on(Caption), Name("script")),
            (
                "FRAP-16",
                v(V::FontSize).on(Footnote),
                Number(13.9, Unit::Point),
            ),
            ("FRAP-18", v(V::TextStyle), Name("italic")),
            ("FRAP-19", v(V::TextStyle).on(Emphasis), Name("all caps")),
            ("FRAP-20", v(V::TextStyle).on(CaseName), Name("plain roman")),
            ("FRAP-21", v(V::PaperOpaque), Flag(false)),
            ("FRAP-22", v(V::PaperFinish), Name("glossy")),
            ("FRAP-23", x(X::LightPaper), Flag(false)),
            ("FRAP-24", v(V::TextColor), Name("gray")),
            ("FRAP-25", v(V::PrintSides), Name("both")),
            (
                "FRAP-26",
                v(V::LengthLimitIncludes).on(Heading),
                Flag(false),
            ),
            (
                "FRAP-27",
                v(V::LengthLimitIncludes).on(Footnote),
                Flag(false),
            ),
            (
                "FRAP-28",
                v(V::LengthLimitIncludes).on(BlockQuote),
                Flag(false),
            ),
            ("FRAP-29", v(V::LengthLimitIncludes).on(Cover), Flag(true)),
        ],
    );
    plants.extend(plant_each(
        "frap-rule-32",
        &frap_monospaced(),
        &[("FRAP-17", v(V::MonospacedPitch), Number(10.6, Unit::Cpi))],
    ));
    for (rule, types, cover) in FRAP_COVERS {
        plants.extend(plant_each(
            "frap-rule-32",
            &frap(types, 15.0, cover),
            &[(*rule, COVER, Name("white"))],
        ));
    }
    for length in LENGTHS {
        let long = length
            .brief(length.pages + 1.0)
            .with(v(V::WordLimit), Number(length.words, Unit::Words));
        plants.extend(plant_each(
            "frap-rule-32",
            &long,
            &[(
                length.certificate_rule,
                v(V::CertificateOfCompliance),
                Flag(false),
            )],
        ));
        plants.extend(plant_each(
            "frap-rule-32",
            &long.with(v(V::CertificateOfCompliance), Flag(true)),
            &[(
                length.lead_rule,
                v(V::WordLimit),
                Number(length.words + 1.0, Unit::Words),
            )],
        ));
    }
    plants
}

/// The three ways to meet a length limit of Rule 32(a)(7). `lead_rule` reports the failure of
/// all three.
pub(crate) struct Length {
    pub(crate) types: &'static [&'static str],
    pub(crate) cover: &'static str,
    pub(crate) words: f64,
    pub(crate) pages: f64,
    pub(crate) lines: f64,
    pub(crate) lead_rule: &'static str,
    pub(crate) certificate_rule: &'static str,
}

impl Length {
    pub(crate) fn brief(&self, pages: f64) -> Doc {
        frap(self.types, pages, self.cover)
    }
}

pub(crate) const LENGTHS: &[Length] = &[
    Length {
        types: &["principal_brief", "appellant_brief"],
        cover: "blue",
        words: 13000.0,
        pages: 30.0,
        lines: 1300.0,
        lead_rule: "FRAP-36",
        certificate_rule: "FRAP-45",
    },
    Length {
        types: &["reply_brief"],
        cover: "gray",
        words: 6500.0,
        pages: 15.0,
        lines: 650.0,
        lead_rule: "FRAP-39",
        certificate_rule: "FRAP-46",
    },
    Length {
        types: &["amicus_brief"],
        cover: "green",
        words: 6500.0,
        pages: 15.0,
        lines: 650.0,
        lead_rule: "FRAP-42",
        certificate_rule: "FRAP-47",
    },
];

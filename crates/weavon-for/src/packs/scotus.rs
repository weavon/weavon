use crate::check::Check::{Extension as X, Vocabulary as V};
use crate::extension::ExtensionCheck as Ext;
use crate::pack::{DestinationPack, PackBacking, Source};
use crate::rule::{Condition, Limit, Rule};
use crate::scope::Element;
use crate::unit::Unit;
use crate::vocabulary::CheckType as Core;

const RULES_PDF: &str = "https://www.supremecourt.gov/filingandrules/2026RulesoftheCourt_WEB.pdf";

pub(super) const PACK: DestinationPack<'static> = DestinationPack {
    id: "scotus-rule-33",
    title: "Supreme Court Rule 33.1",
    sources: &[Source {
        title: "Rules of the Supreme Court of the United States, adopted 2026-02-17",
        url: RULES_PDF,
        publication_date: Some("2026-02-17"),
        effective_date: Some("2026-03-16"),
    }],
    verified_date: "2026-12-25",
    backing: PackBacking::SpecOnly {
        rules: RULES,
        type_choices: TYPE_CHOICES,
    },
};

/// A second type beside the type of the chart. The cover is then gray for each row.
const UNITED_STATES: &str = "document_filed_by_the_united_states";

const TYPE_CHOICES: &[&[&str]] = &[&[
    "petition_for_a_writ_of_certiorari",
    "brief_in_opposition",
    "reply_to_brief_in_opposition",
    "supplemental_brief",
    "brief_on_the_merits_for_petitioner_or_appellant",
    "brief_on_the_merits_for_respondent_or_appellee",
    "reply_brief_on_the_merits",
    "reply_to_plaintiff_exceptions",
    "reply_to_exceptions_by_other_party",
    "amicus_petition_stage",
    "amicus_rule_37_6_for_petitioner_or_neither",
    "other_amicus_for_petitioner_or_neither",
    "amicus_rule_37_6_for_respondent",
    "other_amicus_for_respondent",
    "petition_for_rehearing",
    "other",
]];

/// The rule permits a Century family and names three of them as examples.
const CENTURY: &[&str] = &[
    "century",
    "century_expanded",
    "century_schoolbook",
    "new_century_schoolbook",
];

const PAGE: &str =
    "every document filed with the Court shall be prepared in a 6⅛- by 9¼-inch booklet format";
const TEXT_FIELD: &str = "The text field, including footnotes, may not exceed 4⅛ by 7⅛ inches.";
const MARGINS: &str = "shall have margins of at least three-fourths of an inch on all sides.";
const TEXT_TYPE: &str = "shall be typeset in a Century family (e. g., Century Expanded, New Century Schoolbook, or Century Schoolbook) 12-point type with 2-point or more leading between lines.";
const FOOTNOTE_TYPE: &str =
    "The typeface of footnotes shall be 10-point type with 2-point or more leading between lines.";
const IMAGE: &str = "The process used must produce a clear, black image on white paper.";
const PAPER: &str = "Every booklet-format document shall be produced on paper that is opaque, unglazed, and not less than 60 pounds in weight";
const BINDING: &str =
    "The document shall be bound firmly in at least two places along the left margin";
const ROW_I: &str = "(i) Petition for a Writ of Certiorari (Rule 14); Motion for Leave to File a Bill of Complaint and Brief in Support (Rule 17.3); Jurisdictional Statement (Rule 18.3); Petition for an Extraordinary Writ (Rule 20.2) 9,000 white";
const ROW_II: &str = "(ii) Brief in Opposition (Rule 15.3); Brief in Opposition to Motion for Leave to File an Original Action (Rule 17.5); Motion to Dismiss or Affirm (Rule 18.6); Brief in Opposition to Mandamus or Prohibition (Rule 20.3(b)); Response to a Petition for Habeas Corpus (Rule 20.4); Respondent’s Brief in Support of Certiorari (Rule 12.6) 9,000 orange";
const ROW_III: &str = "(iii) Reply to Brief in Opposition (Rules 15.6 and 17.5); Brief Opposing a Motion to Dismiss or Affirm (Rule 18.8) 3,000 tan";
const ROW_IV: &str = "(iv) Supplemental Brief (Rules 15.8, 17, 18.10, and 25.6) 3,000 tan";
const ROW_V: &str = "(v) Brief on the Merits for Petitioner or Appellant (Rule 24); Exceptions by Plaintiff to Report of Special Master (Rule 17) 13,000 light blue";
const ROW_VI: &str = "(vi) Brief on the Merits for Respondent or Appellee (Rule 24.2); Brief on the Merits for Respondent or Appellee Supporting Petitioner or Appellant (Rule 12.6); Exceptions by Party Other Than Plaintiff to Report of Special Master (Rule 17) 13,000 light red";
const ROW_VII: &str = "(vii) Reply Brief on the Merits (Rule 24.4) 6,000 yellow";
const ROW_VIII: &str =
    "(viii) Reply to Plaintiff’s Exceptions to Report of Special Master (Rule 17) 13,000 orange";
const ROW_IX: &str = "(ix) Reply to Exceptions by Party Other Than Plaintiff to Report of Special Master (Rule 17) 13,000 yellow";
const ROW_X: &str = "(x) Brief for an Amicus Curiae at the Petition Stage or pertaining to a Motion for Leave to file a Bill of Complaint (Rule 37.2) 6,000 cream";
const ROW_XI: &str = "(xi) Brief for an Amicus Curiae Identified in Rule 37.6 in Support of the Plaintiff, Petitioner, or Appellant, or in Support of Neither Party, on the Merits or in an Original Action at the Exceptions Stage (Rule 37.3) 9,000 light green";
const ROW_XII: &str = "(xii) Brief for any Other Amicus Curiae in Support of the Plaintiff, Petitioner, or Appellant, or in Support of Neither Party, on the Merits or in an Original Action at the Exceptions Stage (Rule 37.3) 8,000 light green";
const ROW_XIII: &str = "(xiii) Brief for an Amicus Curiae Identified in Rule 37.6 in Support of the Defendant, Respondent, or Appellee, on the Merits or in an Original Action at the Exceptions Stage (Rule 37.3) 9,000 dark green";
const ROW_XIV: &str = "(xiv) Brief for any Other Amicus Curiae in Support of the Defendant, Respondent, or Appellee, on the Merits or in an Original Action at the Exceptions Stage (Rule 37.3) 8,000 dark green";
const ROW_XV: &str = "(xv) Petition for Rehearing (Rule 44) 3,000 tan";

const fn word_limit(
    id: &'static str,
    document_type: &'static str,
    words: f64,
    row: &'static str,
) -> Rule<'static> {
    Rule::new(
        id,
        V(Core::WordLimit),
        Limit::at_most(words, Unit::Words),
        row,
        RULES_PDF,
        "Shorten the document to the word limit of the chart in Rule 33.1(g).",
    )
    .for_type(document_type)
}

const fn cover(
    id: &'static str,
    document_type: &'static str,
    color: &'static str,
    row: &'static str,
) -> Rule<'static> {
    Rule::new(
        id,
        V(Core::CoverColor),
        Limit::is(color),
        row,
        RULES_PDF,
        "Use the cover color of the chart in Rule 33.1(g).",
    )
    .for_type(document_type)
    .when(Condition::NotType(UNITED_STATES))
}

const RULES: &[Rule<'static>] = &[
    Rule::new(
        "SCOTUS-01",
        V(Core::PageWidth),
        Limit::exactly(6.125, Unit::Inch),
        PAGE,
        RULES_PDF,
        "Trim the booklet to 6 1/8 by 9 1/4 in.",
    ),
    Rule::new(
        "SCOTUS-02",
        V(Core::PageHeight),
        Limit::exactly(9.25, Unit::Inch),
        PAGE,
        RULES_PDF,
        "Trim the booklet to 6 1/8 by 9 1/4 in.",
    ),
    Rule::new(
        "SCOTUS-03",
        V(Core::TextAreaWidth),
        Limit::at_most(4.125, Unit::Inch),
        TEXT_FIELD,
        RULES_PDF,
        "Set the text field, with the footnotes, to 4 1/8 in wide or less.",
    ),
    Rule::new(
        "SCOTUS-04",
        V(Core::TextAreaHeight),
        Limit::at_most(7.125, Unit::Inch),
        TEXT_FIELD,
        RULES_PDF,
        "Set the text field, with the footnotes, to 7 1/8 in high or less.",
    ),
    Rule::new(
        "SCOTUS-05",
        V(Core::MarginTop),
        Limit::at_least(0.75, Unit::Inch),
        MARGINS,
        RULES_PDF,
        "Set the top margin to 3/4 in or more.",
    ),
    Rule::new(
        "SCOTUS-06",
        V(Core::MarginBottom),
        Limit::at_least(0.75, Unit::Inch),
        MARGINS,
        RULES_PDF,
        "Set the bottom margin to 3/4 in or more.",
    ),
    Rule::new(
        "SCOTUS-07",
        V(Core::MarginLeft),
        Limit::at_least(0.75, Unit::Inch),
        MARGINS,
        RULES_PDF,
        "Set the left margin to 3/4 in or more.",
    ),
    Rule::new(
        "SCOTUS-08",
        V(Core::MarginRight),
        Limit::at_least(0.75, Unit::Inch),
        MARGINS,
        RULES_PDF,
        "Set the right margin to 3/4 in or more.",
    ),
    Rule::new(
        "SCOTUS-09",
        V(Core::FontFamily),
        Limit::one_of(CENTURY),
        TEXT_TYPE,
        RULES_PDF,
        "Set the text in a Century family, for example Century Schoolbook.",
    ),
    Rule::new(
        "SCOTUS-10",
        V(Core::FontSize),
        Limit::exactly(12.0, Unit::Point),
        TEXT_TYPE,
        RULES_PDF,
        "Set the text in 12 pt type.",
    ),
    Rule::new(
        "SCOTUS-11",
        V(Core::FontSize),
        Limit::exactly(10.0, Unit::Point),
        FOOTNOTE_TYPE,
        RULES_PDF,
        "Set the footnotes in 10 pt type.",
    )
    .on(Element::Footnote),
    Rule::new(
        "SCOTUS-12",
        V(Core::LineLeading),
        Limit::at_least(2.0, Unit::Point),
        TEXT_TYPE,
        RULES_PDF,
        "Add 2 pt or more between the lines, for example 12 pt type on 14 pt lines.",
    ),
    Rule::new(
        "SCOTUS-13",
        V(Core::LineLeading),
        Limit::at_least(2.0, Unit::Point),
        FOOTNOTE_TYPE,
        RULES_PDF,
        "Add 2 pt or more between the lines, for example 10 pt type on 12 pt lines.",
    )
    .on(Element::Footnote),
    Rule::new(
        "SCOTUS-14",
        X(Ext::RunInQuotation),
        Limit::at_most(50.0, Unit::Words),
        "Quotations in excess of 50 words shall be indented.",
        RULES_PDF,
        "Set each quotation of more than 50 words as an indented block.",
    ),
    Rule::new(
        "SCOTUS-15",
        V(Core::PrintSides),
        Limit::is("both"),
        "The text of the document must appear on both sides of the page.",
        RULES_PDF,
        "Print the booklet on both sides of the page.",
    ),
    Rule::new(
        "SCOTUS-16",
        V(Core::TextColor),
        Limit::is("black"),
        IMAGE,
        RULES_PDF,
        "Print the text in black.",
    ),
    Rule::new(
        "SCOTUS-17",
        V(Core::PaperColor),
        Limit::is("white"),
        IMAGE,
        RULES_PDF,
        "Print on white paper.",
    ),
    Rule::new(
        "SCOTUS-18",
        V(Core::PaperOpaque),
        Limit::REQUIRED,
        PAPER,
        RULES_PDF,
        "Print on opaque paper.",
    ),
    Rule::new(
        "SCOTUS-19",
        V(Core::PaperFinish),
        Limit::is("unglazed"),
        PAPER,
        RULES_PDF,
        "Print on unglazed paper.",
    ),
    Rule::new(
        "SCOTUS-20",
        V(Core::PaperWeight),
        Limit::at_least(60.0, Unit::Pounds),
        PAPER,
        RULES_PDF,
        "Print on paper of 60 lb or more.",
    ),
    Rule::new(
        "SCOTUS-21",
        V(Core::PaperWeight),
        Limit::exactly(65.0, Unit::Pounds),
        "Every booklet-format document shall have a suitable cover consisting of 65-pound weight paper",
        RULES_PDF,
        "Print the cover on 65 lb paper.",
    )
    .on(Element::Cover),
    Rule::new(
        "SCOTUS-22",
        V(Core::BindingEdge),
        Limit::is("left"),
        BINDING,
        RULES_PDF,
        "Bind the booklet along the left margin.",
    ),
    Rule::new(
        "SCOTUS-23",
        V(Core::BindingPoints),
        Limit::at_least(2.0, Unit::Count),
        BINDING,
        RULES_PDF,
        "Bind the booklet in two or more places.",
    ),
    Rule::new(
        "SCOTUS-24",
        V(Core::BindingType),
        Limit::none_of(&["metal", "plastic", "spiral", "string"]),
        "Spiral, plastic, metal, or string bindings may not be used.",
        RULES_PDF,
        "Use a saddle stitch or a perfect binding.",
    ),
    Rule::new(
        "SCOTUS-25",
        V(Core::CopyCount),
        Limit::exactly(40.0, Unit::Copies),
        "Forty copies of a booklet-format document shall be filed.",
        RULES_PDF,
        "File 40 copies.",
    ),
    Rule::new(
        "SCOTUS-26",
        V(Core::CertificateOfCompliance),
        Limit::REQUIRED,
        "A document prepared under Rule 33.1 must be accompanied by a certificate signed by the attorney, the unrepresented party, or the preparer of the document stating that the brief complies with the word limitations.",
        RULES_PDF,
        "Add a signed certificate that states the number of words.",
    ),
    Rule::new(
        "SCOTUS-27",
        V(Core::LengthLimitIncludes),
        Limit::REQUIRED,
        "The word limits include footnotes.",
        RULES_PDF,
        "Count the words of the footnotes.",
    )
    .on(Element::Footnote),
    Rule::new(
        "SCOTUS-28",
        V(Core::LengthLimitIncludes),
        Limit::PROHIBITED,
        "The word limits do not include the questions presented, the list of parties and the corporate disclosure statement, the table of contents, the table of cited authorities, the listing of counsel at the end of the document, or any appendix.",
        RULES_PDF,
        "Leave the appendix out of the word count.",
    )
    .on(Element::Appendix),
    word_limit("SCOTUS-29", "petition_for_a_writ_of_certiorari", 9000.0, ROW_I),
    cover("SCOTUS-30", "petition_for_a_writ_of_certiorari", "white", ROW_I),
    word_limit("SCOTUS-31", "brief_in_opposition", 9000.0, ROW_II),
    cover("SCOTUS-32", "brief_in_opposition", "orange", ROW_II),
    word_limit("SCOTUS-33", "reply_to_brief_in_opposition", 3000.0, ROW_III),
    cover("SCOTUS-34", "reply_to_brief_in_opposition", "tan", ROW_III),
    word_limit("SCOTUS-35", "supplemental_brief", 3000.0, ROW_IV),
    cover("SCOTUS-36", "supplemental_brief", "tan", ROW_IV),
    word_limit("SCOTUS-37", "brief_on_the_merits_for_petitioner_or_appellant", 13000.0, ROW_V),
    cover("SCOTUS-38", "brief_on_the_merits_for_petitioner_or_appellant", "light_blue", ROW_V),
    word_limit("SCOTUS-39", "brief_on_the_merits_for_respondent_or_appellee", 13000.0, ROW_VI),
    cover("SCOTUS-40", "brief_on_the_merits_for_respondent_or_appellee", "light_red", ROW_VI),
    word_limit("SCOTUS-41", "reply_brief_on_the_merits", 6000.0, ROW_VII),
    cover("SCOTUS-42", "reply_brief_on_the_merits", "yellow", ROW_VII),
    word_limit("SCOTUS-43", "reply_to_plaintiff_exceptions", 13000.0, ROW_VIII),
    cover("SCOTUS-44", "reply_to_plaintiff_exceptions", "orange", ROW_VIII),
    word_limit("SCOTUS-45", "reply_to_exceptions_by_other_party", 13000.0, ROW_IX),
    cover("SCOTUS-46", "reply_to_exceptions_by_other_party", "yellow", ROW_IX),
    word_limit("SCOTUS-47", "amicus_petition_stage", 6000.0, ROW_X),
    cover("SCOTUS-48", "amicus_petition_stage", "cream", ROW_X),
    word_limit("SCOTUS-49", "amicus_rule_37_6_for_petitioner_or_neither", 9000.0, ROW_XI),
    cover("SCOTUS-50", "amicus_rule_37_6_for_petitioner_or_neither", "light_green", ROW_XI),
    word_limit("SCOTUS-51", "other_amicus_for_petitioner_or_neither", 8000.0, ROW_XII),
    cover("SCOTUS-52", "other_amicus_for_petitioner_or_neither", "light_green", ROW_XII),
    word_limit("SCOTUS-53", "amicus_rule_37_6_for_respondent", 9000.0, ROW_XIII),
    cover("SCOTUS-54", "amicus_rule_37_6_for_respondent", "dark_green", ROW_XIII),
    word_limit("SCOTUS-55", "other_amicus_for_respondent", 8000.0, ROW_XIV),
    cover("SCOTUS-56", "other_amicus_for_respondent", "dark_green", ROW_XIV),
    word_limit("SCOTUS-57", "petition_for_rehearing", 3000.0, ROW_XV),
    cover("SCOTUS-58", "petition_for_rehearing", "tan", ROW_XV),
    cover(
        "SCOTUS-59",
        "other",
        "tan",
        "A joint appendix, answer to a bill of complaint, motion for leave to intervene, and any other document not listed in subparagraph 1(g) of this Rule shall have a tan cover.",
    ),
    Rule::new(
        "SCOTUS-60",
        V(Core::CoverColor),
        Limit::is("gray"),
        "A document filed by the United States, or by any other federal party represented by the Solicitor General, shall have a gray cover.",
        RULES_PDF,
        "Use a gray cover.",
    )
    .for_type(UNITED_STATES),
];

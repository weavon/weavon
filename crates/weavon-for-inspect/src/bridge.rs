//! Turns measurements into the facts that `weavon-for` compares with the rules of a destination.

mod docx;
mod image;
mod pdf;
mod vocabulary;

use std::collections::BTreeSet;
use std::fmt;

pub use vocabulary::{Check, Element, FileKind, Unit};

use crate::docx_inspect::{DocxFacts, inspect_docx, is_docx};
use crate::error::{InspectError, Limits};
use crate::image_inspect::{ImageFacts, inspect_image};
use crate::pdf_inspect::{ColorModel, PdfFacts, inspect_pdf, is_pdf};
use crate::role::TextRole;

const BYTES_PER_MEGABYTE: f64 = 1_048_576.0;

/// A measured value.
#[derive(Debug, Clone, PartialEq)]
pub enum FactValue {
    /// A number with its unit.
    Measure(f64, Unit),
    /// A name, for example a font family.
    Name(String),
    /// Whether a feature is present.
    Flag(bool),
}

impl fmt::Display for FactValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Measure(value, unit) => {
                let rounded = if value.abs() < f64::MAX / 1000.0 {
                    (value * 1000.0).round() / 1000.0
                } else {
                    *value
                };
                write!(f, "{rounded} {unit}")
            }
            Self::Name(name) => f.write_str(name),
            Self::Flag(present) => write!(f, "{present}"),
        }
    }
}

/// One value that a check can compare with a rule.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedFact {
    /// What was measured.
    pub check: Check,
    /// The part of the document.
    pub element: Element,
    /// The file of the submission.
    pub file_kind: FileKind,
    /// The value.
    pub value: FactValue,
    /// The first place that has this value, for example `p12` for a page or
    /// `word/document.xml` for the main text. `None` means the whole file.
    pub place: Option<String>,
}

/// A check that has no complete measurement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    /// The check.
    pub check: Check,
    /// The reason.
    pub reason: String,
}

/// The facts of one file, in the vocabulary of `weavon-for`.
///
/// Each of the 88 checks has a fact or a gap, so nothing is missing without a reason. A check
/// that covers more than one element can have both: facts for some elements, and a gap that
/// names a different one. A measurement of only a part of the file is a gap and never a fact,
/// so a rule cannot pass on it.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedFactSet {
    /// The file of the submission. A TIFF or EPS figure has its own kind.
    pub file_kind: FileKind,
    /// Equal values share one fact unless each location needs a separate correction.
    pub facts: Vec<ExtractedFact>,
    /// The checks that need a different measurement, each with the reason.
    pub gaps: Vec<Gap>,
    /// The parts that the file does not have. A rule on them does not apply.
    pub absent_elements: BTreeSet<Element>,
    /// The kinds of file that a submission of only this file does not have. A different file of
    /// the submission can have the kind.
    pub absent_files: BTreeSet<FileKind>,
    /// The PDF/X version that a PDF claims, for example `PDF/X-1a:2001`. The `file_format` fact
    /// of the file is `pdf`. Use the claim in its place for a destination that lists PDF/X
    /// versions.
    pub claimed_format: Option<String>,
}

impl ExtractedFactSet {
    /// The values of a check.
    pub fn values(&self, check: Check) -> impl Iterator<Item = &FactValue> {
        self.facts
            .iter()
            .filter(move |fact| fact.check == check)
            .map(|fact| &fact.value)
    }

    /// The reason that a check has no complete measurement.
    #[must_use]
    pub fn gap(&self, check: Check) -> Option<&str> {
        let gap = self.gaps.iter().find(|gap| gap.check == check)?;
        Some(&gap.reason)
    }

    /// The facts of a PDF file.
    #[must_use]
    pub fn from_pdf(facts: &PdfFacts, file_kind: FileKind) -> Self {
        pdf::facts(facts, file_kind)
    }

    /// The facts of a DOCX file.
    #[must_use]
    pub fn from_docx(facts: &DocxFacts, file_kind: FileKind) -> Self {
        docx::facts(facts, file_kind)
    }

    /// The facts of a figure file. The kind [`FileKind::Figure`] becomes the kind for TIFF or
    /// EPS when the figure has that format.
    #[must_use]
    pub fn from_image(facts: &ImageFacts, file_kind: FileKind) -> Self {
        image::facts(facts, file_kind)
    }
}

/// Measures a PDF, a DOCX file or a figure. The first bytes of the file tell the format.
///
/// # Errors
///
/// Returns [`InspectError`] when the format is a different one, when the structure of the file
/// is damaged, or when the file is over a limit.
pub fn inspect(
    bytes: &[u8],
    file_kind: FileKind,
    limits: Limits,
) -> Result<ExtractedFactSet, InspectError> {
    Ok(if is_docx(bytes) {
        ExtractedFactSet::from_docx(&inspect_docx(bytes, limits)?, file_kind)
    } else if is_pdf(bytes) {
        ExtractedFactSet::from_pdf(&inspect_pdf(bytes, limits)?, file_kind)
    } else {
        ExtractedFactSet::from_image(&inspect_image(bytes, limits)?, file_kind)
    })
}

/// Measures a document submission (DOCX or PDF). An image passed as a document records its
/// file format without pulling in figure parsers.
///
/// # Errors
///
/// Returns [`InspectError`] when the format is unknown, damaged, or over a limit.
pub fn inspect_document(bytes: &[u8], limits: Limits) -> Result<ExtractedFactSet, InspectError> {
    Ok(if is_docx(bytes) {
        ExtractedFactSet::from_docx(&inspect_docx(bytes, limits)?, FileKind::Document)
    } else if is_pdf(bytes) {
        ExtractedFactSet::from_pdf(&inspect_pdf(bytes, limits)?, FileKind::Document)
    } else if let Some(name) = crate::image_inspect::sniff_image_format(bytes) {
        let mut out = Recorder::new(FileKind::Document);
        out.file(name, Some(bytes.len() as u64), false);
        out.finish("the file is an image, and an image has no pages of text")
    } else {
        return Err(InspectError::UnknownFormat);
    })
}

/// Collects facts and gaps. It keeps the first place of each value.
struct Recorder {
    set: ExtractedFactSet,
    /// Bitmask of checks whose facts are incomplete (`Check` has 88 variants).
    withdrawn: u128,
}

fn same_value(a: &FactValue, b: &FactValue) -> bool {
    match (a, b) {
        (FactValue::Measure(av, au), FactValue::Measure(bv, bu)) => {
            au == bu && av.to_bits() == bv.to_bits()
        }
        (FactValue::Name(an), FactValue::Name(bn)) => an == bn,
        (FactValue::Flag(af), FactValue::Flag(bf)) => af == bf,
        _ => false,
    }
}

impl Recorder {
    fn new(file_kind: FileKind) -> Self {
        Self {
            set: ExtractedFactSet {
                file_kind,
                facts: Vec::new(),
                gaps: Vec::new(),
                absent_elements: BTreeSet::new(),
                absent_files: BTreeSet::new(),
                claimed_format: None,
            },
            withdrawn: 0,
        }
    }

    #[inline(never)]
    fn fact_in(
        &mut self,
        file_kind: FileKind,
        (check, element): (Check, Element),
        value: FactValue,
        place: Option<String>,
    ) {
        if self.set.facts.iter().any(|f| {
            f.check == check
                && f.element == element
                && f.file_kind == file_kind
                && same_value(&f.value, &value)
        }) {
            return;
        }
        self.each_in(file_kind, (check, element), value, place);
    }

    /// Records a value again for each place that has it.
    #[inline(never)]
    fn each_in(
        &mut self,
        file_kind: FileKind,
        (check, element): (Check, Element),
        value: FactValue,
        place: Option<String>,
    ) {
        match &value {
            FactValue::Measure(number, unit) => {
                let count = matches!(unit, Unit::Pixel | Unit::Pages | Unit::Words | Unit::Count);
                if !number.is_finite() || *number < 0.0 || (count && number.fract() != 0.0) {
                    return self.gap(check, "the file gives an invalid measurement");
                }
            }
            FactValue::Name(name) if !name.chars().any(char::is_alphanumeric) => {
                return self.gap(check, "the name has no letter or digit");
            }
            _ => {}
        }
        self.set.facts.push(ExtractedFact {
            check,
            element,
            file_kind,
            value,
            place,
        });
    }

    fn fact(&mut self, key: (Check, Element), value: FactValue, place: Option<String>) {
        self.fact_in(self.set.file_kind, key, value, place);
    }

    fn measure(&mut self, key: (Check, Element), value: f64, unit: Unit, place: Option<String>) {
        self.fact(key, FactValue::Measure(value, unit), place);
    }

    fn flag(&mut self, key: (Check, Element), is_present: bool) {
        self.fact(key, FactValue::Flag(is_present), None);
    }

    /// Records that a check has no complete measurement, and withdraws its facts.
    #[inline(never)]
    fn gap(&mut self, check: Check, reason: &str) {
        self.withdrawn |= 1u128 << (check as u8);
        self.partial_gap(check, reason);
    }

    /// Records that a check has no measurement for one element. Its other facts stay.
    #[inline(never)]
    fn partial_gap(&mut self, check: Check, reason: &str) {
        if self.set.gap(check).is_none() {
            self.set.gaps.push(Gap {
                check,
                reason: reason.to_owned(),
            });
        }
    }

    #[inline(never)]
    fn gaps(&mut self, checks: &[Check], reason: &str) {
        for check in checks {
            self.gap(*check, reason);
        }
    }

    /// Records whether the file has a feature. One place proves that it has the feature. Only a
    /// file with no unread part proves that it does not.
    #[inline(never)]
    fn feature(&mut self, check: Check, place: Option<Option<String>>, unread: Option<&str>) {
        let key = (check, Element::File);
        match (place, unread) {
            (Some(place), _) => self.fact(key, FactValue::Flag(true), place),
            (None, None) => self.flag(key, false),
            (None, Some(reason)) => self.gap(check, reason),
        }
    }

    /// Records the format, the size and the protection of the file.
    #[inline(never)]
    fn file(&mut self, format: &str, byte_len: Option<u64>, is_protected: bool) {
        self.fact(
            (Check::FileFormat, Element::File),
            FactValue::Name(format.to_owned()),
            None,
        );
        match byte_len {
            Some(bytes) => self.measure(
                (Check::FileSizeLimit, Element::File),
                bytes as f64 / BYTES_PER_MEGABYTE,
                Unit::Megabytes,
                None,
            ),
            None => self.gap(Check::FileSizeLimit, "only the parts of the file are known"),
        }
        // `weavon-for` has one protection check for figures of all formats.
        let file_kind = match self.set.file_kind {
            kind if kind.is_figure() => FileKind::Figure,
            kind => kind,
        };
        let key = (Check::FileProtection, Element::File);
        self.fact_in(file_kind, key, FactValue::Flag(is_protected), None);
    }

    /// Records one value for each text, or the reason that one of them has no value.
    #[inline(never)]
    fn texts(
        &mut self,
        check: Check,
        texts: &mut dyn Iterator<Item = (TextRole, Option<FactValue>, String)>,
        reason: &str,
    ) {
        let mut found = Vec::new();
        for (role, value, place) in texts {
            let Some(element) = self.element(check, role) else {
                continue;
            };
            match value {
                Some(value) => found.push((element, value, place)),
                None => {
                    let mut msg = String::with_capacity(reason.len() + place.len() + 3);
                    msg.push_str(reason);
                    msg.push_str(" (");
                    msg.push_str(&place);
                    msg.push(')');
                    return self.gap(check, &msg);
                }
            }
        }
        for (element, value, place) in found {
            self.fact((check, element), value, Some(place));
        }
    }

    /// The element of a text for a check. A check has no word for each role, and then the text
    /// counts as body text. `None` is a text that the check does not govern.
    fn element(&self, check: Check, role: TextRole) -> Option<Element> {
        const SPACED: &[Element] = &[
            Element::Footnote,
            Element::Endnote,
            Element::Heading,
            Element::Caption,
            Element::BlockQuote,
            Element::Table,
            Element::Reference,
        ];
        const FACES: &[Element] = &[
            Element::Footnote,
            Element::Heading,
            Element::Caption,
            Element::Table,
        ];
        if self.set.file_kind.is_figure() {
            return Some(Element::FigureText);
        }
        if check == Check::MonospacedPitch && matches!(role, TextRole::Heading | TextRole::Title) {
            return None;
        }
        let named: &[Element] = match check {
            Check::FontFamily | Check::FontSize => &[
                Element::Footnote,
                Element::Endnote,
                Element::Heading,
                Element::Caption,
                Element::BlockQuote,
                Element::Title,
                Element::Abstract,
                Element::Table,
                Element::Reference,
            ],
            Check::TypefaceSpacing | Check::FontSerifStyle => FACES,
            Check::LineSpacing | Check::LineLeading => SPACED,
            Check::MonospacedPitch => &[Element::Footnote, Element::BlockQuote],
            Check::TextStyle => &[
                Element::Heading,
                Element::Footnote,
                Element::Caption,
                Element::Title,
            ],
            _ => &[Element::Heading, Element::Footnote],
        };
        let is_layout = matches!(
            check,
            Check::LineSpacing | Check::LineLeading | Check::TextStyle
        );
        let own = match role {
            TextRole::Heading => Element::Heading,
            TextRole::Title if named.contains(&Element::Title) => Element::Title,
            TextRole::Title => Element::Heading,
            TextRole::Abstract => Element::Abstract,
            TextRole::Footnote => Element::Footnote,
            TextRole::Endnote if named.contains(&Element::Endnote) => Element::Endnote,
            TextRole::Endnote => Element::Footnote,
            TextRole::BlockQuote => Element::BlockQuote,
            TextRole::Caption => Element::Caption,
            TextRole::Table => Element::Table,
            TextRole::Reference => Element::Reference,
            // The layout of body text says nothing about them, but their type must be legible.
            TextRole::Figure | TextRole::HeaderOrFooter if is_layout => return None,
            TextRole::Figure | TextRole::HeaderOrFooter | TextRole::Body => Element::Body,
        };
        Some(if named.contains(&own) {
            own
        } else {
            Element::Body
        })
    }

    /// Gives a reason to each check that has no fact and no gap yet.
    #[inline(never)]
    fn finish(mut self, other: &str) -> ExtractedFactSet {
        let withdrawn = self.withdrawn;
        self.set
            .facts
            .retain(|fact| (withdrawn & (1u128 << (fact.check as u8))) == 0);
        for check in Check::ALL {
            if self.set.facts.iter().any(|fact| fact.check == *check) {
                continue;
            }
            let reason = match check {
                Check::PrintSides
                | Check::PaperColor
                | Check::PaperOpaque
                | Check::PaperFinish
                | Check::PaperWeight
                | Check::CoverColor
                | Check::BindingEdge
                | Check::BindingPoints
                | Check::BindingType
                | Check::CopyCount
                | Check::LightPaper => {
                    "a file does not describe its paper, its cover or its binding"
                }
                Check::BlockQuoteIndentThreshold
                | Check::CertificateOfCompliance
                | Check::InlineCitations
                | Check::CitationStyle
                | Check::EmbeddedCaption
                | Check::RunInQuotation => "it depends on the meaning of the text",
                _ => other,
            };
            self.gap(*check, reason);
        }
        self.set
    }
}

fn color_name(model: ColorModel) -> &'static str {
    match model {
        ColorModel::Monochrome => "monochrome",
        ColorModel::Gray => "grayscale",
        ColorModel::Rgb => "rgb",
        ColorModel::Cmyk => "cmyk",
        ColorModel::Lab => "lab",
        ColorModel::Indexed => "indexed",
        ColorModel::Separation => "spot",
    }
}

/// The English name of a language tag, which is the form that rules use. A tag that is not in
/// the list stays as it is.
fn language_name(tag: &str) -> String {
    const LANGUAGES: &str = "ar:arabic cs:czech da:danish de:german el:greek en:english es:spanish fa:persian fi:finnish fr:french he:hebrew hi:hindi hu:hungarian id:indonesian it:italian ja:japanese ko:korean la:latin nb:norwegian nn:norwegian no:norwegian nl:dutch pl:polish pt:portuguese ro:romanian ru:russian sv:swedish tr:turkish uk:ukrainian vi:vietnamese zh:chinese";
    let code = tag.split(['-', '_']).next().unwrap_or_default();
    for entry in LANGUAGES.split(' ') {
        if let Some((k, v)) = entry.split_once(':')
            && code.eq_ignore_ascii_case(k)
        {
            return v.to_owned();
        }
    }
    tag.to_owned()
}

fn spacing_name(is_monospaced: bool) -> FactValue {
    let name = if is_monospaced {
        "monospaced"
    } else {
        "proportional"
    };
    FactValue::Name(name.to_owned())
}

fn serif_name(is_serif: bool) -> FactValue {
    let name = if is_serif { "serif" } else { "sans_serif" };
    FactValue::Name(name.to_owned())
}

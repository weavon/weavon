use crate::check::Check::Vocabulary as V;
use crate::pack::{DestinationPack, PackBacking, Source};
use crate::rule::{Limit, Rule};
use crate::scope::{Element, FileKind};
use crate::unit::Unit;
use crate::vocabulary::CheckType as Core;

const GUIDELINES: &str = "https://journals.plos.org/plosone/s/submission-guidelines";
const FIGURES: &str = "https://journals.plos.org/plosone/s/figures";

pub(super) const PACK: DestinationPack<'static> = DestinationPack {
    id: "plos-one",
    title: "PLOS ONE",
    sources: &[
        Source {
            title: "PLOS ONE, Submission guidelines",
            url: GUIDELINES,
            publication_date: None,
            effective_date: None,
        },
        Source {
            title: "PLOS ONE, Figures",
            url: FIGURES,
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

const RULES: &[Rule<'static>] = &[
    Rule::new(
        "PLOS-01",
        V(Core::FileFormat),
        Limit::one_of(&["doc", "docx", "pdf", "rtf"]),
        "Manuscript files can be in the following formats: DOC, DOCX, or RTF. Microsoft Word documents should not be locked or protected. LaTeX manuscripts must be submitted as PDFs.",
        GUIDELINES,
        "Save the manuscript as DOC, DOCX or RTF, or as PDF for LaTeX.",
    ),
    Rule::new(
        "PLOS-02",
        V(Core::FileProtection),
        Limit::PROHIBITED,
        "Microsoft Word documents should not be locked or protected.",
        GUIDELINES,
        "Remove the lock or the password from the manuscript.",
    ),
    Rule::new(
        "PLOS-03",
        V(Core::FontFamily),
        Limit::none_of(&["symbol"]),
        "Use a standard font size and any standard font, except for the font named “Symbol”.",
        GUIDELINES,
        "Use a standard font other than Symbol.",
    ),
    Rule::new(
        "PLOS-04",
        V(Core::HeadingLevelLimit),
        Limit::at_most(3.0, Unit::Count),
        "Limit manuscript sections and sub-sections to 3 heading levels.",
        GUIDELINES,
        "Use three heading levels or fewer.",
    ),
    Rule::new(
        "PLOS-05",
        V(Core::LineSpacing),
        Limit::one_of(&["double"]),
        "Manuscript text should be double-spaced.",
        GUIDELINES,
        "Set the text to double spacing.",
    )
    .advisory(),
    Rule::new(
        "PLOS-06",
        V(Core::ColumnCount),
        Limit::exactly(1.0, Unit::Count),
        "Do not format text in multiple columns.",
        GUIDELINES,
        "Set the text in one column.",
    ),
    Rule::new(
        "PLOS-07",
        V(Core::PageNumbers),
        Limit::REQUIRED,
        "Include page numbers and line numbers in the manuscript file.",
        GUIDELINES,
        "Add page numbers.",
    ),
    Rule::new(
        "PLOS-08",
        V(Core::LineNumbers),
        Limit::REQUIRED,
        "Include page numbers and line numbers in the manuscript file.",
        GUIDELINES,
        "Add line numbers.",
    ),
    Rule::new(
        "PLOS-09",
        V(Core::ContinuousLineNumbers),
        Limit::REQUIRED,
        "Use continuous line numbers (do not restart the numbering on each page).",
        GUIDELINES,
        "Let the line numbers continue from page to page.",
    ),
    Rule::new(
        "PLOS-10",
        V(Core::Footnotes),
        Limit::PROHIBITED,
        "Footnotes are not permitted.",
        GUIDELINES,
        "Move each footnote into the text or the reference list.",
    ),
    Rule::new(
        "PLOS-11",
        V(Core::DocumentLanguage),
        Limit::is("english"),
        "Manuscripts must be submitted in English.",
        GUIDELINES,
        "Submit the manuscript in English.",
    ),
    Rule::new(
        "PLOS-12",
        V(Core::CitationStyle),
        Limit::is("vancouver"),
        "PLOS uses “Vancouver” style, as outlined in the ICMJE sample references.",
        GUIDELINES,
        "Format the references in Vancouver style.",
    ),
    Rule::new(
        "PLOS-13",
        V(Core::CharLimit),
        Limit::at_most(250.0, Unit::Count),
        "Full title | 250 characters",
        GUIDELINES,
        "Shorten the title to 250 characters or fewer.",
    )
    .on(Element::Title),
    Rule::new(
        "PLOS-14",
        V(Core::CharLimit),
        Limit::at_most(100.0, Unit::Count),
        "Short title | 100 characters",
        GUIDELINES,
        "Shorten the short title to 100 characters or fewer.",
    )
    .on(Element::ShortTitle),
    Rule::new(
        "PLOS-15",
        V(Core::PageLimit),
        Limit::at_most(1.0, Unit::Pages),
        "Upload a cover letter as a separate file in the online system. The length limit is 1 page.",
        GUIDELINES,
        "Shorten the cover letter to one page.",
    )
    .in_file(FileKind::CoverLetter),
    Rule::new(
        "PLOS-16",
        V(Core::WordLimit),
        Limit::at_most(300.0, Unit::Words),
        "Not exceed 300 words",
        GUIDELINES,
        "Shorten the abstract to 300 words or fewer.",
    )
    .on(Element::Abstract),
    Rule::new(
        "PLOS-17",
        V(Core::InlineCitations),
        Limit::PROHIBITED,
        "Do not include citations in abstracts.",
        GUIDELINES,
        "Remove the citations from the abstract.",
    )
    .on(Element::Abstract),
    Rule::new(
        "PLOS-18",
        V(Core::EmbeddedFigures),
        Limit::PROHIBITED,
        "Do not include figures in the main manuscript file.",
        GUIDELINES,
        "Remove the figures from the manuscript and upload each one as a file.",
    ),
    Rule::new(
        "PLOS-19",
        V(Core::FileSizeLimit),
        Limit::at_most(20.0, Unit::Megabytes),
        "All file types can be submitted, but files must be smaller than 20 MB in size.",
        GUIDELINES,
        "Make each supporting information file smaller than 20 MB.",
    )
    .in_file(FileKind::SupportingInfo),
    Rule::new(
        "PLOS-20",
        V(Core::WordLimit),
        Limit::at_most(15.0, Unit::Words),
        "The title should be concise and descriptive. Restrict it to 15 words or less.",
        GUIDELINES,
        "Shorten the title of the caption to 15 words or fewer.",
    )
    .on(Element::CaptionTitle),
    Rule::new(
        "PLOS-21",
        V(Core::FileFormat),
        Limit::one_of(&["eps", "tiff"]),
        "TIFF or EPS only.",
        FIGURES,
        "Save the figure as TIFF or EPS.",
    )
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-22",
        V(Core::ImageWidth),
        Limit::between(2.63, 7.5, Unit::Inch),
        "Minimum width | 6.68 | 2.63 | 789 | Maximum width | 19.05 | 7.5 | 2250",
        FIGURES,
        "Make the figure 2.63 to 7.5 in wide.",
    )
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-23",
        V(Core::ImageHeight),
        Limit::at_most(8.75, Unit::Inch),
        "Height maximum | 22.23 | 8.75 | 2625",
        FIGURES,
        "Make the figure 8.75 in high or less.",
    )
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-24",
        V(Core::ResolutionDpi),
        Limit::between(300.0, 600.0, Unit::Dpi),
        "Submit figures at the desired dimensions with a resolution no greater than 300-600 dpi.",
        FIGURES,
        "Export the figure at 300 to 600 dpi.",
    )
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-25",
        V(Core::FileSizeLimit),
        Limit::at_most(10.0, Unit::Megabytes),
        "Submit files at a size of 10 MB or less.",
        FIGURES,
        "Make the figure file 10 MB or less.",
    )
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-26",
        V(Core::FontFamily),
        Limit::one_of(&["arial", "symbol", "times"]),
        "Use only Arial, Times, or Symbol font in 8-12 point.",
        FIGURES,
        "Use Arial, Times or Symbol in the figure.",
    )
    .on(Element::FigureText)
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-27",
        V(Core::FontSize),
        Limit::between(8.0, 12.0, Unit::Point),
        "Use only Arial, Times, or Symbol font in 8-12 point.",
        FIGURES,
        "Set the text of the figure in 8 to 12 pt.",
    )
    .on(Element::FigureText)
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-28",
        V(Core::EmbeddedCaption),
        Limit::PROHIBITED,
        "Do not include author names, article title, or figure number/title/caption within figure files.",
        FIGURES,
        "Remove the author names, the title and the caption from the figure file.",
    )
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-29",
        V(Core::ColorSpace),
        Limit::one_of(&["grayscale", "rgb"]),
        "RGB (8 bit/channel) or grayscale only.",
        FIGURES,
        "Convert the figure to RGB or grayscale.",
    )
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-30",
        V(Core::ColorBitDepth),
        Limit::exactly(8.0, Unit::Count),
        "RGB (8 bit/channel) or grayscale only.",
        FIGURES,
        "Convert the figure to 8 bits for each channel.",
    )
    .in_file(FileKind::Figure),
    Rule::new(
        "PLOS-31",
        V(Core::FontEmbedding),
        Limit::REQUIRED,
        "Embed fonts, or convert them to outlines to prevent missing or improperly rendered text.",
        FIGURES,
        "Embed the fonts of the EPS file, or convert them to outlines.",
    )
    .in_file(FileKind::EpsFigure),
    Rule::new(
        "PLOS-32",
        V(Core::FigureGeneratorTool),
        Limit::none_of(&["latex"]),
        "PLOS does not accept vector EPS figures generated in LaTeX.",
        FIGURES,
        "Export the figure from a program other than LaTeX, or save it as TIFF.",
    )
    .in_file(FileKind::EpsFigure),
    Rule::new(
        "PLOS-33",
        V(Core::ImageLayers),
        Limit::PROHIBITED,
        "Flattened, with no layers.",
        FIGURES,
        "Flatten the layers of the TIFF file.",
    )
    .in_file(FileKind::TiffFigure),
    Rule::new(
        "PLOS-34",
        V(Core::ImageAlphaChannel),
        Limit::PROHIBITED,
        "No alpha channels.",
        FIGURES,
        "Remove the alpha channel.",
    )
    .in_file(FileKind::TiffFigure),
    Rule::new(
        "PLOS-35",
        V(Core::ImageCompression),
        Limit::is("lzw"),
        "LZW compression is required.",
        FIGURES,
        "Save the TIFF file with LZW compression.",
    )
    .in_file(FileKind::TiffFigure),
    Rule::new(
        "PLOS-36",
        V(Core::ImageMultipage),
        Limit::PROHIBITED,
        "We cannot publish TIFF figures that span multiple pages.",
        FIGURES,
        "Save each page as a separate TIFF file.",
    )
    .in_file(FileKind::TiffFigure),
];

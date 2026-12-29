//! The closed vocabulary of check types.

use crate::check::CheckSpec;
use crate::scope::{Element, FileKind};
use crate::unit::Unit;
use crate::wire::wire_enum;

wire_enum! {
    /// The 62 check types of the closed destination vocabulary.
    CheckType {
        /// Width of the page.
        PageWidth => "page_width",
        /// Height of the page.
        PageHeight => "page_height",
        /// Width of the text block.
        TextAreaWidth => "text_area_width",
        /// Height of the text block.
        TextAreaHeight => "text_area_height",
        /// Top margin.
        MarginTop => "margin_top",
        /// Bottom margin.
        MarginBottom => "margin_bottom",
        /// Left margin.
        MarginLeft => "margin_left",
        /// Right margin.
        MarginRight => "margin_right",
        /// Text columns on a page.
        ColumnCount => "column_count",
        /// Deepest heading level.
        HeadingLevelLimit => "heading_level_limit",
        /// Whether an element can be in the page margins. The fact is a flag, true when the
        /// element is in the margins.
        MarginContentPolicy => "margin_content_policy",
        /// Font family.
        FontFamily => "font_family",
        /// Type size.
        FontSize => "font_size",
        /// Space added between lines, the line pitch minus the type size.
        LineLeading => "line_leading",
        /// Named line spacing.
        LineSpacing => "line_spacing",
        /// Proportional or monospaced type. [`crate::DocumentFacts::record`]
        /// records both classes for `mixed` text.
        TypefaceSpacing => "typeface_spacing",
        /// Serif or sans-serif type.
        FontSerifStyle => "font_serif_style",
        /// Characters per inch of monospaced type.
        MonospacedPitch => "monospaced_pitch",
        /// Roman, italic, bold and similar styles.
        TextStyle => "text_style",
        /// Length of a quotation that is set as an indented block.
        BlockQuoteIndentThreshold => "block_quote_indent_threshold",
        /// Words.
        WordLimit => "word_limit",
        /// Pages.
        PageLimit => "page_limit",
        /// Lines of text.
        LineLimit => "line_limit",
        /// Characters.
        CharLimit => "char_limit",
        /// Whether the length count includes an element.
        LengthLimitIncludes => "length_limit_includes",
        /// Printed sides of each sheet.
        PrintSides => "print_sides",
        /// Colour of the text.
        TextColor => "text_color",
        /// Colour of the interior paper.
        PaperColor => "paper_color",
        /// Whether the paper is opaque.
        PaperOpaque => "paper_opaque",
        /// Finish of the paper.
        PaperFinish => "paper_finish",
        /// Basis weight of the paper.
        PaperWeight => "paper_weight",
        /// Colour of the cover.
        CoverColor => "cover_color",
        /// Bound edge.
        BindingEdge => "binding_edge",
        /// Places where the document is bound.
        BindingPoints => "binding_points",
        /// Type of binding.
        BindingType => "binding_type",
        /// Printed copies.
        CopyCount => "copy_count",
        /// Page numbers.
        PageNumbers => "page_numbers",
        /// Line numbers.
        LineNumbers => "line_numbers",
        /// Line numbers that do not restart on a page.
        ContinuousLineNumbers => "continuous_line_numbers",
        /// Footnotes.
        Footnotes => "footnotes",
        /// Figures inside the main file.
        EmbeddedFigures => "embedded_figures",
        /// A certificate that states the length.
        CertificateOfCompliance => "certificate_of_compliance",
        /// Citations inside an element.
        InlineCitations => "inline_citations",
        /// Language of the document.
        DocumentLanguage => "document_language",
        /// Reference style.
        CitationStyle => "citation_style",
        /// File format.
        FileFormat => "file_format",
        /// File size.
        FileSizeLimit => "file_size_limit",
        /// Encryption, a password or an editing lock.
        FileProtection => "file_protection",
        /// Image resolution at the printed size.
        ResolutionDpi => "resolution_dpi",
        /// Printed width of an image.
        ImageWidth => "image_width",
        /// Printed height of an image.
        ImageHeight => "image_height",
        /// Width of an image in pixels.
        ImagePixelWidth => "image_pixel_width",
        /// Height of an image in pixels.
        ImagePixelHeight => "image_pixel_height",
        /// Colour space.
        ColorSpace => "color_space",
        /// Bits in each color channel.
        ColorBitDepth => "color_bit_depth",
        /// Image compression.
        ImageCompression => "image_compression",
        /// Image layers.
        ImageLayers => "image_layers",
        /// An alpha channel.
        ImageAlphaChannel => "image_alpha_channel",
        /// More than one page in an image file.
        ImageMultipage => "image_multipage",
        /// Whether a font is embedded.
        FontEmbedding => "font_embedding",
        /// A caption, a title or an author name inside a figure file.
        EmbeddedCaption => "embedded_caption",
        /// The tool that made a figure.
        FigureGeneratorTool => "figure_generator_tool",
    }
}

const LENGTH: &[Unit] = &[Unit::Inch, Unit::Millimeter];
const DOCUMENT: &[Element] = &[Element::Document];
const FILE: &[Element] = &[Element::File];
const BINDING: &[Element] = &[Element::Binding];
const MAIN: &[FileKind] = &[FileKind::Document];
const MAIN_OR_FIGURE: &[FileKind] = &[FileKind::Document, FileKind::Figure];
const IMAGES: &[FileKind] = &[FileKind::Figure, FileKind::TiffFigure, FileKind::EpsFigure];
const TEXT_FILES: &[FileKind] = &[
    FileKind::Document,
    FileKind::CoverLetter,
    FileKind::SupportingInfo,
    FileKind::Appendix,
];
const SPACED: &[Element] = &[
    Element::Body,
    Element::Footnote,
    Element::Endnote,
    Element::Heading,
    Element::Caption,
    Element::BlockQuote,
    Element::Table,
    Element::Reference,
];
const FACES: &[Element] = &[
    Element::Body,
    Element::Footnote,
    Element::Heading,
    Element::Caption,
    Element::Table,
    Element::FigureText,
];
const SIZED: &[Element] = &[
    Element::Body,
    Element::Footnote,
    Element::Endnote,
    Element::Heading,
    Element::Caption,
    Element::CaptionTitle,
    Element::BlockQuote,
    Element::Title,
    Element::ShortTitle,
    Element::Abstract,
    Element::Table,
    Element::FigureText,
    Element::Reference,
    Element::Citation,
];
const NAMED_FONTS: &[Element] = &[
    Element::Body,
    Element::Footnote,
    Element::Endnote,
    Element::Heading,
    Element::Caption,
    Element::CaptionTitle,
    Element::BlockQuote,
    Element::Title,
    Element::ShortTitle,
    Element::Abstract,
    Element::Table,
    Element::FigureText,
    Element::Reference,
    Element::Citation,
    Element::CaseName,
];

const PROTECTED_FILES: &[FileKind] = &[
    FileKind::Document,
    FileKind::CoverLetter,
    FileKind::Figure,
    FileKind::TableFile,
    FileKind::SupportingInfo,
    FileKind::Appendix,
];

impl CheckType {
    /// The operators, units, elements, files and values that the vocabulary permits.
    #[must_use]
    pub const fn spec(self) -> CheckSpec {
        match self {
            Self::PageWidth
            | Self::PageHeight
            | Self::MarginTop
            | Self::MarginBottom
            | Self::MarginLeft
            | Self::MarginRight => CheckSpec::number(LENGTH, DOCUMENT, MAIN),
            Self::TextAreaWidth | Self::TextAreaHeight => {
                CheckSpec::number(LENGTH, &[Element::TextArea], MAIN)
            }
            Self::ColumnCount | Self::HeadingLevelLimit => {
                CheckSpec::number(&[Unit::Count], DOCUMENT, MAIN)
            }
            Self::MarginContentPolicy => CheckSpec::token(
                &["required", "permitted", "prohibited"],
                &[
                    Element::Body,
                    Element::PageNumber,
                    Element::Header,
                    Element::Footer,
                    Element::Footnote,
                ],
                MAIN,
            ),
            Self::FontFamily => CheckSpec::set(&[], NAMED_FONTS, MAIN_OR_FIGURE),
            Self::FontSize => CheckSpec::number(&[Unit::Point], SIZED, MAIN_OR_FIGURE),
            Self::LineLeading => CheckSpec::number(&[Unit::Point], SPACED, MAIN),
            Self::LineSpacing => CheckSpec::set(
                &["single", "one_and_half", "double", "triple"],
                SPACED,
                MAIN,
            ),
            Self::TypefaceSpacing => {
                CheckSpec::set(&["proportional", "monospaced"], FACES, MAIN_OR_FIGURE)
            }
            Self::FontSerifStyle => CheckSpec::set(&["serif", "sans_serif"], FACES, MAIN_OR_FIGURE),
            Self::MonospacedPitch => CheckSpec::number(
                &[Unit::Cpi],
                &[Element::Body, Element::Footnote, Element::BlockQuote],
                MAIN,
            ),
            Self::TextStyle => CheckSpec::set(
                &[
                    "plain_roman",
                    "italic",
                    "bold",
                    "underline",
                    "small_caps",
                    "all_caps",
                ],
                &[
                    Element::Body,
                    Element::Heading,
                    Element::Footnote,
                    Element::Caption,
                    Element::CaseName,
                    Element::Emphasis,
                    Element::Citation,
                    Element::Title,
                ],
                MAIN,
            ),
            Self::BlockQuoteIndentThreshold => {
                CheckSpec::threshold(&[Unit::Words, Unit::Lines], &[Element::BlockQuote], MAIN)
            }
            Self::WordLimit => CheckSpec::number(
                &[Unit::Words],
                &[
                    Element::Document,
                    Element::Abstract,
                    Element::Title,
                    Element::ShortTitle,
                    Element::Caption,
                    Element::CaptionTitle,
                    Element::Footnote,
                    Element::Appendix,
                ],
                TEXT_FILES,
            ),
            Self::PageLimit => CheckSpec::number(&[Unit::Pages], DOCUMENT, TEXT_FILES),
            Self::LineLimit => CheckSpec::number(
                &[Unit::Lines],
                &[Element::Document, Element::Abstract, Element::Caption],
                MAIN,
            ),
            Self::CharLimit => CheckSpec::number(
                &[Unit::Count],
                &[
                    Element::Document,
                    Element::Title,
                    Element::ShortTitle,
                    Element::Abstract,
                    Element::CaptionTitle,
                    Element::RunningHead,
                ],
                MAIN,
            ),
            Self::LengthLimitIncludes => CheckSpec::flag(
                &[
                    Element::Heading,
                    Element::Footnote,
                    Element::Endnote,
                    Element::BlockQuote,
                    Element::Table,
                    Element::Figure,
                    Element::Caption,
                    Element::Reference,
                    Element::Appendix,
                    Element::Title,
                    Element::Abstract,
                    Element::Cover,
                ],
                MAIN,
            ),
            Self::PrintSides => CheckSpec::token(&["single", "both"], DOCUMENT, MAIN),
            Self::TextColor => CheckSpec::token(
                &[],
                &[
                    Element::Body,
                    Element::Heading,
                    Element::Footnote,
                    Element::FigureText,
                    Element::Cover,
                ],
                MAIN_OR_FIGURE,
            ),
            Self::PaperColor => CheckSpec::token(&[], &[Element::Paper], MAIN),
            Self::PaperOpaque => CheckSpec::flag(&[Element::Paper], MAIN),
            Self::PaperFinish => CheckSpec::token(
                &["unglazed", "matte", "glossy", "coated", "uncoated"],
                &[Element::Paper, Element::Cover],
                MAIN,
            ),
            Self::PaperWeight => {
                CheckSpec::number(&[Unit::Pounds], &[Element::Paper, Element::Cover], MAIN)
            }
            Self::CoverColor => CheckSpec::token(&[], &[Element::Cover], MAIN),
            Self::BindingEdge => {
                CheckSpec::token(&["left", "top", "right", "bottom"], BINDING, MAIN)
            }
            Self::BindingPoints => CheckSpec::number(&[Unit::Count], BINDING, MAIN),
            Self::BindingType => CheckSpec::set(&[], BINDING, MAIN),
            Self::CopyCount => CheckSpec::number(&[Unit::Copies], DOCUMENT, MAIN),
            Self::PageNumbers
            | Self::LineNumbers
            | Self::ContinuousLineNumbers
            | Self::Footnotes
            | Self::EmbeddedFigures
            | Self::CertificateOfCompliance => CheckSpec::flag(DOCUMENT, MAIN),
            Self::InlineCitations => CheckSpec::flag(
                &[
                    Element::Abstract,
                    Element::Title,
                    Element::Heading,
                    Element::Caption,
                    Element::Footnote,
                    Element::Body,
                ],
                MAIN,
            ),
            Self::DocumentLanguage | Self::CitationStyle => CheckSpec::token(&[], DOCUMENT, MAIN),
            Self::FileFormat => CheckSpec::set(&[], FILE, FileKind::ALL),
            Self::FileSizeLimit => CheckSpec::number(&[Unit::Megabytes], FILE, FileKind::ALL),
            Self::FileProtection => CheckSpec::flag(FILE, PROTECTED_FILES),
            Self::ResolutionDpi => CheckSpec::number(&[Unit::Dpi], FILE, IMAGES),
            Self::ImageWidth | Self::ImageHeight => CheckSpec::number(LENGTH, FILE, IMAGES),
            Self::ImagePixelWidth | Self::ImagePixelHeight => {
                CheckSpec::number(&[Unit::Pixel], FILE, IMAGES)
            }
            Self::ColorSpace => CheckSpec::set(
                &["rgb", "cmyk", "grayscale", "monochrome", "indexed", "lab"],
                FILE,
                &[
                    FileKind::Figure,
                    FileKind::TiffFigure,
                    FileKind::EpsFigure,
                    FileKind::Document,
                ],
            ),
            Self::ColorBitDepth => CheckSpec::number(&[Unit::Count], FILE, IMAGES),
            Self::ImageCompression => CheckSpec::token(
                &["lzw", "none", "zip", "packbits", "jpeg", "ccitt"],
                FILE,
                IMAGES,
            ),
            Self::ImageLayers
            | Self::ImageAlphaChannel
            | Self::ImageMultipage
            | Self::EmbeddedCaption => CheckSpec::flag(FILE, IMAGES),
            Self::FontEmbedding => CheckSpec::flag(
                FILE,
                &[FileKind::Document, FileKind::Figure, FileKind::EpsFigure],
            ),
            Self::FigureGeneratorTool => CheckSpec::set(&[], FILE, IMAGES),
        }
    }

    /// Whether a rule on body text governs each text element that has no rule of its own.
    ///
    /// These three checks describe the type itself. A rule such as "14-point or larger" is
    /// written once for all text, and a source names a heading or a footnote only to give it a
    /// different limit.
    #[must_use]
    pub const fn body_rule_is_default(self) -> bool {
        matches!(
            self,
            Self::FontFamily | Self::FontSize | Self::FontSerifStyle
        )
    }

    pub(crate) const fn pairs_figure_text_with_figures(self) -> bool {
        matches!(
            self,
            Self::FontFamily
                | Self::FontSize
                | Self::TypefaceSpacing
                | Self::FontSerifStyle
                | Self::TextColor
        )
    }
}

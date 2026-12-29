use weavon_for::CheckType as V;
use weavon_for::Element::{Abstract, CaptionTitle, FigureText, ShortTitle, Title};
use weavon_for::FileKind::{CoverLetter, EpsFigure, Figure, SupportingInfo, TiffFigure};
use weavon_for::{FactKey, Unit};

use super::{Plant, plant_each};
use crate::support::Value::{Flag, Name, Number};
use crate::support::{Doc, v};

const FIGURE_FORMAT: FactKey = v(V::FileFormat).in_file(Figure);
const FIGURE_SIZE: FactKey = v(V::FileSizeLimit).in_file(Figure);
const FIGURE_FONT: FactKey = v(V::FontFamily).on(FigureText).in_file(Figure);
const FIGURE_TYPE_SIZE: FactKey = v(V::FontSize).on(FigureText).in_file(Figure);
const EPS_FONTS: FactKey = v(V::FontEmbedding).in_file(EpsFigure);
const EPS_TOOL: FactKey = v(V::FigureGeneratorTool).in_file(EpsFigure);

const fn tiff(check: V) -> FactKey {
    v(check).in_file(TiffFigure)
}

pub(crate) fn plos() -> Doc {
    Doc::new(&[
        (v(V::FileFormat), Name("DOCX")),
        (v(V::FileProtection), Flag(false)),
        (v(V::FontFamily), Name("Times New Roman")),
        (v(V::HeadingLevelLimit), Number(3.0, Unit::Count)),
        (v(V::LineSpacing), Name("double")),
        (v(V::ColumnCount), Number(1.0, Unit::Count)),
        (v(V::PageNumbers), Flag(true)),
        (v(V::LineNumbers), Flag(true)),
        (v(V::ContinuousLineNumbers), Flag(true)),
        (v(V::Footnotes), Flag(false)),
        (v(V::DocumentLanguage), Name("English")),
        (v(V::CitationStyle), Name("Vancouver")),
        (v(V::CharLimit).on(Title), Number(250.0, Unit::Count)),
        (v(V::CharLimit).on(ShortTitle), Number(100.0, Unit::Count)),
        (
            v(V::PageLimit).in_file(CoverLetter),
            Number(1.0, Unit::Pages),
        ),
        (v(V::WordLimit).on(Abstract), Number(300.0, Unit::Words)),
        (v(V::InlineCitations).on(Abstract), Flag(false)),
        (v(V::EmbeddedFigures), Flag(false)),
        (
            v(V::FileSizeLimit).in_file(SupportingInfo),
            Number(20.0, Unit::Megabytes),
        ),
        (v(V::WordLimit).on(CaptionTitle), Number(15.0, Unit::Words)),
        (FIGURE_FORMAT, Name("TIFF")),
        (v(V::ImageWidth), Number(7.5, Unit::Inch)),
        (v(V::ImageHeight), Number(8.75, Unit::Inch)),
        (v(V::ResolutionDpi), Number(600.0, Unit::Dpi)),
        (FIGURE_SIZE, Number(10.0, Unit::Megabytes)),
        (FIGURE_FONT, Name("Arial")),
        (FIGURE_TYPE_SIZE, Number(8.0, Unit::Point)),
        (v(V::EmbeddedCaption), Flag(false)),
        (v(V::ColorSpace), Name("RGB")),
        (v(V::ColorBitDepth), Number(8.0, Unit::Count)),
        (EPS_FONTS, Flag(true)),
        (EPS_TOOL, Name("R")),
        (tiff(V::ImageLayers), Flag(false)),
        (tiff(V::ImageAlphaChannel), Flag(false)),
        (tiff(V::ImageCompression), Name("LZW")),
        (tiff(V::ImageMultipage), Flag(false)),
    ])
}

pub(crate) fn plos_plants() -> Vec<Plant> {
    plant_each(
        "plos-one",
        &plos(),
        &[
            ("PLOS-01", v(V::FileFormat), Name("ODT")),
            ("PLOS-02", v(V::FileProtection), Flag(true)),
            ("PLOS-03", v(V::FontFamily), Name("Symbol")),
            ("PLOS-04", v(V::HeadingLevelLimit), Number(4.0, Unit::Count)),
            ("PLOS-05", v(V::LineSpacing), Name("single")),
            ("PLOS-06", v(V::ColumnCount), Number(2.0, Unit::Count)),
            ("PLOS-07", v(V::PageNumbers), Flag(false)),
            ("PLOS-08", v(V::LineNumbers), Flag(false)),
            ("PLOS-09", v(V::ContinuousLineNumbers), Flag(false)),
            ("PLOS-10", v(V::Footnotes), Flag(true)),
            ("PLOS-11", v(V::DocumentLanguage), Name("French")),
            ("PLOS-12", v(V::CitationStyle), Name("APA")),
            (
                "PLOS-13",
                v(V::CharLimit).on(Title),
                Number(251.0, Unit::Count),
            ),
            (
                "PLOS-14",
                v(V::CharLimit).on(ShortTitle),
                Number(101.0, Unit::Count),
            ),
            (
                "PLOS-15",
                v(V::PageLimit).in_file(CoverLetter),
                Number(2.0, Unit::Pages),
            ),
            (
                "PLOS-16",
                v(V::WordLimit).on(Abstract),
                Number(301.0, Unit::Words),
            ),
            ("PLOS-17", v(V::InlineCitations).on(Abstract), Flag(true)),
            ("PLOS-18", v(V::EmbeddedFigures), Flag(true)),
            (
                "PLOS-19",
                v(V::FileSizeLimit).in_file(SupportingInfo),
                Number(20.1, Unit::Megabytes),
            ),
            (
                "PLOS-20",
                v(V::WordLimit).on(CaptionTitle),
                Number(16.0, Unit::Words),
            ),
            ("PLOS-21", FIGURE_FORMAT, Name("PNG")),
            ("PLOS-22", v(V::ImageWidth), Number(2.62, Unit::Inch)),
            ("PLOS-23", v(V::ImageHeight), Number(8.76, Unit::Inch)),
            ("PLOS-24", v(V::ResolutionDpi), Number(299.0, Unit::Dpi)),
            ("PLOS-25", FIGURE_SIZE, Number(10.1, Unit::Megabytes)),
            ("PLOS-26", FIGURE_FONT, Name("Comic Sans MS")),
            ("PLOS-27", FIGURE_TYPE_SIZE, Number(12.1, Unit::Point)),
            ("PLOS-28", v(V::EmbeddedCaption), Flag(true)),
            ("PLOS-29", v(V::ColorSpace), Name("CMYK")),
            ("PLOS-30", v(V::ColorBitDepth), Number(16.0, Unit::Count)),
            ("PLOS-31", EPS_FONTS, Flag(false)),
            ("PLOS-32", EPS_TOOL, Name("LaTeX")),
            ("PLOS-33", tiff(V::ImageLayers), Flag(true)),
            ("PLOS-34", tiff(V::ImageAlphaChannel), Flag(true)),
            ("PLOS-35", tiff(V::ImageCompression), Name("none")),
            ("PLOS-36", tiff(V::ImageMultipage), Flag(true)),
        ],
    )
}

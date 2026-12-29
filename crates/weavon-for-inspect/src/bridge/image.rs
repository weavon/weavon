//! The facts of a figure file.

use super::{
    Check, Element, ExtractedFactSet, FactValue, FileKind, Recorder, Unit, color_name, serif_name,
    spacing_name,
};
use crate::geometry::POINTS_PER_INCH;
use crate::image_inspect::{ImageFacts, ImageFormat, ImagePage};
use crate::typeface;

const FILE: Element = Element::File;

pub(super) fn facts(image: &ImageFacts, file_kind: FileKind) -> ExtractedFactSet {
    let format = image.format;
    let own_kind = match format {
        ImageFormat::Tiff => FileKind::TiffFigure,
        ImageFormat::Eps => FileKind::EpsFigure,
        ImageFormat::Png | ImageFormat::Jpeg => FileKind::Figure,
    };
    let is_figure = file_kind.is_figure();
    let mut out = Recorder::new(if is_figure { own_kind } else { file_kind });
    let name = match format {
        ImageFormat::Tiff => "tiff",
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Eps => "eps",
    };
    out.file(name, Some(image.byte_len), false);
    if !is_figure {
        return out.finish("the file is an image, and an image has no pages of text");
    }
    out.set.absent_files = [FileKind::TiffFigure, FileKind::EpsFigure]
        .into_iter()
        .filter(|kind| *kind != own_kind)
        .collect();
    for (number, page) in (1..).zip(&image.pages) {
        let place = (image.pages.len() > 1).then(|| format!("p{number}"));
        page_facts(&mut out, page, format == ImageFormat::Eps, place.as_deref());
    }
    let has = |found: fn(&ImagePage) -> bool| image.pages.iter().any(found);
    out.flag((Check::ImageLayers, FILE), has(|page| page.has_layers));
    out.flag((Check::ImageAlphaChannel, FILE), has(|page| page.has_alpha));
    out.flag((Check::ImageMultipage, FILE), image.image_count > 1);
    match &image.software {
        Some(software) => out.fact(
            (Check::FigureGeneratorTool, FILE),
            FactValue::Name(tool(software).to_owned()),
            None,
        ),
        None => out.gap(
            Check::FigureGeneratorTool,
            "the file does not name the program that made it",
        ),
    }
    font_facts(&mut out, image);
    out.finish("a figure file does not state it")
}

pub(super) fn page_facts(
    out: &mut Recorder,
    page: &ImagePage,
    is_vector: bool,
    place: Option<&str>,
) {
    let kind = if out.set.file_kind == FileKind::Document {
        FileKind::Figure
    } else {
        out.set.file_kind
    };
    const VECTOR: &str = "a vector figure has no pixels";
    let place = || place.map(str::to_owned);
    let mut pair =
        |checks: [Check; 2], values: Option<(f64, f64)>, unit: Unit, reason: &str| match values {
            Some((x, y)) => {
                out.fact_in(
                    kind,
                    (checks[0], FILE),
                    FactValue::Measure(x, unit),
                    place(),
                );
                out.fact_in(
                    kind,
                    (checks[1], FILE),
                    FactValue::Measure(y, unit),
                    place(),
                );
            }
            None => out.gaps(&checks, reason),
        };
    pair(
        [Check::ImagePixelWidth, Check::ImagePixelHeight],
        page.pixels.map(|(x, y)| (f64::from(x), f64::from(y))),
        Unit::Pixel,
        VECTOR,
    );
    let no_dpi = if is_vector {
        VECTOR
    } else {
        "the file does not state its resolution"
    };
    pair([Check::ResolutionDpi; 2], page.dpi, Unit::Dpi, no_dpi);
    pair(
        [Check::ImageWidth, Check::ImageHeight],
        page.print_size
            .map(|(x, y)| (x / POINTS_PER_INCH, y / POINTS_PER_INCH)),
        Unit::Inch,
        no_dpi,
    );
    match page.bits {
        Some(bits) => {
            let key = (Check::ColorBitDepth, FILE);
            out.fact_in(
                kind,
                key,
                FactValue::Measure(f64::from(bits), Unit::Count),
                place(),
            );
        }
        None if is_vector => out.gap(Check::ColorBitDepth, VECTOR),
        None => out.gap(
            Check::ColorBitDepth,
            "the channels have different bit depths",
        ),
    }
    match &page.compression {
        Some(name) => {
            let key = (Check::ImageCompression, FILE);
            out.fact_in(kind, key, FactValue::Name(name.clone()), place());
        }
        None => out.gap(Check::ImageCompression, VECTOR),
    }
    match &page.colors {
        Some(colors) => {
            for color in colors {
                let name = FactValue::Name(color_name(*color).to_owned());
                out.fact_in(kind, (Check::ColorSpace, FILE), name, place());
            }
        }
        None => out.gap(
            Check::ColorSpace,
            "the file has a color space that this version does not know, or a program that selects one",
        ),
    }
}

/// The name that a rule has for a program. The programs of a LaTeX system have their own names.
pub(super) fn tool(software: &str) -> &str {
    const LATEX: &[&str] = &[
        "dvips", "dvipsk", "tex", "latex", "pdftex", "pdflatex", "xetex", "luatex", "miktex",
        "metapost", "dvipdfmx",
    ];
    let is_latex = software
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| LATEX.contains(&word.to_ascii_lowercase().as_str()));
    if is_latex { "LaTeX" } else { software }
}

fn font_facts(out: &mut Recorder, image: &ImageFacts) {
    let key = (Check::FontEmbedding, FILE);
    let file_kind = match image.format {
        ImageFormat::Eps => FileKind::EpsFigure,
        _ => FileKind::Figure,
    };
    let Some(fonts) = &image.fonts else {
        out.gaps(
            &[
                Check::FontEmbedding,
                Check::FontFamily,
                Check::TypefaceSpacing,
                Check::FontSerifStyle,
            ],
            "the program of the figure computes the name of a font",
        );
        return;
    };
    if fonts.is_empty() {
        out.fact_in(file_kind, key, FactValue::Flag(true), None);
        return out.gaps(
            &[
                Check::FontFamily,
                Check::FontSize,
                Check::TypefaceSpacing,
                Check::FontSerifStyle,
                Check::TextColor,
            ],
            "the figure uses no font, so its text is pixels or outlines",
        );
    }
    out.gaps(
        &[Check::FontSize, Check::TextColor],
        "the program of the figure sets it while it draws",
    );
    for font in fonts {
        let place = Some(font.name.clone());
        out.each_in(
            file_kind,
            key,
            FactValue::Flag(font.is_embedded),
            place.clone(),
        );
        let family = FactValue::Name(font.family.clone());
        let serif = typeface::is_serif(&font.family).map(serif_name);
        let spacing = typeface::is_monospaced(&font.family).map(spacing_name);
        for (check, value) in [
            (Check::FontFamily, Some(family)),
            (Check::FontSerifStyle, serif),
            (Check::TypefaceSpacing, spacing),
        ] {
            let key = (check, Element::FigureText);
            match value {
                // `weavon-for` has the text of a figure in the general kind of file.
                Some(value) => out.fact_in(FileKind::Figure, key, value, place.clone()),
                None => out.gap(
                    check,
                    format!("the class of the font {} is unknown", font.name),
                ),
            }
        }
    }
}

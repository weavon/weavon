//! The facts of a PDF file.

use super::{
    Check, Element, ExtractedFactSet, FactValue, FileKind, Recorder, Unit, color_name,
    language_name, serif_name, spacing_name,
};
use crate::geometry::{POINTS_PER_INCH, Rect};
use crate::pdf_inspect::{
    ColorModel, ColorUse, PdfFacts, PdfFont, PdfPage, PlacedImage, TextUse, Unread,
};
use crate::role::TextRole;

const FILE: Element = Element::File;
const DOCUMENT: Element = Element::Document;

#[inline(never)]
pub(super) fn facts(pdf: &PdfFacts, file_kind: FileKind) -> ExtractedFactSet {
    let kind = if file_kind.is_figure() {
        FileKind::Figure
    } else {
        file_kind
    };
    let mut out = Recorder::new(kind);
    out.file("pdf", Some(pdf.byte_len), pdf.is_encrypted);
    out.set.claimed_format.clone_from(&pdf.metadata.pdfx_claim);
    let count = pdf.pages.len();
    let has_each_page = count > 0
        && pdf
            .declared_page_count
            .and_then(|n| usize::try_from(n).ok())
            == Some(count);
    if !has_each_page {
        return out.finish(if pdf.is_encrypted {
            "the file is encrypted"
        } else {
            "the page tree does not have the count of pages that it declares"
        });
    }
    let unread = unread(&pdf.pages);
    let unread = unread.as_deref();
    match kind {
        FileKind::Document => document(&mut out, pdf, unread),
        FileKind::Figure => figure(&mut out, pdf, unread),
        FileKind::Appendix | FileKind::CoverLetter | FileKind::SupportingInfo => {
            page_count(&mut out, pdf);
        }
        FileKind::TiffFigure | FileKind::EpsFigure | FileKind::TableFile => {}
    }
    out.finish("a PDF file has glyphs at places on a page, and it does not state this")
}

/// The first page that has no complete measurement, with the reason.
fn unread(pages: &[PdfPage]) -> Option<String> {
    pages.iter().find_map(|page| {
        let reason = match page.unread.as_ref()? {
            Unread::Filter(name) => format!("its content has the filter {name}"),
            Unread::Damaged => "its content is damaged".to_owned(),
            Unread::OverLimit => "its content is over a limit".to_owned(),
            Unread::Encrypted => "the file is encrypted".to_owned(),
        };
        Some(format!(
            "page {} has no measurement, because {reason}",
            page.number
        ))
    })
}

fn place(page: u32) -> Option<String> {
    Some(format!("p{page}"))
}

fn first_page(page: Option<u32>) -> Option<Option<String>> {
    page.map(place)
}

fn page_count(out: &mut Recorder, pdf: &PdfFacts) {
    let count = pdf.pages.len() as f64;
    out.measure((Check::PageLimit, DOCUMENT), count, Unit::Pages, None);
}

fn document(out: &mut Recorder, pdf: &PdfFacts, unread: Option<&str>) {
    page_count(out, pdf);
    sheets(out, pdf);
    margins(out, pdf, unread);
    content(out, pdf, unread);
    text(out, pdf, unread);
    colors(out, pdf, unread);
    images(out, pdf, unread);
    if pdf.is_tagged && unread.is_none() {
        // PDF has one tag for footnotes and endnotes.
        if pdf.text.iter().all(|text| text.role != TextRole::Footnote) {
            out.set.absent_elements = [Element::Footnote, Element::Endnote].into();
        }
    }
}

fn sheets(out: &mut Recorder, pdf: &PdfFacts) {
    let inches = |out: &mut Recorder, check: Check, points: f64, page: u32| {
        let key = (check, DOCUMENT);
        out.measure(key, points / POINTS_PER_INCH, Unit::Inch, place(page));
    };
    for page in &pdf.pages {
        let boxes = &page.boxes;
        let (bleed, trim) = (boxes.bleed, boxes.trim);
        let is_right_hand = (page.number % 2 == 1) != pdf.is_right_to_left;
        let (left, right) = (trim.left - bleed.left, bleed.right - trim.right);
        let (bind, outside) = if is_right_hand {
            (left, right)
        } else {
            (right, left)
        };
        for (check, points) in [
            (Check::PageWidth, boxes.crop.width()),
            (Check::PageHeight, boxes.crop.height()),
            (Check::TrimWidth, trim.width()),
            (Check::TrimHeight, trim.height()),
            (Check::BleedTrimEdges, bleed.top - trim.top),
            (Check::BleedTrimEdges, trim.bottom - bleed.bottom),
            (Check::BleedTrimEdges, outside),
            (Check::BleedBindEdge, bind),
        ] {
            inches(out, check, points, page.number);
        }
    }
    let wide = pdf.pages.iter().find(|page| {
        let trim = page.boxes.trim;
        trim.width() > trim.height()
    });
    match wide {
        None => out.flag((Check::PageSpreads, FILE), false),
        Some(page) => out.gap(
            Check::PageSpreads,
            &format!(
                "page {} is wide, so it is a landscape page or a spread",
                page.number
            ),
        ),
    }
}

fn margins(out: &mut Recorder, pdf: &PdfFacts, unread: Option<&str>) {
    const ALL: &[Check] = &[
        Check::MarginInside,
        Check::MarginOutside,
        Check::MarginAllSides,
        Check::MarginLeft,
        Check::MarginRight,
        Check::TextAreaWidth,
        Check::MarginTop,
        Check::MarginBottom,
        Check::TextAreaHeight,
    ];
    const ENDS: &[Check] = &[Check::MarginTop, Check::MarginBottom, Check::TextAreaHeight];
    if let Some(reason) = unread {
        return out.gaps(ALL, reason);
    }
    if let Some(page) = pdf.pages.iter().find(|page| !page.is_text_measured) {
        let reason = format!("a font of page {} has no character widths", page.number);
        return out.gaps(ALL, &reason);
    }
    if pdf.pages.iter().all(|page| page.text_area.is_none()) {
        return out.gaps(ALL, "no page has text");
    }
    for page in &pdf.pages {
        let (Some(text), number) = (page.text_area, page.number) else {
            continue;
        };
        let trim = page.boxes.trim;
        let mut record = |check: Check, element: Element, points: f64| {
            let inches = points / POINTS_PER_INCH;
            out.measure((check, element), inches, Unit::Inch, place(number));
        };
        let edges = |area: Rect| {
            [
                area.left - trim.left,
                trim.right - area.right,
                trim.top - area.top,
                area.bottom - trim.bottom,
            ]
        };
        let [left, right, top, bottom] = edges(text);
        let is_right_hand = (number % 2 == 1) != pdf.is_right_to_left;
        let (inside, outside) = if is_right_hand {
            (left, right)
        } else {
            (right, left)
        };
        record(Check::MarginInside, DOCUMENT, inside);
        for edge in [top, bottom, outside] {
            record(Check::MarginOutside, DOCUMENT, edge);
        }
        for edge in [top, bottom, left, right] {
            record(Check::MarginAllSides, DOCUMENT, edge);
        }
        // Without tags, a header and a page number look like body text. They do not change the
        // left and right margins of the text block.
        let Some(body) = (if pdf.is_tagged {
            page.body_area
        } else {
            Some(text)
        }) else {
            continue;
        };
        let [left, right, top, bottom] = edges(body);
        record(Check::MarginLeft, DOCUMENT, left);
        record(Check::MarginRight, DOCUMENT, right);
        record(Check::TextAreaWidth, Element::TextArea, body.width());
        if pdf.is_tagged {
            record(Check::MarginTop, DOCUMENT, top);
            record(Check::MarginBottom, DOCUMENT, bottom);
            record(Check::TextAreaHeight, Element::TextArea, body.height());
        }
    }
    if !pdf.is_tagged {
        let reason = "the file has no tags, so its headers and page numbers look like body text";
        out.gaps(ENDS, reason);
    }
}

fn content(out: &mut Recorder, pdf: &PdfFacts, unread: Option<&str>) {
    let page_with = |found: fn(&PdfPage) -> bool| {
        let page = pdf.pages.iter().find(|page| found(page));
        page.map(|page| place(page.number))
    };
    match (page_with(|page| page.has_bleed_content), unread) {
        (None, Some(reason)) => out.gap(Check::BleedElements, reason),
        (found, _) => {
            let value = FactValue::Flag(found.is_some());
            out.fact((Check::BleedElements, DOCUMENT), value, found.flatten());
        }
    }
    let marks = page_with(|page| page.has_printer_marks);
    out.feature(Check::PrinterMarks, marks, unread);
    let layers = (pdf.layers > 0).then_some(None);
    let transparency = first_page(pdf.transparency).or(layers);
    out.feature(Check::Transparency, transparency, unread);
    // An outline dictionary counts, also when it holds no bookmark.
    out.flag((Check::Bookmarks, FILE), pdf.bookmarks.is_some());
    let annotation = |is_match: fn(&crate::Annotation) -> bool| {
        let found = pdf
            .annotations
            .iter()
            .find(|annotation| is_match(annotation));
        found.map(|annotation| place(annotation.page))
    };
    out.feature(Check::Comments, annotation(|_| true), None);
    let local = annotation(|annotation| annotation.opens_local_file);
    out.feature(Check::LocalHyperlinks, local, None);
    let hidden = first_page(pdf.hidden_text)
        .or_else(|| annotation(|annotation| annotation.is_hidden))
        .or(pdf.has_hidden_layer.then_some(None));
    out.feature(Check::HiddenContent, hidden, unread);
    for check in [
        Check::TrackedChanges,
        Check::ContentControls,
        Check::CustomXml,
    ] {
        out.flag((check, FILE), false);
    }
    let footnote = pdf.text.iter().find(|text| text.role == TextRole::Footnote);
    match footnote {
        Some(text) => {
            let key = (Check::Footnotes, DOCUMENT);
            out.fact(key, FactValue::Flag(true), place(text.page));
        }
        None if pdf.is_tagged && unread.is_none() => {
            out.flag((Check::Footnotes, DOCUMENT), false);
        }
        None => out.gap(
            Check::Footnotes,
            "the file has no tags, so a footnote looks like body text",
        ),
    }
    match &pdf.metadata.language {
        Some(tag) => {
            let name = FactValue::Name(language_name(tag));
            out.fact((Check::DocumentLanguage, DOCUMENT), name, None);
        }
        None => out.gap(
            Check::DocumentLanguage,
            if pdf.is_encrypted {
                "the file is encrypted"
            } else {
                "the file does not declare its language"
            },
        ),
    }
}

/// Records the fonts and the type of the text. A figure file has the same facts on its text.
fn text(out: &mut Recorder, pdf: &PdfFacts, unread: Option<&str>) {
    fonts(out, pdf, unread);
    let checks = [
        Check::FontFamily,
        Check::FontSize,
        Check::FontSerifStyle,
        Check::TypefaceSpacing,
        Check::MonospacedPitch,
        Check::TextColor,
    ];
    if let Some(reason) = unread {
        return out.gaps(&checks, reason);
    }
    if pdf.text.is_empty() {
        return out.gaps(&checks, "no page has text");
    }
    let of_font = |value: fn(&PdfFont) -> Option<FactValue>| {
        move |text: &TextUse| value(pdf.fonts.get(text.font)?)
    };
    let mut record = |check: Check, value: &dyn Fn(&TextUse) -> Option<FactValue>, reason: &str| {
        let mut texts = pdf
            .text
            .iter()
            .map(|text| (text.role, value(text), format!("p{}", text.page)));
        out.texts(check, &mut texts, reason);
    };
    record(
        Check::FontFamily,
        &of_font(|font| Some(FactValue::Name(font.family.clone()))),
        "",
    );
    record(
        Check::FontSize,
        &|text| Some(FactValue::Measure(text.size?, Unit::Point)),
        "a Type 3 font does not state its type size",
    );
    record(
        Check::FontSerifStyle,
        &of_font(|font| font.is_serif.map(serif_name)),
        "a font does not tell whether it has serifs",
    );
    record(
        Check::TypefaceSpacing,
        &of_font(|font| font.is_monospaced.map(spacing_name)),
        "a font does not tell its character widths",
    );
    record(
        Check::TextColor,
        &|text| text.color.clone().map(FactValue::Name),
        "the color of a text needs a color profile",
    );
    if out.set.file_kind.is_figure() {
        return;
    }
    let is_monospaced = |text: &&TextUse| {
        let font = pdf.fonts.get(text.font);
        font.is_some_and(|font| font.is_monospaced == Some(true))
    };
    let mut pitches = pdf.text.iter().filter(is_monospaced).map(|text| {
        let font = pdf.fonts.get(text.font);
        let pitch = font
            .and_then(|font| font.unit_pitch)
            .zip(text.size)
            .map(|(pitch, size)| FactValue::Measure(pitch / size, Unit::Cpi));
        (text.role, pitch, format!("p{}", text.page))
    });
    out.texts(
        Check::MonospacedPitch,
        &mut pitches,
        "a monospaced font does not tell its character width",
    );
    if out.set.values(Check::MonospacedPitch).next().is_none() {
        out.gap(Check::MonospacedPitch, "no text is monospaced");
    }
}

fn fonts(out: &mut Recorder, pdf: &PdfFacts, unread: Option<&str>) {
    let key = (Check::FontEmbedding, FILE);
    let missing: Vec<&PdfFont> = pdf.fonts.iter().filter(|font| !font.is_embedded).collect();
    for font in &missing {
        // The name is in the place, because each missing font needs its own correction.
        let place = Some(format!("p{}, {}", font.page, font.name));
        out.each_in(out.set.file_kind, key, FactValue::Flag(false), place);
    }
    match unread {
        _ if !missing.is_empty() => {}
        Some(reason) => out.gap(key.0, reason),
        None => out.flag(key, true),
    }
}

fn colors(out: &mut Recorder, pdf: &PdfFacts, unread: Option<&str>) {
    let mix = pdf
        .colors
        .iter()
        .find(|(color, _)| color.is_spot || color.is_icc)
        .map(|(_, page)| place(*page));
    let unknown = pdf
        .unknown_color
        .map(|page| format!("page {page} has a color space that this version does not know"));
    let reason = unread.or(unknown.as_deref());
    if !out.set.file_kind.is_figure() {
        out.feature(Check::SpotOrIccColor, mix, reason);
        match (reason, pdf.unknown_ink) {
            (Some(reason), _) => out.gap(Check::TotalInkCoverage, reason),
            (None, Some(page)) => out.gap(
                Check::TotalInkCoverage,
                &format!("page {page} has a color that a printer converts to ink"),
            ),
            (None, None) => {
                let key = (Check::TotalInkCoverage, FILE);
                out.measure(key, pdf.max_ink_percent, Unit::Percent, None);
            }
        }
    }
    if let Some(reason) = reason {
        return out.gap(Check::ColorSpace, reason);
    }
    for (color, page) in &pdf.colors {
        let name = FactValue::Name(pdf_color_name(*color).to_owned());
        out.fact((Check::ColorSpace, FILE), name, place(*page));
    }
    if pdf.colors.is_empty() {
        out.gap(Check::ColorSpace, "no page has a color");
    }
}

fn pdf_color_name(color: ColorUse) -> &'static str {
    match color.model {
        ColorModel::Separation if !color.is_spot => "cmyk",
        model => color_name(model),
    }
}

/// Records the images. The images of a document count as its figures.
fn images(out: &mut Recorder, pdf: &PdfFacts, unread: Option<&str>) {
    const EACH: &[Check] = &[
        Check::ResolutionDpi,
        Check::ImageWidth,
        Check::ImageHeight,
        Check::ImagePixelWidth,
        Check::ImagePixelHeight,
        Check::ColorBitDepth,
        Check::LineArtResolution,
    ];
    if let Some(image) = pdf.images.first() {
        let key = (Check::EmbeddedFigures, DOCUMENT);
        out.fact(key, FactValue::Flag(true), place(image.page));
    } else {
        out.gap(
            Check::EmbeddedFigures,
            unread.unwrap_or("the file has no image, and a vector figure looks like other lines"),
        );
    }
    if let Some(reason) = unread {
        return out.gaps(EACH, reason);
    }
    if pdf.images.is_empty() {
        out.set.absent_files.insert(FileKind::Figure);
        return out.gaps(EACH, "the file has no image");
    }
    for image in &pdf.images {
        let (x, y) = image.dpi();
        let mut record = |check: Check, value: f64, unit: Unit| {
            let value = FactValue::Measure(value, unit);
            out.fact_in(FileKind::Figure, (check, FILE), value, place(image.page));
        };
        record(Check::ResolutionDpi, x, Unit::Dpi);
        record(Check::ResolutionDpi, y, Unit::Dpi);
        record(
            Check::ImageWidth,
            image.width_pt / POINTS_PER_INCH,
            Unit::Inch,
        );
        record(
            Check::ImageHeight,
            image.height_pt / POINTS_PER_INCH,
            Unit::Inch,
        );
        record(
            Check::ImagePixelWidth,
            f64::from(image.width_px),
            Unit::Pixel,
        );
        record(
            Check::ImagePixelHeight,
            f64::from(image.height_px),
            Unit::Pixel,
        );
        bit_depth(out, image);
        if let Some(color) = image.color {
            out.fact_in(
                FileKind::Figure,
                (Check::ColorSpace, FILE),
                FactValue::Name(pdf_color_name(color).to_owned()),
                place(image.page),
            );
        }
        if image.bits == Some(1) {
            let key = (Check::LineArtResolution, FILE);
            out.measure(key, x, Unit::Dpi, place(image.page));
            out.measure(key, y, Unit::Dpi, place(image.page));
        }
    }
    if pdf.images.iter().all(|image| image.bits != Some(1)) {
        out.gap(Check::LineArtResolution, "the file has no 1-bit image");
    }
}

fn bit_depth(out: &mut Recorder, image: &PlacedImage) {
    let key = (Check::ColorBitDepth, FILE);
    match image.bits {
        Some(bits) => {
            let value = FactValue::Measure(f64::from(bits), Unit::Count);
            out.fact_in(FileKind::Figure, key, value, place(image.page));
        }
        None => out.gap(
            key.0,
            &format!(
                "an image of page {} does not state its bit depth",
                image.page
            ),
        ),
    }
}

/// Records a PDF that is a figure file of its own.
fn figure(out: &mut Recorder, pdf: &PdfFacts, unread: Option<&str>) {
    out.set.absent_files = [FileKind::TiffFigure, FileKind::EpsFigure].into();
    for page in &pdf.pages {
        let trim = page.boxes.trim;
        for (check, points) in [
            (Check::ImageWidth, trim.width()),
            (Check::ImageHeight, trim.height()),
        ] {
            let inches = points / POINTS_PER_INCH;
            out.measure((check, FILE), inches, Unit::Inch, place(page.number));
        }
    }
    out.flag((Check::ImageMultipage, FILE), pdf.pages.len() > 1);
    out.flag((Check::ImageLayers, FILE), pdf.layers > 0);
    out.feature(
        Check::ImageAlphaChannel,
        first_page(pdf.transparency),
        unread,
    );
    text(out, pdf, unread);
    colors(out, pdf, unread);
    let raster = [Check::ResolutionDpi, Check::ColorBitDepth];
    if let Some(reason) = unread {
        return out.gaps(&raster, reason);
    }
    for image in &pdf.images {
        let (x, y) = image.dpi();
        let key = (Check::ResolutionDpi, FILE);
        out.measure(key, x, Unit::Dpi, place(image.page));
        out.measure(key, y, Unit::Dpi, place(image.page));
        bit_depth(out, image);
    }
    if pdf.images.is_empty() {
        out.gaps(&raster, "a vector figure has no pixels");
    }
    match pdf
        .metadata
        .creator
        .as_ref()
        .or(pdf.metadata.producer.as_ref())
    {
        Some(program) => {
            let name = FactValue::Name(super::image::tool(program).to_owned());
            out.fact((Check::FigureGeneratorTool, FILE), name, None);
        }
        None => out.gap(
            Check::FigureGeneratorTool,
            "the file does not name the program that made it",
        ),
    }
}

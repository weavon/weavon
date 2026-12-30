//! The facts of a DOCX file.

use super::{
    Check, Element, ExtractedFactSet, FactValue, FileKind, Recorder, Unit, language_name,
    serif_name, spacing_name,
};
use crate::docx_inspect::{ApplicationPart, DocxFacts, DocxSection, LineSpacing, TextLength};
use crate::role::TextRole;
use crate::typeface;

const FILE: Element = Element::File;
const DOCUMENT: Element = Element::Document;
const TWIPS_PER_INCH: f64 = 1440.0;
const TWIPS_PER_POINT: f64 = 20.0;

#[inline(never)]
pub(super) fn facts(docx: &DocxFacts, file_kind: FileKind) -> ExtractedFactSet {
    let mut out = Recorder::new(file_kind);
    out.file("docx", docx.byte_len, docx.is_encrypted || docx.is_locked);
    if docx.is_encrypted {
        return out.finish("the file is encrypted");
    }
    match file_kind {
        FileKind::Document => {
            layout(&mut out, docx);
            text(&mut out, docx);
            lengths(&mut out, docx);
            content(&mut out, docx);
        }
        FileKind::CoverLetter | FileKind::SupportingInfo | FileKind::Appendix => {
            lengths(&mut out, docx);
        }
        _ => {}
    }
    out.gaps(
        &[Check::PageLimit, Check::LineLimit],
        "the count depends on the program that lays out the file",
    );
    out.finish("a DOCX file does not state it")
}

fn section_place(docx: &DocxFacts, number: usize) -> Option<String> {
    (docx.sections.len() > 1).then(|| format!("section{number}"))
}

fn layout(out: &mut Recorder, docx: &DocxFacts) {
    const SIZE: &[Check] = &[Check::PageWidth, Check::PageHeight];
    const MARGINS: &[Check] = &[
        Check::MarginTop,
        Check::MarginBottom,
        Check::MarginLeft,
        Check::MarginRight,
        Check::MarginInside,
        Check::MarginOutside,
        Check::MarginAllSides,
    ];
    const TEXT_AREA: &[Check] = &[Check::TextAreaWidth, Check::TextAreaHeight];
    if docx.sections.is_empty() {
        let reason = "the document has no section properties, so each program uses its own page";
        out.gaps(SIZE, reason);
        out.gaps(MARGINS, reason);
        out.gaps(TEXT_AREA, reason);
    }
    for (number, section) in (1..).zip(&docx.sections) {
        let mut inches = |check: Check, twips: f64| {
            let element = if TEXT_AREA.contains(&check) {
                Element::TextArea
            } else {
                DOCUMENT
            };
            let place = section_place(docx, number);
            out.measure((check, element), twips / TWIPS_PER_INCH, Unit::Inch, place);
        };
        if let Some((width, height)) = section.page_size {
            inches(Check::PageWidth, width);
            inches(Check::PageHeight, height);
        }
        if let Some(margins) = section.margins {
            for (check, twips) in [
                (Check::MarginTop, margins.top),
                (Check::MarginBottom, margins.bottom),
                (Check::MarginLeft, margins.left),
                (Check::MarginRight, margins.right),
                (Check::MarginOutside, margins.top),
                (Check::MarginOutside, margins.bottom),
                (Check::MarginInside, margins.left),
                (Check::MarginOutside, margins.right),
                (Check::MarginAllSides, margins.top),
                (Check::MarginAllSides, margins.bottom),
                (Check::MarginAllSides, margins.left),
                (Check::MarginAllSides, margins.right),
            ] {
                inches(check, twips);
            }
            if !docx.has_mirrored_margins {
                // A left page has its bound edge on the right.
                inches(Check::MarginInside, margins.right);
                inches(Check::MarginOutside, margins.left);
            }
            if let Some((width, height)) = section.page_size {
                inches(Check::TextAreaWidth, width - margins.left - margins.right);
                inches(Check::TextAreaHeight, height - margins.top - margins.bottom);
            }
        }
        let missing = |name: &str| {
            format!("section {number} has no {name}, so each program uses its own value")
        };
        if section.page_size.is_none() {
            let msg = missing("w:pgSz");
            out.gaps(SIZE, &msg);
            out.gaps(TEXT_AREA, &msg);
        }
        if section.margins.is_none() {
            let msg = missing("w:pgMar");
            out.gaps(MARGINS, &msg);
            out.gaps(TEXT_AREA, &msg);
        }
        let key = (Check::ColumnCount, DOCUMENT);
        let columns = section.columns as f64;
        out.measure(key, columns, Unit::Count, section_place(docx, number));
    }
    running_text(out, &docx.sections);
}

/// Records what the page margins hold, and the page and line numbers.
fn running_text(out: &mut Recorder, sections: &[DocxSection]) {
    let any = |found: fn(&DocxSection) -> bool| sections.iter().any(found);
    let has_header = any(|section| section.has_header);
    let has_footer = any(|section| section.has_footer);
    let has_page_number = any(|section| section.has_page_number);
    let policy = Check::MarginContentPolicy;
    // A rule on body text in the margins excepts the page number, so it does not count here.
    out.flag((policy, Element::Body), has_header || has_footer);
    out.flag((policy, Element::Header), has_header);
    out.flag((policy, Element::Footer), has_footer);
    out.flag((policy, Element::PageNumber), has_page_number);
    out.flag((Check::PageNumbers, DOCUMENT), has_page_number);
    let has_line_numbers = any(|section| section.has_line_numbers);
    out.flag((Check::LineNumbers, DOCUMENT), has_line_numbers);
    let restarts = any(|section| section.has_line_numbers && !section.has_continuous_line_numbers);
    let key = (Check::ContinuousLineNumbers, DOCUMENT);
    out.flag(key, has_line_numbers && !restarts);
    for (element, is_present) in [
        (Element::Header, has_header),
        (Element::Footer, has_footer),
        (Element::PageNumber, has_page_number),
    ] {
        if !is_present {
            out.set.absent_elements.insert(element);
        }
    }
}

fn text(out: &mut Recorder, docx: &DocxFacts) {
    let faces = [
        Check::FontFamily,
        Check::FontSerifStyle,
        Check::TypefaceSpacing,
    ];
    if docx.text.is_empty() {
        out.gaps(&faces, "the document has no text");
        out.gaps(
            &[
                Check::FontSize,
                Check::TextColor,
                Check::TextStyle,
                Check::FontEmbedding,
            ],
            "the document has no text",
        );
    }
    let class = |typeface: &str| {
        docx.font_table
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(typeface))
            .map(|(_, class)| *class)
            .unwrap_or_default()
    };
    let used = docx
        .text
        .iter()
        .map(|text| (text.role, text.typeface.as_str(), text.part.clone()));
    let family = |name: &str| Some(FactValue::Name(typeface::family(name)));
    let of_text = used
        .clone()
        .map(|(role, name, place)| (role, family(name), place));
    // The typeface of a style counts, also when no text uses the style.
    let of_styles = docx.style_typefaces.iter().map(|named| {
        let place = format!("word/styles.xml/{}", named.style);
        (named.role, family(&named.typeface), place)
    });
    let mut families = of_text.chain(of_styles);
    out.texts(Check::FontFamily, &mut families, "");
    let mut record = |check: Check, value: &dyn Fn(&str) -> Option<FactValue>, reason: &str| {
        let mut texts = used
            .clone()
            .map(|(role, typeface, place)| (role, value(typeface), place));
        out.texts(check, &mut texts, reason);
    };
    record(
        Check::FontSerifStyle,
        &|name| {
            class(name)
                .is_serif
                .or_else(|| typeface::is_serif(name))
                .map(serif_name)
        },
        "the font table does not tell whether a typeface has serifs",
    );
    record(
        Check::TypefaceSpacing,
        &|name| {
            let known = class(name)
                .is_monospaced
                .or_else(|| typeface::is_monospaced(name));
            known.map(spacing_name)
        },
        "the font table does not tell the character widths of a typeface",
    );
    let mut typefaces: Vec<&str> = used.map(|(_, typeface, _)| typeface).collect();
    weavon_base::sort::sort_unstable(&mut typefaces);
    typefaces.dedup();
    for typeface in typefaces {
        let value = FactValue::Flag(class(typeface).is_embedded);
        let key = (Check::FontEmbedding, FILE);
        out.each_in(out.set.file_kind, key, value, Some(typeface.to_owned()));
    }
    out.texts(
        Check::FontSize,
        &mut docx.text.iter().map(|text| {
            let points = f64::from(text.half_points) / 2.0;
            let value = FactValue::Measure(points, Unit::Point);
            (text.role, Some(value), text.part.clone())
        }),
        "",
    );
    out.texts(
        Check::TextColor,
        &mut docx.text.iter().map(|text| {
            let value = FactValue::Name(text.color.clone());
            (text.role, Some(value), text.part.clone())
        }),
        "",
    );
    out.gap(
        Check::MonospacedPitch,
        "a DOCX file does not have the character widths",
    );
    look(out, docx);
    spacing(out, docx);
}

/// Records the styles of the text.
///
/// Body text with a style other than plain roman counts as emphasis when the document has plain
/// body text too. Rules on the style of body text except emphasis, and the check has a separate
/// element for it.
fn look(out: &mut Recorder, docx: &DocxFacts) {
    let has_plain_body = docx
        .text
        .iter()
        .any(|text| text.role == TextRole::Body && text.look.names().is_empty());
    for text in &docx.text {
        let Some(mut element) = out.element(Check::TextStyle, text.role) else {
            continue;
        };
        let names = text.look.names();
        if element == Element::Body && !names.is_empty() && has_plain_body {
            element = Element::Emphasis;
        }
        let names = if names.is_empty() {
            vec!["plain_roman"]
        } else {
            names
        };
        for name in names {
            let value = FactValue::Name(name.to_owned());
            out.fact((Check::TextStyle, element), value, Some(text.part.clone()));
        }
    }
}

fn spacing(out: &mut Recorder, docx: &DocxFacts) {
    if docx.paragraphs.is_empty() {
        return out.gaps(
            &[Check::LineSpacing, Check::LineLeading],
            "the document has no text",
        );
    }
    let paragraphs = || docx.paragraphs.iter();
    out.texts(
        Check::LineSpacing,
        &mut paragraphs().map(|paragraph| {
            let name = match paragraph.line {
                LineSpacing::Multiple(line) => Some(match line {
                    ..240 => "less_than_single",
                    240..360 => "single",
                    360..480 => "one_and_half",
                    480..720 => "double",
                    720.. => "triple",
                }),
                LineSpacing::Exact(_) | LineSpacing::AtLeast(_) => None,
            };
            let value = name.map(|name| FactValue::Name(name.to_owned()));
            (paragraph.role, value, paragraph.part.clone())
        }),
        "a paragraph has a line pitch in points",
    );
    out.texts(
        Check::LineLeading,
        &mut paragraphs().map(|paragraph| {
            let points = match paragraph.line {
                LineSpacing::Exact(twips) => {
                    let size = f64::from(paragraph.half_points) / 2.0;
                    Some((f64::from(twips) / TWIPS_PER_POINT - size).max(0.0))
                }
                LineSpacing::Multiple(_) | LineSpacing::AtLeast(_) => None,
            };
            let value = points.map(|points| FactValue::Measure(points, Unit::Point));
            (paragraph.role, value, paragraph.part.clone())
        }),
        "a paragraph has a line pitch that depends on the font",
    );
}

/// The elements that the lengths count.
const COUNTED: &[(TextRole, Element)] = &[
    (TextRole::Heading, Element::Heading),
    (TextRole::Title, Element::Title),
    (TextRole::Abstract, Element::Abstract),
    (TextRole::Footnote, Element::Footnote),
    (TextRole::Endnote, Element::Endnote),
    (TextRole::BlockQuote, Element::BlockQuote),
    (TextRole::Caption, Element::Caption),
    (TextRole::Table, Element::Table),
    (TextRole::Reference, Element::Reference),
];

fn lengths(out: &mut Recorder, docx: &DocxFacts) {
    let mut total = TextLength::default();
    for (role, length) in &docx.lengths {
        if *role != TextRole::HeaderOrFooter {
            total.words = total.words.saturating_add(length.words);
            total.characters = total.characters.saturating_add(length.characters);
        }
    }
    let mut record = |element: Element, length: TextLength| {
        let words = length.words as f64;
        out.measure((Check::WordLimit, element), words, Unit::Words, None);
        let takes_characters = matches!(element, DOCUMENT | Element::Title | Element::Abstract);
        if takes_characters && out.set.file_kind == FileKind::Document {
            let characters = length.characters as f64;
            out.measure((Check::CharLimit, element), characters, Unit::Count, None);
        }
    };
    record(DOCUMENT, total);
    let mut unknown = Vec::new();
    for (role, element) in COUNTED {
        let length = docx.lengths.get(role).copied();
        match (element, length) {
            (
                Element::Title | Element::Abstract | Element::Caption | Element::Footnote,
                Some(length),
            ) => record(*element, length),
            (Element::Title | Element::Abstract | Element::Caption, None) => {
                unknown.push(element.as_str());
            }
            _ => {}
        }
    }
    if !unknown.is_empty() {
        let reason = format!("no paragraph has the style of: {}", unknown.join(", "));
        out.partial_gap(Check::WordLimit, &reason);
    }
    if out.set.file_kind != FileKind::Document {
        return;
    }
    match docx.lengths.get(&TextRole::Abstract) {
        Some(length) => {
            let key = (Check::ParagraphCount, Element::Abstract);
            out.measure(key, length.paragraphs as f64, Unit::Count, None);
        }
        None => out.gap(
            Check::ParagraphCount,
            "no paragraph has the style of an abstract",
        ),
    }
    for (_, element) in COUNTED {
        out.flag((Check::LengthLimitIncludes, *element), true);
    }
}

fn content(out: &mut Recorder, docx: &DocxFacts) {
    let depth = f64::from(docx.deepest_heading);
    out.measure(
        (Check::HeadingLevelLimit, DOCUMENT),
        depth,
        Unit::Count,
        None,
    );
    out.flag((Check::Footnotes, DOCUMENT), docx.footnotes > 0);
    out.flag((Check::EmbeddedFigures, DOCUMENT), docx.figures > 0);
    let is_repeated = |part: &ApplicationPart| {
        docx.application_parts
            .get(part)
            .is_some_and(|count| *count > 1)
    };
    let has_repeated_part = docx.application_parts.keys().any(is_repeated);
    for (check, is_present) in [
        (
            Check::Comments,
            docx.comments.is_some_and(|count| count > 0),
        ),
        (Check::TrackedChanges, docx.tracked_changes > 0),
        (Check::ContentControls, docx.content_controls > 0),
        (Check::CustomXml, docx.custom_xml > 0),
        (Check::LocalHyperlinks, !docx.local_links.is_empty()),
        (Check::HiddenContent, docx.has_hidden_text),
        (Check::Bookmarks, docx.bookmarks > 0),
        (Check::DuplicateParts, has_repeated_part),
    ] {
        out.flag((check, FILE), is_present);
    }
    let key = (Check::FieldCodes, FILE);
    for field in &docx.fields {
        out.fact(key, FactValue::Name(field.clone()), None);
    }
    if docx.fields.is_empty() {
        out.fact(key, FactValue::Name("none".to_owned()), None);
    }
    match &docx.language {
        Some(tag) => {
            let name = FactValue::Name(language_name(tag));
            out.fact((Check::DocumentLanguage, DOCUMENT), name, None);
        }
        None => out.gap(
            Check::DocumentLanguage,
            "the file does not declare the language of its text",
        ),
    }
    for (element, count) in [
        (Element::Footnote, docx.footnotes),
        (Element::Endnote, docx.endnotes),
        (Element::Table, docx.tables),
        (Element::Figure, docx.figures),
    ] {
        if count == 0 {
            out.set.absent_elements.insert(element);
        }
    }
    let images = [
        Check::ResolutionDpi,
        Check::ImageWidth,
        Check::ImageHeight,
        Check::ImagePixelWidth,
        Check::ImagePixelHeight,
        Check::ColorBitDepth,
        Check::ImageCompression,
        Check::ColorSpace,
        Check::LineArtResolution,
    ];
    if docx.figures == 0 {
        out.set.absent_files.insert(FileKind::Figure);
        out.gaps(&images, "the document has no figure");
    } else if docx.images.len() != docx.figures {
        out.gaps(&images, "a figure has no complete raster measurement");
    } else {
        for (name, page) in &docx.images {
            super::image::page_facts(out, page, false, Some(name));
            if page.bits == Some(1)
                && let Some((x, y)) = page.dpi
            {
                for dpi in [x, y] {
                    out.measure(
                        (Check::LineArtResolution, FILE),
                        dpi,
                        Unit::Dpi,
                        Some(name.clone()),
                    );
                }
            }
        }
    }
}

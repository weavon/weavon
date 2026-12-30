//! Measures the structure and the pages of a PDF file.

mod color;
mod content;
mod file;
mod filter;
mod font;
mod ledger;
mod page;
mod standard;
mod tags;

use weavon_cos::{Dict, Object};

pub use color::{ColorModel, ColorUse};
pub use font::{FontKind, PdfFont};
pub use ledger::{PlacedImage, TextUse, Unread};
pub use page::PageBoxes;

use content::Painter;
use file::{Pdf, obj_items, obj_ref, obj_size, obj_text};
use ledger::{Ledger, PageScope};
use page::PageNode;
use tags::Tags;

use crate::error::{InspectError, Limits};
use crate::geometry::{POINTS_PER_INCH, Rect};

/// What a PDF file has.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfFacts {
    /// The size of the file.
    pub byte_len: u64,
    /// Whether the file has an `/Encrypt` dictionary. Then the pages have no measurements.
    pub is_encrypted: bool,
    /// The pages of the page tree. An encrypted file can hide them.
    pub pages: Vec<PdfPage>,
    /// The page count that the page tree declares.
    pub declared_page_count: Option<u32>,
    /// The bookmarks, or `None` when the file has no `/Outlines` dictionary. A dictionary with
    /// no bookmark gives `Some(0)`.
    pub bookmarks: Option<usize>,
    /// The fonts that the pages can use.
    pub fonts: Vec<PdfFont>,
    /// The visible text by font, size, role and color.
    pub text: Vec<TextUse>,
    /// The images at their printed sizes.
    pub images: Vec<PlacedImage>,
    /// Each color space, with the first page that uses it.
    pub colors: Vec<(ColorUse, u32)>,
    /// The first page with a color space that this crate does not know.
    pub unknown_color: Option<u32>,
    /// The highest sum of the ink percentages of one color. A gray image counts as 100.
    pub max_ink_percent: f64,
    /// The first page with a color whose ink is unknown, for example RGB or a JPEG image in CMYK.
    pub unknown_ink: Option<u32>,
    /// The first page with an opacity below 1, a soft mask, a blend mode or a transparency group.
    pub transparency: Option<u32>,
    /// The first page with invisible text.
    pub hidden_text: Option<u32>,
    /// The optional content groups, which are layers.
    pub layers: usize,
    /// Whether a layer is off when the file opens.
    pub has_hidden_layer: bool,
    /// The annotations.
    pub annotations: Vec<Annotation>,
    /// The metadata. An encrypted file has none here.
    pub metadata: PdfMetadata,
    /// Whether the file has a structure tree.
    pub is_tagged: bool,
    /// Whether the book is bound on its right edge.
    pub is_right_to_left: bool,
}

/// One page of a PDF file.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfPage {
    /// The page number, from 1.
    pub number: u32,
    /// The page boxes.
    pub boxes: PageBoxes,
    /// The area of all visible text.
    pub text_area: Option<Rect>,
    /// The area of the visible text outside headers, footers and page numbers. Only a file that
    /// marks them as artifacts tells the difference.
    pub body_area: Option<Rect>,
    /// The area of all visible marks, for example text, lines and images.
    pub mark_area: Option<Rect>,
    /// Whether a mark touches or crosses the trimmed edge.
    pub has_bleed_content: bool,
    /// Whether the page has marks outside the bleed, or a printer mark annotation.
    pub has_printer_marks: bool,
    /// Whether the widths of all visible characters are known.
    pub is_text_measured: bool,
    /// The reason that a part of the content has no measurement.
    pub unread: Option<Unread>,
}

impl PdfFacts {
    /// Sets the trim size, in points, of each page that has no `/TrimBox`.
    ///
    /// Some printers take a page with bleed and no trim box, and ask for the size of the book in
    /// a form. The page is then larger than the book by the bleed: the same amount at the top
    /// and at the bottom, and the full difference in width at the outside edge. A page that is
    /// smaller than this size, or that has more than 0.25 in of bleed, keeps its own size.
    pub fn set_trim_size(&mut self, width: f64, height: f64) {
        const LARGEST_BLEED: f64 = 0.25 * POINTS_PER_INCH;
        const TOLERANCE: f64 = 0.5;
        if !(width > 0.0 && height > 0.0) {
            return;
        }
        for page in &mut self.pages {
            let sheet = page.boxes.crop;
            let side = sheet.width() - width;
            let ends = (sheet.height() - height) / 2.0;
            let is_bleed = |points: f64| (0.0..=LARGEST_BLEED + TOLERANCE).contains(&points);
            if page.boxes.has_trim_box || !is_bleed(side) || !is_bleed(ends) {
                continue;
            }
            let is_right_hand = (page.number % 2 == 1) != self.is_right_to_left;
            let (left, right) = if is_right_hand {
                (0.0, side)
            } else {
                (side, 0.0)
            };
            let trim = Rect {
                left: sheet.left + left,
                right: sheet.right - right,
                bottom: sheet.bottom + ends,
                top: sheet.top - ends,
            };
            page.boxes.trim = trim;
            page.has_bleed_content = page
                .mark_area
                .is_some_and(|marks| marks.reaches_edge_of(trim));
        }
    }
}

/// An annotation, for example a link or a comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    /// The page number, from 1.
    pub page: u32,
    /// The type, for example `Link`.
    pub kind: String,
    /// Whether a flag hides it.
    pub is_hidden: bool,
    /// Whether it opens a file on the computer or on a local network.
    pub opens_local_file: bool,
}

/// The metadata of a PDF file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdfMetadata {
    /// The title.
    pub title: Option<String>,
    /// The author.
    pub author: Option<String>,
    /// The program that made the source document.
    pub creator: Option<String>,
    /// The program that made the PDF.
    pub producer: Option<String>,
    /// The language tag of the document, for example `en-US`.
    pub language: Option<String>,
    /// The PDF/X version that the file claims, for example `PDF/X-1a:2001`. The claim has no
    /// proof before a PDF/X validator accepts the file.
    pub pdfx_claim: Option<String>,
    /// Whether the file has an XMP metadata stream.
    pub has_xmp: bool,
    /// The programs that keep private data in `/PieceInfo`.
    pub piece_info: Vec<String>,
}

/// Measures a PDF file.
///
/// # Errors
///
/// Returns [`InspectError`] when the bytes are not a PDF file, when no page tree is found, or
/// when the structure is over a limit. A damaged page is not an error. Its
/// [`PdfPage::unread`] has the reason.
pub fn inspect_pdf(bytes: &[u8], limits: Limits) -> Result<PdfFacts, InspectError> {
    let pdf = Pdf::open(bytes, limits)?;
    let is_encrypted = pdf.is_encrypted();
    let empty = Dict::new();
    let catalog = match pdf.catalog() {
        Some(catalog) => catalog,
        None if is_encrypted => &empty,
        None => return Err(InspectError::Damaged("it has no page tree")),
    };
    let nodes = page::pages(&pdf)?;
    if nodes.is_empty() && !is_encrypted {
        return Err(InspectError::Damaged("it has no page"));
    }
    let mut ledger = Ledger::new(Tags::read(&pdf, catalog)?);
    let mut annotations = Vec::new();
    let mut pages = Vec::new();
    for (number, node) in (1..).zip(&nodes) {
        let first = annotations.len();
        annotations.extend(page_annotations(&pdf, node, number));
        let own = annotations.get(first..).unwrap_or_default();
        let mut scope = PageScope::new(number, node.boxes);
        let read = if is_encrypted {
            Err(Unread::Encrypted)
        } else {
            draw(&pdf, node, &mut ledger, &mut scope)
        };
        pages.push(PdfPage {
            number,
            boxes: node.boxes,
            text_area: scope.text_area,
            body_area: scope.body_area,
            mark_area: scope.mark_area,
            has_bleed_content: scope.has_bleed_content,
            has_printer_marks: scope.has_outside_marks
                || own
                    .iter()
                    .any(|annotation| annotation.kind == "PrinterMark"),
            is_text_measured: !scope.has_unknown_extent && read.is_ok(),
            unread: read.err(),
        });
    }
    let (layers, has_hidden_layer) = layers(&pdf, catalog);
    let text = ledger.text_uses();
    let fonts = std::mem::take(&mut ledger.fonts);
    let images = std::mem::take(&mut ledger.images);
    let unknown_color = ledger.unknown_color;
    let max_ink_percent = ledger.max_ink;
    let unknown_ink = ledger.unknown_ink;
    let transparency = ledger.transparency;
    let hidden_text = ledger.hidden_text;
    let colors = ledger.sorted_colors();
    Ok(PdfFacts {
        byte_len: bytes.len() as u64,
        is_encrypted,
        pages,
        declared_page_count: pdf
            .dict(catalog, "Pages")
            .and_then(|root| pdf.get(root, "Count"))
            .and_then(obj_size)
            .and_then(|count| u32::try_from(count).ok()),
        bookmarks: bookmarks(&pdf, catalog),
        text,
        fonts,
        images,
        colors,
        unknown_color,
        max_ink_percent,
        unknown_ink,
        transparency,
        hidden_text,
        layers,
        has_hidden_layer,
        annotations,
        metadata: if is_encrypted {
            PdfMetadata::default()
        } else {
            metadata(&pdf, catalog, &nodes)
        },
        is_tagged: catalog.get(b"StructTreeRoot").is_some(),
        is_right_to_left: pdf
            .dict(catalog, "ViewerPreferences")
            .and_then(|preferences| pdf.name(preferences, "Direction"))
            == Some("R2L"),
    })
}

/// Whether the bytes have the header of a PDF.
pub(crate) fn is_pdf(bytes: &[u8]) -> bool {
    file::header(bytes).is_some()
}

fn draw<'p>(
    pdf: &'p Pdf<'_>,
    node: &PageNode<'p>,
    ledger: &mut Ledger<'p>,
    scope: &mut PageScope,
) -> Result<(), Unread> {
    let number = scope.number;
    let mut painter = Painter::new(pdf, ledger, scope, node.to_view);
    if painter.is_transparency_group(node.dict) {
        painter.see_transparency(number);
    }
    painter.page(node.dict, node.resources)?;
    for annotation in annotation_dicts(pdf, node.dict) {
        let Some(place) =
            page::rect(pdf, annotation, "Rect").filter(|_| !is_hidden(pdf, annotation))
        else {
            continue;
        };
        let normal = pdf
            .dict(annotation, "AP")
            .and_then(|appearance| appearance.get(b"N"));
        let state = pdf.name(annotation, "AS");
        let form = match normal.map(|normal| (normal, pdf.raw_stream(normal))) {
            Some((form, Ok(Some(_)))) => Some(form),
            Some((states, _)) => pdf
                .resolve(states)
                .as_dict()
                .and_then(|states| states.get(state?.as_bytes())),
            None => None,
        };
        if let Some(form) = form {
            painter.appearance(form, place)?;
        }
    }
    Ok(())
}

fn annotation_dicts<'p>(
    pdf: &'p Pdf<'_>,
    page: &'p Dict,
) -> impl Iterator<Item = &'p Dict> + use<'p> {
    pdf.get(page, "Annots")
        .map(obj_items)
        .unwrap_or_default()
        .iter()
        .filter_map(|annotation| pdf.resolve(annotation).as_dict())
}

fn is_hidden(pdf: &Pdf<'_>, annotation: &Dict) -> bool {
    const HIDDEN: u32 = 1 << 1;
    const NO_VIEW: u32 = 1 << 5;
    pdf.number(annotation, "F")
        .is_some_and(|flags| flags as u32 & (HIDDEN | NO_VIEW) != 0)
}

fn page_annotations(pdf: &Pdf<'_>, node: &PageNode<'_>, page: u32) -> Vec<Annotation> {
    annotation_dicts(pdf, node.dict)
        .map(|annotation| Annotation {
            page,
            kind: pdf
                .name(annotation, "Subtype")
                .unwrap_or_default()
                .to_owned(),
            is_hidden: is_hidden(pdf, annotation),
            opens_local_file: pdf.dict(annotation, "A").is_some_and(|action| {
                match pdf.name(action, "S") {
                    Some("Launch" | "GoToR") => true,
                    Some("URI") => pdf
                        .get(action, "URI")
                        .and_then(obj_text)
                        .is_some_and(|uri| crate::link::is_local(&text_string(uri))),
                    _ => false,
                }
            }),
        })
        .collect()
}

fn bookmarks(pdf: &Pdf<'_>, catalog: &Dict) -> Option<usize> {
    let root = pdf.dict(catalog, "Outlines")?;
    let mut seen: Vec<u32> = Vec::new();
    let mut waiting: Vec<&Object> = root.get(b"First").into_iter().collect();
    while let Some(item) = waiting.pop() {
        let is_new = match obj_ref(item) {
            None => true,
            Some(number) => match seen.binary_search(&number) {
                Ok(_) => false,
                Err(pos) => {
                    seen.insert(pos, number);
                    true
                }
            },
        };
        if let Some(dict) = pdf.resolve(item).as_dict().filter(|_| is_new) {
            waiting.extend(dict.get(b"Next"));
            waiting.extend(dict.get(b"First"));
        }
    }
    Some(seen.len())
}

fn layers(pdf: &Pdf<'_>, catalog: &Dict) -> (usize, bool) {
    let Some(properties) = pdf.dict(catalog, "OCProperties") else {
        return (0, false);
    };
    let count = pdf
        .get(properties, "OCGs")
        .map_or(0, |groups| obj_items(groups).len());
    let is_off = pdf.dict(properties, "D").is_some_and(|default| {
        let off = pdf.get(default, "OFF").map(obj_items).unwrap_or_default();
        !off.is_empty() || pdf.name(default, "BaseState") == Some("OFF")
    });
    (count, count > 0 && is_off)
}

fn metadata(pdf: &Pdf<'_>, catalog: &Dict, pages: &[PageNode<'_>]) -> PdfMetadata {
    let empty = Dict::new();
    let info = pdf.dict(&pdf.trailer, "Info").unwrap_or(&empty);
    let text = |dict: &Dict, key: &str| {
        pdf.get(dict, key)
            .and_then(obj_text)
            .map(text_string)
            .filter(|text| !text.trim().is_empty())
    };
    let has_pdfx_intent = pdf
        .get(catalog, "OutputIntents")
        .map(obj_items)
        .unwrap_or_default()
        .iter()
        .filter_map(|intent| pdf.resolve(intent).as_dict())
        .any(|intent| pdf.name(intent, "S") == Some("GTS_PDFX"));
    let xmp = catalog.get(b"Metadata").map(|stream| pdf.stream(stream));
    let claim = text(info, "GTS_PDFXConformance")
        .or_else(|| text(info, "GTS_PDFXVersion"))
        .or_else(|| match &xmp {
            Some(Ok(xmp)) => xmp_value(&String::from_utf8_lossy(xmp), "GTS_PDFXVersion"),
            _ => None,
        });
    let mut piece_info: Vec<String> = pages
        .iter()
        .map(|page| page.dict)
        .chain([catalog])
        .filter_map(|dict| pdf.dict(dict, "PieceInfo"))
        .flat_map(|programs| {
            programs
                .iter()
                .map(|(program, _)| program.clone().into_string_lossy())
        })
        .collect();
    weavon_base::sort::sort(&mut piece_info);
    piece_info.dedup();
    PdfMetadata {
        title: text(info, "Title"),
        author: text(info, "Author"),
        creator: text(info, "Creator"),
        producer: text(info, "Producer"),
        language: text(catalog, "Lang"),
        pdfx_claim: claim.filter(|_| has_pdfx_intent),
        has_xmp: xmp.is_some(),
        piece_info,
    }
}

/// The value of an XMP property, as an element or as an attribute.
fn xmp_value(xmp: &str, property: &str) -> Option<String> {
    let (_, after) = xmp.split_once(property)?;
    let after = after.trim_start_matches([' ', '=']);
    let value = after
        .strip_prefix(['>', '"', '\''])?
        .split(['<', '"', '\''])
        .next()?;
    Some(value.trim().to_owned()).filter(|value| !value.is_empty())
}

/// Decodes a text string: UTF-16 or UTF-8 with its marker, and Latin-1 for other text.
fn text_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        let (units, _) = rest.as_chunks::<2>();
        let units: Vec<u16> = units.iter().map(|unit| u16::from_be_bytes(*unit)).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

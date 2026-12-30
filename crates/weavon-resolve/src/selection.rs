use std::fmt;

use crate::json::Writer;
use crate::locator::{Locator, SingleCellRef};
use crate::names::{HtmlId, NonEmptyText, QuoteExcerpt, RuleId, Sha256Digest, wire_enum};

/// The analysis that numbered the pages and blocks of a revision.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AnalysisId {
    /// The version of the block division, for example `understand-3`.
    pub segmentation_version: NonEmptyText,
    /// The digest of the other settings that change the numbers.
    pub fingerprint: Option<Sha256Digest>,
}

/// One state of a source.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Revision {
    /// The identifier of the source, for example its path.
    pub source_id: NonEmptyText,
    /// The digest of the bytes of the source.
    pub digest: Sha256Digest,
    /// The analysis that numbered the pages and blocks.
    pub analysis: AnalysisId,
}

impl Revision {
    pub(crate) fn write_json(&self, w: &mut Writer) {
        w.str("source_id", self.source_id.as_str());
        w.display("digest", &self.digest);
        w.begin_obj("analysis");
        w.str(
            "segmentation_version",
            self.analysis.segmentation_version.as_str(),
        );
        if let Some(fp) = &self.analysis.fingerprint {
            w.display("fingerprint", fp);
        }
        w.end_obj();
    }
}

wire_enum! {
    /// The corner of a page where its coordinates start.
    pub enum CoordOrigin {
        /// The top-left corner.
        TopLeft => "top-left",
        /// The bottom-left corner.
        BottomLeft => "bottom-left",
    }
}

/// A box on a page of a known size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageBox {
    bbox: [f64; 4],
    origin: CoordOrigin,
    width: f64,
    height: f64,
}

impl PageBox {
    /// Returns the box `[x0, y0, x1, y1]` on a page of `width` by `height`.
    ///
    /// # Errors
    ///
    /// A number is not finite, the box is reversed, or the page has no area.
    pub fn new(
        bbox: [f64; 4],
        origin: CoordOrigin,
        width: f64,
        height: f64,
    ) -> Result<Self, SelectionError> {
        let [x0, y0, x1, y1] = bbox;
        let finite = bbox.iter().chain([&width, &height]).all(|n| n.is_finite());
        if !finite || x0 > x1 || y0 > y1 || width <= 0.0 || height <= 0.0 {
            return Err(SelectionError::InvalidPageBox);
        }
        Ok(PageBox {
            bbox,
            origin,
            width,
            height,
        })
    }
}

/// The part that an anchor names in the file itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AnchorTarget {
    /// A paragraph of a Word document.
    DocxParagraph {
        /// The `w14:paraId` of the paragraph.
        para_id: u32,
    },
    /// A shape of a presentation.
    PptxShape {
        /// The identifier of the slide.
        slide_id: u32,
        /// The identifier of the shape on the slide.
        shape_id: u32,
    },
    /// An element of an HTML document.
    HtmlId {
        /// The file inside a container, for example a chapter of an EPUB.
        document: Option<NonEmptyText>,
        /// The `id` of the element.
        id: HtmlId,
    },
    /// A defined name of a workbook.
    XlsxName {
        /// The name.
        name: NonEmptyText,
    },
}

/// A name in the file that finds a part again after its number changed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AnchorHint {
    /// The part that the anchor names.
    pub target: AnchorTarget,
    /// The digest of the content of the part.
    pub content_sha256: Sha256Digest,
}

impl AnchorHint {
    fn write_json(&self, w: &mut Writer) {
        let kind = match &self.target {
            AnchorTarget::DocxParagraph { .. } => "docx_paragraph",
            AnchorTarget::PptxShape { .. } => "pptx_shape",
            AnchorTarget::HtmlId { .. } => "html_id",
            AnchorTarget::XlsxName { .. } => "xlsx_name",
        };
        w.str("kind", kind);
        w.begin_obj("value");
        match &self.target {
            AnchorTarget::DocxParagraph { para_id } => w.i64("para_id", i64::from(*para_id)),
            AnchorTarget::PptxShape { slide_id, shape_id } => {
                w.i64("slide_id", i64::from(*slide_id));
                w.i64("shape_id", i64::from(*shape_id));
            }
            AnchorTarget::HtmlId { document, id } => {
                if let Some(doc) = document {
                    w.str("document", doc.as_str());
                }
                w.str("id", id.as_str());
            }
            AnchorTarget::XlsxName { name } => w.str("name", name.as_str()),
        }
        w.end_obj();
        w.display("content_sha256", &self.content_sha256);
    }
}

/// One part of one revision.
///
/// The path of the locator is always the source of the revision, so a
/// selection cannot carry the digest of a different file.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    locator: Locator,
    revision: Revision,
    expected_digest: Option<Sha256Digest>,
    anchor: Option<AnchorHint>,
    page_box: Option<PageBox>,
}

impl Selection {
    /// Returns the part `locator` of `revision`.
    ///
    /// # Errors
    ///
    /// The path of the locator is not the source of the revision.
    pub fn new(locator: Locator, revision: Revision) -> Result<Self, SelectionError> {
        if locator.path() != revision.source_id.as_str() {
            return Err(SelectionError::DifferentSource);
        }
        Ok(Selection {
            locator,
            revision,
            expected_digest: None,
            anchor: None,
            page_box: None,
        })
    }

    /// Sets the digest that the content of the part must have.
    #[must_use]
    pub fn with_expected_digest(mut self, digest: Sha256Digest) -> Self {
        self.expected_digest = Some(digest);
        self
    }

    /// Sets the anchor.
    #[must_use]
    pub fn with_anchor(mut self, anchor: AnchorHint) -> Self {
        self.anchor = Some(anchor);
        self
    }

    /// Sets the box on the page.
    #[must_use]
    pub fn with_page_box(mut self, page_box: PageBox) -> Self {
        self.page_box = Some(page_box);
        self
    }

    /// Returns the locator.
    pub const fn locator(&self) -> &Locator {
        &self.locator
    }

    /// Returns the revision.
    pub const fn revision(&self) -> &Revision {
        &self.revision
    }

    pub(crate) fn write_json(&self, w: &mut Writer) {
        w.display("locator", &self.locator);
        w.begin_obj("revision");
        self.revision.write_json(w);
        w.end_obj();
        if let Some(digest) = &self.expected_digest {
            w.display("expected_digest", digest);
        }
        if let Some(anchor) = &self.anchor {
            w.begin_obj("anchor");
            anchor.write_json(w);
            w.end_obj();
        }
        if let Some(page) = self.page_box {
            w.begin_arr("bbox");
            for value in page.bbox {
                w.arr_f64(value);
            }
            w.end_arr();
            w.str("coord_origin", page.origin.as_str());
            w.f64("page_width", page.width);
            w.f64("page_height", page.height);
        }
    }
}

/// A selection of exactly one spreadsheet cell.
#[derive(Debug, Clone, PartialEq)]
pub struct CellSelection(Selection);

impl CellSelection {
    /// Returns the cell `cell` of `revision`.
    ///
    /// # Errors
    ///
    /// The path of the cell is not the source of the revision.
    pub fn new(cell: &SingleCellRef, revision: Revision) -> Result<Self, SelectionError> {
        Selection::new(cell.locator().clone(), revision).map(CellSelection)
    }

    /// Returns the selection.
    pub const fn selection(&self) -> &Selection {
        &self.0
    }
}

/// A quote that proves why a rule matched.
#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    /// The part that holds the quote.
    pub at: Selection,
    /// The rule that matched.
    pub rule: RuleId,
    /// The verbatim text at `at`.
    pub quote_excerpt: QuoteExcerpt,
    /// The digest of the source that justified the match.
    pub source_digest: Sha256Digest,
    /// A short context.
    pub note: Option<NonEmptyText>,
}

impl Evidence {
    pub(crate) fn write_json(&self, w: &mut Writer) {
        w.begin_obj("at");
        self.at.write_json(w);
        w.end_obj();
        w.str("rule", self.rule.as_str());
        w.str("quote_excerpt", self.quote_excerpt.as_str());
        w.display("source_digest", &self.source_digest);
        if let Some(note) = &self.note {
            w.str("note", note.as_str());
        }
    }
}

/// A selection whose parts do not agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SelectionError {
    /// The locator and the revision name different files.
    DifferentSource,
    /// The page box is not finite, is reversed, or is on a page with no area.
    InvalidPageBox,
}

impl fmt::Display for SelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SelectionError::DifferentSource => "The locator and the revision name different files",
            SelectionError::InvalidPageBox => {
                "A page box is finite, runs from its low to its high corner, and is on a page with an area"
            }
        })
    }
}

impl std::error::Error for SelectionError {}

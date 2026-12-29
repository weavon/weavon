use std::fmt;

use crate::json::{Fields, Json};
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
    pub(crate) fn json(&self) -> Json {
        let analysis = Fields::default()
            .with(
                "segmentation_version",
                Json::text(&self.analysis.segmentation_version),
            )
            .with_some("fingerprint", self.analysis.fingerprint.map(Json::text));
        Fields::default()
            .with("source_id", Json::text(&self.source_id))
            .with("digest", Json::text(self.digest))
            .with("analysis", analysis.object())
            .object()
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
    fn json(&self) -> Json {
        let id = |id: &u32| Json::Integer(i64::from(*id));
        let (kind, value) = match &self.target {
            AnchorTarget::DocxParagraph { para_id } => (
                "docx_paragraph",
                Fields::default().with("para_id", id(para_id)),
            ),
            AnchorTarget::PptxShape { slide_id, shape_id } => (
                "pptx_shape",
                Fields::default()
                    .with("slide_id", id(slide_id))
                    .with("shape_id", id(shape_id)),
            ),
            AnchorTarget::HtmlId { document, id } => (
                "html_id",
                Fields::default()
                    .with_some("document", document.as_ref().map(Json::text))
                    .with("id", Json::text(id)),
            ),
            AnchorTarget::XlsxName { name } => (
                "xlsx_name",
                Fields::default().with("name", Json::text(name)),
            ),
        };
        Fields::default()
            .with("kind", Json::text(kind))
            .with("value", value.object())
            .with("content_sha256", Json::text(self.content_sha256))
            .object()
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

    pub(crate) fn json(&self) -> Json {
        let page_box = self.page_box.map_or_else(Fields::default, |page| {
            Fields::default()
                .with("bbox", Json::array(page.bbox, Json::Number))
                .with("coord_origin", Json::text(page.origin))
                .with("page_width", Json::Number(page.width))
                .with("page_height", Json::Number(page.height))
        });
        Fields::default()
            .with("locator", Json::text(&self.locator))
            .with("revision", self.revision.json())
            .with_some("expected_digest", self.expected_digest.map(Json::text))
            .with_some("anchor", self.anchor.as_ref().map(AnchorHint::json))
            .extend(page_box)
            .object()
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
    pub(crate) fn json(&self) -> Json {
        Fields::default()
            .with("at", self.at.json())
            .with("rule", Json::text(&self.rule))
            .with("quote_excerpt", Json::text(&self.quote_excerpt))
            .with("source_digest", Json::text(self.source_digest))
            .with_some("note", self.note.as_ref().map(Json::text))
            .object()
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

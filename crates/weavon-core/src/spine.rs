//! The addressable parts of one revision, and the resolution of a selection.
//!
//! A [`Spine`] lists each part of one [`Revision`] with its positional
//! [`Locator`], the SHA-256 of its text and its [`NativeAnchor`].
//! [`Spine::resolve`] applies rules 7 to 14 of
//! `docs/adr/0012-revisions-and-anchors.md`. It finds the part of a
//! [`Selection`] in the revision of the spine, or it refuses the selection.
//! It never uses the nearest part, the next part or the first match.

use std::collections::HashMap;
use std::fmt;

use crate::diagnostics::{Diagnostic, DiagnosticEntry};
use crate::json::Json;
use crate::locator::{Loc, Locator};
use crate::revision::{AddressMove, Revision, Selection, Sha256Digest};
use crate::spans::ByteSpan;

/// An identifier that the source format stores in the file, by rule 10 of
/// `docs/adr/0012-revisions-and-anchors.md`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NativeAnchor {
    /// The `w14:paraId` of a Word paragraph.
    DocxParagraph {
        /// The paragraph identifier.
        para_id: u32,
    },
    /// A PowerPoint shape.
    PptxShape {
        /// The `id` of the slide in `p:sldIdLst`.
        slide_id: u32,
        /// The `id` of the shape in `p:cNvPr`.
        shape_id: u32,
    },
    /// The `id` attribute of an HTML or EPUB element.
    HtmlId {
        /// The path of the EPUB content document, or `None` for one HTML
        /// file.
        document: Option<String>,
        /// The value of the `id` attribute.
        id: String,
    },
    /// A defined name of an Excel workbook.
    XlsxName {
        /// The defined name.
        name: String,
    },
}

impl NativeAnchor {
    fn kind(&self) -> &'static str {
        match self {
            NativeAnchor::DocxParagraph { .. } => "docx_paragraph",
            NativeAnchor::PptxShape { .. } => "pptx_shape",
            NativeAnchor::HtmlId { .. } => "html_id",
            NativeAnchor::XlsxName { .. } => "xlsx_name",
        }
    }

    fn value_json(&self) -> Json {
        let number = |id: &u32| Json::Number(u64::from(*id));
        Json::Object(match self {
            NativeAnchor::DocxParagraph { para_id } => vec![("para_id", number(para_id))],
            NativeAnchor::PptxShape { slide_id, shape_id } => {
                vec![
                    ("slide_id", number(slide_id)),
                    ("shape_id", number(shape_id)),
                ]
            }
            NativeAnchor::HtmlId { document, id } => document
                .iter()
                .map(|document| ("document", Json::string(document)))
                .chain([("id", Json::string(id))])
                .collect(),
            NativeAnchor::XlsxName { name } => vec![("name", Json::string(name))],
        })
    }
}

impl fmt::Display for NativeAnchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NativeAnchor::DocxParagraph { para_id } => {
                write!(f, "the Word paragraph with w14:paraId {para_id:08X}")
            }
            NativeAnchor::PptxShape { slide_id, shape_id } => {
                write!(f, "the PowerPoint shape {shape_id} on the slide {slide_id}")
            }
            NativeAnchor::HtmlId { document: None, id } => write!(f, "the HTML id {id}"),
            NativeAnchor::HtmlId {
                document: Some(document),
                id,
            } => write!(f, "the HTML id {id} in {document}"),
            NativeAnchor::XlsxName { name } => write!(f, "the Excel name {name}"),
        }
    }
}

/// A native anchor and the SHA-256 of the UTF-8 text of its part, by rule
/// 11 of `docs/adr/0012-revisions-and-anchors.md`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AnchorHint {
    /// The anchor.
    pub anchor: NativeAnchor,
    /// The SHA-256 of the text of the part, in the revision where the
    /// program read it.
    pub content_sha256: Sha256Digest,
}

impl AnchorHint {
    /// Returns the hint of `anchor` for a part whose text has the SHA-256
    /// `content_sha256`.
    pub fn new(anchor: NativeAnchor, content_sha256: Sha256Digest) -> Self {
        AnchorHint {
            anchor,
            content_sha256,
        }
    }

    /// Writes the hint as one JSON object on one line, with no final
    /// newline.
    ///
    /// The object has the keys `kind`, `value` and `content_sha256`, in
    /// this order. `kind` is `"docx_paragraph"`, `"pptx_shape"`,
    /// `"html_id"` or `"xlsx_name"`. `value` is an object with the fields
    /// of the [`NativeAnchor`] variant, by their Rust names and in their
    /// order. An HTML id has `document` only when it has one.
    /// `content_sha256` holds 64 lowercase hexadecimal digits. The same
    /// hint always gives the same bytes.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        Json::Object(vec![
            ("kind", Json::string(self.anchor.kind())),
            ("value", self.anchor.value_json()),
            (
                "content_sha256",
                Json::String(self.content_sha256.to_string()),
            ),
        ])
        .write(&mut out);
        out
    }
}

/// One addressable part of a revision.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpineEntry {
    /// The positional locator of the part in the revision.
    pub locator: Locator,
    /// The SHA-256 of the UTF-8 text of the part, as `weavon read` prints
    /// it.
    pub content_sha256: Sha256Digest,
    /// The native anchor that the source stores for the part.
    pub anchor: Option<NativeAnchor>,
    /// The index of the node of the part in the scene of the revision.
    pub node_index: Option<usize>,
    /// The bytes of the part in a text source.
    pub byte_span: Option<ByteSpan>,
    /// The path of the archive member that holds the part, for example
    /// `word/document.xml`.
    pub part_path: Option<String>,
    /// The level of the heading, when the part is a heading.
    pub heading_level: Option<u8>,
}

impl SpineEntry {
    /// Returns the part at `locator` whose text has the SHA-256
    /// `content_sha256`, with no anchor and no other data.
    pub fn new(locator: Locator, content_sha256: Sha256Digest) -> Self {
        SpineEntry {
            locator,
            content_sha256,
            anchor: None,
            node_index: None,
            byte_span: None,
            part_path: None,
            heading_level: None,
        }
    }

    /// Sets the native anchor.
    #[must_use]
    pub fn with_anchor(mut self, anchor: NativeAnchor) -> Self {
        self.anchor = Some(anchor);
        self
    }
}

/// Why [`Spine::push`] refused a part.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpineError {
    /// A different part of the spine already has the locator.
    DuplicateLocator {
        /// The locator.
        locator: Locator,
    },
    /// The path of the locator is not the source of the revision.
    OtherSource {
        /// The locator.
        locator: Locator,
        /// The source of the revision of the spine.
        source_id: String,
    },
}

impl fmt::Display for SpineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpineError::DuplicateLocator { locator } => {
                write!(f, "Two parts of the revision have the locator {locator}")
            }
            SpineError::OtherSource { locator, source_id } => write!(
                f,
                "The locator {locator} names a part of a different source than {source_id}"
            ),
        }
    }
}

impl std::error::Error for SpineError {}

/// The revision that a selection names and the revision of the spine, when
/// they differ.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RevisionChange {
    /// The revision of the selection.
    pub expected: Revision,
    /// The revision of the spine.
    pub current: Revision,
}

impl fmt::Display for RevisionChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let describe = |revision: &Revision| {
            let analysis = &revision.analysis;
            let fingerprint = analysis
                .fingerprint
                .map(|fingerprint| format!(" with fingerprint {fingerprint}"))
                .unwrap_or_default();
            format!(
                "SHA-256 {} and analysis {}{fingerprint}",
                revision.digest, analysis.segmentation_version
            )
        };
        write!(
            f,
            "The selection expects {}, and the source has {}.",
            describe(&self.expected),
            describe(&self.current)
        )
    }
}

/// Why [`Spine::resolve`] refused a selection.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResolveError {
    /// The selection names a different source, or it names the revision of
    /// the spine and no part has its locator.
    NotFound {
        /// The locator of the selection.
        locator: Locator,
    },
    /// The selection names a different revision and has no anchor hint, by
    /// rule 8.
    StaleRevision {
        /// The locator of the selection.
        locator: Locator,
        /// The two revisions.
        revisions: RevisionChange,
    },
    /// No part has the anchor of the hint, by rules 13 and 14.
    AnchorMissing {
        /// The locator of the selection.
        locator: Locator,
        /// The anchor of the hint.
        anchor: NativeAnchor,
        /// The two revisions, when the selection names a different revision.
        revisions: Option<RevisionChange>,
    },
    /// Two or more parts have the anchor of the hint, by rule 13.
    AnchorDuplicate {
        /// The locator of the selection.
        locator: Locator,
        /// The anchor of the hint.
        anchor: NativeAnchor,
        /// The locator of each part with the anchor, in the order of the
        /// spine.
        candidates: Vec<Locator>,
        /// The two revisions, when the selection names a different revision.
        revisions: Option<RevisionChange>,
    },
    /// The text of the anchored part has a different SHA-256 than the hint.
    /// Rule 12 refuses a stale selection for this reason, and the spine also
    /// refuses a current selection for it.
    AnchorContentChanged {
        /// The locator of the selection.
        locator: Locator,
        /// The locator of the part with the anchor.
        anchored: Locator,
        /// The SHA-256 of the hint.
        expected_content: Sha256Digest,
        /// The SHA-256 of the text of the part.
        current_content: Sha256Digest,
        /// The two revisions, when the selection names a different revision.
        revisions: Option<RevisionChange>,
    },
    /// The anchor names a different part than the locator, by rule 14.
    AnchorMismatch {
        /// The locator of the selection.
        locator: Locator,
        /// The locator of the part with the anchor.
        anchored: Locator,
    },
    /// The text of the part has a different SHA-256 than the expected
    /// digest of the selection.
    ContentChanged {
        /// The locator of the selection.
        locator: Locator,
        /// The expected digest of the selection.
        expected_content: Sha256Digest,
        /// The SHA-256 of the text of the part.
        current_content: Sha256Digest,
    },
}

impl ResolveError {
    /// Returns the code of the diagnostic. It is `"E_LOCATOR_NOT_FOUND"`
    /// for [`ResolveError::NotFound`] and `"E_ADDRESS_STALE"` for each
    /// other refusal.
    pub fn code(&self) -> &'static str {
        match self {
            ResolveError::NotFound { .. } => "E_LOCATOR_NOT_FOUND",
            _ => "E_ADDRESS_STALE",
        }
    }

    /// Returns the locator of the selection.
    pub fn locator(&self) -> &Locator {
        match self {
            ResolveError::NotFound { locator }
            | ResolveError::StaleRevision { locator, .. }
            | ResolveError::AnchorMissing { locator, .. }
            | ResolveError::AnchorDuplicate { locator, .. }
            | ResolveError::AnchorContentChanged { locator, .. }
            | ResolveError::AnchorMismatch { locator, .. }
            | ResolveError::ContentChanged { locator, .. } => locator,
        }
    }

    fn revisions(&self) -> Option<&RevisionChange> {
        match self {
            ResolveError::StaleRevision { revisions, .. } => Some(revisions),
            ResolveError::AnchorMissing { revisions, .. }
            | ResolveError::AnchorDuplicate { revisions, .. }
            | ResolveError::AnchorContentChanged { revisions, .. } => revisions.as_ref(),
            ResolveError::NotFound { .. }
            | ResolveError::AnchorMismatch { .. }
            | ResolveError::ContentChanged { .. } => None,
        }
    }

    /// Returns the error diagnostic of `docs/adr/0011-errors.md`, with the
    /// locator of the selection as its `loc`.
    ///
    /// The diagnostic of [`ResolveError::AnchorDuplicate`] has one item of
    /// `secondary` with the `loc` of each candidate, in order. The
    /// diagnostic of an anchored part at a different locator has one item
    /// with the `loc` of that part.
    pub fn to_diagnostic_entry(&self) -> DiagnosticEntry {
        let locator = self.locator();
        let entry = Diagnostic::error(self.code(), self.to_string())
            .with_loc(Loc::Locator(locator.clone()));
        match self {
            ResolveError::AnchorDuplicate { candidates, .. } => {
                candidates.iter().fold(entry, |entry, candidate| {
                    entry.with_secondary_loc(
                        Loc::Locator(candidate.clone()),
                        "a part with the same anchor",
                    )
                })
            }
            ResolveError::AnchorContentChanged { anchored, .. }
            | ResolveError::AnchorMismatch { anchored, .. }
                if anchored != locator =>
            {
                entry.with_secondary_loc(Loc::Locator(anchored.clone()), "the anchored part")
            }
            _ => entry,
        }
    }
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(revisions) = self.revisions() {
            write!(f, "The locator {} is stale. {revisions} ", self.locator())?;
        }
        match self {
            ResolveError::NotFound { locator } => {
                write!(f, "No part of the revision has the locator {locator}.")
            }
            ResolveError::StaleRevision { .. } => f.write_str("Read the source again."),
            ResolveError::AnchorMissing { anchor, .. } => write!(f, "No part has {anchor}."),
            ResolveError::AnchorDuplicate {
                anchor, candidates, ..
            } => write!(f, "{} parts have {anchor}.", candidates.len()),
            ResolveError::AnchorContentChanged {
                anchored,
                expected_content,
                current_content,
                ..
            } => write!(
                f,
                "The text of the anchored part {anchored} has SHA-256 {current_content}, and the anchor hint expects {expected_content}."
            ),
            ResolveError::AnchorMismatch { locator, anchored } => write!(
                f,
                "The anchor hint names the part {anchored}, and the selection names {locator}."
            ),
            ResolveError::ContentChanged {
                locator,
                expected_content,
                current_content,
            } => write!(
                f,
                "The text of the part {locator} has SHA-256 {current_content}, and the selection expects {expected_content}."
            ),
        }
    }
}

impl std::error::Error for ResolveError {}

/// The part that a selection names in the revision of a spine.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResolvedSelection<'a> {
    /// The part.
    pub entry: &'a SpineEntry,
    /// The locator of the selection.
    pub original_locator: Locator,
    /// `true` when the selection names a different revision and its anchor
    /// hint found the part, by rule 12.
    pub relocated: bool,
}

impl ResolvedSelection<'_> {
    /// Returns the move from the locator of the selection to the locator of
    /// the part, or `None` when the two are equal.
    pub fn address_move(&self) -> Option<AddressMove> {
        (self.entry.locator != self.original_locator)
            .then(|| AddressMove::new(self.original_locator.clone(), self.entry.locator.clone()))
    }
}

/// The addressable parts of one revision, in the order of the document.
///
/// Each locator names at most one part. An anchor can be on two or more
/// parts, for example after a copy and paste in Word. The spine keeps each
/// of them, and it does not use such an anchor.
#[derive(Debug, Clone)]
pub struct Spine {
    revision: Revision,
    entries: Vec<SpineEntry>,
    by_locator: HashMap<Locator, usize>,
    by_anchor: HashMap<NativeAnchor, Vec<usize>>,
}

impl Spine {
    /// Returns the spine of `revision` with no part.
    pub fn new(revision: Revision) -> Self {
        Spine {
            revision,
            entries: Vec::new(),
            by_locator: HashMap::new(),
            by_anchor: HashMap::new(),
        }
    }

    /// Adds `entry` after the last part.
    ///
    /// # Errors
    ///
    /// A different part already has the locator of `entry`, or the path of
    /// the locator is not the `source_id` of the revision.
    pub fn push(&mut self, entry: SpineEntry) -> Result<(), SpineError> {
        if entry.locator.path() != self.revision.source_id {
            return Err(SpineError::OtherSource {
                locator: entry.locator,
                source_id: self.revision.source_id.clone(),
            });
        }
        if self.by_locator.contains_key(&entry.locator) {
            return Err(SpineError::DuplicateLocator {
                locator: entry.locator,
            });
        }
        let index = self.entries.len();
        self.by_locator.insert(entry.locator.clone(), index);
        if let Some(anchor) = &entry.anchor {
            self.by_anchor
                .entry(anchor.clone())
                .or_default()
                .push(index);
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Returns the revision.
    pub fn revision(&self) -> &Revision {
        &self.revision
    }

    /// Returns the parts, in the order of the document.
    pub fn entries(&self) -> &[SpineEntry] {
        &self.entries
    }

    /// Returns the number of parts.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the spine has no part.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the part at `locator`.
    pub fn get(&self, locator: &Locator) -> Option<&SpineEntry> {
        self.by_locator
            .get(locator)
            .and_then(|&index| self.entries.get(index))
    }

    /// Returns each part with `anchor`, in the order of the document.
    pub fn entries_with_anchor(&self, anchor: &NativeAnchor) -> Vec<&SpineEntry> {
        self.by_anchor
            .get(anchor)
            .into_iter()
            .flatten()
            .filter_map(|&index| self.entries.get(index))
            .collect()
    }

    /// Returns the anchor hint of the part at `locator`, or `None` when the
    /// part has no anchor or a different part has the same anchor.
    pub fn anchor_hint(&self, locator: &Locator) -> Option<AnchorHint> {
        let entry = self.get(locator)?;
        let anchor = entry.anchor.as_ref()?;
        self.only_entry_with(anchor)?;
        Some(AnchorHint::new(anchor.clone(), entry.content_sha256))
    }

    /// Finds the part of `selection` in the revision of the spine, by rules
    /// 7 to 14 of `docs/adr/0012-revisions-and-anchors.md`.
    ///
    /// When the selection names the revision of the spine, the part is the
    /// part at its locator. An anchor hint must then name the same part,
    /// with the same text. When the selection names a different revision,
    /// the locator is stale, and only an anchor hint can find the part. The
    /// anchor must be on exactly one part, and the text of that part must
    /// have the SHA-256 of the hint. When the selection has an expected
    /// digest, the text of the part must also have that SHA-256.
    ///
    /// # Errors
    ///
    /// Each [`ResolveError`] variant names one refusal.
    pub fn resolve(
        &self,
        selection: &Selection,
        hint: Option<&AnchorHint>,
    ) -> Result<ResolvedSelection<'_>, Box<ResolveError>> {
        let locator = &selection.locator;
        let source_id = &self.revision.source_id;
        if selection.revision.source_id != *source_id || locator.path() != source_id {
            return Err(Box::new(ResolveError::NotFound {
                locator: locator.clone(),
            }));
        }
        let resolved = if selection.revision == self.revision {
            self.resolve_current(locator, hint)?
        } else {
            self.resolve_stale(selection, hint)?
        };
        match selection.expected_digest {
            Some(expected) if expected != resolved.entry.content_sha256 => {
                Err(Box::new(ResolveError::ContentChanged {
                    locator: locator.clone(),
                    expected_content: expected,
                    current_content: resolved.entry.content_sha256,
                }))
            }
            _ => Ok(resolved),
        }
    }

    /// Returns a move for each part that has its anchor on no other part in
    /// this spine and in `after`, and a different locator in `after`.
    ///
    /// The moves are in the order of this spine. They are the `moves` of a
    /// [`Receipt`](crate::revision::Receipt) from the revision of this spine
    /// to the revision of `after`.
    pub fn diff_moves(&self, after: &Spine) -> Vec<AddressMove> {
        self.entries
            .iter()
            .filter_map(|entry| {
                let anchor = entry.anchor.as_ref()?;
                self.only_entry_with(anchor)?;
                let moved = after.only_entry_with(anchor)?;
                (moved.locator != entry.locator)
                    .then(|| AddressMove::new(entry.locator.clone(), moved.locator.clone()))
            })
            .collect()
    }

    fn only_entry_with(&self, anchor: &NativeAnchor) -> Option<&SpineEntry> {
        match self.by_anchor.get(anchor)?.as_slice() {
            [index] => self.entries.get(*index),
            _ => None,
        }
    }

    fn resolve_current(
        &self,
        locator: &Locator,
        hint: Option<&AnchorHint>,
    ) -> Result<ResolvedSelection<'_>, Box<ResolveError>> {
        let entry = self.get(locator).ok_or_else(|| {
            Box::new(ResolveError::NotFound {
                locator: locator.clone(),
            })
        })?;
        if let Some(hint) = hint {
            let anchored = self.anchored_entry(locator, hint, None)?;
            if anchored.locator != entry.locator {
                return Err(Box::new(ResolveError::AnchorMismatch {
                    locator: locator.clone(),
                    anchored: anchored.locator.clone(),
                }));
            }
            check_content(locator, anchored, hint, None)?;
        }
        Ok(ResolvedSelection {
            entry,
            original_locator: locator.clone(),
            relocated: false,
        })
    }

    fn resolve_stale(
        &self,
        selection: &Selection,
        hint: Option<&AnchorHint>,
    ) -> Result<ResolvedSelection<'_>, Box<ResolveError>> {
        let locator = &selection.locator;
        let revisions = RevisionChange {
            expected: selection.revision.clone(),
            current: self.revision.clone(),
        };
        let Some(hint) = hint else {
            return Err(Box::new(ResolveError::StaleRevision {
                locator: locator.clone(),
                revisions,
            }));
        };
        let entry = self.anchored_entry(locator, hint, Some(&revisions))?;
        check_content(locator, entry, hint, Some(revisions))?;
        Ok(ResolvedSelection {
            entry,
            original_locator: locator.clone(),
            relocated: true,
        })
    }

    fn anchored_entry(
        &self,
        locator: &Locator,
        hint: &AnchorHint,
        revisions: Option<&RevisionChange>,
    ) -> Result<&SpineEntry, Box<ResolveError>> {
        match self.entries_with_anchor(&hint.anchor).as_slice() {
            [entry] => Ok(entry),
            [] => Err(Box::new(ResolveError::AnchorMissing {
                locator: locator.clone(),
                anchor: hint.anchor.clone(),
                revisions: revisions.cloned(),
            })),
            entries => Err(Box::new(ResolveError::AnchorDuplicate {
                locator: locator.clone(),
                anchor: hint.anchor.clone(),
                candidates: entries.iter().map(|entry| entry.locator.clone()).collect(),
                revisions: revisions.cloned(),
            })),
        }
    }
}

fn check_content(
    locator: &Locator,
    anchored: &SpineEntry,
    hint: &AnchorHint,
    revisions: Option<RevisionChange>,
) -> Result<(), Box<ResolveError>> {
    if anchored.content_sha256 == hint.content_sha256 {
        return Ok(());
    }
    Err(Box::new(ResolveError::AnchorContentChanged {
        locator: locator.clone(),
        anchored: anchored.locator.clone(),
        expected_content: hint.content_sha256,
        current_content: anchored.content_sha256,
        revisions,
    }))
}

#[cfg(test)]
mod tests;

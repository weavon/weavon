//! The two forms of a review manifest.
//!
//! [`EmbeddedCustomXmlManifest`] travels in the exported DOCX.
//! [`LocalSidecarManifest`] stays on the machine of the author. They are two
//! types with no common base, so no code path can put a source locator, a
//! source digest or a raw block digest in the exported file.

use std::collections::BTreeSet;
use std::fmt;
use std::num::NonZeroU32;

use crate::crypto::{HmacTag, ReviewKey, Sha256, Sha256Digest};
use crate::ids::{
    BlockId, FilingProfileId, GitOid, HmacKeyRef, InvalidValue, Locator, ParaId, ReviewId,
    SnapshotPath, WeavonVersion, is_local_path,
};
use crate::normalize::{BlockKind, NormalizedText, SourceFormat, names};

/// The largest `w:id` of a tracked change.
pub(crate) const MAX_REVISION_ID: u32 = 0x7FFF_FFFF;

pub(crate) const REVISION_ID_RANGE: InvalidValue =
    InvalidValue::new("an integer from 0 to 2147483647");

/// The filing destinations that reject a DOCX with a `customXml` part.
const PROFILES_WITHOUT_CUSTOM_XML: [&str; 1] = ["uspto-docx"];

/// The reason why a value is not a valid manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ManifestProblem {
    /// The JSON or the XML has a syntax error.
    Syntax {
        /// The position of the error in bytes.
        offset: usize,
        /// The cause.
        detail: &'static str,
    },
    /// A required field is absent.
    Missing,
    /// The manifest form does not have this field.
    Unknown,
    /// The value is not one that the field accepts.
    Invalid {
        /// The values that the field accepts.
        expected: &'static str,
    },
    /// An embedded text looks like a local file system path.
    LocalPath,
    /// The value occurs two times in a list of unique values.
    Duplicate,
    /// A list that needs one or more items is empty.
    Empty,
}

/// A value that is not a valid manifest, and the place of the problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestError {
    path: String,
    problem: ManifestProblem,
}

impl ManifestError {
    pub(crate) fn new(path: impl Into<String>, problem: ManifestProblem) -> Self {
        ManifestError {
            path: path.into(),
            problem,
        }
    }

    pub(crate) fn invalid(path: impl Into<String>, error: InvalidValue) -> Self {
        let expected = error.expected();
        Self::new(path, ManifestProblem::Invalid { expected })
    }

    /// Returns the place of the problem, for example `$.entries[2].kind`.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the problem.
    pub fn problem(&self) -> &ManifestProblem {
        &self.problem
    }
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.path)?;
        match &self.problem {
            ManifestProblem::Syntax { offset, detail } => {
                write!(f, "The text has {detail} at byte {offset}")
            }
            ManifestProblem::Missing => f.write_str("The field is absent"),
            ManifestProblem::Unknown => f.write_str("This manifest form does not have the field"),
            ManifestProblem::Invalid { expected } => write!(f, "The value must be {expected}"),
            ManifestProblem::LocalPath => f.write_str(
                "The text looks like a local path, and the exported file must not hold one",
            ),
            ManifestProblem::Duplicate => f.write_str("The value occurs two times"),
            ManifestProblem::Empty => f.write_str("The list must have one or more items"),
        }
    }
}

impl std::error::Error for ManifestError {}

pub(crate) fn check_unique<T: Ord>(
    values: impl Iterator<Item = (usize, T)>,
    path: impl Fn(usize) -> String,
) -> Result<(), ManifestError> {
    let mut items: Vec<(T, usize)> = values.map(|(index, value)| (value, index)).collect();
    weavon_base::sort::sort_unstable(&mut items);
    let mut first_dup: Option<usize> = None;
    for pair in items.windows(2) {
        if pair[0].0 == pair[1].0 {
            first_dup = Some(first_dup.map_or(pair[1].1, |best| best.min(pair[1].1)));
        }
    }
    match first_dup {
        Some(index) => Err(ManifestError::new(path(index), ManifestProblem::Duplicate)),
        None => Ok(()),
    }
}

/// Where the embedded manifest is in the package, and which filing
/// destinations get a file without it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomXmlPackaging {
    item: String,
    strip_on_filing_profiles: Vec<FilingProfileId>,
}

impl CustomXmlPackaging {
    /// Returns the packaging as `customXml/itemN.xml` with the number `item`.
    /// The filing destinations that reject `customXml` are in the list.
    pub fn new(item: NonZeroU32) -> Self {
        CustomXmlPackaging {
            item: item.to_string(),
            strip_on_filing_profiles: PROFILES_WITHOUT_CUSTOM_XML
                .iter()
                .filter_map(|profile| profile.parse().ok())
                .collect(),
        }
    }

    pub(crate) fn from_parts(item: String, strip_on_filing_profiles: Vec<FilingProfileId>) -> Self {
        CustomXmlPackaging {
            item,
            strip_on_filing_profiles,
        }
    }

    /// Adds a filing destination that gets a file without the manifest.
    #[must_use]
    pub fn with_filing_profile(mut self, profile: FilingProfileId) -> Self {
        if !self.strip_on_filing_profiles.contains(&profile) {
            self.strip_on_filing_profiles.push(profile);
        }
        self
    }

    /// Returns the number of the `customXml` item.
    pub fn item(&self) -> &str {
        &self.item
    }

    /// Returns the filing destinations that get a file without the manifest.
    pub fn strip_on_filing_profiles(&self) -> &[FilingProfileId] {
        &self.strip_on_filing_profiles
    }

    /// Returns `false` when the export for `destination` must not hold the
    /// manifest.
    pub fn embeds_for(&self, destination: Option<&FilingProfileId>) -> bool {
        destination.is_none_or(|destination| {
            !PROFILES_WITHOUT_CUSTOM_XML.contains(&destination.as_str())
                && !self.strip_on_filing_profiles.contains(destination)
        })
    }
}

/// One block of an [`EmbeddedCustomXmlManifest`].
///
/// A raw digest has a different type, so it does not compile here:
///
/// ```compile_fail,E0308
/// use weavon_review_manifest::{BlockKind, EmbeddedEntry, NormalizedText};
///
/// let digest = NormalizedText::new(BlockKind::Para, "secret").digest();
/// let Ok(block_id) = "blk_0001".parse() else { return };
/// let entry = EmbeddedEntry {
///     block_id,
///     kind: BlockKind::Para,
///     para_id_hint: None,
///     exported_hmac_sha256: Some(digest),
/// };
/// ```
///
/// The entry has no field for a source locator:
///
/// ```compile_fail,E0560
/// use weavon_review_manifest::{BlockKind, EmbeddedEntry};
///
/// let Ok(block_id) = "blk_0001".parse() else { return };
/// let entry = EmbeddedEntry {
///     block_id,
///     kind: BlockKind::Para,
///     para_id_hint: None,
///     exported_hmac_sha256: None,
///     source_locator: "memo.md#b1".parse::<weavon_review_manifest::Locator>().ok(),
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedEntry {
    /// The opaque identifier of the block.
    pub block_id: BlockId,
    /// The kind of the block.
    pub kind: BlockKind,
    /// The `w14:paraId` of the block in the exported file.
    pub para_id_hint: Option<ParaId>,
    /// The keyed tag of the block.
    pub exported_hmac_sha256: Option<HmacTag>,
}

/// The manifest in the exported DOCX. It holds opaque identifiers and keyed
/// tags, and nothing about the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedCustomXmlManifest {
    review_id: ReviewId,
    weavon_version: WeavonVersion,
    packaging: CustomXmlPackaging,
    entries: Vec<EmbeddedEntry>,
}

impl EmbeddedCustomXmlManifest {
    /// Returns the manifest with the given content.
    ///
    /// # Errors
    ///
    /// Returns an error when `entries` is empty, when a block identifier or a
    /// `w14:paraId` occurs two times, or when a text looks like a local path.
    pub fn new(
        review_id: ReviewId,
        weavon_version: WeavonVersion,
        packaging: CustomXmlPackaging,
        entries: Vec<EmbeddedEntry>,
    ) -> Result<Self, ManifestError> {
        if entries.is_empty() {
            return Err(ManifestError::new("$.entries", ManifestProblem::Empty));
        }
        check_unique(
            entries.iter().map(|entry| &entry.block_id).enumerate(),
            |index| format!("$.entries[{index}].block_id"),
        )?;
        check_unique(
            entries
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| Some((index, entry.para_id_hint?))),
            |index| format!("$.entries[{index}].para_id_hint"),
        )?;
        let manifest = EmbeddedCustomXmlManifest {
            review_id,
            weavon_version,
            packaging,
            entries,
        };
        let local_path = manifest.texts().find(|(_, text)| is_local_path(text));
        if let Some((path, _)) = local_path {
            return Err(ManifestError::new(path, ManifestProblem::LocalPath));
        }
        Ok(manifest)
    }

    fn texts(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let profiles = self.packaging.strip_on_filing_profiles.iter();
        let entries = self.entries.iter();
        [
            ("$.review_id", self.review_id.as_str()),
            ("$.weavon_version", self.weavon_version.as_str()),
        ]
        .into_iter()
        .chain(profiles.map(|profile| {
            (
                "$.custom_xml_packaging.strip_on_filing_profiles",
                profile.as_str(),
            )
        }))
        .chain(entries.map(|entry| ("$.entries", entry.block_id.as_str())))
    }

    /// Returns the opaque identifier of the send.
    pub fn review_id(&self) -> &ReviewId {
        &self.review_id
    }

    /// Returns the Weavon version that made the export.
    pub fn weavon_version(&self) -> &WeavonVersion {
        &self.weavon_version
    }

    /// Returns the packaging.
    pub fn packaging(&self) -> &CustomXmlPackaging {
        &self.packaging
    }

    /// Returns the blocks in document order.
    pub fn entries(&self) -> &[EmbeddedEntry] {
        &self.entries
    }
}

names!(
    /// The compatibility mode of an export.
    ManifestCompatMode, "native or pandoc", {
        /// The Weavon mode.
        Native => "native",
        /// The Pandoc mode.
        Pandoc => "pandoc",
    }
);

names!(
    /// How an export treats the tracked changes of the source.
    ManifestTrackChanges, "accept, reject or all", {
        /// The export accepts them.
        Accept => "accept",
        /// The export rejects them.
        Reject => "reject",
        /// The export keeps them.
        All => "all",
    }
);

/// The options of the export. A new export with the same options and the same
/// Weavon version gives the same file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOptions {
    /// The compatibility mode.
    pub compat_mode: ManifestCompatMode,
    /// The treatment of tracked changes.
    pub track_changes: ManifestTrackChanges,
    /// `true` when the export numbers the sections.
    pub number_sections: bool,
    /// `true` when the export has a table of contents.
    pub toc: bool,
    /// The names of the format extensions.
    pub extensions: Vec<String>,
    /// The digest of the reference document.
    pub reference_doc_digest: Option<Sha256Digest>,
    /// The digest of the template.
    pub template_digest: Option<Sha256Digest>,
}

/// Where the author can get the exact source or the exact file of the send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotRef {
    /// A Git object with the source.
    GitObject {
        /// The identifier of the object.
        oid: GitOid,
    },
    /// A local copy of the source.
    LocalSnapshot {
        /// The path of the copy.
        relative_path: SnapshotPath,
    },
    /// A copy of the exported file.
    SentCopy {
        /// The digest of the file.
        exported_docx_digest: Sha256Digest,
    },
}

/// The facts of one send, apart from the blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendRecord {
    /// The opaque identifier of the send.
    pub review_id: ReviewId,
    /// The Weavon version that made the export.
    pub weavon_version: WeavonVersion,
    /// The format of the source.
    pub source_format: SourceFormat,
    /// The digest of the source.
    pub source_digest: Sha256Digest,
    /// The digest of the exported file.
    pub exported_docx_digest: Option<Sha256Digest>,
    /// The options of the export.
    pub export_options: ExportOptions,
    /// Where the source or the file of the send is.
    pub snapshot_ref: Option<SnapshotRef>,
    /// The `w:id` of each tracked change that the export already had.
    pub prior_author_revision_ids: BTreeSet<u32>,
}

/// One block of the exported file, as the DOCX reader gives it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentBlock {
    /// The kind of the block.
    pub kind: BlockKind,
    /// The text of the block, before the normalization.
    pub text: String,
    /// The locator of the block in the exported file.
    pub locator: Locator,
    /// The locator of the block in the source.
    pub source_locator: Option<Locator>,
    /// The `w14:paraId` of the block.
    pub para_id: Option<ParaId>,
}

/// One block of a [`LocalSidecarManifest`]. Its order is its position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarBlock {
    /// The opaque identifier of the block.
    pub block_id: BlockId,
    /// The locator of the block in the exported file.
    pub locator: Locator,
    /// The kind of the block.
    pub kind: BlockKind,
    /// The digest of the normalized text.
    pub exported_digest_sha256: Sha256Digest,
    /// The keyed tag of the normalized text.
    pub exported_hmac_sha256: HmacTag,
    /// The locator of the block in the source.
    pub source_locator: Option<Locator>,
    /// The `w14:paraId` of the block in the exported file.
    pub para_id_hint: Option<ParaId>,
}

/// The manifest on the machine of the author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalSidecarManifest {
    record: SendRecord,
    hmac_key_ref: HmacKeyRef,
    content_tree_digest: Sha256Digest,
    blocks: Vec<SidecarBlock>,
}

impl LocalSidecarManifest {
    /// Returns the manifest of a send. It gives each block an opaque
    /// identifier, a digest and a tag under `key`.
    ///
    /// A `w14:paraId` that two blocks have is not a hint, so the manifest
    /// does not hold it.
    ///
    /// # Errors
    ///
    /// Returns an error for fewer than 1 or more than 99,999,999 blocks.
    /// The schema must also accept each extension and revision number.
    pub fn for_send(
        record: SendRecord,
        blocks: &[SentBlock],
        key: &ReviewKey,
    ) -> Result<Self, ManifestError> {
        let mut all_ids: Vec<ParaId> = blocks.iter().filter_map(|block| block.para_id).collect();
        weavon_base::sort::sort_unstable(&mut all_ids);
        let mut repeated: Vec<ParaId> = all_ids
            .windows(2)
            .filter_map(|pair| (pair[0] == pair[1]).then_some(pair[0]))
            .collect();
        repeated.dedup();
        let mut sidecar_blocks = Vec::with_capacity(blocks.len());
        for (index, block) in blocks.iter().enumerate() {
            let block_id = BlockId::at_index(index)
                .map_err(|error| ManifestError::invalid("$.blocks", error))?;
            let text = NormalizedText::new(block.kind, &block.text);
            sidecar_blocks.push(SidecarBlock {
                exported_digest_sha256: text.digest(),
                exported_hmac_sha256: key.tag(&block_id, &text),
                block_id,
                locator: block.locator.clone(),
                kind: block.kind,
                source_locator: block.source_locator.clone(),
                para_id_hint: block
                    .para_id
                    .filter(|id| repeated.binary_search(id).is_err()),
            });
        }
        let hmac_key_ref = HmacKeyRef::new(record.review_id.clone());
        let content_tree_digest = content_tree_digest(&sidecar_blocks);
        Self::from_parts(record, hmac_key_ref, content_tree_digest, sidecar_blocks)
    }

    pub(crate) fn from_parts(
        record: SendRecord,
        hmac_key_ref: HmacKeyRef,
        content_tree_digest: Sha256Digest,
        blocks: Vec<SidecarBlock>,
    ) -> Result<Self, ManifestError> {
        if hmac_key_ref != HmacKeyRef::new(record.review_id.clone()) {
            return Err(ManifestError::invalid(
                "$.hmac_key_ref",
                InvalidValue::new("the key reference for this review_id"),
            ));
        }
        if blocks.is_empty() {
            return Err(ManifestError::new("$.blocks", ManifestProblem::Empty));
        }
        let extensions = &record.export_options.extensions;
        if let Some(index) = extensions.iter().position(String::is_empty) {
            let path = format!("$.export_options.extensions[{index}]");
            return Err(ManifestError::new(path, ManifestProblem::Empty));
        }
        check_unique(extensions.iter().enumerate(), |index| {
            format!("$.export_options.extensions[{index}]")
        })?;
        if record
            .prior_author_revision_ids
            .last()
            .is_some_and(|id| *id > MAX_REVISION_ID)
        {
            return Err(ManifestError::invalid(
                "$.prior_author_revision_ids",
                REVISION_ID_RANGE,
            ));
        }
        check_unique(
            blocks.iter().map(|block| &block.block_id).enumerate(),
            |index| format!("$.blocks[{index}].block_id"),
        )?;
        check_unique(
            blocks
                .iter()
                .enumerate()
                .filter_map(|(index, block)| Some((index, block.para_id_hint?))),
            |index| format!("$.blocks[{index}].para_id_hint"),
        )?;
        Ok(LocalSidecarManifest {
            record,
            hmac_key_ref,
            content_tree_digest,
            blocks,
        })
    }

    /// Sets the digest of the exported file. The file holds the embedded
    /// manifest, so its digest is known only after both manifests exist.
    #[must_use]
    pub fn with_exported_docx_digest(mut self, digest: Sha256Digest) -> Self {
        self.record.exported_docx_digest = Some(digest);
        self
    }

    /// Returns the manifest for the exported file. It holds the identifier,
    /// the kind, the `w14:paraId` and the tag of each block.
    ///
    /// # Errors
    ///
    /// Returns an error when the Weavon version has a `..`.
    pub fn to_embedded(
        &self,
        packaging: CustomXmlPackaging,
    ) -> Result<EmbeddedCustomXmlManifest, ManifestError> {
        let entries = self
            .blocks
            .iter()
            .map(|block| EmbeddedEntry {
                block_id: block.block_id.clone(),
                kind: block.kind,
                para_id_hint: block.para_id_hint,
                exported_hmac_sha256: Some(block.exported_hmac_sha256),
            })
            .collect();
        EmbeddedCustomXmlManifest::new(
            self.record.review_id.clone(),
            self.record.weavon_version.clone(),
            packaging,
            entries,
        )
    }

    /// Returns the facts of the send.
    pub fn record(&self) -> &SendRecord {
        &self.record
    }

    /// Returns the place of the key.
    pub fn hmac_key_ref(&self) -> &HmacKeyRef {
        &self.hmac_key_ref
    }

    /// Returns the digest of the kinds and the digests of all blocks.
    pub fn content_tree_digest(&self) -> Sha256Digest {
        self.content_tree_digest
    }

    /// Returns `true` when the content tree digest is the one of the blocks.
    pub fn is_intact(&self) -> bool {
        self.content_tree_digest == content_tree_digest(&self.blocks)
    }

    /// Returns the blocks in document order.
    pub fn blocks(&self) -> &[SidecarBlock] {
        &self.blocks
    }
}

fn content_tree_digest(blocks: &[SidecarBlock]) -> Sha256Digest {
    let mut hasher = Sha256::new();
    for block in blocks {
        hasher.update(block.kind.as_str().as_bytes());
        hasher.update(&[0]);
        hasher.update(block.exported_digest_sha256.as_bytes());
    }
    hasher.finalize()
}

/// A manifest of one of the two forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewManifest {
    /// The form in the exported file.
    EmbeddedCustomXml(EmbeddedCustomXmlManifest),
    /// The form on the machine of the author.
    LocalSidecar(Box<LocalSidecarManifest>),
}

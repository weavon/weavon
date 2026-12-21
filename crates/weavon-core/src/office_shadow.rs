//! Content-hashed shadow side table for lossless Office (DOCX and PPTX)
//! round-trip conversions in native mode (ADR 43).
//!
//! Readers populate [`OfficeShadow`] when the context enables shadow capture
//! for a native Office conversion.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use weavon_ast::{Block, Text};

use crate::shared::sha256;

/// The Office document family that produced an [`OfficeShadow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OfficeFamily {
    /// Word OpenXML (`.docx`).
    Docx,
    /// PowerPoint OpenXML (`.pptx`).
    Pptx,
}

/// Content hash identifying a canonical top-level [`Block`] inside a source
/// Office document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockHash(pub [u8; 32]);

/// Raw ZIP archive entries captured from the source Office package.
#[derive(Debug, Clone, Default)]
pub struct SourcePackage {
    /// Map from normalized archive entry path (for example `word/styles.xml`)
    /// to its uncompressed bytes.
    pub entries: BTreeMap<String, Vec<u8>>,
}

impl SourcePackage {
    /// Looks up an uncompressed package entry by path.
    pub fn get(&self, path: &str) -> Option<&[u8]> {
        self.entries.get(path).map(Vec::as_slice)
    }
}

/// Shadow state carried across a native read-to-write Office round trip.
///
/// Unchanged blocks keep their original XML verbatim via [`Self::blocks`], and
/// unchanged package parts (styles, numbering, themes, settings, fonts,
/// headers/footers, customXml, comments, masters, and layouts) are copied from
/// [`Self::package`]. Live Zotero citation JSON payloads are preserved in
/// [`Self::zotero_fields`].
#[derive(Debug, Clone)]
pub struct OfficeShadow {
    /// Source document family (`Docx` or `Pptx`).
    pub family: OfficeFamily,
    /// Uncompressed source ZIP package entries.
    pub package: Arc<SourcePackage>,
    /// Original ZIP bytes for a byte-for-byte round trip.
    pub archive: Option<Arc<[u8]>>,
    /// Canonical block hash -> original top-level XML (`<w:p>`, `<w:tbl>`,
    /// `<p:sp>`, etc.). When multiple identical blocks occur, entries are stored
    /// in document order so each occurrence replays cleanly.
    pub blocks: HashMap<BlockHash, Vec<Arc<str>>>,
    /// Citation key or marker id -> original Zotero field instruction JSON
    /// (`ADDIN ZOTERO_ITEM CSL_CITATION {...}`).
    pub zotero_fields: BTreeMap<Text, Arc<str>>,
    /// Cross-reference bookmark / field payloads keyed by normalized target id.
    pub live_fields: BTreeMap<Text, Arc<str>>,
    /// Layout and speaker notes metadata in source slide order.
    pub slides: Vec<SlideShadow>,
}

/// Captured per-slide shadow data for lossless PPTX round trips.
#[derive(Debug, Clone, Default)]
pub struct SlideShadow {
    /// Slide layout display name (`p:cSld/@name` on the slide layout part).
    pub layout_name: Option<Text>,
    /// Archive path of the layout part (for example `ppt/slideLayouts/slideLayout2.xml`).
    pub layout_path: Option<Text>,
    /// Archive path of the speaker notes part, if present.
    pub notes_path: Option<Text>,
    /// Canonical block hash covering the slide's blocks.
    pub content_hash: Option<BlockHash>,
}

impl OfficeShadow {
    /// Creates an empty shadow for `family` backed by `package`.
    pub fn new(family: OfficeFamily, package: Arc<SourcePackage>) -> Self {
        Self {
            family,
            package,
            archive: None,
            blocks: HashMap::new(),
            zotero_fields: BTreeMap::new(),
            live_fields: BTreeMap::new(),
            slides: Vec::new(),
        }
    }

    /// Keeps `bytes`, the source archive, for a byte-for-byte round trip
    /// when each entry name of the package is relative. A package with
    /// another name gets a new archive, which refuses that name.
    pub fn keep_archive(&mut self, bytes: &[u8]) {
        let relative = self
            .package
            .entries
            .keys()
            .all(|name| crate::is_relative_entry_name(name.as_bytes()));
        self.archive = relative.then(|| Arc::from(bytes));
    }

    /// Records the original XML string for a parsed top-level `block`.
    pub fn record_block(&mut self, block: &Block, xml: impl Into<Arc<str>>) {
        let hash = hash_block(block);
        self.blocks.entry(hash).or_default().push(xml.into());
    }

    /// Computes the canonical hash for a slice of blocks (for example one slide).
    pub fn hash_blocks(blocks: &[Block]) -> BlockHash {
        let mut buf = Vec::with_capacity(blocks.len() * 32);
        for block in blocks {
            buf.extend_from_slice(&hash_block(block).0);
        }
        BlockHash(sha256(&buf))
    }
}

/// Computes a deterministic SHA-256 hash of a [`Block`] using its canonical
/// Pandoc JSON representation so logically identical AST nodes hash identically.
pub fn hash_block(block: &Block) -> BlockHash {
    let encoded = weavon_ast::json::value_to_json(block);
    BlockHash(sha256(encoded.as_bytes()))
}

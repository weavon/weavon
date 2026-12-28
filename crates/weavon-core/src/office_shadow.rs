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
pub struct BlockHash([u8; 32]);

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
/// Unchanged blocks keep their original XML verbatim via [`Self::block_occurrences`], and
/// unchanged package parts (styles, numbering, themes, settings, fonts,
/// headers/footers, customXml, comments, masters, and layouts) are copied from
/// [`Self::package`]. Live Zotero citation JSON payloads are preserved in
/// [`Self::citation`].
#[derive(Debug, Clone)]
pub struct OfficeShadow {
    /// Source document family (`Docx` or `Pptx`).
    family: OfficeFamily,
    /// Uncompressed source ZIP package entries.
    package: Arc<SourcePackage>,
    /// Original ZIP bytes for a byte-for-byte round trip.
    archive: Option<Arc<[u8]>>,
    /// Canonical block hash -> original top-level XML (`<w:p>`, `<w:tbl>`,
    /// `<p:sp>`, etc.). When multiple identical blocks occur, entries are stored
    /// in document order so each occurrence replays cleanly.
    blocks: HashMap<BlockHash, Vec<Arc<str>>>,
    /// Citation key or marker id -> original Zotero field instruction JSON
    /// (`ADDIN ZOTERO_ITEM CSL_CITATION {...}`).
    zotero_fields: BTreeMap<Text, Arc<str>>,
    /// Cross-reference bookmark / field payloads keyed by normalized target id.
    live_fields: BTreeMap<Text, Arc<str>>,
    /// Layout and speaker notes metadata in source slide order.
    slides: Vec<SlideShadow>,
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

    /// Returns the format of the source document.
    pub fn family(&self) -> OfficeFamily {
        self.family
    }

    /// Borrows the shared package so a writer can retain it.
    pub fn package(&self) -> &Arc<SourcePackage> {
        &self.package
    }

    /// Replaces the source parts and discards the original archive.
    pub fn replace_package(&mut self, package: Arc<SourcePackage>) {
        self.package = package;
        self.archive = None;
    }

    /// Borrows the original ZIP bytes if the package still matches them.
    pub fn archive(&self) -> Option<&[u8]> {
        self.archive.as_deref()
    }

    /// Returns matching XML in document order. A marker has an empty slice.
    pub fn block_occurrences(&self, hash: &BlockHash) -> Option<&[Arc<str>]> {
        self.blocks.get(hash).map(Vec::as_slice)
    }

    /// Marks a document or property hash for an unchanged-content check.
    pub fn record_hash(&mut self, hash: BlockHash) {
        self.blocks.entry(hash).or_default();
    }

    /// Removes all occurrences of a block before a merge replaces them.
    pub fn remove_block(&mut self, hash: &BlockHash) {
        self.blocks.remove(hash);
    }

    /// Matches source XML to blocks after a merge rewrites their identifiers.
    pub fn rekey_blocks(&mut self, previous: &[BlockHash], blocks: &[Block]) {
        let mut originals = std::mem::take(&mut self.blocks);
        for group in originals.values_mut() {
            group.reverse();
        }
        for (old, block) in previous.iter().zip(blocks) {
            if let Some(xml) = originals.get_mut(old).and_then(Vec::pop) {
                self.record_block(block, xml);
                if originals.get(old).is_some_and(Vec::is_empty) {
                    originals.remove(old);
                }
            }
        }
        for (hash, mut group) in originals {
            group.reverse();
            self.blocks.entry(hash).or_default().extend(group);
        }
    }

    /// Looks up the original citation instruction by its field key.
    pub fn citation(&self, key: &str) -> Option<&Arc<str>> {
        self.zotero_fields.get(key)
    }

    /// Looks up the original cross-reference instruction by its field key.
    pub fn live_field(&self, key: &str) -> Option<&Arc<str>> {
        self.live_fields.get(key)
    }

    /// Returns the number of recorded citations.
    pub fn citation_count(&self) -> usize {
        self.zotero_fields.len()
    }

    /// Returns the number of recorded cross-references.
    pub fn live_field_count(&self) -> usize {
        self.live_fields.len()
    }

    /// Saves a citation instruction for the field with this key.
    pub fn insert_citation(&mut self, key: Text, instruction: Arc<str>) {
        self.zotero_fields.insert(key, instruction);
    }

    /// Saves a cross-reference instruction for the field with this key.
    pub fn insert_live_field(&mut self, key: Text, instruction: Arc<str>) {
        self.live_fields.insert(key, instruction);
    }

    /// Borrows the slide layouts and notes in source order.
    pub fn slides(&self) -> &[SlideShadow] {
        &self.slides
    }

    /// Appends a slide in source order.
    pub fn push_slide(&mut self, slide: SlideShadow) {
        self.slides.push(slide);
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

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::Inline;

    #[test]
    fn replacing_the_package_invalidates_only_its_own_archive() {
        let mut original = OfficeShadow::new(OfficeFamily::Docx, Arc::default());
        original.keep_archive(b"original");
        let mut changed = original.clone();
        let package = Arc::new(SourcePackage::default());
        changed.replace_package(Arc::clone(&package));
        assert!(Arc::ptr_eq(changed.package(), &package));
        assert_eq!(changed.archive(), None);
        assert_eq!(original.archive(), Some(b"original".as_slice()));
    }

    #[test]
    fn a_merge_keeps_duplicate_xml_in_document_order_and_preserves_markers() {
        let a = Block::Para(vec![Inline::Str("a".into())]);
        let b = Block::Para(vec![Inline::Str("b".into())]);
        let marker = hash_block(&Block::Plain(Vec::new()));
        let mut shadow = OfficeShadow::new(OfficeFamily::Docx, Arc::default());
        shadow.record_hash(marker);
        shadow.record_block(&a, "first");
        shadow.record_block(&b, "middle");
        shadow.record_block(&a, "last");
        shadow.rekey_blocks(
            &[hash_block(&a), hash_block(&b), hash_block(&a)],
            &[b.clone(), b.clone(), b.clone()],
        );
        let xml = shadow.block_occurrences(&hash_block(&b)).unwrap();
        assert_eq!(
            xml.iter().map(AsRef::as_ref).collect::<Vec<&str>>(),
            ["first", "middle", "last"]
        );
        assert_eq!(shadow.block_occurrences(&marker), Some([].as_slice()));
        assert_eq!(shadow.block_occurrences(&hash_block(&a)), None);
    }
}

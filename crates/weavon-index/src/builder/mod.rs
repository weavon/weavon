mod encode;

use std::collections::HashMap;
use std::ops::{Index, IndexMut, Range};
use std::sync::Arc;

use weavon_ast::SortColdFn as _;
use weavon_core::shared::{FastHashMap, sha256};

use crate::analyze::Analyzer;
use crate::document::{BlockKind, Corpus, DocPath, DocumentText, FileStamp, SourceDocument};
use crate::entity::{Entity, extract};
use crate::error::{IndexError, Result};
use crate::fold::fold;
use crate::index::CorpusIndex;
use crate::limits::{IndexConfig, Interrupt, check_limit};
use crate::segment::SegmentMode;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FieldTf {
    title: u32,
    heading: u32,
    body: u32,
}

impl FieldTf {
    pub(crate) fn fields(self) -> [(BlockKind, u32); 3] {
        [
            (BlockKind::Title, self.title),
            (BlockKind::Heading, self.heading),
            (BlockKind::Body, self.body),
        ]
    }
}

impl Index<BlockKind> for FieldTf {
    type Output = u32;

    fn index(&self, kind: BlockKind) -> &u32 {
        match kind {
            BlockKind::Title => &self.title,
            BlockKind::Heading => &self.heading,
            BlockKind::Body => &self.body,
        }
    }
}

impl IndexMut<BlockKind> for FieldTf {
    fn index_mut(&mut self, kind: BlockKind) -> &mut u32 {
        match kind {
            BlockKind::Title => &mut self.title,
            BlockKind::Heading => &mut self.heading,
            BlockKind::Body => &mut self.body,
        }
    }
}

/// What [`IndexBuilder::sync`] did with the documents of a corpus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UpdateStats {
    /// Documents that were not in the index.
    pub added: u32,
    /// Documents whose content changed.
    pub updated: u32,
    /// Documents with the same stamp, or with a new stamp and the same content.
    pub unchanged: u32,
    /// Documents of the index that the corpus no longer lists.
    pub removed: u32,
}

pub(crate) struct StoredBlock {
    pub(crate) kind: BlockKind,
    pub(crate) locator: String,
    pub(crate) text: String,
    pub(crate) source_span: Option<Range<u64>>,
}

pub(crate) struct StoredEntity {
    pub(crate) block: u32,
    pub(crate) entity: Entity,
}

pub(crate) struct AnalyzedDoc {
    pub(crate) stamp: FileStamp,
    pub(crate) content_hash: [u8; 32],
    pub(crate) format: String,
    pub(crate) title: String,
    pub(crate) ids: String,
    pub(crate) blocks: Vec<StoredBlock>,
    pub(crate) terms: Vec<(Arc<str>, FieldTf)>,
    pub(crate) tokens: u32,
    pub(crate) entities: Vec<StoredEntity>,
}

/// The editable form of an index. It holds analyzed documents.
///
/// [`IndexBuilder::encode`] writes the index file, and
/// [`IndexBuilder::build`] opens it. Both give the same bytes for the same
/// documents, whatever order the documents came in.
pub struct IndexBuilder {
    config: IndexConfig,
    analyzer: Analyzer,
    docs: Vec<(DocPath, AnalyzedDoc)>,
    places: HashMap<String, usize>,
    entities: u64,
}

impl IndexBuilder {
    /// Returns a builder with no documents.
    pub fn new(config: IndexConfig) -> Self {
        IndexBuilder::with_docs(config, Vec::new())
    }

    pub(crate) fn with_docs(config: IndexConfig, docs: Vec<(DocPath, AnalyzedDoc)>) -> Self {
        let mut places = HashMap::new();
        for (place, (path, _)) in docs.iter().enumerate() {
            places.insert(path.as_str().to_owned(), place);
        }
        IndexBuilder {
            analyzer: Analyzer::new(&config),
            config,
            entities: docs.iter().map(|(_, doc)| doc.entities.len() as u64).sum(),
            docs,
            places,
        }
    }

    /// Returns the number of documents.
    pub fn len(&self) -> usize {
        self.docs.len()
    }

    /// Returns `true` when the builder has no document.
    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// Adds the document, or replaces the document with the same path.
    ///
    /// # Errors
    ///
    /// [`IndexError::LimitExceeded`] when the document has more text or
    /// blocks than the limits permit, or the index would have too many
    /// documents or entities. [`IndexError::InvalidSourceSpan`] when the
    /// source span of a block ends before it starts.
    pub fn insert(&mut self, document: SourceDocument) -> Result<(), IndexError> {
        self.put(document, &Interrupt::none())?;
        Ok(())
    }

    /// Removes the document `path`. Returns `true` when it was there.
    pub fn remove(&mut self, path: &DocPath) -> bool {
        let Some(place) = self.places.remove(path.as_str()) else {
            return false;
        };
        let (_, doc) = self.docs.swap_remove(place);
        if let Some((moved, _)) = self.docs.get(place) {
            self.places.insert(moved.as_str().to_owned(), place);
        }
        self.entities -= doc.entities.len() as u64;
        true
    }

    /// Makes the documents equal to the documents of `corpus`.
    ///
    /// A document with the stamp of the index stays as it is. A document
    /// with a different stamp is read and hashed. When the SHA-256 is the
    /// same, only its stamp changes. Otherwise the corpus extracts its text
    /// again. Documents that the corpus does not list are removed.
    ///
    /// # Errors
    ///
    /// An error of the corpus, [`IndexError::DuplicatePath`], an error of
    /// [`IndexBuilder::insert`], or the interrupt. The builder can then hold
    /// part of the changes, so drop it or run the sync again.
    pub fn sync(
        &mut self,
        corpus: &mut dyn Corpus,
        interrupt: &Interrupt,
    ) -> Result<UpdateStats, IndexError> {
        interrupt.poll()?;
        let limits = self.config.limits.clone();
        let mut entries = corpus.list()?;
        entries.sort_cold_fn(|a, b| a.path.cmp(&b.path));
        if let Some(pair) = entries.windows(2).find(|pair| pair[0].path == pair[1].path) {
            return Err(IndexError::DuplicatePath(pair[0].path.to_string()));
        }
        check_limit(
            "max_documents",
            entries.len() as u64,
            u64::from(limits.max_documents),
        )?;
        let mut stats = UpdateStats::default();
        let mut gone = Vec::new();
        for (path, _) in &self.docs {
            if entries
                .binary_search_by(|entry| entry.path.cmp(path))
                .is_err()
            {
                gone.push(path.clone());
            }
        }
        for path in &gone {
            self.remove(path);
        }
        stats.removed = gone.len() as u32;
        for entry in entries {
            interrupt.poll()?;
            let place = self
                .places
                .get(entry.path.as_str())
                .copied()
                .filter(|&place| !self.docs[place].1.format.is_empty());
            if place.is_some_and(|place| self.docs[place].1.stamp == entry.stamp) {
                stats.unchanged += 1;
                continue;
            }
            let bytes = corpus.read(&entry.path, limits.max_document_bytes)?;
            check_limit(
                "max_document_bytes",
                bytes.len() as u64,
                limits.max_document_bytes,
            )?;
            let content_hash = sha256(&bytes);
            if let Some((_, doc)) = place.and_then(|place| self.docs.get_mut(place))
                && doc.content_hash == content_hash
            {
                doc.stamp = entry.stamp;
                stats.unchanged += 1;
                continue;
            }
            let text = corpus.extract(&entry.path, &bytes)?;
            let document = SourceDocument {
                path: entry.path,
                stamp: entry.stamp,
                content_hash,
                text,
            };
            if self.put(document, interrupt)? {
                stats.updated += 1;
            } else {
                stats.added += 1;
            }
        }
        Ok(stats)
    }

    /// Writes the index file.
    ///
    /// # Errors
    ///
    /// [`IndexError::LimitExceeded`] when the index has more terms, postings
    /// or entities than the limits permit, or the interrupt.
    pub fn encode(&self, interrupt: &Interrupt) -> Result<Vec<u8>, IndexError> {
        Ok(encode::encode(
            &self.docs,
            &self.analyzer.segmenter_id(),
            &self.config.limits,
            interrupt,
        )?)
    }

    /// Writes the index file and opens it.
    ///
    /// # Errors
    ///
    /// The errors of [`IndexBuilder::encode`].
    pub fn build(&self, interrupt: &Interrupt) -> Result<CorpusIndex, IndexError> {
        CorpusIndex::open(&self.encode(interrupt)?, &self.config, interrupt)
    }

    fn put(&mut self, document: SourceDocument, interrupt: &Interrupt) -> Result<bool> {
        let SourceDocument {
            path,
            stamp,
            content_hash,
            text,
        } = document;
        let place = self.places.get(path.as_str()).copied();
        if place.is_none() {
            check_limit(
                "max_documents",
                self.docs.len() as u64 + 1,
                u64::from(self.config.limits.max_documents),
            )?;
        }
        let replaced = place.map_or(0, |place| self.docs[place].1.entities.len() as u64);
        let others = self.entities - replaced;
        let analyzed = self.analyze(stamp, content_hash, text, others, interrupt)?;
        self.entities = others + analyzed.entities.len() as u64;
        match place {
            Some(place) => self.docs[place].1 = analyzed,
            None => {
                self.places
                    .insert(path.as_str().to_owned(), self.docs.len());
                self.docs.push((path, analyzed));
            }
        }
        Ok(place.is_some())
    }

    fn analyze(
        &self,
        stamp: FileStamp,
        content_hash: [u8; 32],
        text: DocumentText,
        entities_before: u64,
        interrupt: &Interrupt,
    ) -> Result<AnalyzedDoc> {
        let limits = &self.config.limits;
        check_limit("max_text_bytes", text.text_bytes(), limits.max_text_bytes)?;
        check_limit(
            "max_blocks",
            text.blocks.len() as u64,
            u64::from(limits.max_blocks),
        )?;
        if let Some(span) = text
            .blocks
            .iter()
            .filter_map(|block| block.source_span.as_ref())
            .find(|span| span.start > span.end)
        {
            return Err(IndexError::InvalidSourceSpan {
                start: span.start,
                end: span.end,
            }
            .into());
        }
        let mut index: FastHashMap<String, usize> = FastHashMap::default();
        let mut terms: Vec<(Arc<str>, FieldTf)> = Vec::new();
        let mut tokens = 0u64;
        let mut add = |raw: &str, kind: BlockKind| {
            self.analyzer
                .tokens(&fold(raw), SegmentMode::Index, &mut |token, _| {
                    tokens += 1;
                    match index.get(token).copied() {
                        Some(slot) => {
                            if let Some((_, tf)) = terms.get_mut(slot) {
                                tf[kind] += 1;
                            }
                        }
                        None => {
                            let mut tf = FieldTf::default();
                            tf[kind] = 1;
                            let slot = terms.len();
                            index.insert(token.to_owned(), slot);
                            terms.push((Arc::from(token), tf));
                        }
                    }
                });
        };
        add(&text.title, BlockKind::Title);
        for block in &text.blocks {
            interrupt.poll()?;
            add(&block.text, block.kind);
        }
        let tokens = u32::try_from(tokens).map_err(|_| IndexError::LimitExceeded {
            limit: "max_text_bytes",
            value: text.text_bytes(),
            max: limits.max_text_bytes,
        })?;
        terms.sort_cold_fn(|a, b| a.0.cmp(&b.0));
        let max_entities = u64::from(limits.max_entities);
        let mut entities = Vec::new();
        for (index, block) in text.blocks.iter().enumerate() {
            let before = entities_before + entities.len() as u64;
            entities.extend(
                extract(&block.text, before, max_entities, interrupt)?
                    .into_iter()
                    .map(|entity| StoredEntity {
                        block: index as u32,
                        entity,
                    }),
            );
        }
        Ok(AnalyzedDoc {
            stamp,
            content_hash,
            format: text.format,
            title: text.title,
            ids: text.ids,
            blocks: text
                .blocks
                .into_iter()
                .map(|block| StoredBlock {
                    kind: block.kind,
                    locator: block.locator.as_str().to_owned(),
                    text: block.text,
                    source_span: block.source_span,
                })
                .collect(),
            terms,
            tokens,
            entities,
        })
    }
}

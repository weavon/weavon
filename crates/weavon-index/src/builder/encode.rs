use weavon_ast::{SortCold as _, SortColdFn as _};
use weavon_core::shared::FastHashMap;

use super::{AnalyzedDoc, FieldTf};
use crate::codec::bytes::ByteWriter;
use crate::codec::{EntityOrder, frame};
use crate::document::DocPath;
use crate::error::Result;
use crate::limits::{IndexLimits, Interrupt, check_limit};
use crate::segment::SegmenterId;

const TERMS_PER_CHECK: usize = 4096;

pub(super) fn encode(
    docs: &[(DocPath, AnalyzedDoc)],
    segmenter: &SegmenterId,
    limits: &IndexLimits,
    interrupt: &Interrupt,
) -> Result<Vec<u8>> {
    interrupt.poll()?;
    check_limit(
        "max_documents",
        docs.len() as u64,
        u64::from(limits.max_documents),
    )?;
    let mut docs: Vec<&(DocPath, AnalyzedDoc)> = docs.iter().collect();
    docs.sort_cold_fn(|a, b| a.0.cmp(&b.0));
    let block_count: usize = docs.iter().map(|(_, doc)| doc.blocks.len()).sum();
    let mut doc_section = ByteWriter::default();
    let mut block_section = ByteWriter::default();
    let mut text = ByteWriter::default();
    doc_section.u32(docs.len() as u32);
    block_section.u32(u32::try_from(block_count).unwrap_or(u32::MAX));
    let mut total_tokens = 0u64;
    let mut posting_count = 0u64;
    let mut term_index: FastHashMap<&str, usize> = FastHashMap::default();
    let mut terms: Vec<(&str, Vec<(u32, FieldTf)>)> = Vec::new();
    let mut entities: Vec<EntityOrder<'_>> = Vec::new();
    for (id, (path, doc)) in docs.iter().enumerate() {
        interrupt.poll()?;
        let id = id as u32;
        doc_section.str(path.as_str());
        doc_section.raw(&doc.content_hash);
        doc_section.i64(doc.stamp.mtime_secs);
        doc_section.u32(doc.stamp.mtime_nanos);
        doc_section.u64(doc.stamp.size);
        doc_section.str(&doc.format);
        doc_section.str(&doc.title);
        doc_section.str(&doc.ids);
        doc_section.u32(doc.tokens);
        doc_section.u32(doc.blocks.len() as u32);
        total_tokens += u64::from(doc.tokens);
        for block in &doc.blocks {
            block_section.u8(block.kind.code());
            block_section.str(&block.locator);
            match &block.source_span {
                Some(span) => {
                    block_section.u8(1);
                    block_section.u64(span.start);
                    block_section.u64(span.end);
                }
                None => block_section.u8(0),
            }
            block_section.varint(block.text.len() as u64);
            text.raw(block.text.as_bytes());
        }
        for (term, tf) in &doc.terms {
            posting_count += 1;
            match term_index.get(term.as_ref()).copied() {
                Some(slot) => {
                    if let Some((_, list)) = terms.get_mut(slot) {
                        list.push((id, *tf));
                    }
                }
                None => {
                    let slot = terms.len();
                    term_index.insert(term.as_ref(), slot);
                    terms.push((term.as_ref(), vec![(id, *tf)]));
                }
            }
        }
        entities.extend(doc.entities.iter().map(|stored| EntityOrder {
            kind: stored.entity.kind,
            key: &stored.entity.key,
            doc: id,
            block: stored.block,
            start: stored.entity.span.start as u64,
            end: stored.entity.span.end as u64,
            raw: &stored.entity.raw,
        }));
    }
    check_limit("max_terms", terms.len() as u64, u64::from(limits.max_terms))?;
    check_limit("max_postings", posting_count, limits.max_postings)?;
    check_limit(
        "max_entities",
        entities.len() as u64,
        u64::from(limits.max_entities),
    )?;
    terms.sort_cold_fn(|a, b| a.0.cmp(b.0));
    let mut term_section = ByteWriter::default();
    let mut posting_section = ByteWriter::default();
    term_section.u32(terms.len() as u32);
    for (index, (term, list)) in terms.iter().enumerate() {
        if index % TERMS_PER_CHECK == 0 {
            interrupt.poll()?;
        }
        let start = posting_section.bytes.len();
        let mut previous = 0;
        for &(doc, tf) in list {
            posting_section.varint(u64::from(doc - previous));
            previous = doc;
            let mask_at = posting_section.bytes.len();
            posting_section.u8(0);
            for (kind, count) in tf.fields() {
                if count > 0 {
                    posting_section.bytes[mask_at] |= 1 << kind.code();
                    posting_section.varint(u64::from(count));
                }
            }
        }
        term_section.str(term);
        term_section.varint(list.len() as u64);
        term_section.varint((posting_section.bytes.len() - start) as u64);
    }
    entities.sort_cold();
    let mut entity_section = ByteWriter::default();
    entity_section.u32(entities.len() as u32);
    for row in &entities {
        entity_section.u8(row.kind.code());
        entity_section.str(row.key);
        entity_section.str(row.raw);
        entity_section.varint(u64::from(row.doc));
        entity_section.varint(u64::from(row.block));
        entity_section.varint(row.start);
        entity_section.varint(row.end);
    }
    let mut meta = ByteWriter::default();
    meta.str(segmenter.label());
    meta.raw(segmenter.fingerprint());
    meta.u32(limits.max_token_bytes);
    meta.u64(total_tokens);
    meta.u64(posting_count);
    frame(
        [
            meta.bytes,
            doc_section.bytes,
            block_section.bytes,
            text.bytes,
            term_section.bytes,
            posting_section.bytes,
            entity_section.bytes,
        ],
        limits,
    )
}

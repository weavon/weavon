use weavon_ast::{Block, Inline, Pandoc, SortCold as _};
use weavon_core::shared::css_media::{
    AstVisit, HtmlStyleCollector, push_blocks, push_common_block, push_common_inline,
    push_figure_runs, push_inlines, push_table_children,
};
use weavon_core::{
    HtmlStyleEntry, HtmlStyleOrder, fingerprint_block, fingerprint_blocks, has_style_or_template,
};
use weavon_tagsoup::{TokenKind, tokenize};

use super::attribute;
use crate::inline_html;

struct Collector {
    styles: HtmlStyleCollector,
    template_depth: usize,
}

impl Collector {
    #[inline(never)]
    fn scan_html(&mut self, text: &str) {
        let tokens = tokenize(text);
        let mut i = 0usize;
        while let Some(token) = tokens.get(i) {
            match &token.kind {
                TokenKind::Open(name, _) if name.eq_ignore_ascii_case("template") => {
                    self.template_depth += 1;
                }
                TokenKind::Close(name) if name.eq_ignore_ascii_case("template") => {
                    self.template_depth = self.template_depth.saturating_sub(1);
                }
                TokenKind::Open(name, _) if name.eq_ignore_ascii_case("style") => {
                    let start = i + 1;
                    let mut end = start;
                    while let Some(inner) = tokens.get(end) {
                        if matches!(&inner.kind, TokenKind::Close(c) if c.eq_ignore_ascii_case("style"))
                        {
                            break;
                        }
                        end += 1;
                    }
                    let is_css = self.template_depth == 0
                        && attribute(token, "type")
                            .map(str::trim)
                            .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"));
                    if is_css {
                        let media = attribute(token, "media");
                        let mut chunks = tokens[start..end].iter().filter_map(|t| match &t.kind {
                            TokenKind::Text(s) => Some(s.as_str()),
                            _ => None,
                        });
                        self.styles.push_chunks(0, media, 0, &mut chunks);
                    }
                    i = end + 1;
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
    }
}

struct NodeCandidate<'a> {
    addr: usize,
    block_idx: usize,
    exact_hash: u64,
    shape_hash: u64,
    blocks: &'a [Block],
    matched: bool,
}

struct CtrEntry {
    head_idx: usize,
    before_block: usize,
    exact_hash: u64,
    shape_hash: u64,
    used: bool,
}

struct EndnoteSlot<'a> {
    head_idx: usize,
    exact_hash: u64,
    shape_hash: u64,
    remaining_refs: u32,
    inert: bool,
    bound: Option<&'a [Block]>,
}

struct OrderPlan<'a> {
    containers: Vec<(usize, usize)>,
    relocated_notes: Vec<(usize, usize)>,
    endnote_blocks: Vec<(usize, &'a [Block])>,
}

#[cold]
#[inline(never)]
fn sort_addr_pairs(pairs: &mut [(usize, usize)]) {
    pairs.sort_cold_by_key(|&(addr, _)| addr);
}

#[cold]
#[inline(never)]
fn lookup_addr(pairs: &[(usize, usize)], addr: usize) -> Option<usize> {
    let idx = pairs.binary_search_by_key(&addr, |&(key, _)| key).ok()?;
    Some(pairs[idx].1)
}

impl<'a> OrderPlan<'a> {
    #[cold]
    #[inline(never)]
    fn build(doc: &'a Pandoc, head_styles: &[HtmlStyleEntry]) -> Option<Self> {
        let mut ctr_entries: Vec<CtrEntry> = Vec::new();
        let mut note_entries: Vec<EndnoteSlot<'a>> = Vec::new();
        let mut want_figs = false;
        let mut want_tbls = false;
        for (head_idx, entry) in head_styles.iter().enumerate() {
            let ord = entry.order;
            match ord.kind {
                HtmlStyleOrder::FIGURE => {
                    want_figs = true;
                    ctr_entries.push(CtrEntry {
                        head_idx,
                        before_block: entry.before_block,
                        exact_hash: ord.exact_hash,
                        shape_hash: ord.shape_hash,
                        used: false,
                    });
                }
                HtmlStyleOrder::TABLE | HtmlStyleOrder::TABLE_FOOT_FIRST => {
                    want_tbls = true;
                    ctr_entries.push(CtrEntry {
                        head_idx,
                        before_block: entry.before_block,
                        exact_hash: ord.exact_hash,
                        shape_hash: ord.shape_hash,
                        used: false,
                    });
                }
                HtmlStyleOrder::ENDNOTE | HtmlStyleOrder::ENDNOTE_INERT => {
                    note_entries.push(EndnoteSlot {
                        head_idx,
                        exact_hash: ord.exact_hash,
                        shape_hash: ord.shape_hash,
                        remaining_refs: ord.refs,
                        inert: ord.kind == HtmlStyleOrder::ENDNOTE_INERT,
                        bound: None,
                    });
                }
                _ => {}
            }
        }
        if ctr_entries.is_empty() && note_entries.is_empty() {
            return None;
        }
        let want_notes = !note_entries.is_empty();
        let mut ctr_nodes: Vec<NodeCandidate<'a>> = Vec::new();
        let mut note_nodes: Vec<NodeCandidate<'a>> = Vec::new();
        let mut stack: Vec<AstVisit<'a>> = Vec::new();
        for (block_idx, top_block) in doc.blocks.iter().enumerate() {
            stack.push(AstVisit::Block(top_block));
            while let Some(node) = stack.pop() {
                match node {
                    AstVisit::Block(block) => match block {
                        Block::Figure(f) => {
                            if want_figs {
                                let fp = fingerprint_block(block);
                                ctr_nodes.push(NodeCandidate {
                                    addr: std::ptr::from_ref(block) as usize,
                                    block_idx,
                                    exact_hash: fp.exact_hash,
                                    shape_hash: fp.shape_hash,
                                    blocks: &[],
                                    matched: false,
                                });
                            }
                            push_blocks(&mut stack, &f.2);
                            push_blocks(&mut stack, &f.1.long);
                            if let Some(short) = &f.1.short {
                                push_inlines(&mut stack, short);
                            }
                        }
                        Block::Table(t) => {
                            if want_tbls {
                                let fp = fingerprint_block(block);
                                ctr_nodes.push(NodeCandidate {
                                    addr: std::ptr::from_ref(block) as usize,
                                    block_idx,
                                    exact_hash: fp.exact_hash,
                                    shape_hash: fp.shape_hash,
                                    blocks: &[],
                                    matched: false,
                                });
                            }
                            push_table_children(&mut stack, t, false, true);
                        }
                        _ => push_common_block(&mut stack, block, true),
                    },
                    AstVisit::Inline(inline) => match inline {
                        Inline::Note(note_blocks) => {
                            if want_notes {
                                let fp = fingerprint_blocks(note_blocks);
                                note_nodes.push(NodeCandidate {
                                    addr: std::ptr::from_ref(note_blocks) as usize,
                                    block_idx,
                                    exact_hash: fp.exact_hash,
                                    shape_hash: fp.shape_hash,
                                    blocks: note_blocks.as_slice(),
                                    matched: false,
                                });
                            }
                            push_blocks(&mut stack, note_blocks);
                        }
                        _ => push_common_inline(&mut stack, inline),
                    },
                }
            }
        }
        let mut containers: Vec<(usize, usize)> = Vec::with_capacity(ctr_entries.len());
        if !ctr_entries.is_empty() {
            for tier in 0..4u8 {
                for entry in &mut ctr_entries {
                    if entry.used {
                        continue;
                    }
                    let found = ctr_nodes.iter_mut().find(|node| {
                        !node.matched
                            && match tier {
                                0 => {
                                    node.block_idx == entry.before_block
                                        && node.exact_hash == entry.exact_hash
                                }
                                1 => node.exact_hash == entry.exact_hash,
                                2 => {
                                    node.block_idx == entry.before_block
                                        && node.shape_hash == entry.shape_hash
                                }
                                _ => node.shape_hash == entry.shape_hash,
                            }
                    });
                    if let Some(node) = found {
                        entry.used = true;
                        node.matched = true;
                        containers.push((node.addr, entry.head_idx));
                    }
                }
            }
            sort_addr_pairs(&mut containers);
        }
        let mut relocated_notes: Vec<(usize, usize)> = Vec::new();
        for tier in 0..2u8 {
            for node in &mut note_nodes {
                if node.matched {
                    continue;
                }
                let found = note_entries.iter_mut().find(|entry| {
                    entry.remaining_refs > 0
                        && if tier == 0 {
                            entry.exact_hash == node.exact_hash
                        } else {
                            entry.shape_hash == node.shape_hash
                        }
                });
                if let Some(entry) = found {
                    entry.remaining_refs -= 1;
                    entry.bound.get_or_insert(node.blocks);
                    node.matched = true;
                    relocated_notes.push((node.addr, 0));
                }
            }
        }
        sort_addr_pairs(&mut relocated_notes);
        let endnote_blocks = note_entries
            .into_iter()
            .filter_map(|entry| {
                (!entry.inert)
                    .then_some(entry.bound?)
                    .map(|b| (entry.head_idx, b))
            })
            .collect();
        Some(Self {
            containers,
            relocated_notes,
            endnote_blocks,
        })
    }

    fn container_entry<'b>(
        &self,
        block: &Block,
        head_styles: &'b [HtmlStyleEntry],
    ) -> Option<&'b HtmlStyleEntry> {
        if self.containers.is_empty() {
            return None;
        }
        let head_idx = lookup_addr(&self.containers, std::ptr::from_ref(block) as usize)?;
        head_styles.get(head_idx)
    }

    fn is_relocated_note(&self, note_blocks: &Vec<Block>) -> bool {
        !self.relocated_notes.is_empty()
            && lookup_addr(
                &self.relocated_notes,
                std::ptr::from_ref(note_blocks) as usize,
            )
            .is_some()
    }
}

fn visit_raw_html(format: &str, text: &str, collector: &mut Collector) {
    if inline_html::is_html(format) && has_style_or_template(text) {
        collector.scan_html(text);
    }
}

#[inline(never)]
fn walk_blocks<'a>(
    blocks: &'a [Block],
    head_styles: &[HtmlStyleEntry],
    collector: &mut Collector,
    plan: Option<&OrderPlan<'a>>,
) {
    let mut stack: Vec<AstVisit<'a>> = Vec::new();
    push_blocks(&mut stack, blocks);
    while let Some(node) = stack.pop() {
        match node {
            AstVisit::Block(block) => match block {
                Block::RawBlock(raw) => {
                    visit_raw_html(raw.0.0.as_str(), raw.1.as_str(), collector);
                }
                Block::Figure(f) => {
                    if let Some(entry) = plan.and_then(|p| p.container_entry(block, head_styles))
                        && entry.order.kind == HtmlStyleOrder::FIGURE
                        && !entry.css.is_empty()
                    {
                        push_figure_runs(&mut stack, &f.1, &f.2, &entry.css, true);
                    } else {
                        push_blocks(&mut stack, &f.2);
                        push_blocks(&mut stack, &f.1.long);
                        if let Some(short) = &f.1.short {
                            push_inlines(&mut stack, short);
                        }
                    }
                }
                Block::Table(t) => {
                    let foot_first = plan
                        .and_then(|p| p.container_entry(block, head_styles))
                        .is_some_and(|e| e.order.kind == HtmlStyleOrder::TABLE_FOOT_FIRST);
                    push_table_children(&mut stack, t, foot_first, true);
                }
                _ => push_common_block(&mut stack, block, true),
            },
            AstVisit::Inline(inline) => match inline {
                Inline::RawInline(raw) => {
                    visit_raw_html(raw.0.0.as_str(), raw.1.as_str(), collector);
                }
                Inline::Note(note_blocks) => {
                    if !plan.is_some_and(|p| p.is_relocated_note(note_blocks)) {
                        push_blocks(&mut stack, note_blocks);
                    }
                }
                _ => push_common_inline(&mut stack, inline),
            },
        }
    }
}

fn emit_head_entry<'a>(
    head_idx: usize,
    entry: &HtmlStyleEntry,
    head_styles: &[HtmlStyleEntry],
    collector: &mut Collector,
    plan: Option<&OrderPlan<'a>>,
    endnote_cursor: &mut usize,
) {
    match entry.order.kind {
        HtmlStyleOrder::CSS => collector.styles.push_entry(entry, 0),
        HtmlStyleOrder::ENDNOTE => {
            if let Some(plan) = plan {
                while plan
                    .endnote_blocks
                    .get(*endnote_cursor)
                    .is_some_and(|&(idx, _)| idx < head_idx)
                {
                    *endnote_cursor += 1;
                }
                if let Some(&(idx, blocks)) = plan.endnote_blocks.get(*endnote_cursor)
                    && idx == head_idx
                {
                    *endnote_cursor += 1;
                    walk_blocks(blocks, head_styles, collector, Some(plan));
                }
            }
        }
        _ => {}
    }
}

/// Extracts `<style>` elements from HTML raw blocks and raw inlines anywhere
/// in `doc` in document order, ignoring `<template>` descendants and skipped
/// media queries. Returns `(blocks, truncated)` where `truncated` is `true`
/// when applicable CSS exceeded the collection byte limit.
pub fn extract_style_blocks(doc: &Pandoc) -> (Vec<(Option<String>, String)>, bool) {
    extract_document_style_blocks(doc, &[], false)
}

/// Extracts `<style>` elements from `doc` and interleaves side-channel
/// `head_styles` at their recorded top-level block indices, enforcing one
/// shared collection byte budget in true document order.
#[inline(never)]
pub fn extract_document_style_blocks(
    doc: &Pandoc,
    head_styles: &[HtmlStyleEntry],
    head_truncated: bool,
) -> (Vec<(Option<String>, String)>, bool) {
    let mut collector = Collector {
        styles: HtmlStyleCollector::with_truncated(head_truncated),
        template_depth: 0,
    };
    let plan = if head_styles.iter().any(|entry| !entry.order.is_css()) {
        OrderPlan::build(doc, head_styles)
    } else {
        None
    };
    let mut head_idx = 0usize;
    let mut endnote_cursor = 0usize;
    for (block_idx, top_block) in doc.blocks.iter().enumerate() {
        while let Some(entry) = head_styles.get(head_idx)
            && (!entry.order.is_stream() || entry.before_block <= block_idx)
        {
            emit_head_entry(
                head_idx,
                entry,
                head_styles,
                &mut collector,
                plan.as_ref(),
                &mut endnote_cursor,
            );
            head_idx += 1;
        }
        walk_blocks(
            std::slice::from_ref(top_block),
            head_styles,
            &mut collector,
            plan.as_ref(),
        );
    }
    for (offset, entry) in head_styles
        .get(head_idx..)
        .unwrap_or(&[])
        .iter()
        .enumerate()
    {
        emit_head_entry(
            head_idx + offset,
            entry,
            head_styles,
            &mut collector,
            plan.as_ref(),
            &mut endnote_cursor,
        );
    }
    let (entries, truncated) = collector.styles.finish();
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        if !entry.css.is_empty() {
            out.push((entry.media.map(String::from), String::from(entry.css)));
        }
    }
    (out, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::{Attr, Caption, Cell, Format, Row, Table, TableBody, Text};

    fn style_block(css: &str) -> Block {
        Block::RawBlock(Box::new((
            Format(Text::new("html")),
            Text::new(format!("<style>{css}</style>")),
        )))
    }

    fn style_inline(css: &str) -> Inline {
        Inline::RawInline(Box::new((
            Format(Text::new("html")),
            Text::new(format!("<style>{css}</style>")),
        )))
    }

    fn raw_inline(html: &str) -> Inline {
        Inline::RawInline(Box::new((Format(Text::new("html")), Text::new(html))))
    }

    fn joined_css(doc: &Pandoc) -> String {
        extract_style_blocks(doc)
            .0
            .into_iter()
            .map(|(_, css)| css)
            .collect()
    }

    #[test]
    fn definition_list_and_notes_visit_in_document_order() {
        let defs = Pandoc {
            blocks: vec![Block::DefinitionList(vec![
                (vec![style_inline("a")], vec![vec![style_block("b")]]),
                (vec![style_inline("c")], vec![vec![style_block("d")]]),
            ])],
            ..Default::default()
        };
        assert_eq!(joined_css(&defs), "abcd");

        let notes = Pandoc {
            blocks: vec![Block::Para(vec![
                style_inline("a"),
                Inline::Note(vec![style_block("b")]),
                style_inline("c"),
                Inline::Note(vec![style_block("d")]),
                style_inline("e"),
            ])],
            ..Default::default()
        };
        assert_eq!(joined_css(&notes), "abcde");

        let template_after_note = Pandoc {
            blocks: vec![Block::Para(vec![
                Inline::Note(vec![style_block("keep")]),
                raw_inline("<template>"),
                style_inline("skip"),
                raw_inline("</template>"),
            ])],
            ..Default::default()
        };
        assert_eq!(joined_css(&template_after_note), "keep");
    }

    #[test]
    fn figure_and_table_visit_short_caption_before_long_caption() {
        let table = Table {
            caption: Caption {
                short: Some(vec![style_inline("S")]),
                long: vec![style_block("L")],
            },
            bodies: vec![TableBody {
                body: vec![Row {
                    cells: vec![Cell {
                        content: vec![style_block("B")],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let figure = Block::Figure(Box::new((
            Attr::default(),
            Caption {
                short: Some(vec![style_inline("s")]),
                long: vec![style_block("l")],
            },
            vec![style_block("b")],
        )));
        let doc = Pandoc {
            blocks: vec![Block::Table(Box::new(table)), figure],
            ..Default::default()
        };
        assert_eq!(joined_css(&doc), "SLBslb");
    }

    #[test]
    fn deeply_nested_blocks_and_inlines_do_not_overflow_stack() {
        let mut inline = style_inline("deep");
        for _ in 0..20_000 {
            inline = Inline::Emph(vec![inline]);
        }
        let mut block = Block::Para(vec![inline]);
        for _ in 0..20_000 {
            block = Block::BlockQuote(vec![block]);
        }
        let doc = Pandoc {
            blocks: vec![block],
            ..Default::default()
        };
        let got = joined_css(&doc);
        let entry = HtmlStyleEntry::order(
            0,
            HtmlStyleOrder {
                exact_hash: 1,
                shape_hash: 2,
                refs: 1,
                kind: HtmlStyleOrder::ENDNOTE,
            },
            Text::default(),
        );
        let (with_plan, truncated) = extract_document_style_blocks(&doc, &[entry], false);
        let fp = fingerprint_blocks(&doc.blocks);
        std::mem::forget(doc);
        assert_eq!(got, "deep");
        assert_eq!(with_plan, vec![(None, "deep".to_owned())]);
        assert!(!truncated);
        assert!(fp.has_style_or_template);
    }
}

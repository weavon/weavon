use weavon_ast::{Attr, Block, Inline, Row};
use weavon_core::Text;

#[cfg(not(target_arch = "wasm32"))]
use super::SliceCounts;
use super::{COUNT_MAX_DEPTH, Html, is_section_key};

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn count_slice_state(writer: &Html<'_>, blocks: &[Block]) -> SliceCounts {
    let mut counter = Counter {
        writer: Some(writer),
        notes: 0,
        code_blocks: 0,
        taken_note_ids: Vec::new(),
        native: writer.native,
        in_note: false,
        collect_counts: true,
    };
    let ok = counter.blocks(blocks, 0);
    SliceCounts {
        notes: counter.notes,
        code_blocks: counter.code_blocks,
        taken_note_ids: counter.taken_note_ids,
        ok,
    }
}

pub(crate) fn collect_footnote_like_ids(blocks: &[Block]) -> Vec<Text> {
    let mut counter = Counter {
        writer: None,
        notes: 0,
        code_blocks: 0,
        taken_note_ids: Vec::new(),
        native: true,
        in_note: false,
        collect_counts: false,
    };
    let _ = counter.blocks(blocks, 0);
    counter.taken_note_ids
}

struct Counter<'a> {
    writer: Option<&'a Html<'a>>,
    notes: usize,
    code_blocks: usize,
    taken_note_ids: Vec<Text>,
    native: bool,
    in_note: bool,
    collect_counts: bool,
}

impl Counter<'_> {
    #[inline(never)]
    fn take_id(&mut self, attr: &Attr) {
        if self.native && attr.id.starts_with("footnotes") {
            self.taken_note_ids.push(attr.id.clone());
        }
    }

    #[inline(never)]
    fn ids_only_inlines(&mut self, inlines: &[Inline], depth: usize) {
        if !self.native || inlines.is_empty() {
            return;
        }
        let prev = self.collect_counts;
        self.collect_counts = false;
        let _ = self.inlines(inlines, depth);
        self.collect_counts = prev;
    }

    #[inline(never)]
    fn rows(&mut self, rows: &[Row], depth: usize) -> bool {
        for row in rows {
            for cell in &row.cells {
                if !self.blocks(&cell.content, depth) {
                    return false;
                }
            }
        }
        true
    }

    #[inline(never)]
    fn block_lists(&mut self, lists: &[Vec<Block>], depth: usize) -> bool {
        for item in lists {
            if !self.blocks(item, depth) {
                return false;
            }
        }
        true
    }

    #[inline(never)]
    #[cfg_attr(weavon_dist, optimize(speed))]
    fn blocks(&mut self, blocks: &[Block], depth: usize) -> bool {
        if self.collect_counts && depth >= COUNT_MAX_DEPTH {
            return false;
        }
        let next = depth + 1;
        for block in blocks {
            let ok = match block {
                Block::Para(xs) | Block::Plain(xs) => {
                    if self.collect_counts && self.writer.is_some_and(|w| !w.block_present(block)) {
                        self.ids_only_inlines(xs, next);
                        true
                    } else {
                        self.inlines(xs, next)
                    }
                }
                Block::Header(b) => {
                    let attributes = &b.1.attributes;
                    if self.collect_counts
                        && attributes
                            .iter()
                            .any(|(key, value)| is_section_key(key, value))
                    {
                        return false;
                    }
                    self.take_id(&b.1);
                    self.inlines(&b.2, next)
                }
                Block::LineBlock(lines) => {
                    let mut ok = true;
                    for line in lines {
                        if !self.inlines(line, next) {
                            ok = false;
                            break;
                        }
                    }
                    ok
                }
                Block::CodeBlock(b) => {
                    self.take_id(&b.0);
                    if self.collect_counts && b.0.id.is_empty() {
                        self.code_blocks += 1;
                    }
                    true
                }
                Block::RawBlock(_) | Block::HorizontalRule => true,
                Block::BlockQuote(bs) => self.blocks(bs, next),
                Block::Div(b) => {
                    self.take_id(&b.0);
                    self.blocks(&b.1, next)
                }
                Block::BulletList(items) => self.block_lists(items, next),
                Block::OrderedList(b) => self.block_lists(&b.1, next),
                Block::DefinitionList(items) => {
                    let mut ok = true;
                    for (term, defs) in items {
                        if !self.inlines(term, next) || !self.block_lists(defs, next) {
                            ok = false;
                            break;
                        }
                    }
                    ok
                }
                Block::Figure(b) => {
                    self.take_id(&b.0);
                    if let Some(short) = b.1.short.as_deref() {
                        self.ids_only_inlines(short, next);
                    }
                    self.blocks(&b.2, next) && self.blocks(&b.1.long, next)
                }
                Block::Table(table) => {
                    self.take_id(&table.attr);
                    if let Some(short) = table.caption.short.as_deref() {
                        self.ids_only_inlines(short, next);
                    }
                    let mut ok =
                        self.blocks(&table.caption.long, next) && self.rows(&table.head.rows, next);
                    if ok {
                        for body in &table.bodies {
                            if !self.rows(&body.head, next) || !self.rows(&body.body, next) {
                                ok = false;
                                break;
                            }
                        }
                    }
                    ok && self.rows(&table.foot.rows, next)
                }
            };
            if !ok {
                return false;
            }
        }
        true
    }

    #[inline(never)]
    #[cfg_attr(weavon_dist, optimize(speed))]
    fn inlines(&mut self, inlines: &[Inline], depth: usize) -> bool {
        if self.collect_counts && depth >= COUNT_MAX_DEPTH {
            return false;
        }
        let next = depth + 1;
        for inline in inlines {
            let ok = match inline {
                Inline::Note(bs) => {
                    if self.collect_counts && !self.in_note {
                        self.notes += 1;
                    }
                    let prev = self.in_note;
                    self.in_note = true;
                    let ok = self.blocks(bs, next);
                    self.in_note = prev;
                    ok
                }
                Inline::Emph(xs)
                | Inline::Underline(xs)
                | Inline::Strong(xs)
                | Inline::Strikeout(xs)
                | Inline::Superscript(xs)
                | Inline::Subscript(xs)
                | Inline::SmallCaps(xs)
                | Inline::Quoted(_, xs) => self.inlines(xs, next),
                Inline::Span(b) => {
                    self.take_id(&b.0);
                    self.inlines(&b.1, next)
                }
                Inline::Cite(b) => {
                    if self.native {
                        for citation in &b.0 {
                            self.ids_only_inlines(&citation.prefix, next);
                            self.ids_only_inlines(&citation.suffix, next);
                        }
                    }
                    self.inlines(&b.1, next)
                }
                Inline::Link(b) => {
                    self.take_id(&b.0);
                    self.inlines(&b.1, next)
                }
                Inline::Image(b) => {
                    self.take_id(&b.0);
                    self.ids_only_inlines(&b.1, next);
                    true
                }
                Inline::Code(b) => {
                    self.take_id(&b.0);
                    true
                }
                Inline::Str(_)
                | Inline::Space
                | Inline::SoftBreak
                | Inline::LineBreak
                | Inline::Math(..)
                | Inline::RawInline(..) => true,
            };
            if !ok {
                return false;
            }
        }
        true
    }
}

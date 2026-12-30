use weavon_ast::{Attr, Block, Inline, Table};
use weavon_core::Text;

use super::{COUNT_MAX_DEPTH, Html, SliceCounts};

pub(super) fn count_slice_state(writer: &Html<'_>, blocks: &[Block]) -> SliceCounts {
    let mut notes = 0usize;
    let mut code_blocks = 0usize;
    let mut taken_note_ids = Vec::new();
    let ok = count_blocks(
        writer,
        blocks,
        false,
        0,
        &mut notes,
        &mut code_blocks,
        writer.native.then_some(&mut taken_note_ids),
    );
    SliceCounts {
        notes,
        code_blocks,
        taken_note_ids,
        ok,
    }
}

fn take_footnote_id(attr: &Attr, taken: &mut Option<&mut Vec<Text>>) {
    if let Some(ids) = taken.as_deref_mut()
        && attr.id.starts_with("footnotes")
    {
        ids.push(attr.id.clone());
    }
}

fn collect_footnote_ids_inlines(inlines: &[Inline], ids: &mut Vec<Text>) {
    struct Taken<'a>(&'a mut Vec<Text>);
    impl weavon_ast::walk::Visitor for Taken<'_> {
        fn block(&mut self, block: &Block) {
            let attr = match block {
                Block::CodeBlock(b) => &b.0,
                Block::Header(b) => &b.1,
                Block::Table(table) => &table.attr,
                Block::Figure(b) => &b.0,
                Block::Div(b) => &b.0,
                _ => return,
            };
            if attr.id.starts_with("footnotes") {
                self.0.push(attr.id.clone());
            }
        }
        fn inline(&mut self, inline: &Inline) {
            let attr = match inline {
                Inline::Code(b) => &b.0,
                Inline::Link(b) | Inline::Image(b) => &b.0,
                Inline::Span(b) => &b.0,
                _ => return,
            };
            if attr.id.starts_with("footnotes") {
                self.0.push(attr.id.clone());
            }
        }
    }
    let mut visitor = Taken(ids);
    for inline in inlines {
        weavon_ast::walk::query(inline, &mut visitor);
    }
}

fn count_table(
    writer: &Html<'_>,
    table: &Table,
    in_note: bool,
    depth: usize,
    notes: &mut usize,
    code_blocks: &mut usize,
    mut taken: Option<&mut Vec<Text>>,
) -> bool {
    take_footnote_id(&table.attr, &mut taken);
    if let (Some(short), Some(ids)) = (table.caption.short.as_deref(), taken.as_deref_mut()) {
        collect_footnote_ids_inlines(short, ids);
    }
    if !count_blocks(
        writer,
        &table.caption.long,
        in_note,
        depth + 1,
        notes,
        code_blocks,
        taken.as_deref_mut(),
    ) {
        return false;
    }
    let all_rows = table
        .head
        .rows
        .iter()
        .chain(
            table
                .bodies
                .iter()
                .flat_map(|body| body.head.iter().chain(&body.body)),
        )
        .chain(&table.foot.rows);
    for row in all_rows {
        for cell in &row.cells {
            if !count_blocks(
                writer,
                &cell.content,
                in_note,
                depth + 1,
                notes,
                code_blocks,
                taken.as_deref_mut(),
            ) {
                return false;
            }
        }
    }
    true
}

fn count_blocks(
    writer: &Html<'_>,
    blocks: &[Block],
    in_note: bool,
    depth: usize,
    notes: &mut usize,
    code_blocks: &mut usize,
    mut taken: Option<&mut Vec<Text>>,
) -> bool {
    if depth >= COUNT_MAX_DEPTH {
        return false;
    }
    for block in blocks {
        let next = depth + 1;
        let ok = match block {
            Block::Para(xs) | Block::Plain(xs) => {
                if writer.block_present(block) {
                    count_inlines(
                        writer,
                        xs,
                        in_note,
                        next,
                        notes,
                        code_blocks,
                        taken.as_deref_mut(),
                    )
                } else {
                    if let Some(ids) = taken.as_deref_mut() {
                        collect_footnote_ids_inlines(xs, ids);
                    }
                    true
                }
            }
            Block::Header(b) => {
                take_footnote_id(&b.1, &mut taken);
                count_inlines(
                    writer,
                    &b.2,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }
            Block::LineBlock(lines) => lines.iter().all(|line| {
                count_inlines(
                    writer,
                    line,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }),
            Block::CodeBlock(b) => {
                take_footnote_id(&b.0, &mut taken);
                *code_blocks += usize::from(b.0.id.is_empty());
                true
            }
            Block::RawBlock(_) | Block::HorizontalRule => true,
            Block::BlockQuote(bs) => count_blocks(
                writer,
                bs,
                in_note,
                next,
                notes,
                code_blocks,
                taken.as_deref_mut(),
            ),
            Block::Div(b) => {
                take_footnote_id(&b.0, &mut taken);
                count_blocks(
                    writer,
                    &b.1,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }
            Block::BulletList(items) => items.iter().all(|item| {
                count_blocks(
                    writer,
                    item,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }),
            Block::OrderedList(b) => b.1.iter().all(|item| {
                count_blocks(
                    writer,
                    item,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }),
            Block::DefinitionList(items) => items.iter().all(|(term, defs)| {
                count_inlines(
                    writer,
                    term,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                ) && defs.iter().all(|def| {
                    count_blocks(
                        writer,
                        def,
                        in_note,
                        next,
                        notes,
                        code_blocks,
                        taken.as_deref_mut(),
                    )
                })
            }),
            Block::Figure(b) => {
                take_footnote_id(&b.0, &mut taken);
                if let (Some(short), Some(ids)) = (b.1.short.as_deref(), taken.as_deref_mut()) {
                    collect_footnote_ids_inlines(short, ids);
                }
                count_blocks(
                    writer,
                    &b.2,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                ) && count_blocks(
                    writer,
                    &b.1.long,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }
            Block::Table(table) => count_table(
                writer,
                table,
                in_note,
                depth,
                notes,
                code_blocks,
                taken.as_deref_mut(),
            ),
        };
        if !ok {
            return false;
        }
    }
    true
}

fn count_inlines(
    writer: &Html<'_>,
    inlines: &[Inline],
    in_note: bool,
    depth: usize,
    notes: &mut usize,
    code_blocks: &mut usize,
    mut taken: Option<&mut Vec<Text>>,
) -> bool {
    if depth >= COUNT_MAX_DEPTH {
        return false;
    }
    for inline in inlines {
        let next = depth + 1;
        let ok = match inline {
            Inline::Note(bs) => {
                if !in_note {
                    *notes += 1;
                }
                count_blocks(
                    writer,
                    bs,
                    true,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }
            Inline::Emph(xs)
            | Inline::Underline(xs)
            | Inline::Strong(xs)
            | Inline::Strikeout(xs)
            | Inline::Superscript(xs)
            | Inline::Subscript(xs)
            | Inline::SmallCaps(xs)
            | Inline::Quoted(_, xs) => count_inlines(
                writer,
                xs,
                in_note,
                next,
                notes,
                code_blocks,
                taken.as_deref_mut(),
            ),
            Inline::Span(b) => {
                take_footnote_id(&b.0, &mut taken);
                count_inlines(
                    writer,
                    &b.1,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }
            Inline::Cite(b) => {
                if let Some(ids) = taken.as_deref_mut() {
                    for citation in &b.0 {
                        collect_footnote_ids_inlines(&citation.prefix, ids);
                        collect_footnote_ids_inlines(&citation.suffix, ids);
                    }
                }
                count_inlines(
                    writer,
                    &b.1,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }
            Inline::Link(b) => {
                take_footnote_id(&b.0, &mut taken);
                count_inlines(
                    writer,
                    &b.1,
                    in_note,
                    next,
                    notes,
                    code_blocks,
                    taken.as_deref_mut(),
                )
            }
            Inline::Image(b) => {
                take_footnote_id(&b.0, &mut taken);
                if let Some(ids) = taken.as_deref_mut() {
                    collect_footnote_ids_inlines(&b.1, ids);
                }
                true
            }
            Inline::Code(b) => {
                take_footnote_id(&b.0, &mut taken);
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

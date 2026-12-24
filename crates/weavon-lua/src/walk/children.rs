//! The walk into the children of one node of the tree.

use super::*;

pub(super) type WalkInlinesFn<'a> =
    &'a mut dyn FnMut(&[SInline], usize) -> Peek<Option<Vec<SInline>>>;

pub(super) type WalkBlocksFn<'a> = &'a mut dyn FnMut(&[SBlock], usize) -> Peek<Option<Vec<SBlock>>>;

fn walk_citation(
    cx: &Cx,
    citation: &SCitation,
    level: usize,
    walk_inlines: WalkInlinesFn<'_>,
) -> Peek<Option<SCitation>> {
    let data = citation.data();
    let new_prefix = walk_inlines(&data.prefix, level)?;
    let new_suffix = walk_inlines(&data.suffix, level)?;
    if new_prefix.is_none() && new_suffix.is_none() {
        return Ok(None);
    }
    Ok(Some(SCitation::new(
        cx,
        SCitationData {
            id: data.id.clone(),
            prefix: new_prefix.unwrap_or_else(|| data.prefix.clone()),
            suffix: new_suffix.unwrap_or_else(|| data.suffix.clone()),
            mode: data.mode,
            note_num: data.note_num,
            hash: data.hash,
        },
    )?))
}

fn walk_caption(
    cx: &Cx,
    caption: &SCaption,
    level: usize,
    walk_inlines: WalkInlinesFn<'_>,
    walk_blocks: WalkBlocksFn<'_>,
) -> Peek<Option<SCaption>> {
    let data = caption.data();
    let new_short = match &data.short {
        Some(short) => walk_inlines(short, level)?,
        None => None,
    };
    let new_long = walk_blocks(&data.long, level)?;
    if new_short.is_none() && new_long.is_none() {
        return Ok(None);
    }
    Ok(Some(SCaption::new(
        cx,
        SCaptionData {
            short: match new_short {
                Some(s) => Some(s),
                None => data.short.clone(),
            },
            long: new_long.unwrap_or_else(|| data.long.clone()),
        },
    )?))
}

pub(super) fn walk_cell(
    cx: &Cx,
    cell: &SCell,
    level: usize,
    walk_blocks: WalkBlocksFn<'_>,
) -> Peek<Option<SCell>> {
    let data = cell.data();
    let Some(new_content) = walk_blocks(&data.content, level)? else {
        return Ok(None);
    };
    Ok(Some(SCell::new(
        cx,
        SCellData {
            attr: data.attr.clone(),
            align: data.align,
            row_span: data.row_span,
            col_span: data.col_span,
            content: new_content,
        },
    )?))
}

pub(super) fn walk_row(
    cx: &Cx,
    row: &SRow,
    level: usize,
    walk_blocks: WalkBlocksFn<'_>,
) -> Peek<Option<SRow>> {
    let data = row.data();
    let Some(new_cells) = walk_vec(&data.cells, |cell| walk_cell(cx, cell, level, walk_blocks))?
    else {
        return Ok(None);
    };
    Ok(Some(SRow::new(
        cx,
        SRowData {
            attr: data.attr.clone(),
            cells: new_cells,
        },
    )?))
}

fn walk_table_section(
    cx: &Cx,
    section: &STableSection,
    level: usize,
    walk_blocks: WalkBlocksFn<'_>,
) -> Peek<Option<STableSection>> {
    let data = section.data();
    let Some(new_rows) = walk_vec(&data.rows, |row| walk_row(cx, row, level, walk_blocks))? else {
        return Ok(None);
    };
    Ok(Some(STableSection::new(
        cx,
        STableSectionData {
            attr: data.attr.clone(),
            rows: new_rows,
        },
    )?))
}

fn walk_table_body(
    cx: &Cx,
    body: &STableBody,
    level: usize,
    walk_blocks: WalkBlocksFn<'_>,
) -> Peek<Option<STableBody>> {
    let data = body.data();
    let new_head = walk_vec(&data.head, |row| walk_row(cx, row, level, walk_blocks))?;
    let new_body = walk_vec(&data.body, |row| walk_row(cx, row, level, walk_blocks))?;
    if new_head.is_none() && new_body.is_none() {
        return Ok(None);
    }
    Ok(Some(STableBody::new(
        cx,
        STableBodyData {
            attr: data.attr.clone(),
            row_head_columns: data.row_head_columns,
            head: new_head.unwrap_or_else(|| data.head.clone()),
            body: new_body.unwrap_or_else(|| data.body.clone()),
        },
    )?))
}

pub(super) fn walk_inline_children(
    cx: &Cx,
    inline: &SInline,
    child_level: usize,
    walk_inlines: WalkInlinesFn<'_>,
    walk_blocks: WalkBlocksFn<'_>,
) -> Peek<Option<SInline>> {
    let kind = match inline.data() {
        SInlineKind::Emph(c) => walk_inlines(c, child_level)?.map(SInlineKind::Emph),
        SInlineKind::Underline(c) => walk_inlines(c, child_level)?.map(SInlineKind::Underline),
        SInlineKind::Strong(c) => walk_inlines(c, child_level)?.map(SInlineKind::Strong),
        SInlineKind::Strikeout(c) => walk_inlines(c, child_level)?.map(SInlineKind::Strikeout),
        SInlineKind::Superscript(c) => walk_inlines(c, child_level)?.map(SInlineKind::Superscript),
        SInlineKind::Subscript(c) => walk_inlines(c, child_level)?.map(SInlineKind::Subscript),
        SInlineKind::SmallCaps(c) => walk_inlines(c, child_level)?.map(SInlineKind::SmallCaps),
        SInlineKind::Quoted(q, c) => {
            walk_inlines(c, child_level)?.map(|c| SInlineKind::Quoted(*q, c))
        }
        SInlineKind::Link(a, c, t) => {
            walk_inlines(c, child_level)?.map(|c| SInlineKind::Link(a.clone(), c, t.clone()))
        }
        SInlineKind::Image(a, c, t) => {
            walk_inlines(c, child_level)?.map(|c| SInlineKind::Image(a.clone(), c, t.clone()))
        }
        SInlineKind::Span(a, c) => {
            walk_inlines(c, child_level)?.map(|c| SInlineKind::Span(a.clone(), c))
        }
        SInlineKind::Cite(citations, content) => {
            let new_cits = walk_vec(citations, |cit| {
                walk_citation(cx, cit, child_level, walk_inlines)
            })?;
            let new_content = walk_inlines(content, child_level)?;
            if new_cits.is_none() && new_content.is_none() {
                None
            } else {
                Some(SInlineKind::Cite(
                    new_cits.unwrap_or_else(|| citations.clone()),
                    new_content.unwrap_or_else(|| content.clone()),
                ))
            }
        }
        SInlineKind::Note(blocks) => walk_blocks(blocks, child_level)?.map(SInlineKind::Note),
        SInlineKind::Str(_)
        | SInlineKind::Code(..)
        | SInlineKind::Space
        | SInlineKind::SoftBreak
        | SInlineKind::LineBreak
        | SInlineKind::Math(..)
        | SInlineKind::RawInline(..) => None,
    };
    match kind {
        Some(kind) => Ok(Some(SInline::new(cx, kind)?)),
        None => Ok(None),
    }
}

pub(super) fn walk_block_children(
    cx: &Cx,
    block: &SBlock,
    child_level: usize,
    walk_inlines: WalkInlinesFn<'_>,
    walk_blocks: WalkBlocksFn<'_>,
) -> Peek<Option<SBlock>> {
    let kind = match block.data() {
        SBlockKind::Plain(c) => walk_inlines(c, child_level)?.map(SBlockKind::Plain),
        SBlockKind::Para(c) => walk_inlines(c, child_level)?.map(SBlockKind::Para),
        SBlockKind::Header(l, a, c) => {
            walk_inlines(c, child_level)?.map(|c| SBlockKind::Header(*l, a.clone(), c))
        }
        SBlockKind::LineBlock(lines) => {
            walk_vec(lines, |line| walk_inlines(line, child_level))?.map(SBlockKind::LineBlock)
        }
        SBlockKind::BlockQuote(c) => walk_blocks(c, child_level)?.map(SBlockKind::BlockQuote),
        SBlockKind::Div(a, c) => {
            walk_blocks(c, child_level)?.map(|c| SBlockKind::Div(a.clone(), c))
        }
        SBlockKind::BulletList(items) => {
            walk_vec(items, |item| walk_blocks(item, child_level))?.map(SBlockKind::BulletList)
        }
        SBlockKind::OrderedList(la, items) => {
            walk_vec(items, |item| walk_blocks(item, child_level))?
                .map(|items| SBlockKind::OrderedList(*la, items))
        }
        SBlockKind::DefinitionList(items) => walk_vec(items, |(term, defs)| {
            let new_term = walk_inlines(term, child_level)?;
            let new_defs = walk_vec(defs, |def| walk_blocks(def, child_level))?;
            if new_term.is_none() && new_defs.is_none() {
                return Ok(None);
            }
            Ok(Some((
                new_term.unwrap_or_else(|| term.clone()),
                new_defs.unwrap_or_else(|| defs.clone()),
            )))
        })?
        .map(SBlockKind::DefinitionList),
        SBlockKind::Table(table) => {
            let new_caption =
                walk_caption(cx, &table.caption, child_level, walk_inlines, walk_blocks)?;
            let new_head = walk_table_section(cx, &table.head, child_level, walk_blocks)?;
            let new_bodies = walk_vec(&table.bodies, |body| {
                walk_table_body(cx, body, child_level, walk_blocks)
            })?;
            let new_foot = walk_table_section(cx, &table.foot, child_level, walk_blocks)?;
            if new_caption.is_none()
                && new_head.is_none()
                && new_bodies.is_none()
                && new_foot.is_none()
            {
                None
            } else {
                Some(SBlockKind::Table(Box::new(STable {
                    attr: table.attr.clone(),
                    caption: new_caption.unwrap_or_else(|| table.caption.clone()),
                    col_specs: table.col_specs.clone(),
                    head: new_head.unwrap_or_else(|| table.head.clone()),
                    bodies: new_bodies.unwrap_or_else(|| table.bodies.clone()),
                    foot: new_foot.unwrap_or_else(|| table.foot.clone()),
                })))
            }
        }
        SBlockKind::Figure(attr, caption, content) => {
            let new_caption = walk_caption(cx, caption, child_level, walk_inlines, walk_blocks)?;
            let new_content = walk_blocks(content, child_level)?;
            if new_caption.is_none() && new_content.is_none() {
                None
            } else {
                Some(SBlockKind::Figure(
                    attr.clone(),
                    new_caption.unwrap_or_else(|| caption.clone()),
                    new_content.unwrap_or_else(|| content.clone()),
                ))
            }
        }
        SBlockKind::CodeBlock(..) | SBlockKind::RawBlock(..) | SBlockKind::HorizontalRule => None,
    };
    match kind {
        Some(kind) => Ok(Some(SBlock::new(cx, kind)?)),
        None => Ok(None),
    }
}

use super::figure_v1_22::encode_figure_v1_22;
use super::inlines::{Flow, close_nested, fast_inlines_then, inlines_fast, inlines_from};
use super::task::{
    DIRECT_DEPTH, STRING_PART, Task, attr_has_long_text, constructor, insert_tasks, leaf_pair,
    with_content,
};
use super::{Encode, tag_only, write_string_bytes};
use crate::{Alignment, Attr, Block, Cell, Format, Inline, ListAttributes, Row, Table, Text};

pub(super) fn cells_from<'a>(
    cells: &'a [Cell],
    index: usize,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
) {
    for (offset, cell) in cells.iter().enumerate().skip(index) {
        if offset > 0 {
            out.push(b',');
        }
        if (flush_limit != usize::MAX && !cell.attr.is_empty()) || attr_has_long_text(&cell.attr) {
            if offset + 1 < cells.len() {
                stack.push(Task::CellsFrom(cells, offset + 1));
            }
            stack.push(Task::Cell(cell));
            return;
        }
        if cell.attr.is_empty()
            && cell.align == Alignment::AlignDefault
            && cell.row_span == 1
            && cell.col_span == 1
        {
            out.extend_from_slice(b"[[\"\",[],[]],{\"t\":\"AlignDefault\"},1,1,[");
        } else {
            out.push(b'[');
            cell.attr.encode(out);
            out.push(b',');
            cell.align.encode(out);
            out.push(b',');
            cell.row_span.encode(out);
            out.push(b',');
            cell.col_span.encode(out);
            out.extend_from_slice(b",[");
        }
        if cell.content.is_empty() {
            out.extend_from_slice(b"]]");
            if out.len() >= flush_limit && offset + 1 < cells.len() {
                stack.push(Task::CellsFrom(cells, offset + 1));
                return;
            }
            continue;
        }
        if let [block @ (Block::Plain(inlines) | Block::Para(inlines))] = cell.content.as_slice() {
            out.extend_from_slice(if matches!(block, Block::Plain(_)) {
                b"{\"t\":\"Plain\",\"c\":["
            } else {
                b"{\"t\":\"Para\",\"c\":["
            });
            if let Some(next) = inlines_fast(inlines, 0, out, flush_limit) {
                if offset + 1 < cells.len() {
                    stack.push(Task::CellsFrom(cells, offset + 1));
                }
                stack.push(Task::Lit(b"]}]]"));
                stack.push(Task::InlinesFrom(inlines, next));
                return;
            }
            out.extend_from_slice(b"]}]]");
            if out.len() >= flush_limit && offset + 1 < cells.len() {
                stack.push(Task::CellsFrom(cells, offset + 1));
                return;
            }
            continue;
        }
        if offset + 1 < cells.len() {
            stack.push(Task::CellsFrom(cells, offset + 1));
        }
        stack.push(Task::Lit(b"]]"));
        stack.push(Task::BlocksFrom(&cell.content, 0));
        return;
    }
}

pub(super) fn rows_from<'a>(
    rows: &'a [Row],
    index: usize,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
) {
    for (offset, row) in rows.iter().enumerate().skip(index) {
        if offset > 0 {
            out.push(b',');
        }
        if (flush_limit != usize::MAX && !row.attr.is_empty()) || attr_has_long_text(&row.attr) {
            if offset + 1 < rows.len() {
                stack.push(Task::RowsFrom(rows, offset + 1));
            }
            stack.push(Task::Row(row));
            return;
        }
        if row.attr.is_empty() {
            out.extend_from_slice(b"[[\"\",[],[]],[");
        } else {
            out.push(b'[');
            row.attr.encode(out);
            out.extend_from_slice(b",[");
        }
        let base = stack.len();
        cells_from(&row.cells, 0, stack, out, flush_limit);
        if stack.len() == base {
            out.extend_from_slice(b"]]");
            if out.len() >= flush_limit && offset + 1 < rows.len() {
                stack.push(Task::RowsFrom(rows, offset + 1));
                return;
            }
        } else {
            if offset + 1 < rows.len() {
                insert_tasks(
                    stack,
                    base,
                    &[Task::RowsFrom(rows, offset + 1), Task::Lit(b"]]")],
                );
            } else {
                stack.insert(base, Task::Lit(b"]]"));
            }
            return;
        }
    }
}

pub(super) fn block_lists_from<'a>(
    items: &'a [Vec<Block>],
    index: usize,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
    legacy_1_22: bool,
) {
    for (offset, blocks) in items.iter().enumerate().skip(index) {
        if offset > 0 {
            out.push(b',');
        }
        out.push(b'[');
        let base = stack.len();
        blocks_from(blocks, 0, stack, out, flush_limit, depth + 1, legacy_1_22);
        if stack.len() == base {
            out.push(b']');
            if out.len() >= flush_limit && offset + 1 < items.len() {
                stack.push(Task::BlockListsFrom(items, offset + 1));
                return;
            }
        } else {
            if offset + 1 < items.len() {
                insert_tasks(
                    stack,
                    base,
                    &[Task::BlockListsFrom(items, offset + 1), Task::Lit(b"]")],
                );
            } else {
                stack.insert(base, Task::Lit(b"]"));
            }
            return;
        }
    }
}

pub(super) fn blocks_from<'a>(
    items: &'a [Block],
    index: usize,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
    legacy_1_22: bool,
) {
    for (offset, item) in items.iter().enumerate().skip(index) {
        if offset > 0 {
            out.push(b',');
        }
        let flow = match item {
            Block::Para(inlines) => {
                out.extend_from_slice(b"{\"t\":\"Para\",\"c\":[");
                block_inlines(inlines, b"]}", stack, out, flush_limit, depth)
            }
            Block::Plain(inlines) => {
                out.extend_from_slice(b"{\"t\":\"Plain\",\"c\":[");
                block_inlines(inlines, b"]}", stack, out, flush_limit, depth)
            }
            Block::Header(b)
                if (flush_limit == usize::MAX || b.1.is_empty()) && !attr_has_long_text(&b.1) =>
            {
                header_direct(b, stack, out, flush_limit, depth)
            }
            Block::BulletList(list_items) if depth < DIRECT_DEPTH => {
                bullet_list_direct(list_items, stack, out, flush_limit, depth, legacy_1_22)
            }
            Block::OrderedList(b) if depth < DIRECT_DEPTH => {
                ordered_list_direct(b, stack, out, flush_limit, depth, legacy_1_22)
            }
            Block::BlockQuote(inner) if depth < DIRECT_DEPTH => {
                block_quote_direct(inner, stack, out, flush_limit, depth, legacy_1_22)
            }
            Block::Div(b)
                if depth < DIRECT_DEPTH
                    && (flush_limit == usize::MAX || b.0.is_empty())
                    && !attr_has_long_text(&b.0) =>
            {
                div_direct(b, stack, out, flush_limit, depth, legacy_1_22)
            }
            Block::CodeBlock(b)
                if (flush_limit == usize::MAX || b.0.is_empty())
                    && b.1.len() <= STRING_PART
                    && !attr_has_long_text(&b.0) =>
            {
                code_block_direct(b, out)
            }
            Block::RawBlock(b)
                if b.0.0.len() <= STRING_PART
                    && b.1.len() <= STRING_PART
                    && (flush_limit == usize::MAX
                        || b.0.0.len().saturating_add(b.1.len()) <= STRING_PART) =>
            {
                raw_block_direct(b, out)
            }
            Block::HorizontalRule => {
                out.extend_from_slice(b"{\"t\":\"HorizontalRule\"}");
                Flow::Next
            }
            Block::Table(table) if table_is_direct(table, depth, flush_limit) => {
                table_direct(table, stack, out, flush_limit)
            }
            _ => Flow::Generic,
        };
        match flow {
            Flow::Next => {}
            Flow::Suspend { rest_at } => {
                if offset + 1 < items.len() {
                    stack.insert(rest_at, Task::BlocksFrom(items, offset + 1));
                }
                return;
            }
            Flow::Generic => {
                if offset + 1 < items.len() {
                    stack.push(Task::BlocksFrom(items, offset + 1));
                }
                block_step(item, stack, out, flush_limit, legacy_1_22);
                return;
            }
        }
        if out.len() >= flush_limit && offset + 1 < items.len() {
            stack.push(Task::BlocksFrom(items, offset + 1));
            return;
        }
    }
}

#[inline(always)]
fn block_inlines<'a>(
    inlines: &'a [Inline],
    close: &'static [u8],
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
) -> Flow {
    if depth < DIRECT_DEPTH {
        let base = stack.len();
        inlines_from(inlines, 0, stack, out, flush_limit, depth + 1);
        return close_nested(stack, out, base, close);
    }
    fast_inlines_then(inlines, close, stack, out, flush_limit)
}

#[inline(always)]
fn header_direct<'a>(
    b: &'a (i64, Attr, Vec<Inline>),
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
) -> Flow {
    out.extend_from_slice(b"{\"t\":\"Header\",\"c\":[");
    b.0.encode(out);
    out.push(b',');
    b.1.encode(out);
    out.extend_from_slice(b",[");
    block_inlines(&b.2, b"]]}", stack, out, flush_limit, depth)
}

#[inline(always)]
fn bullet_list_direct<'a>(
    list_items: &'a [Vec<Block>],
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
    legacy_1_22: bool,
) -> Flow {
    out.extend_from_slice(b"{\"t\":\"BulletList\",\"c\":[");
    let base = stack.len();
    block_lists_from(
        list_items,
        0,
        stack,
        out,
        flush_limit,
        depth + 1,
        legacy_1_22,
    );
    close_nested(stack, out, base, b"]}")
}

#[inline(always)]
fn ordered_list_direct<'a>(
    b: &'a (ListAttributes, Vec<Vec<Block>>),
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
    legacy_1_22: bool,
) -> Flow {
    out.extend_from_slice(b"{\"t\":\"OrderedList\",\"c\":[");
    b.0.encode(out);
    out.extend_from_slice(b",[");
    let base = stack.len();
    block_lists_from(&b.1, 0, stack, out, flush_limit, depth + 1, legacy_1_22);
    close_nested(stack, out, base, b"]]}")
}

#[inline(always)]
fn block_quote_direct<'a>(
    inner: &'a [Block],
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
    legacy_1_22: bool,
) -> Flow {
    out.extend_from_slice(b"{\"t\":\"BlockQuote\",\"c\":[");
    let base = stack.len();
    blocks_from(inner, 0, stack, out, flush_limit, depth + 1, legacy_1_22);
    close_nested(stack, out, base, b"]}")
}

#[inline(always)]
fn div_direct<'a>(
    b: &'a (Attr, Vec<Block>),
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
    legacy_1_22: bool,
) -> Flow {
    out.extend_from_slice(b"{\"t\":\"Div\",\"c\":[");
    b.0.encode(out);
    out.extend_from_slice(b",[");
    let base = stack.len();
    blocks_from(&b.1, 0, stack, out, flush_limit, depth + 1, legacy_1_22);
    close_nested(stack, out, base, b"]]}")
}

#[inline(always)]
fn code_block_direct(b: &(Attr, Text), out: &mut Vec<u8>) -> Flow {
    out.extend_from_slice(b"{\"t\":\"CodeBlock\",\"c\":[");
    b.0.encode(out);
    out.push(b',');
    write_string_bytes(out, &b.1);
    out.extend_from_slice(b"]}");
    Flow::Next
}

#[inline(always)]
fn raw_block_direct(b: &(Format, Text), out: &mut Vec<u8>) -> Flow {
    out.extend_from_slice(b"{\"t\":\"RawBlock\",\"c\":[");
    write_string_bytes(out, &b.0.0);
    out.push(b',');
    write_string_bytes(out, &b.1);
    out.extend_from_slice(b"]}");
    Flow::Next
}

#[inline(always)]
fn table_is_direct(table: &Table, depth: usize, flush_limit: usize) -> bool {
    depth == 0
        && !attr_has_long_text(&table.attr)
        && table.caption.short.is_none()
        && table.caption.long.is_empty()
        && !attr_has_long_text(&table.head.attr)
        && table.bodies.len() == 1
        && !attr_has_long_text(&table.bodies[0].attr)
        && table.bodies[0].head.is_empty()
        && !attr_has_long_text(&table.foot.attr)
        && table.foot.rows.is_empty()
        && (flush_limit == usize::MAX
            || (table.col_specs.len() <= 256
                && table.attr.is_empty()
                && table.head.attr.is_empty()
                && table.bodies[0].attr.is_empty()
                && table.foot.attr.is_empty()))
}

#[inline(always)]
fn table_direct<'a>(
    table: &'a Table,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
) -> Flow {
    let body = &table.bodies[0];
    out.extend_from_slice(b"{\"t\":\"Table\",\"c\":[");
    table.attr.encode(out);
    out.extend_from_slice(b",[null,[]],");
    table.col_specs.encode(out);
    out.extend_from_slice(b",[");
    table.head.attr.encode(out);
    out.extend_from_slice(b",[");
    let base = stack.len();
    rows_from(&table.head.rows, 0, stack, out, flush_limit);
    if stack.len() != base {
        let tail = [
            Task::Lit(b"]}"),
            Task::Foot(&table.foot),
            Task::Lit(b","),
            Task::Bodies(&table.bodies),
            Task::Lit(b"]],"),
        ];
        insert_tasks(stack, base, &tail);
        return Flow::Suspend { rest_at: base };
    }
    out.extend_from_slice(b"]],[[");
    body.attr.encode(out);
    out.push(b',');
    body.row_head_columns.encode(out);
    out.extend_from_slice(b",[],[");
    rows_from(&body.body, 0, stack, out, flush_limit);
    if stack.len() != base {
        let tail = [
            Task::Lit(b"]}"),
            Task::Foot(&table.foot),
            Task::Lit(b"]]],"),
        ];
        insert_tasks(stack, base, &tail);
        return Flow::Suspend { rest_at: base };
    }
    out.extend_from_slice(b"]]],[");
    table.foot.attr.encode(out);
    out.extend_from_slice(b",[]]]}");
    Flow::Next
}

pub(super) fn block_step<'a>(
    block: &'a Block,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    legacy_1_22: bool,
) {
    use Task as T;
    match block {
        Block::Plain(inlines) => with_content(stack, out, "Plain", T::Inlines(inlines)),
        Block::Para(inlines) => with_content(stack, out, "Para", T::Inlines(inlines)),
        Block::LineBlock(lines) => with_content(stack, out, "LineBlock", T::InlineLists(lines)),
        Block::CodeBlock(b) => {
            if (flush_limit == usize::MAX || b.0.is_empty()) && !attr_has_long_text(&b.0) {
                leaf_pair(stack, out, "CodeBlock", &b.0, &b.1);
            } else {
                constructor(stack, out, "CodeBlock", &[T::Attr(&b.0), T::Str(&b.1)]);
            }
        }
        Block::RawBlock(b) => {
            if b.0.0.len() <= STRING_PART
                && (flush_limit == usize::MAX
                    || b.0.0.len().saturating_add(b.1.len()) <= STRING_PART)
            {
                leaf_pair(stack, out, "RawBlock", &b.0, &b.1);
            } else {
                constructor(stack, out, "RawBlock", &[T::Str(&b.0.0), T::Str(&b.1)]);
            }
        }
        Block::BlockQuote(blocks) => with_content(stack, out, "BlockQuote", T::Blocks(blocks)),
        Block::OrderedList(b) => constructor(
            stack,
            out,
            "OrderedList",
            &[T::Leaf(&b.0), T::BlockLists(&b.1)],
        ),
        Block::BulletList(items) => with_content(stack, out, "BulletList", T::BlockLists(items)),
        Block::DefinitionList(items) => {
            with_content(stack, out, "DefinitionList", T::Definitions(items))
        }
        Block::Header(b) => constructor(
            stack,
            out,
            "Header",
            &[T::Leaf(&b.0), T::Attr(&b.1), T::Inlines(&b.2)],
        ),
        Block::HorizontalRule => tag_only(out, "HorizontalRule"),
        Block::Table(table) => with_content(stack, out, "Table", T::Table(table)),
        Block::Figure(b) => {
            if legacy_1_22 {
                encode_figure_v1_22(&b.0, &b.1, &b.2, stack, out);
            } else {
                constructor(
                    stack,
                    out,
                    "Figure",
                    &[T::Attr(&b.0), T::Caption(&b.1), T::Blocks(&b.2)],
                );
            }
        }
        Block::Div(b) => constructor(stack, out, "Div", &[T::Attr(&b.0), T::Blocks(&b.1)]),
    }
}

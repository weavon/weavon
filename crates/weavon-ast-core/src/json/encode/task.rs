use std::collections::BTreeMap;

use super::blocks::{block_lists_from, block_step, blocks_from, cells_from, rows_from};
use super::inlines::{fast_inlines_then, inline_step, inlines_from};
use super::{Encode, open_tag, tag_with, write_escaped_bytes, write_string_bytes};
use crate::{
    Attr, Block, Caption, Cell, Citation, ColSpec, Inline, MetaValue, Row, Table, TableBody,
    TableFoot, TableHead, Target, Text,
};

/// One step of the encoder for the types that can nest without a limit.
///
/// The encoder keeps the open steps in a vector instead of on the call
/// stack, so a deep tree that a caller builds cannot overflow the stack.
#[derive(Clone, Copy)]
pub(super) enum Task<'a> {
    Lit(&'static [u8]),
    /// A single JSON string literal, chunked in [`STRING_PART`] steps when long.
    Str(&'a str),
    /// The escaped characters of a long string from a byte index, in parts
    /// of at most [`STRING_PART`] bytes, so that the streaming encoder can
    /// write each part before the next one.
    StrPart(&'a str, usize),
    Attr(&'a Attr),
    Target(&'a Target),
    PrefixedTarget(&'a Target),
    StrList(&'a [Text]),
    StrListFrom(&'a [Text], usize),
    KeyValues(&'a [(Text, Text)]),
    KeyValuesFrom(&'a [(Text, Text)], usize),
    KeyValue(&'a (Text, Text)),
    Leaf(&'a dyn Encode),
    Block(&'a Block),
    Inline(&'a Inline),
    Meta(&'a MetaValue),
    Blocks(&'a [Block]),
    Inlines(&'a [Inline]),
    /// The items of a list of blocks from an index, after the first item.
    BlocksFrom(&'a [Block], usize),
    /// The items of a list of inlines from an index, after the first item.
    InlinesFrom(&'a [Inline], usize),
    BlockLists(&'a [Vec<Block>]),
    BlockListsFrom(&'a [Vec<Block>], usize),
    InlineLists(&'a [Vec<Inline>]),
    Metas(&'a [MetaValue]),
    MetaMap(&'a BTreeMap<Text, MetaValue>),
    Citation(&'a Citation),
    Citations(&'a [Citation]),
    Definitions(&'a [(Vec<Inline>, Vec<Vec<Block>>)]),
    Definition(&'a (Vec<Inline>, Vec<Vec<Block>>)),
    Table(&'a Table),
    ColSpecs(&'a [ColSpec]),
    ColSpecsFrom(&'a [ColSpec], usize),
    Caption(&'a Caption),
    Head(&'a TableHead),
    Bodies(&'a [TableBody]),
    Body(&'a TableBody),
    Foot(&'a TableFoot),
    Rows(&'a [Row]),
    RowsFrom(&'a [Row], usize),
    Row(&'a Row),
    Cells(&'a [Cell]),
    CellsFrom(&'a [Cell], usize),
    Cell(&'a Cell),
}

use Task as T;

/// Maximum direct call-stack recursion depth before falling back to the heap `Task` stack.
pub(super) const DIRECT_DEPTH: usize = 4;

pub(super) fn insert_tasks<'a>(stack: &mut Vec<Task<'a>>, at: usize, tasks: &[Task<'a>]) {
    stack.extend_from_slice(tasks);
    stack[at..].rotate_right(tasks.len());
}

/// Pushes the steps of a JSON array or a constructor: `items` separated by
/// commas, then `close`. The caller writes the opening text.
fn push_seq<'a>(stack: &mut Vec<Task<'a>>, close: &'static [u8], items: &[Task<'a>]) {
    stack.push(Task::Lit(close));
    for (index, item) in items.iter().enumerate().rev() {
        stack.push(*item);
        if index > 0 {
            stack.push(Task::Lit(b","));
        }
    }
}

/// Pushes the steps of a JSON array with one step for each item.
fn push_list<'a, T>(
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    items: &'a [T],
    task: fn(&'a T) -> Task<'a>,
) {
    out.push(b'[');
    stack.push(Task::Lit(b"]"));
    for (index, item) in items.iter().enumerate().rev() {
        stack.push(task(item));
        if index > 0 {
            stack.push(Task::Lit(b","));
        }
    }
}

/// Writes `{"t":"TAG","c":[` and pushes the fields and the end `]}`.
pub(super) fn constructor<'a>(
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    tag: &str,
    fields: &[Task<'a>],
) {
    open_tag(out, tag);
    out.extend_from_slice(b",\"c\":[");
    push_seq(stack, b"]}", fields);
}

/// Writes `{"t":"TAG","c":` and pushes the content and the end `}`.
pub(super) fn with_content<'a>(
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    tag: &str,
    content: Task<'a>,
) {
    open_tag(out, tag);
    out.extend_from_slice(b",\"c\":");
    stack.push(Task::Lit(b"}"));
    stack.push(content);
}

/// The largest part of a long string in one step: 8 KiB of text gives at
/// most 48 KiB of JSON text, also when each byte needs `\u00XX`.
pub(super) const STRING_PART: usize = 8 << 10;

/// Writes the string literal `text`, then `close`. A string longer than
/// [`STRING_PART`] goes in parts on the stack. Returns `true` when the
/// steps of the string are on the stack.
pub(super) fn text_then<'a>(
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    text: &'a str,
    close: &'static [u8],
) -> bool {
    if text.len() <= STRING_PART {
        write_string_bytes(out, text);
        out.extend_from_slice(close);
        return false;
    }
    out.push(b'"');
    stack.push(Task::Lit(close));
    stack.push(Task::Lit(b"\""));
    stack.push(Task::StrPart(text, 0));
    true
}

/// Returns `true` when `attr` holds long text or many entries so the streaming
/// encoder writes it incrementally instead of buffering the whole `Attr` in one
/// step.
#[inline]
pub(super) fn attr_has_long_text(attr: &Attr) -> bool {
    if attr.is_empty() {
        return false;
    }
    if attr.classes.len().saturating_add(attr.attributes.len()) > 64 {
        return true;
    }
    let mut total = attr.id.len();
    if total > STRING_PART {
        return true;
    }
    for class in &attr.classes {
        total = total.saturating_add(class.len());
        if total > STRING_PART {
            return true;
        }
    }
    for (key, value) in &attr.attributes {
        total = total.saturating_add(key.len()).saturating_add(value.len());
        if total > STRING_PART {
            return true;
        }
    }
    false
}

/// Runs the encoder from one step until no step is left.
pub(super) fn run(first: Task<'_>, out: &mut Vec<u8>) {
    let mut stack = vec![first];
    while let Some(task) = stack.pop() {
        step(task, &mut stack, out, usize::MAX, false);
    }
}

pub(super) fn step<'a>(
    task: Task<'a>,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
    legacy_1_22: bool,
) {
    match task {
        T::Lit(text) => out.extend_from_slice(text),
        T::Str(text) => {
            text_then(stack, out, text, b"");
        }
        T::StrPart(text, from) => str_part(text, from, stack, out),
        T::Attr(attr) => attr_task(attr, stack, out),
        T::Target(target) => target_task(target, stack, out),
        T::PrefixedTarget(target) => {
            out.push(b'[');
            write_string_bytes(out, &target.url);
            out.extend_from_slice(b",\"fig:");
            write_escaped_bytes(out, &target.title);
            out.extend_from_slice(b"\"]");
        }
        T::StrList(items) => {
            out.push(b'[');
            stack.push(T::Lit(b"]"));
            if !items.is_empty() {
                stack.push(T::StrListFrom(items, 0));
            }
        }
        T::StrListFrom(items, index) => str_list_from(items, index, stack, out, flush_limit),
        T::KeyValues(items) => {
            out.push(b'[');
            stack.push(T::Lit(b"]"));
            if !items.is_empty() {
                stack.push(T::KeyValuesFrom(items, 0));
            }
        }
        T::KeyValuesFrom(items, index) => key_values_from(items, index, stack, out, flush_limit),
        T::KeyValue(kv) => {
            out.push(b'[');
            push_seq(stack, b"]", &[T::Str(&kv.0), T::Str(&kv.1)]);
        }
        T::Leaf(value) => value.encode(out),
        T::Block(block) => block_step(block, stack, out, flush_limit, legacy_1_22),
        T::Inline(inline) => inline_step(inline, stack, out, flush_limit),
        T::Meta(meta) => meta_task(meta, stack, out),
        T::Blocks(items) => bracketed(stack, out, |stack, out| {
            blocks_from(items, 0, stack, out, flush_limit, 0, legacy_1_22);
        }),
        T::Inlines(items) => bracketed(stack, out, |stack, out| {
            inlines_from(items, 0, stack, out, flush_limit, 0);
        }),
        T::BlocksFrom(items, index) => {
            blocks_from(items, index, stack, out, flush_limit, 0, legacy_1_22);
        }
        T::InlinesFrom(items, index) => inlines_from(items, index, stack, out, flush_limit, 0),
        T::BlockLists(items) => bracketed(stack, out, |stack, out| {
            block_lists_from(items, 0, stack, out, flush_limit, 0, legacy_1_22);
        }),
        T::BlockListsFrom(items, index) => {
            block_lists_from(items, index, stack, out, flush_limit, 0, legacy_1_22);
        }
        T::InlineLists(items) => push_list(stack, out, items, |item| T::Inlines(item)),
        T::Metas(items) => push_list(stack, out, items, T::Meta),
        T::Citations(items) => push_list(stack, out, items, T::Citation),
        T::Rows(rows) => bracketed(stack, out, |stack, out| {
            rows_from(rows, 0, stack, out, flush_limit);
        }),
        T::RowsFrom(rows, index) => rows_from(rows, index, stack, out, flush_limit),
        T::Row(row) => {
            out.push(b'[');
            push_seq(stack, b"]", &[T::Attr(&row.attr), T::Cells(&row.cells)]);
        }
        T::Cells(cells) => bracketed(stack, out, |stack, out| {
            cells_from(cells, 0, stack, out, flush_limit);
        }),
        T::CellsFrom(cells, index) => cells_from(cells, index, stack, out, flush_limit),
        T::Cell(cell) => cell_task(cell, stack, out, flush_limit),
        T::MetaMap(map) => meta_map(map, stack, out),
        T::Citation(citation) => citation_task(citation, stack, out),
        T::Definitions(items) => push_list(stack, out, items, T::Definition),
        T::Definition((term, definitions)) => {
            out.push(b'[');
            push_seq(stack, b"]", &[T::Inlines(term), T::BlockLists(definitions)]);
        }
        T::Table(table) => {
            out.push(b'[');
            push_seq(
                stack,
                b"]",
                &[
                    T::Attr(&table.attr),
                    T::Caption(&table.caption),
                    T::ColSpecs(&table.col_specs),
                    T::Head(&table.head),
                    T::Bodies(&table.bodies),
                    T::Foot(&table.foot),
                ],
            );
        }
        T::ColSpecs(specs) => {
            out.push(b'[');
            stack.push(T::Lit(b"]"));
            if !specs.is_empty() {
                stack.push(T::ColSpecsFrom(specs, 0));
            }
        }
        T::ColSpecsFrom(specs, index) => col_specs_from(specs, index, stack, out, flush_limit),
        T::Caption(caption) => {
            out.push(b'[');
            let short = match &caption.short {
                Some(inlines) => T::Inlines(inlines),
                None => T::Lit(b"null"),
            };
            push_seq(stack, b"]", &[short, T::Blocks(&caption.long)]);
        }
        T::Head(head) => {
            out.push(b'[');
            push_seq(stack, b"]", &[T::Attr(&head.attr), T::Rows(&head.rows)]);
        }
        T::Foot(foot) => {
            out.push(b'[');
            push_seq(stack, b"]", &[T::Attr(&foot.attr), T::Rows(&foot.rows)]);
        }
        T::Bodies(bodies) => push_list(stack, out, bodies, T::Body),
        T::Body(body) => {
            out.push(b'[');
            push_seq(
                stack,
                b"]",
                &[
                    T::Attr(&body.attr),
                    T::Leaf(&body.row_head_columns),
                    T::Rows(&body.head),
                    T::Rows(&body.body),
                ],
            );
        }
    }
}

#[inline(always)]
fn bracketed<'a>(
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    fill: impl FnOnce(&mut Vec<Task<'a>>, &mut Vec<u8>),
) {
    out.push(b'[');
    let base = stack.len();
    fill(stack, out);
    if stack.len() == base {
        out.push(b']');
    } else {
        stack.insert(base, T::Lit(b"]"));
    }
}

#[inline(always)]
fn str_part<'a>(text: &'a str, from: usize, stack: &mut Vec<Task<'a>>, out: &mut Vec<u8>) {
    let mut end = from.saturating_add(STRING_PART).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    write_escaped_bytes(out, text.get(from..end).unwrap_or_default());
    if end < text.len() {
        stack.push(T::StrPart(text, end));
    }
}

#[inline(always)]
fn attr_task<'a>(attr: &'a Attr, stack: &mut Vec<Task<'a>>, out: &mut Vec<u8>) {
    if !attr_has_long_text(attr) {
        attr.encode(out);
    } else {
        out.push(b'[');
        push_seq(
            stack,
            b"]",
            &[
                T::Str(&attr.id),
                T::StrList(&attr.classes),
                T::KeyValues(&attr.attributes),
            ],
        );
    }
}

#[inline(always)]
fn target_task<'a>(target: &'a Target, stack: &mut Vec<Task<'a>>, out: &mut Vec<u8>) {
    if target.url.len() <= STRING_PART && target.title.len() <= STRING_PART {
        target.encode(out);
    } else {
        out.push(b'[');
        push_seq(stack, b"]", &[T::Str(&target.url), T::Str(&target.title)]);
    }
}

#[inline(always)]
fn str_list_from<'a>(
    items: &'a [Text],
    index: usize,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
) {
    for (offset, item) in items.iter().enumerate().skip(index) {
        if offset > 0 {
            out.push(b',');
        }
        if text_then(stack, out, item.as_str(), b"") {
            if offset + 1 < items.len() {
                // Emit remaining items after the chunked string completes.
                // Insert below the string tasks that `text_then` pushed.
                let split = stack.len().saturating_sub(3);
                stack.insert(split, T::StrListFrom(items, offset + 1));
            }
            return;
        }
        if out.len() >= flush_limit && offset + 1 < items.len() {
            stack.push(T::StrListFrom(items, offset + 1));
            return;
        }
    }
}

#[inline(always)]
fn key_values_from<'a>(
    items: &'a [(Text, Text)],
    index: usize,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
) {
    for (offset, kv) in items.iter().enumerate().skip(index) {
        if offset > 0 {
            out.push(b',');
        }
        if kv.0.len() <= STRING_PART && kv.1.len() <= STRING_PART {
            out.push(b'[');
            write_string_bytes(out, kv.0.as_str());
            out.push(b',');
            write_string_bytes(out, kv.1.as_str());
            out.push(b']');
        } else {
            if offset + 1 < items.len() {
                stack.push(T::KeyValuesFrom(items, offset + 1));
            }
            stack.push(T::KeyValue(kv));
            return;
        }
        if out.len() >= flush_limit && offset + 1 < items.len() {
            stack.push(T::KeyValuesFrom(items, offset + 1));
            return;
        }
    }
}

#[inline(always)]
fn meta_task<'a>(meta: &'a MetaValue, stack: &mut Vec<Task<'a>>, out: &mut Vec<u8>) {
    match meta {
        MetaValue::MetaMap(map) => with_content(stack, out, "MetaMap", T::MetaMap(map)),
        MetaValue::MetaList(items) => with_content(stack, out, "MetaList", T::Metas(items)),
        MetaValue::MetaBool(flag) => tag_with(out, "MetaBool", flag),
        MetaValue::MetaString(text) => {
            open_tag(out, "MetaString");
            out.extend_from_slice(b",\"c\":");
            text_then(stack, out, text, b"}");
        }
        MetaValue::MetaInlines(inlines) => {
            with_content(stack, out, "MetaInlines", T::Inlines(inlines))
        }
        MetaValue::MetaBlocks(blocks) => with_content(stack, out, "MetaBlocks", T::Blocks(blocks)),
    }
}

#[inline(always)]
fn cell_task<'a>(cell: &'a Cell, stack: &mut Vec<Task<'a>>, out: &mut Vec<u8>, flush_limit: usize) {
    if (flush_limit == usize::MAX || cell.attr.is_empty()) && !attr_has_long_text(&cell.attr) {
        out.push(b'[');
        cell.attr.encode(out);
        out.push(b',');
        cell.align.encode(out);
        out.push(b',');
        cell.row_span.encode(out);
        out.push(b',');
        cell.col_span.encode(out);
        out.extend_from_slice(b",[");
        if cell.content.is_empty() {
            out.extend_from_slice(b"]]");
        } else if let [block @ (Block::Plain(inlines) | Block::Para(inlines))] =
            cell.content.as_slice()
        {
            out.extend_from_slice(if matches!(block, Block::Plain(_)) {
                b"{\"t\":\"Plain\",\"c\":["
            } else {
                b"{\"t\":\"Para\",\"c\":["
            });
            fast_inlines_then(inlines, b"]}]]", stack, out, flush_limit);
        } else {
            stack.push(T::Lit(b"]]"));
            stack.push(T::BlocksFrom(&cell.content, 0));
        }
    } else {
        out.push(b'[');
        push_seq(
            stack,
            b"]",
            &[
                T::Attr(&cell.attr),
                T::Leaf(&cell.align),
                T::Leaf(&cell.row_span),
                T::Leaf(&cell.col_span),
                T::Blocks(&cell.content),
            ],
        );
    }
}

#[inline(always)]
fn meta_map<'a>(map: &'a BTreeMap<Text, MetaValue>, stack: &mut Vec<Task<'a>>, out: &mut Vec<u8>) {
    out.push(b'{');
    stack.push(T::Lit(b"}"));
    let len = map.len();
    for (index, (key, value)) in map.iter().rev().enumerate() {
        stack.push(T::Meta(value));
        stack.push(T::Lit(b":"));
        stack.push(T::Str(key));
        if index + 1 < len {
            stack.push(T::Lit(b","));
        }
    }
}

#[inline(always)]
fn citation_task<'a>(citation: &'a Citation, stack: &mut Vec<Task<'a>>, out: &mut Vec<u8>) {
    out.extend_from_slice(b"{\"citationId\":");
    stack.push(T::Lit(b"}"));
    stack.push(T::Leaf(&citation.hash));
    stack.push(T::Lit(b",\"citationHash\":"));
    stack.push(T::Leaf(&citation.note_num));
    stack.push(T::Lit(b",\"citationNoteNum\":"));
    stack.push(T::Leaf(&citation.mode));
    stack.push(T::Lit(b",\"citationMode\":"));
    stack.push(T::Inlines(&citation.suffix));
    stack.push(T::Lit(b",\"citationSuffix\":"));
    stack.push(T::Inlines(&citation.prefix));
    stack.push(T::Lit(b",\"citationPrefix\":"));
    stack.push(T::Str(&citation.id));
}

#[inline(always)]
fn col_specs_from<'a>(
    specs: &'a [ColSpec],
    index: usize,
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
) {
    for (offset, spec) in specs.iter().enumerate().skip(index) {
        if offset > 0 {
            out.push(b',');
        }
        spec.encode(out);
        if out.len() >= flush_limit && offset + 1 < specs.len() {
            stack.push(T::ColSpecsFrom(specs, offset + 1));
            return;
        }
    }
}

/// Writes a constructor with two fields that cannot nest. Only a long
/// string ([`text_then`]) puts steps on the stack.
pub(super) fn leaf_pair<'a>(
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    tag: &str,
    first: &dyn Encode,
    text: &'a str,
) {
    open_tag(out, tag);
    out.extend_from_slice(b",\"c\":[");
    first.encode(out);
    out.push(b',');
    text_then(stack, out, text, b"]}");
}

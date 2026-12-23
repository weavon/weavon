use super::task::{
    DIRECT_DEPTH, STRING_PART, Task, attr_has_long_text, constructor, insert_tasks, leaf_pair,
    text_then, with_content,
};
use super::{Encode, Out, write_escaped_bytes, write_escaped_word, write_string_bytes};
use crate::{Attr, Block, Citation, Format, Inline, MathType, QuoteType, Target, Text};

/// Writes the simple inlines from `offset`, which are words, spaces, line
/// breaks and code without attributes. Returns the offset of the first item
/// that needs the stack or a flush, or `None` when it wrote each item.
pub(super) fn inlines_fast(
    items: &[Inline],
    offset: usize,
    out: &mut Out,
    flush_limit: usize,
) -> Option<usize> {
    let mut rest = items.get(offset..)?;
    if rest.is_empty() {
        return None;
    }
    if offset > 0 {
        out.text(b",");
    }
    loop {
        out.fill(|room| write_words(&mut rest, room));
        let [item, after @ ..] = rest else {
            break;
        };
        if out.len() >= flush_limit {
            break;
        }
        match item {
            Inline::Str(text) if text.len() <= STRING_PART => {
                out.text(OPEN);
                write_escaped_word(out, text);
                out.text(CLOSE);
            }
            Inline::Space => out.text(SPACE),
            Inline::SoftBreak => out.text(SOFT_BREAK),
            Inline::LineBreak => out.text(b"{\"t\":\"LineBreak\"},"),
            Inline::Code(b) if b.0.is_empty() && b.1.len() <= STRING_PART => {
                out.text(b"{\"t\":\"Code\",\"c\":[[\"\",[],[]],\"");
                write_escaped_word(out, &b.1);
                out.text(b"\"]},");
            }
            _ => break,
        }
        rest = after;
    }
    let next = items.len() - rest.len();
    let ends_with_comma = next > 0;
    if ends_with_comma {
        out.remove_last(1);
    }
    (!rest.is_empty()).then_some(next)
}

const OPEN: &[u8; 16] = b"{\"t\":\"Str\",\"c\":\"";
const CLOSE: &[u8; 3] = b"\"},";
const CLOSE_AND_SPACE: &[u8; 17] = b"\"},{\"t\":\"Space\"},";
const SPACE: &[u8; 14] = b"{\"t\":\"Space\"},";
const SOFT_BREAK: &[u8; 18] = b"{\"t\":\"SoftBreak\"},";
const LONGEST_WORD: usize = 3 * 8;
const ROOM: usize = 64;
const _: () = assert!(OPEN.len() + LONGEST_WORD + CLOSE_AND_SPACE.len() <= ROOM);

/// Writes words and spaces and removes them from `items`. Returns the number
/// of bytes.
#[inline(always)]
fn write_words(items: &mut &[Inline], mut room: &mut [u8]) -> usize {
    let size = room.len();
    while let (Some(start), [item, after @ ..]) = (room.first_chunk_mut::<ROOM>(), *items) {
        let mut after = after;
        let length = match item {
            Inline::Str(text) => {
                let Some(length) = write_word(start, text.as_bytes()) else {
                    break;
                };
                if let [Inline::Space, rest @ ..] = after {
                    after = rest;
                    put(start, length, CLOSE_AND_SPACE)
                } else {
                    put(start, length, CLOSE)
                }
            }
            Inline::Space => put(start, 0, SPACE),
            Inline::SoftBreak => put(start, 0, SOFT_BREAK),
            _ => break,
        };
        room = &mut room[length..];
        *items = after;
    }
    size - room.len()
}

#[inline(always)]
fn put<const N: usize>(room: &mut [u8; ROOM], at: usize, bytes: &[u8; N]) -> usize {
    room[at..at + N].copy_from_slice(bytes);
    at + N
}

/// Returns 0 when no byte needs an escape. The space and `!` also give a value
/// above 0, because one test finds each byte below `#`.
#[inline(always)]
fn special(bytes: &[u8; 8]) -> u64 {
    const ONES: u64 = u64::MAX / 0xff;
    let word = u64::from_ne_bytes(*bytes);
    let below = word.wrapping_sub(ONES * u64::from(b'#'));
    let backslash = (word ^ (ONES * u64::from(b'\\'))).wrapping_sub(ONES);
    (below | backslash) & !word & (ONES << 7)
}

#[inline(always)]
fn write_word(room: &mut [u8; ROOM], text: &[u8]) -> Option<usize> {
    let length = text.len();
    if length > LONGEST_WORD || length == 0 {
        return None;
    }
    let start = put(room, 0, OPEN);
    let end = start + length;
    let found = if let (Some(first), Some(last)) = (text.first_chunk::<8>(), text.last_chunk::<8>())
    {
        put(room, start, first);
        let mut found = special(first) | special(last);
        if let Some(middle) = text[8..].first_chunk::<8>() {
            put(room, start + 8, middle);
            found |= special(middle);
        }
        put(room, end - 8, last);
        found
    } else if let (Some(first), Some(last)) = (text.first_chunk::<4>(), text.last_chunk::<4>()) {
        put(room, start, first);
        put(room, end - 4, last);
        let ([a, b, c, d], [e, f, g, h]) = (*first, *last);
        special(&[a, b, c, d, e, f, g, h])
    } else {
        let (first, middle, last) = (text[0], text[length / 2], text[length - 1]);
        room[start] = first;
        room[start + length / 2] = middle;
        room[end - 1] = last;
        special(&[first, middle, last, b'x', b'x', b'x', b'x', b'x'])
    };
    (found == 0).then_some(end)
}

pub(super) enum Flow {
    Next,
    Suspend { rest_at: usize },
    Generic,
}

#[inline(always)]
pub(super) fn close_nested<'a, const N: usize>(
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    base: usize,
    close: &'static [u8; N],
) -> Flow {
    if stack.len() == base {
        out.text(close);
        return Flow::Next;
    }
    stack.insert(base, Task::Lit(close));
    Flow::Suspend { rest_at: base }
}

#[inline(always)]
pub(super) fn fast_inlines_then<'a, const N: usize>(
    inlines: &'a [Inline],
    close: &'static [u8; N],
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    flush_limit: usize,
) -> Flow {
    if let Some(next) = inlines_fast(inlines, 0, out, flush_limit) {
        let base = stack.len();
        stack.push(Task::Lit(close));
        stack.push(Task::InlinesFrom(inlines, next));
        return Flow::Suspend { rest_at: base };
    }
    out.text(close);
    Flow::Next
}

/// Writes the items of an inline list from `offset`. Uses bounded direct
/// recursion for common wrappers (`Emph`, `Strong`, `Link`, `Span`, etc.) and
/// falls back to the explicit `stack` at `DIRECT_DEPTH` or when `out` reaches
/// `flush_limit`.
pub(super) fn inlines_from<'a>(
    items: &'a [Inline],
    mut offset: usize,
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    flush_limit: usize,
    depth: usize,
) {
    let start_offset = offset;
    while let Some(next) = inlines_fast(items, offset, out, flush_limit) {
        offset = next;
        if out.len() >= flush_limit && offset > start_offset {
            stack.push(Task::InlinesFrom(items, offset));
            return;
        }
        let item = &items[offset];
        if offset > 0 {
            out.text(b",");
        }
        let flow = if depth < DIRECT_DEPTH {
            match item {
                Inline::Emph(children)
                | Inline::Strong(children)
                | Inline::Underline(children)
                | Inline::Strikeout(children)
                | Inline::Superscript(children)
                | Inline::Subscript(children)
                | Inline::SmallCaps(children) => {
                    emph_like_direct(item, children, stack, out, flush_limit, depth)
                }
                Inline::Quoted(kind, children) => {
                    quoted_direct(*kind, children, stack, out, flush_limit, depth)
                }
                Inline::Link(b) | Inline::Image(b)
                    if flush_limit == usize::MAX
                        && !attr_has_long_text(&b.0)
                        && b.2.url.len() <= STRING_PART
                        && b.2.title.len() <= STRING_PART =>
                {
                    link_or_image_direct(item, b, stack, out, flush_limit, depth)
                }
                Inline::Span(b)
                    if (flush_limit == usize::MAX || b.0.is_empty())
                        && !attr_has_long_text(&b.0) =>
                {
                    span_direct(b, stack, out, flush_limit, depth)
                }
                Inline::Math(kind, text) if text.len() <= STRING_PART => {
                    math_direct(*kind, text, out)
                }
                Inline::RawInline(b)
                    if b.0.0.len() <= STRING_PART
                        && b.1.len() <= STRING_PART
                        && (flush_limit == usize::MAX
                            || b.0.0.len().saturating_add(b.1.len()) <= STRING_PART) =>
                {
                    raw_inline_direct(b, out)
                }
                Inline::Cite(b)
                    if flush_limit == usize::MAX
                        && b.0.iter().all(|c| {
                            c.id.len() <= STRING_PART && c.prefix.is_empty() && c.suffix.is_empty()
                        }) =>
                {
                    cite_direct(b, stack, out, flush_limit, depth)
                }
                Inline::Note(blocks) if depth <= 1 => note_direct(blocks, stack, out, flush_limit),
                _ => Flow::Generic,
            }
        } else {
            Flow::Generic
        };
        match flow {
            Flow::Next => {}
            Flow::Suspend { rest_at } => {
                if offset + 1 < items.len() {
                    stack.insert(rest_at, Task::InlinesFrom(items, offset + 1));
                }
                return;
            }
            Flow::Generic => {
                let leaf = match item {
                    Inline::Str(text) | Inline::Math(_, text) => text.len() <= STRING_PART,
                    Inline::Code(b) => {
                        (flush_limit == usize::MAX || b.0.is_empty())
                            && !attr_has_long_text(&b.0)
                            && b.1.len() <= STRING_PART
                    }
                    Inline::RawInline(b) => {
                        b.0.0.len() <= STRING_PART
                            && b.1.len() <= STRING_PART
                            && (flush_limit == usize::MAX
                                || b.0.0.len().saturating_add(b.1.len()) <= STRING_PART)
                    }
                    _ => false,
                };
                if !leaf && offset + 1 < items.len() {
                    stack.push(Task::InlinesFrom(items, offset + 1));
                }
                inline_step(item, stack, out, flush_limit);
                if !leaf {
                    return;
                }
            }
        }
        offset += 1;
        if out.len() >= flush_limit && offset < items.len() {
            stack.push(Task::InlinesFrom(items, offset));
            return;
        }
    }
}

#[inline(always)]
fn emph_like_direct<'a>(
    item: &Inline,
    children: &'a [Inline],
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    flush_limit: usize,
    depth: usize,
) -> Flow {
    let prefix: &[u8] = match item {
        Inline::Emph(_) => b"{\"t\":\"Emph\",\"c\":[",
        Inline::Strong(_) => b"{\"t\":\"Strong\",\"c\":[",
        Inline::Underline(_) => b"{\"t\":\"Underline\",\"c\":[",
        Inline::Strikeout(_) => b"{\"t\":\"Strikeout\",\"c\":[",
        Inline::Superscript(_) => b"{\"t\":\"Superscript\",\"c\":[",
        Inline::Subscript(_) => b"{\"t\":\"Subscript\",\"c\":[",
        Inline::SmallCaps(_) => b"{\"t\":\"SmallCaps\",\"c\":[",
        _ => unreachable!(),
    };
    out.extend_from_slice(prefix);
    let base = stack.len();
    inlines_from(children, 0, stack, out, flush_limit, depth + 1);
    close_nested(stack, out, base, b"]}")
}

#[inline(always)]
fn quoted_direct<'a>(
    kind: QuoteType,
    children: &'a [Inline],
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    flush_limit: usize,
    depth: usize,
) -> Flow {
    out.extend_from_slice(match kind {
        QuoteType::SingleQuote => b"{\"t\":\"Quoted\",\"c\":[{\"t\":\"SingleQuote\"},[",
        QuoteType::DoubleQuote => b"{\"t\":\"Quoted\",\"c\":[{\"t\":\"DoubleQuote\"},[",
    });
    let base = stack.len();
    inlines_from(children, 0, stack, out, flush_limit, depth + 1);
    close_nested(stack, out, base, b"]]}")
}

#[inline(always)]
fn link_or_image_direct<'a>(
    item: &Inline,
    b: &'a (Attr, Vec<Inline>, Target),
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    flush_limit: usize,
    depth: usize,
) -> Flow {
    out.extend_from_slice(if matches!(item, Inline::Link(_)) {
        b"{\"t\":\"Link\",\"c\":["
    } else {
        b"{\"t\":\"Image\",\"c\":["
    });
    b.0.write_to(out);
    out.text(b",[");
    let base = stack.len();
    inlines_from(&b.1, 0, stack, out, flush_limit, depth + 1);
    if stack.len() == base {
        out.text(b"],");
        b.2.write_to(out);
        out.text(b"]}");
        return Flow::Next;
    }
    let tail = [Task::Lit(b"]}"), Task::Target(&b.2), Task::Lit(b"],")];
    insert_tasks(stack, base, &tail);
    Flow::Suspend { rest_at: base }
}

#[inline(always)]
fn span_direct<'a>(
    b: &'a (Attr, Vec<Inline>),
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    flush_limit: usize,
    depth: usize,
) -> Flow {
    out.text(b"{\"t\":\"Span\",\"c\":[");
    b.0.write_to(out);
    out.text(b",[");
    let base = stack.len();
    inlines_from(&b.1, 0, stack, out, flush_limit, depth + 1);
    close_nested(stack, out, base, b"]]}")
}

#[inline(always)]
fn math_direct(kind: MathType, text: &str, out: &mut Out) -> Flow {
    out.extend_from_slice(match kind {
        MathType::InlineMath => b"{\"t\":\"Math\",\"c\":[{\"t\":\"InlineMath\"},\"",
        MathType::DisplayMath => b"{\"t\":\"Math\",\"c\":[{\"t\":\"DisplayMath\"},\"",
    });
    write_escaped_bytes(out, text);
    out.extend_from_slice(b"\"]}");
    Flow::Next
}

#[inline(always)]
fn raw_inline_direct(b: &(Format, Text), out: &mut Out) -> Flow {
    out.extend_from_slice(b"{\"t\":\"RawInline\",\"c\":[");
    write_string_bytes(out, &b.0.0);
    out.push(b',');
    write_string_bytes(out, &b.1);
    out.extend_from_slice(b"]}");
    Flow::Next
}

#[inline(always)]
fn cite_direct<'a>(
    b: &'a (Vec<Citation>, Vec<Inline>),
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    flush_limit: usize,
    depth: usize,
) -> Flow {
    out.extend_from_slice(b"{\"t\":\"Cite\",\"c\":[[");
    for (ci, cit) in b.0.iter().enumerate() {
        if ci > 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"citationId\":");
        write_string_bytes(out, &cit.id);
        out.extend_from_slice(b",\"citationPrefix\":[],\"citationSuffix\":[],\"citationMode\":");
        cit.mode.write_to(out);
        out.extend_from_slice(b",\"citationNoteNum\":");
        cit.note_num.write_to(out);
        out.extend_from_slice(b",\"citationHash\":");
        cit.hash.write_to(out);
        out.push(b'}');
    }
    out.extend_from_slice(b"],[");
    let base = stack.len();
    inlines_from(&b.1, 0, stack, out, flush_limit, depth + 1);
    close_nested(stack, out, base, b"]]}")
}

#[inline(always)]
fn note_direct<'a>(
    blocks: &'a [Block],
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    flush_limit: usize,
) -> Flow {
    let [block @ (Block::Para(xs) | Block::Plain(xs))] = blocks else {
        return Flow::Generic;
    };
    out.extend_from_slice(if matches!(block, Block::Para(_)) {
        b"{\"t\":\"Note\",\"c\":[{\"t\":\"Para\",\"c\":["
    } else {
        b"{\"t\":\"Note\",\"c\":[{\"t\":\"Plain\",\"c\":["
    });
    fast_inlines_then(xs, b"]}]}", stack, out, flush_limit)
}

pub(super) fn inline_step<'a>(
    inline: &'a Inline,
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
    flush_limit: usize,
) {
    use Task as T;
    match inline {
        Inline::Str(text) => {
            out.extend_from_slice(b"{\"t\":\"Str\",\"c\":");
            text_then(stack, out, text, b"}");
        }
        Inline::Emph(inlines) => with_content(stack, out, "Emph", T::Inlines(inlines)),
        Inline::Underline(inlines) => with_content(stack, out, "Underline", T::Inlines(inlines)),
        Inline::Strong(inlines) => with_content(stack, out, "Strong", T::Inlines(inlines)),
        Inline::Strikeout(inlines) => with_content(stack, out, "Strikeout", T::Inlines(inlines)),
        Inline::Superscript(inlines) => {
            with_content(stack, out, "Superscript", T::Inlines(inlines))
        }
        Inline::Subscript(inlines) => with_content(stack, out, "Subscript", T::Inlines(inlines)),
        Inline::SmallCaps(inlines) => with_content(stack, out, "SmallCaps", T::Inlines(inlines)),
        Inline::Quoted(kind, inlines) => {
            constructor(stack, out, "Quoted", &[T::Leaf(kind), T::Inlines(inlines)])
        }
        Inline::Cite(b) => constructor(stack, out, "Cite", &[T::Citations(&b.0), T::Inlines(&b.1)]),
        Inline::Code(b) => {
            if (flush_limit == usize::MAX || b.0.is_empty()) && !attr_has_long_text(&b.0) {
                leaf_pair(stack, out, "Code", &b.0, &b.1);
            } else {
                constructor(stack, out, "Code", &[T::Attr(&b.0), T::Str(&b.1)]);
            }
        }
        Inline::Space => out.extend_from_slice(b"{\"t\":\"Space\"}"),
        Inline::SoftBreak => out.extend_from_slice(b"{\"t\":\"SoftBreak\"}"),
        Inline::LineBreak => out.extend_from_slice(b"{\"t\":\"LineBreak\"}"),
        Inline::Math(kind, text) => leaf_pair(stack, out, "Math", kind, text),
        Inline::RawInline(b) => {
            if b.0.0.len() <= STRING_PART
                && (flush_limit == usize::MAX
                    || b.0.0.len().saturating_add(b.1.len()) <= STRING_PART)
            {
                leaf_pair(stack, out, "RawInline", &b.0, &b.1);
            } else {
                constructor(stack, out, "RawInline", &[T::Str(&b.0.0), T::Str(&b.1)]);
            }
        }
        Inline::Link(b) => constructor(
            stack,
            out,
            "Link",
            &[T::Attr(&b.0), T::Inlines(&b.1), T::Target(&b.2)],
        ),
        Inline::Image(b) => constructor(
            stack,
            out,
            "Image",
            &[T::Attr(&b.0), T::Inlines(&b.1), T::Target(&b.2)],
        ),
        Inline::Note(blocks) => with_content(stack, out, "Note", T::Blocks(blocks)),
        Inline::Span(b) => constructor(stack, out, "Span", &[T::Attr(&b.0), T::Inlines(&b.1)]),
    }
}

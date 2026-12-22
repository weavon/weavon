use super::task::{
    DIRECT_DEPTH, STRING_PART, Task, attr_has_long_text, constructor, insert_tasks, leaf_pair,
    text_then, with_content,
};
use super::{Encode, write_escaped_bytes, write_escaped_word, write_string_bytes};
use crate::{Attr, Block, Citation, Format, Inline, MathType, QuoteType, Target, Text};

/// Fast-encodes simple leaf inlines (`Str`, `Space`, `SoftBreak`, `LineBreak`,
/// and short empty-attr `Code`) starting at `offset` directly into `out`.
///
/// Returns `None` when the entire slice was written, or `Some(offset)` at the
/// first item that requires stack handling or flushing.
pub(super) fn inlines_fast(
    items: &[Inline],
    mut offset: usize,
    out: &mut Vec<u8>,
    flush_limit: usize,
) -> Option<usize> {
    let len = items.len();
    if offset >= len {
        return None;
    }
    if flush_limit == usize::MAX {
        out.reserve((len - offset).saturating_mul(24));
    }
    while offset < len {
        let sep = offset > 0;
        match &items[offset] {
            Inline::Str(text) if text.len() <= STRING_PART => {
                if sep {
                    out.extend_from_slice(b",{\"t\":\"Str\",\"c\":\"");
                } else {
                    out.extend_from_slice(b"{\"t\":\"Str\",\"c\":\"");
                }
                write_escaped_word(out, text);
                match items.get(offset + 1) {
                    Some(Inline::Space) => {
                        out.extend_from_slice(b"\"},{\"t\":\"Space\"}");
                        offset += 2;
                    }
                    Some(Inline::SoftBreak) => {
                        out.extend_from_slice(b"\"},{\"t\":\"SoftBreak\"}");
                        offset += 2;
                    }
                    _ => {
                        out.extend_from_slice(b"\"}");
                        offset += 1;
                    }
                }
            }
            Inline::Space => {
                if sep {
                    out.extend_from_slice(b",{\"t\":\"Space\"}");
                } else {
                    out.extend_from_slice(b"{\"t\":\"Space\"}");
                }
                offset += 1;
            }
            Inline::SoftBreak => {
                if sep {
                    out.extend_from_slice(b",{\"t\":\"SoftBreak\"}");
                } else {
                    out.extend_from_slice(b"{\"t\":\"SoftBreak\"}");
                }
                offset += 1;
            }
            Inline::LineBreak => {
                if sep {
                    out.extend_from_slice(b",{\"t\":\"LineBreak\"}");
                } else {
                    out.extend_from_slice(b"{\"t\":\"LineBreak\"}");
                }
                offset += 1;
            }
            Inline::Code(b) if b.0.is_empty() && b.1.len() <= STRING_PART => {
                if sep {
                    out.extend_from_slice(b",{\"t\":\"Code\",\"c\":[[\"\",[],[]],\"");
                } else {
                    out.extend_from_slice(b"{\"t\":\"Code\",\"c\":[[\"\",[],[]],\"");
                }
                write_escaped_word(out, &b.1);
                out.extend_from_slice(b"\"]}");
                offset += 1;
            }
            _ => return Some(offset),
        }
        if out.len() >= flush_limit && offset < len {
            return Some(offset);
        }
    }
    None
}

pub(super) enum Flow {
    Next,
    Suspend { rest_at: usize },
    Generic,
}

pub(super) fn close_nested<'a>(
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    base: usize,
    close: &'static [u8],
) -> Flow {
    if stack.len() == base {
        out.extend_from_slice(close);
        return Flow::Next;
    }
    stack.insert(base, Task::Lit(close));
    Flow::Suspend { rest_at: base }
}

#[inline(always)]
pub(super) fn fast_inlines_then<'a>(
    inlines: &'a [Inline],
    close: &'static [u8],
    stack: &mut Vec<Task<'a>>,
    out: &mut Vec<u8>,
    flush_limit: usize,
) -> Flow {
    if let Some(next) = inlines_fast(inlines, 0, out, flush_limit) {
        let base = stack.len();
        stack.push(Task::Lit(close));
        stack.push(Task::InlinesFrom(inlines, next));
        return Flow::Suspend { rest_at: base };
    }
    out.extend_from_slice(close);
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
    out: &mut Vec<u8>,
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
            out.push(b',');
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
    out: &mut Vec<u8>,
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
    out: &mut Vec<u8>,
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
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
) -> Flow {
    out.extend_from_slice(if matches!(item, Inline::Link(_)) {
        b"{\"t\":\"Link\",\"c\":["
    } else {
        b"{\"t\":\"Image\",\"c\":["
    });
    b.0.encode(out);
    out.extend_from_slice(b",[");
    let base = stack.len();
    inlines_from(&b.1, 0, stack, out, flush_limit, depth + 1);
    if stack.len() == base {
        out.extend_from_slice(b"],");
        b.2.encode(out);
        out.extend_from_slice(b"]}");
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
    out: &mut Vec<u8>,
    flush_limit: usize,
    depth: usize,
) -> Flow {
    out.extend_from_slice(b"{\"t\":\"Span\",\"c\":[");
    b.0.encode(out);
    out.extend_from_slice(b",[");
    let base = stack.len();
    inlines_from(&b.1, 0, stack, out, flush_limit, depth + 1);
    close_nested(stack, out, base, b"]]}")
}

#[inline(always)]
fn math_direct(kind: MathType, text: &str, out: &mut Vec<u8>) -> Flow {
    out.extend_from_slice(match kind {
        MathType::InlineMath => b"{\"t\":\"Math\",\"c\":[{\"t\":\"InlineMath\"},\"",
        MathType::DisplayMath => b"{\"t\":\"Math\",\"c\":[{\"t\":\"DisplayMath\"},\"",
    });
    write_escaped_bytes(out, text);
    out.extend_from_slice(b"\"]}");
    Flow::Next
}

#[inline(always)]
fn raw_inline_direct(b: &(Format, Text), out: &mut Vec<u8>) -> Flow {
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
    out: &mut Vec<u8>,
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
        cit.mode.encode(out);
        out.extend_from_slice(b",\"citationNoteNum\":");
        cit.note_num.encode(out);
        out.extend_from_slice(b",\"citationHash\":");
        cit.hash.encode(out);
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
    out: &mut Vec<u8>,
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
    out: &mut Vec<u8>,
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

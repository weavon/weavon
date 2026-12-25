use std::collections::BTreeMap;
use std::slice::from_ref;

use super::figure_v1_22::encode_figure_v1_22;
use super::words::{CLOSE, OPEN, SOFT_BREAK, SPACE, write_words};
use super::{Encode, Out, write_escaped_bytes, write_string_bytes};
use crate::{
    Alignment, Attr, Block, Caption, Cell, Citation, Inline, MetaValue, Row, Table, TableBody,
    Target, Text,
};

/// A part of the document that the encoder did not write yet. Each list is the
/// rest of a list, and the encoder writes a comma after each item.
#[derive(Clone, Copy)]
pub(super) enum Part<'a> {
    /// The end of a list. The encoder removes the last comma.
    End,
    Value(&'a dyn Encode),
    Inlines(&'a [Inline]),
    Blocks(&'a [Block]),
    InlineLists(&'a [Vec<Inline>]),
    BlockLists(&'a [Vec<Block>]),
    Definitions(&'a [(Vec<Inline>, Vec<Vec<Block>>)]),
    Citations(&'a [Citation]),
    CitationSuffix(&'a Citation),
    CitationNumbers(&'a Citation),
    Table(&'a Table),
    Caption(&'a Caption),
    Bodies(&'a [TableBody]),
    Rows(&'a [Row]),
    Cells(&'a [Cell]),
    Metas(&'a [MetaValue]),
    MetaMap(&'a BTreeMap<Text, MetaValue>),
    MetaEntry(&'a Text, &'a MetaValue),
    /// The target of an implicit figure of Pandoc 1.22.
    FigureTarget(&'a Target),
}

/// The encoder of the types that can nest without a limit.
///
/// The open lists are in a vector and not on the call stack, so a deep tree
/// that a caller builds cannot overflow the stack.
pub(super) struct Encoder<'a, 'o, 's> {
    pub(super) out: &'o mut Out<'s>,
    /// The text that closes each open list, and the part after that text.
    stack: Vec<(Close, Part<'a>)>,
    /// Writes each figure as Pandoc 1.22 does.
    legacy_1_22: bool,
}

/// The text that closes a list, with its length in the last byte. The fixed
/// size permits a copy without a call.
#[derive(Clone, Copy)]
pub(super) struct Close([u8; 8]);

impl Close {
    pub(super) const fn new(text: &[u8]) -> Self {
        assert!(text.len() < 8);
        let mut close = [0; 8];
        close.split_at_mut(text.len()).0.copy_from_slice(text);
        close[7] = text.len() as u8;
        Self(close)
    }

    #[inline(always)]
    fn write_to(self, out: &mut Out<'_>) {
        out.text(&self.0);
        out.remove_last(8 - usize::from(self.0[7]));
    }
}

macro_rules! close {
    ($text:literal) => {
        const { $crate::json::encode::tree::Close::new($text) }
    };
}
pub(super) use close;

/// The text before the content of a constructor that has a list as its content.
macro_rules! open {
    ($tag:literal) => {
        concat!("{\"t\":\"", $tag, "\",\"c\":[").as_bytes()
    };
}

/// Writes one part and the parts in it.
pub(super) fn encode_part(part: Part<'_>, out: &mut Out<'_>) {
    Encoder::new(out, false).run(part);
}

impl<'a, 'o, 's> Encoder<'a, 'o, 's> {
    pub(super) fn new(out: &'o mut Out<'s>, legacy_1_22: bool) -> Self {
        Self {
            out,
            stack: Vec::new(),
            legacy_1_22,
        }
    }

    /// Keeps a part for later, with the text before it.
    #[inline(never)]
    pub(super) fn push(&mut self, close: Close, part: Part<'a>) {
        self.stack.push((close, part));
    }

    pub(super) fn run(&mut self, mut part: Part<'a>) {
        loop {
            part = match part {
                Part::End => {
                    self.out.end_list();
                    if self.out.failed() {
                        return;
                    }
                    let Some((close, next)) = self.stack.pop() else {
                        return;
                    };
                    close.write_to(self.out);
                    next
                }
                Part::Value(value) => {
                    value.write_to(self.out);
                    Part::End
                }
                Part::Inlines(items) => self.inlines(items),
                Part::Blocks(items) => self.blocks(items),
                Part::InlineLists([item, rest @ ..]) => {
                    self.out.text(b"[");
                    self.push(close!(b"],"), Part::InlineLists(rest));
                    Part::Inlines(item)
                }
                Part::BlockLists([item, rest @ ..]) => {
                    self.out.text(b"[");
                    self.push(close!(b"],"), Part::BlockLists(rest));
                    Part::Blocks(item)
                }
                Part::Definitions([(term, definitions), rest @ ..]) => {
                    self.out.extend_from_slice(b"[[");
                    self.stack.extend_from_slice(&[
                        (close!(b"]],"), Part::Definitions(rest)),
                        (close!(b"],["), Part::BlockLists(definitions)),
                    ]);
                    Part::Inlines(term)
                }
                Part::Citations([citation, rest @ ..]) => {
                    self.out.extend_from_slice(b"{\"citationId\":");
                    citation.id.write_to(self.out);
                    self.out.extend_from_slice(b",\"citationPrefix\":[");
                    self.push(close!(b"},"), Part::Citations(rest));
                    self.push(close!(b"],"), Part::CitationSuffix(citation));
                    Part::Inlines(&citation.prefix)
                }
                Part::CitationSuffix(citation) => {
                    self.out.extend_from_slice(b"\"citationSuffix\":[");
                    self.push(close!(b"],"), Part::CitationNumbers(citation));
                    Part::Inlines(&citation.suffix)
                }
                Part::CitationNumbers(citation) => {
                    self.out.extend_from_slice(b"\"citationMode\":");
                    citation.mode.write_to(self.out);
                    self.out.extend_from_slice(b",\"citationNoteNum\":");
                    citation.note_num.write_to(self.out);
                    self.out.extend_from_slice(b",\"citationHash\":");
                    citation.hash.write_to(self.out);
                    Part::End
                }
                Part::Table(table) => {
                    self.out.push(b'[');
                    table.attr.write_to(self.out);
                    self.out.push(b',');
                    self.stack.extend_from_slice(&[
                        (close!(b"]]]"), Part::End),
                        (close!(b",["), Part::Rows(&table.foot.rows)),
                        (close!(b"],["), Part::Value(&table.foot.attr)),
                        (close!(b"]],["), Part::Bodies(&table.bodies)),
                        (close!(b",["), Part::Rows(&table.head.rows)),
                        (close!(b",["), Part::Value(&table.head.attr)),
                        (close!(b","), Part::Value(&table.col_specs)),
                    ]);
                    Part::Caption(&table.caption)
                }
                Part::Caption(caption) => {
                    self.push(close!(b"]]"), Part::End);
                    match &caption.short {
                        Some(short) => {
                            self.out.extend_from_slice(b"[[");
                            self.push(close!(b"],["), Part::Blocks(&caption.long));
                            Part::Inlines(short)
                        }
                        None => {
                            self.out.extend_from_slice(b"[null,[");
                            Part::Blocks(&caption.long)
                        }
                    }
                }
                Part::Bodies([body, rest @ ..]) => {
                    self.out.push(b'[');
                    body.attr.write_to(self.out);
                    self.out.push(b',');
                    body.row_head_columns.write_to(self.out);
                    self.out.extend_from_slice(b",[");
                    self.stack.extend_from_slice(&[
                        (close!(b"]],"), Part::Bodies(rest)),
                        (close!(b"],["), Part::Rows(&body.body)),
                    ]);
                    Part::Rows(&body.head)
                }
                Part::Rows([row, rest @ ..]) => {
                    self.out.text(b"[");
                    row.attr.write_to(self.out);
                    self.out.text(b",[");
                    self.push(close!(b"]],"), Part::Rows(rest));
                    Part::Cells(&row.cells)
                }
                Part::Cells(items) => self.cells(items),
                Part::Metas([item, rest @ ..]) => self.meta(item, rest),
                Part::MetaMap(map) => {
                    self.out.push(b'{');
                    self.push(close!(b"}"), Part::End);
                    for (key, value) in map.iter().rev() {
                        self.push(close!(b","), Part::MetaEntry(key, value));
                    }
                    if let (false, Some(first)) = (map.is_empty(), self.stack.last_mut()) {
                        first.0 = close!(b"");
                    }
                    Part::End
                }
                Part::MetaEntry(key, value) => {
                    key.write_to(self.out);
                    self.out.push(b':');
                    Part::Metas(from_ref(value))
                }
                Part::FigureTarget(target) => {
                    self.out.push(b'[');
                    target.url.write_to(self.out);
                    self.out.extend_from_slice(b",\"fig:");
                    write_escaped_bytes(self.out, &target.title);
                    self.out.extend_from_slice(b"\"]");
                    Part::End
                }
                Part::InlineLists([])
                | Part::BlockLists([])
                | Part::Definitions([])
                | Part::Citations([])
                | Part::Bodies([])
                | Part::Rows([])
                | Part::Metas([]) => Part::End,
            }
        }
    }

    /// Writes words and spaces, and returns the other items.
    #[inline(never)]
    fn words(&mut self, mut items: &'a [Inline]) -> &'a [Inline] {
        loop {
            let count = items.len();
            self.out.fill(|room| write_words(&mut items, room));
            match items {
                [] => {
                    self.out.end_list();
                    return items;
                }
                // The room was too small.
                [Inline::Str(_) | Inline::Space | Inline::SoftBreak, ..] if items.len() < count => {
                }
                _ => return items,
            }
        }
    }

    #[inline(never)]
    fn inlines(&mut self, mut items: &'a [Inline]) -> Part<'a> {
        loop {
            let [item, rest @ ..] = self.words(items) else {
                return Part::End;
            };
            let (open, close, children) = match item {
                Inline::Emph(children) => (open!("Emph"), close!(b"]},"), children),
                Inline::Strong(children) => (open!("Strong"), close!(b"]},"), children),
                Inline::Underline(children) => (open!("Underline"), close!(b"]},"), children),
                Inline::Strikeout(children) => (open!("Strikeout"), close!(b"]},"), children),
                Inline::Superscript(children) => (open!("Superscript"), close!(b"]},"), children),
                Inline::Subscript(children) => (open!("Subscript"), close!(b"]},"), children),
                Inline::SmallCaps(children) => (open!("SmallCaps"), close!(b"]},"), children),
                Inline::Quoted(kind, children) => {
                    self.out.extend_from_slice(open!("Quoted"));
                    kind.write_to(self.out);
                    (b",[".as_slice(), close!(b"]]},"), children)
                }
                Inline::Span(span) => {
                    self.out.extend_from_slice(open!("Span"));
                    span.0.write_to(self.out);
                    (b",[".as_slice(), close!(b"]]},"), &span.1)
                }
                Inline::Link(link) | Inline::Image(link) => {
                    self.out.extend_from_slice(match item {
                        Inline::Link(_) => open!("Link"),
                        _ => open!("Image"),
                    });
                    link.0.write_to(self.out);
                    self.push(close!(b"]},"), Part::Inlines(rest));
                    self.out.extend_from_slice(b",[");
                    self.push(close!(b"],"), Part::Value(&link.2));
                    items = &link.1;
                    continue;
                }
                Inline::Cite(cite) => {
                    self.out.extend_from_slice(open!("Cite"));
                    self.out.push(b'[');
                    self.push(close!(b"]]},"), Part::Inlines(rest));
                    self.push(close!(b"],["), Part::Inlines(&cite.1));
                    return Part::Citations(&cite.0);
                }
                Inline::Note(blocks) => {
                    self.out.extend_from_slice(open!("Note"));
                    self.push(close!(b"]},"), Part::Inlines(rest));
                    return Part::Blocks(blocks);
                }
                leaf => {
                    match leaf {
                        Inline::Str(text) => {
                            self.out.text(OPEN);
                            write_escaped_bytes(self.out, text);
                            self.out.text(CLOSE);
                        }
                        Inline::Code(code) => self.leaf(open!("Code"), &code.0, &code.1),
                        Inline::Math(kind, text) => self.leaf(open!("Math"), kind, text),
                        Inline::RawInline(raw) => self.leaf(open!("RawInline"), &raw.0, &raw.1),
                        Inline::Space => self.out.extend_from_slice(SPACE),
                        Inline::SoftBreak => self.out.extend_from_slice(SOFT_BREAK),
                        _ => self.out.extend_from_slice(b"{\"t\":\"LineBreak\"},"),
                    }
                    items = rest;
                    continue;
                }
            };
            self.out.extend_from_slice(open);
            items = self.words(children);
            if items.is_empty() {
                close.write_to(self.out);
                items = rest;
            } else {
                self.push(close, Part::Inlines(rest));
            }
        }
    }

    #[inline(never)]
    fn blocks(&mut self, mut items: &'a [Block]) -> Part<'a> {
        while let [item, rest @ ..] = items {
            let (close, children) = match item {
                Block::Plain(children) => {
                    self.out.text(b"{\"t\":\"Plain\",\"c\":[");
                    (close!(b"]},"), children)
                }
                Block::Para(children) => {
                    self.out.text(b"{\"t\":\"Para\",\"c\":[");
                    (close!(b"]},"), children)
                }
                Block::Header(header) => {
                    self.out.extend_from_slice(open!("Header"));
                    header.0.write_to(self.out);
                    self.out.push(b',');
                    header.1.write_to(self.out);
                    self.out.extend_from_slice(b",[");
                    (close!(b"]]},"), &header.2)
                }
                Block::BlockQuote(blocks) => {
                    self.out.extend_from_slice(open!("BlockQuote"));
                    self.push(close!(b"]},"), Part::Blocks(rest));
                    items = blocks;
                    continue;
                }
                Block::Div(div) => {
                    self.out.extend_from_slice(open!("Div"));
                    div.0.write_to(self.out);
                    self.out.extend_from_slice(b",[");
                    self.push(close!(b"]]},"), Part::Blocks(rest));
                    items = &div.1;
                    continue;
                }
                Block::BulletList(items) => {
                    self.out.extend_from_slice(open!("BulletList"));
                    self.push(close!(b"]},"), Part::Blocks(rest));
                    return Part::BlockLists(items);
                }
                Block::OrderedList(list) => {
                    self.out.extend_from_slice(open!("OrderedList"));
                    list.0.write_to(self.out);
                    self.out.extend_from_slice(b",[");
                    self.push(close!(b"]]},"), Part::Blocks(rest));
                    return Part::BlockLists(&list.1);
                }
                Block::DefinitionList(items) => {
                    self.out.extend_from_slice(open!("DefinitionList"));
                    self.push(close!(b"]},"), Part::Blocks(rest));
                    return Part::Definitions(items);
                }
                Block::LineBlock(lines) => {
                    self.out.extend_from_slice(open!("LineBlock"));
                    self.push(close!(b"]},"), Part::Blocks(rest));
                    return Part::InlineLists(lines);
                }
                Block::Table(table) => {
                    self.out.extend_from_slice(b"{\"t\":\"Table\",\"c\":");
                    self.push(close!(b"},"), Part::Blocks(rest));
                    return Part::Table(table);
                }
                Block::Figure(figure) if self.legacy_1_22 => {
                    self.push(close!(b","), Part::Blocks(rest));
                    return encode_figure_v1_22(&figure.0, &figure.1, &figure.2, self);
                }
                Block::Figure(figure) => {
                    self.out.extend_from_slice(open!("Figure"));
                    figure.0.write_to(self.out);
                    self.out.push(b',');
                    self.push(close!(b"]]},"), Part::Blocks(rest));
                    self.push(close!(b",["), Part::Blocks(&figure.2));
                    return Part::Caption(&figure.1);
                }
                leaf => {
                    match leaf {
                        Block::CodeBlock(code) => self.leaf(open!("CodeBlock"), &code.0, &code.1),
                        Block::RawBlock(raw) => self.leaf(open!("RawBlock"), &raw.0, &raw.1),
                        _ => self.out.extend_from_slice(b"{\"t\":\"HorizontalRule\"},"),
                    }
                    items = rest;
                    continue;
                }
            };
            let children = self.words(children);
            if !children.is_empty() {
                self.push(close, Part::Blocks(rest));
                return Part::Inlines(children);
            }
            close.write_to(self.out);
            items = rest;
        }
        Part::End
    }

    #[inline(never)]
    fn cells(&mut self, mut items: &'a [Cell]) -> Part<'a> {
        while let [cell, rest @ ..] = items {
            if cell.attr.is_empty()
                && cell.align == Alignment::AlignDefault
                && (cell.row_span, cell.col_span) == (1, 1)
            {
                self.out
                    .text(b"[[\"\",[],[]],{\"t\":\"AlignDefault\"},1,1,[");
            } else {
                self.out.push(b'[');
                let fields: [&dyn Encode; 4] =
                    [&cell.attr, &cell.align, &cell.row_span, &cell.col_span];
                for field in fields {
                    field.write_to(self.out);
                    self.out.push(b',');
                }
                self.out.push(b'[');
            }
            let [Block::Plain(children)] = cell.content.as_slice() else {
                self.push(close!(b"]],"), Part::Cells(rest));
                return Part::Blocks(&cell.content);
            };
            self.out.text(b"{\"t\":\"Plain\",\"c\":[");
            let children = self.words(children);
            if !children.is_empty() {
                self.push(close!(b"]}]],"), Part::Cells(rest));
                return Part::Inlines(children);
            }
            self.out.text(b"]}]],");
            items = rest;
        }
        Part::End
    }

    fn meta(&mut self, item: &'a MetaValue, rest: &'a [MetaValue]) -> Part<'a> {
        let rest = Part::Metas(rest);
        match item {
            MetaValue::MetaMap(map) => {
                self.out.extend_from_slice(b"{\"t\":\"MetaMap\",\"c\":");
                self.push(close!(b"},"), rest);
                Part::MetaMap(map)
            }
            MetaValue::MetaList(items) => {
                self.out.extend_from_slice(open!("MetaList"));
                self.push(close!(b"]},"), rest);
                Part::Metas(items)
            }
            MetaValue::MetaInlines(inlines) => {
                self.out.extend_from_slice(open!("MetaInlines"));
                self.push(close!(b"]},"), rest);
                Part::Inlines(inlines)
            }
            MetaValue::MetaBlocks(blocks) => {
                self.out.extend_from_slice(open!("MetaBlocks"));
                self.push(close!(b"]},"), rest);
                Part::Blocks(blocks)
            }
            MetaValue::MetaString(text) => {
                self.out.extend_from_slice(b"{\"t\":\"MetaString\",\"c\":");
                text.write_to(self.out);
                self.out.extend_from_slice(b"},");
                rest
            }
            MetaValue::MetaBool(flag) => {
                self.out.extend_from_slice(b"{\"t\":\"MetaBool\",\"c\":");
                flag.write_to(self.out);
                self.out.extend_from_slice(b"},");
                rest
            }
        }
    }

    /// Writes a constructor with two fields that cannot nest.
    fn leaf(&mut self, open: &'static [u8], first: &dyn Encode, text: &str) {
        self.out.extend_from_slice(open);
        first.write_to(self.out);
        self.out.text(b",");
        write_string_bytes(self.out, text);
        self.out.text(b"]},");
    }
}

/// Writes the head or the foot of a table.
pub(super) fn encode_rows(attr: &Attr, rows: &[Row], out: &mut Out<'_>) {
    out.push(b'[');
    attr.write_to(out);
    out.extend_from_slice(b",[");
    encode_part(Part::Rows(rows), out);
    out.extend_from_slice(b"]]");
}

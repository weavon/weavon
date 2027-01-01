//! The block parser. It reads the input line by line and builds a tree of
//! blocks, as the CommonMark reference implementations do. Inline content
//! stays raw text here; `convert` parses it later.

use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;
mod containers;
mod leaves;
mod lists;

pub(crate) use weavon_commonmark_cold::leaves::Align;
pub(crate) use weavon_commonmark_cold::lists::{NumStyle, alert_title};

use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroU32;

use weavon_ast::{Attr, Inline, Text};

use crate::inlines::LinkDef;
use crate::scan::is_space_or_tab;
use crate::sourcepos::{Anchor, BlockPos, CellPos, Point};
use crate::{Config, FastHashMap, attrs};
use leaves::{accepts_lines, html_block_ends};

mod incorporate;

/// Raw block text stored either as a zero-copy byte range into `Tree::source`
/// or as owned text when lines are non-contiguous, tab-expanded, or synthetic.
#[derive(Debug, Default)]
pub(crate) enum Content {
    #[default]
    Empty,
    Slice(u32, u32),
    Owned(Text),
    /// The finished inlines of a paragraph, from `Converter::parse_paragraphs`.
    Parsed(Box<[Inline]>),
}

impl Content {
    #[inline]
    pub(crate) fn as_str<'a>(&'a self, full: &'a str) -> &'a str {
        match self {
            Self::Empty | Self::Parsed(_) => "",
            Self::Slice(s, e) => full.get(*s as usize..*e as usize).unwrap_or(""),
            Self::Owned(t) => t.as_str(),
        }
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Empty | Self::Parsed(_) => 0,
            Self::Slice(s, e) => (*e - *s) as usize,
            Self::Owned(t) => t.len(),
        }
    }

    #[inline]
    pub(crate) fn clear(&mut self) {
        *self = Self::Empty;
    }

    pub(crate) fn advance_start(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        match self {
            Self::Empty | Self::Parsed(_) => {}
            Self::Slice(s, e) => {
                let ns = (*s as usize).saturating_add(n);
                if ns >= *e as usize {
                    *self = Self::Empty;
                } else {
                    *s = ns as u32;
                }
            }
            Self::Owned(t) => {
                if n >= t.len() {
                    *self = Self::Empty;
                } else {
                    *t = text_from(t.at(n..));
                }
            }
        }
    }

    #[inline]
    pub(crate) fn from_slice(start: usize, end: usize, full: &str) -> Self {
        if start >= end {
            Self::Empty
        } else if end <= u32::MAX as usize {
            Self::Slice(start as u32, end as u32)
        } else {
            Self::Owned(text_from(full.get(start..end).unwrap_or("")))
        }
    }

    fn push_line(&mut self, full: &str, start: usize, rest: &str, to_tab: usize, want_nl: bool) {
        let rest_end = start + rest.len();
        let sliceable = to_tab == 0
            && (!want_nl || full.as_bytes().get(rest_end) == Some(&b'\n'))
            && rest_end + usize::from(want_nl) <= u32::MAX as usize;
        if sliceable {
            let piece_end = (rest_end + usize::from(want_nl)) as u32;
            match self {
                Self::Empty => {
                    *self = Self::Slice(start as u32, piece_end);
                    return;
                }
                Self::Slice(_, e) if *e as usize == start => {
                    *e = piece_end;
                    return;
                }
                _ => {}
            }
        }
        let needed = rest.len() + to_tab + usize::from(want_nl);
        let text = match self {
            Self::Empty | Self::Parsed(_) => {
                let mut t = Text::default();
                if needed > 24 {
                    t.reserve(needed);
                }
                *self = Self::Owned(t);
                match self {
                    Self::Owned(t) => t,
                    _ => unreachable!(),
                }
            }
            Self::Slice(s, e) => {
                let existing = full.get(*s as usize..*e as usize).unwrap_or("");
                let mut t = Text::with_capacity(existing.len() + needed);
                t.push_str(existing);
                *self = Self::Owned(t);
                match self {
                    Self::Owned(t) => t,
                    _ => unreachable!(),
                }
            }
            Self::Owned(t) => t,
        };
        if to_tab > 0 {
            text.extend(std::iter::repeat_n(' ', to_tab));
        }
        text.push_str(rest);
        if want_nl {
            text.push('\n');
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListKind {
    Bullet(u8),
    /// The number style and the delimiter: `.`, `)` or `(` for two parentheses.
    Ordered(NumStyle, u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListData {
    pub(crate) kind: ListKind,
    pub(crate) start: i64,
    pub(crate) tight: bool,
    pub(crate) marker_offset: u32,
    pub(crate) padding: u32,
    pub(crate) task: Option<bool>,
}

/// Boxed payload for `Kind::CodeBlock` so `Kind` stays compact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CodeBlockData {
    pub(crate) fenced: bool,
    pub(crate) fence_char: u8,
    pub(crate) fence_len: usize,
    pub(crate) fence_offset: usize,
    pub(crate) info: Text,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind {
    Document,
    BlockQuote,
    List(ListData),
    Item(ListData),
    Paragraph,
    Heading {
        level: i64,
        setext: bool,
    },
    ThematicBreak,
    /// A fenced or indented code block. The index points into `Tree::code_blocks`.
    CodeBlock(usize),
    HtmlBlock(u8),
    /// A pipe table. The index points into `Tree::tables`.
    Table(usize),
    FootnoteDef(String),
    Div {
        fence_len: usize,
    },
    DefList,
    /// A term and its definitions. The term is the content.
    DefItem {
        tight: bool,
    },
    Definition {
        indent: usize,
    },
}

#[derive(Debug)]
pub(crate) struct Node {
    pub(crate) kind: Kind,
    pub(crate) parent: usize,
    pub(crate) first_child: Option<Link>,
    pub(crate) last_child: Option<Link>,
    pub(crate) next: Option<Link>,
    pub(crate) previous: Option<Link>,
    pub(crate) child_count: u32,
    pub(crate) newest_blank: Option<Link>,
    pub(crate) open: bool,
    pub(crate) start_line: usize,
    pub(crate) source: Option<Box<BlockPos>>,
    /// Bytes of link definitions removed from the start of the inline text.
    pub(crate) content_origin: usize,
    pub(crate) depth: usize,
    pub(crate) content: Content,
    pub(crate) attr: Option<Box<Attr>>,
    /// Attributes from attribute lines before the block.
    pub(crate) block_attrs: Option<Box<attrs::Pairs>>,
    /// An empty paragraph that stays.
    pub(crate) keep: bool,
    /// For a list item: a blank line ends the item (`listItemBlanksAtEnd`).
    pub(crate) blank_end: bool,
    /// For a list item: a blank line is inside the item (`listItemBlanksInside`).
    pub(crate) blank_inside: bool,
    /// Paragraphs of only reference definitions that left the children. Upstream they stay
    /// children, so that an item with one continues after a blank line.
    pub(crate) removed_children: u32,
}

const _: () = assert!(std::mem::size_of::<Node>() <= 144);

impl Node {
    pub(crate) fn new(kind: Kind, parent: usize, start_line: usize, depth: usize) -> Self {
        Self {
            kind,
            parent,
            first_child: None,
            last_child: None,
            next: None,
            previous: None,
            child_count: 0,
            newest_blank: None,
            open: true,
            start_line,
            source: None,
            content_origin: 0,
            depth,
            content: Content::Empty,
            attr: None,
            block_attrs: None,
            keep: false,
            blank_end: false,
            blank_inside: false,
            removed_children: 0,
        }
    }

    pub(crate) fn set_attr(&mut self, attr: Attr) {
        self.attr = if attr.is_empty() {
            None
        } else {
            Some(Box::new(attr))
        };
    }

    pub(crate) fn id(&self) -> &str {
        self.attr.as_deref().map_or("", |a| a.id.as_str())
    }
}

/// The place of a node or of a blank line. The first place, 0, needs no link, because
/// it holds the document or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Link(NonZeroU32);

impl Link {
    fn to(index: usize) -> Option<Self> {
        u32::try_from(index)
            .ok()
            .and_then(NonZeroU32::new)
            .map(Self)
    }

    pub(crate) fn index(self) -> usize {
        self.0.get() as usize
    }
}

#[derive(Default)]
struct BlankLine {
    line: usize,
    previous: Option<Link>,
}

/// The cells of a pipe table.
#[derive(Debug, Default)]
pub(crate) struct TableData {
    pub(crate) aligns: Vec<Align>,
    pub(crate) header: Vec<Text>,
    pub(crate) rows: Vec<Vec<Text>>,
    pub(crate) positions: Vec<Vec<CellPos>>,
    /// The number of cells that the body rows hold in the source.
    pub(crate) cells: usize,
}

/// The result of block parsing.
pub(crate) struct Tree<'a> {
    pub(crate) source: Cow<'a, str>,
    pub(crate) nodes: Vec<Node>,
    pub(crate) refs: HashMap<Text, LinkDef>,
    pub(crate) tables: Vec<TableData>,
    pub(crate) code_blocks: Vec<CodeBlockData>,
    /// The footnote definitions, in the order in which they closed. A closed
    /// definition is not a child of a block, as in `Commonmark/Extensions/Footnote.hs`.
    pub(crate) notes: Vec<usize>,
}

struct Parser<'c> {
    config: &'c Config,
    /// The input ended: the finalizations of the open blocks run.
    at_end: bool,
    nodes: Vec<Node>,
    blank_lines: Vec<BlankLine>,
    tables: Vec<TableData>,
    code_blocks: Vec<CodeBlockData>,
    /// The open fenced divs, outermost first, with their fence lengths.
    /// Each entry has the node, the fence length and the index of the nearest
    /// entry below with a shorter fence, so that a search skips longer fences.
    open_divs: Vec<(usize, usize, Option<usize>)>,
    /// For each div that starts a chain of nested divs, the deepest open div of the chain.
    div_chain_end: FastHashMap<usize, usize>,
    /// The line number and the div that the closing fence of that line closes.
    div_close: Option<(usize, usize, Option<usize>)>,
    /// A run of spaces of the line that is known: start offset and end offset.
    spaces: Option<(usize, usize)>,
    /// The last line has no line ending (a metadata value).
    open_last_line: bool,
    full: &'c str,
    /// Byte offset of `self.line` within `self.full`.
    line_start: usize,
    /// Lines that an attribute group of an earlier line holds.
    skip_lines: usize,
    /// A task item with no text after its box takes the next line when that
    /// line is blank (`taskListItemBlockSpec` reads it in its start), so the
    /// line is no blank line of any container.
    skip_blank_line: bool,
    is_last_line: bool,
    refs: HashMap<Text, LinkDef>,
    notes: Vec<usize>,
    tip: usize,
    oldtip: usize,
    line: &'c str,
    line_columns: Vec<usize>,
    line_number: usize,
    offset: usize,
    column: usize,
    next_nonspace: usize,
    next_nonspace_column: usize,
    indent: usize,
    indented: bool,
    blank: bool,
    partially_consumed_tab: bool,
    all_closed: bool,
    last_matched_container: usize,
    pending_attrs: Option<attrs::Pairs>,
    /// The container and the last line of the last block of attribute lines.
    attr_block: Option<(usize, usize)>,
    /// The position of the last byte of the line that cannot be in a thematic break,
    /// computed lazily on the first thematic-break check for the current line.
    last_other: Option<Option<usize>>,
    /// Cached parsed cells for the current line when `continue_block` already
    /// validated a pipe table continuation row.
    pending_table_row: Option<Vec<leaves::ParsedCell>>,
}

/// Result of a block start.
#[derive(PartialEq, Eq)]
enum Start {
    None,
    Container,
    Leaf,
    Consumed,
}

/// Result of a block continuation.
#[derive(PartialEq, Eq)]
enum Continue {
    Matched,
    NotMatched,
    LineDone,
}

/// Parses blocks. With `open_last_line`, the last line of a text without a
/// final line ending has no line ending, as in a metadata value: block starts
/// that need a line ending do not match on it.
pub(crate) fn parse_with<'a>(text: &'a str, config: &Config, open_last_line: bool) -> Tree<'a> {
    parse_with_flags(text, config, open_last_line, false)
}

/// Parses blocks, optionally behaving as if one trailing `\n` were appended to
/// `text` without copying the input buffer.
pub(crate) fn parse_with_flags<'a>(
    text: &'a str,
    config: &Config,
    open_last_line: bool,
    extra_newline: bool,
) -> Tree<'a> {
    let source = if weavon_core::shared::has_byte(text, 0) {
        Cow::Owned(text.replace('\0', "\u{FFFD}"))
    } else {
        Cow::Borrowed(text)
    };
    let (nodes, refs, tables, code_blocks, notes) = {
        let full: &str = &source;
        // Room for the blocks of a dense text. The system backs only the used part with memory.
        let mut nodes = Vec::with_capacity((full.len() / 48).clamp(16, 32_768));
        nodes.push(Node::new(Kind::Document, 0, 1, 0));
        let mut parser = Parser {
            config,
            blank_lines: vec![BlankLine::default()],
            tables: Vec::new(),
            code_blocks: Vec::new(),
            open_divs: Vec::new(),
            div_chain_end: FastHashMap::default(),
            div_close: None,
            spaces: None,
            open_last_line: open_last_line && !extra_newline && !full.ends_with('\n'),
            full,
            line_start: 0,
            skip_lines: 0,
            skip_blank_line: false,
            is_last_line: false,
            nodes,
            refs: HashMap::new(),
            notes: Vec::new(),
            tip: 0,
            oldtip: 0,
            line: "",
            line_columns: Vec::new(),
            line_number: 0,
            offset: 0,
            column: 0,
            next_nonspace: 0,
            next_nonspace_column: 0,
            indent: 0,
            indented: false,
            blank: false,
            partially_consumed_tab: false,
            all_closed: true,
            last_matched_container: 0,
            pending_attrs: None,
            attr_block: None,
            last_other: None,
            pending_table_row: None,
            at_end: false,
        };
        let body = if extra_newline {
            full
        } else {
            full.strip_suffix('\n').unwrap_or(full)
        };
        loop {
            let end = line_end(body.as_bytes(), parser.line_start);
            let line = body.get(parser.line_start..end).unwrap_or("");
            parser.is_last_line = parser.open_last_line && end == body.len();
            if !parser.try_plain_line(line) {
                parser.incorporate_line(line);
            }
            if end == body.len() {
                break;
            }
            parser.line_start = end + 1;
        }
        parser.at_end = true;
        while parser.tip != 0 {
            let tip = parser.tip;
            parser.finalize(tip);
        }
        parser.finalize(0);
        (
            parser.nodes,
            parser.refs,
            parser.tables,
            parser.code_blocks,
            parser.notes,
        )
    };
    Tree {
        source,
        nodes,
        refs,
        tables,
        code_blocks,
        notes,
    }
}

fn line_end(bytes: &[u8], mut pos: usize) -> usize {
    const ONES: u128 = u128::from_le_bytes([1; 16]);
    while let Some(chunk) = bytes.get(pos..).and_then(|rest| rest.first_chunk::<16>()) {
        let zero_at_end = u128::from_le_bytes(*chunk) ^ (ONES * b'\n' as u128);
        let found = zero_at_end.wrapping_sub(ONES) & !zero_at_end & (ONES << 7);
        if found != 0 {
            return pos + (found.trailing_zeros() >> 3) as usize;
        }
        pos += 16;
    }
    while bytes.get(pos).is_some_and(|&b| b != b'\n') {
        pos += 1;
    }
    pos
}

impl<'c> Parser<'c> {
    fn byte(&self, pos: usize) -> u8 {
        self.line.as_bytes().get(pos).copied().unwrap_or(0)
    }

    fn kind(&self, index: usize) -> &Kind {
        self.nodes.get(index).map_or(&Kind::Document, |n| &n.kind)
    }

    fn last_child(&self, index: usize) -> Option<usize> {
        self.nodes.get(index)?.last_child.map(Link::index)
    }

    /// The last child that stays in the tree: an open footnote definition leaves
    /// the tree when it closes, so the child before it counts.
    fn last_block(&self, index: usize) -> Option<usize> {
        let last = self.last_child(index)?;
        if matches!(self.kind(last), Kind::FootnoteDef(_)) {
            self.nodes.get(last)?.previous.map(Link::index)
        } else {
            Some(last)
        }
    }

    fn link(&mut self, parent: usize, child: usize) {
        let Some(node) = self.nodes.get_mut(parent) else {
            return;
        };
        let previous = std::mem::replace(&mut node.last_child, Link::to(child));
        node.child_count += 1;
        self.set_next(parent, previous, Link::to(child));
        if let Some(node) = self.nodes.get_mut(child) {
            node.previous = previous;
            node.next = None;
        }
    }

    fn set_next(&mut self, parent: usize, node: Option<Link>, next: Option<Link>) {
        match node {
            Some(node) => self.nodes.at_mut(node.index()).next = next,
            None => self.nodes.at_mut(parent).first_child = next,
        }
    }

    fn set_previous(&mut self, parent: usize, node: Option<Link>, previous: Option<Link>) {
        match node {
            Some(node) => self.nodes.at_mut(node.index()).previous = previous,
            None => self.nodes.at_mut(parent).last_child = previous,
        }
    }

    fn unlink(&mut self, child: usize) {
        let Some(&Node {
            parent,
            next,
            previous,
            ..
        }) = self.nodes.get(child)
        else {
            return;
        };
        self.set_next(parent, previous, next);
        self.set_previous(parent, next, previous);
        self.nodes.at_mut(parent).child_count -= 1;
    }

    /// Puts a new node of the kind in the place of `old`, which has no parent then.
    fn replace(&mut self, old: usize, kind: Kind) -> usize {
        let index = self.nodes.len();
        let &Node {
            parent,
            next,
            previous,
            depth,
            ..
        } = self.nodes.at(old);
        let mut node = Node::new(kind, parent, self.line_number, depth);
        (node.previous, node.next) = (previous, next);
        self.nodes.push(node);
        self.set_next(parent, previous, Link::to(index));
        self.set_previous(parent, next, Link::to(index));
        index
    }

    fn push_blank(&mut self, index: usize, line: usize) {
        if let Some(node) = self.nodes.get_mut(index) {
            let blank = Link::to(self.blank_lines.len());
            let previous = std::mem::replace(&mut node.newest_blank, blank);
            self.blank_lines.push(BlankLine { line, previous });
        }
    }

    fn blanks_newest_first(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        let mut entry = self.nodes.get(index).and_then(|n| n.newest_blank);
        std::iter::from_fn(move || {
            let blank = self.blank_lines.get(entry?.index())?;
            entry = blank.previous;
            Some(blank.line)
        })
    }

    fn is_open(&self, index: usize) -> bool {
        self.nodes.get(index).is_some_and(|n| n.open)
    }

    fn parent(&self, index: usize) -> usize {
        self.nodes.get(index).map_or(0, |n| n.parent)
    }

    fn record_line(&mut self, index: usize, byte: usize) {
        if self.config.positions {
            let point = self.point(byte);
            if let Some(node) = self.nodes.get_mut(index) {
                node.source
                    .get_or_insert_with(|| Box::new(BlockPos::default()))
                    .add_line(point);
            }
        }
    }

    fn anchor_content(&mut self, index: usize, byte: usize) {
        if self.config.positions {
            let point = self.point(byte);
            if let Some(node) = self.nodes.get_mut(index) {
                let offset = node.content.len();
                node.source
                    .get_or_insert_with(|| Box::new(BlockPos::default()))
                    .anchors
                    .push(Anchor { offset, point });
            }
        }
    }

    fn add_line(&mut self) {
        let mut to_tab = 0;
        if self.partially_consumed_tab {
            self.offset += 1;
            to_tab = 4 - self.column % 4;
        }
        let tip = self.tip;
        if self.config.positions && matches!(self.kind(tip), Kind::Paragraph) {
            self.record_line(tip, self.offset);
            self.anchor_content(tip, self.offset);
        }
        let rest = self.line.get(self.offset..).unwrap_or("");
        let start = self.line_start + self.offset;
        let want_nl = !self.is_last_line;
        if let Some(node) = self.nodes.get_mut(tip) {
            node.content
                .push_line(self.full, start, rest, to_tab, want_nl);
        }
    }

    fn can_contain(&self, parent: usize, child: &Kind) -> bool {
        match self.kind(parent) {
            Kind::Document
            | Kind::BlockQuote
            | Kind::Item(_)
            | Kind::FootnoteDef(_)
            | Kind::Definition { .. }
            | Kind::Div { .. } => !matches!(child, Kind::Item(_)),
            Kind::List(_) => matches!(child, Kind::Item(_)),
            Kind::DefList => matches!(child, Kind::DefItem { .. }),
            Kind::DefItem { .. } => matches!(child, Kind::Definition { .. }),
            _ => false,
        }
    }

    fn add_child(&mut self, kind: Kind) -> usize {
        while !self.can_contain(self.tip, &kind) {
            let tip = self.tip;
            self.finalize(tip);
        }
        let parent = self.tip;
        let depth = self.nodes.get(parent).map_or(0, |n| n.depth) + 1;
        let index = self.nodes.len();
        self.nodes
            .push(Node::new(kind, parent, self.line_number, depth));
        self.link(parent, index);
        if let Some(pairs) = self.pending_attrs.take()
            && let Some(node) = self.nodes.get_mut(index)
        {
            node.block_attrs = Some(Box::new(pairs));
        }
        self.tip = index;
        let start = match self.kind(index) {
            Kind::CodeBlock(ci) if !self.code_blocks.at(*ci).fenced => self.offset,
            Kind::HtmlBlock(_) => self.offset,
            _ => self.next_nonspace,
        };
        self.record_line(index, start);
        index
    }

    fn close_unmatched_blocks(&mut self) {
        if !self.all_closed {
            while self.oldtip != self.last_matched_container {
                let parent = self.parent(self.oldtip);
                let oldtip = self.oldtip;
                self.finalize(oldtip);
                self.oldtip = parent;
            }
            self.all_closed = true;
        }
    }

    fn depth_ok(&self) -> bool {
        self.nodes.get(self.tip).map_or(0, |n| n.depth) + 2 < self.config.max_depth
    }
}

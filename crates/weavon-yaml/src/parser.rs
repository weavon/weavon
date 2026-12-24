//! The syntax layer: YAML text to an arena of raw nodes with unresolved
//! aliases.
//!
//! The parser reads block mappings and sequences, plain, quoted and block
//! scalars, flow collections, comments, anchors, aliases, tags and document
//! markers. It gives the error texts of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

mod block;
mod flow;
mod properties;
mod scalar;
mod unexpected;

use std::collections::HashMap;

use properties::{Handles, directives, first_content};
pub(crate) use properties::{full_tag_size, node_name};

use crate::error::{Fault, LineIndex, Result, first_line, is_printable};
use crate::{Limits, Style};

/// The place of a node in the arena of its document.
pub(crate) type NodeId = usize;

/// A node before alias expansion. `pos` is a byte position in the text.
pub(crate) struct Raw {
    pub(crate) pos: usize,
    pub(crate) tag: Option<String>,
    /// The anchor numbers of the node in the document.
    pub(crate) anchors: Vec<usize>,
    pub(crate) kind: RawKind,
}

pub(crate) enum RawKind {
    Scalar {
        text: String,
        style: Style,
    },
    Sequence(Vec<NodeId>),
    Mapping(Vec<(NodeId, NodeId)>),
    /// An alias, with the anchor number that its name refers to at its place.
    Alias(Option<usize>),
}

/// One document of the stream.
pub(crate) struct RawDocument {
    /// Each node of the document, and no other node.
    pub(crate) nodes: Vec<Raw>,
    pub(crate) root: NodeId,
    pub(crate) anchor_name_lengths: Vec<usize>,
}

/// Reads each document of the text. The text has no NUL character.
pub(crate) fn parse(text: &str, lines: &LineIndex<'_>, limits: Limits) -> Result<Vec<RawDocument>> {
    let mut documents = Vec::new();
    let mut pos = 0;
    let mut explicit = false;
    loop {
        let mut handles = Handles::new();
        if !explicit && first_content(text, pos).starts_with('%') {
            (pos, handles) = directives(text, pos, lines)?;
            explicit = true;
        }
        let mut end = pos;
        let mut next = None;
        let mut first = true;
        while end < text.len() {
            let rest = text.get(end..).unwrap_or("");
            let marker = marker(rest);
            if marker.is_some() && !(first && explicit) {
                next = marker;
                break;
            }
            first = false;
            end = next_line(text, end);
        }
        let mut parser = Parser::new(text.get(..end).unwrap_or(""), lines, pos, limits);
        parser.handles = handles;
        if let Some(root) = parser.document(explicit)? {
            documents.push(RawDocument {
                nodes: parser.nodes,
                root,
                anchor_name_lengths: parser
                    .anchor_definitions
                    .iter()
                    .map(|anchor| anchor.name.chars().count())
                    .collect(),
            });
        }
        pos = end.saturating_add(3);
        explicit = match next {
            None => return Ok(documents),
            Some(Marker::Start) => true,
            Some(Marker::End) => {
                let next = next_line(text, end);
                let line = text.get(..next).unwrap_or("");
                let mut after = Parser::new(line, lines, pos, limits);
                if after.finish_line().is_err() {
                    return Err(after.error(
                        after.pos,
                        "unexpected content after the document end marker (...)",
                    ));
                }
                pos = next;
                false
            }
        };
    }
}

/// Returns the position after the line at `pos` and its line break.
fn next_line(text: &str, pos: usize) -> usize {
    let len = first_line(text.get(pos..).unwrap_or("")).len();
    crate::steps::add(len + 1);
    pos.saturating_add(len).saturating_add(1).min(text.len())
}

#[derive(Clone, Copy)]
enum Marker {
    Start,
    End,
}

fn marker(line: &str) -> Option<Marker> {
    let kind = if line.starts_with("---") {
        Marker::Start
    } else if line.starts_with("...") {
        Marker::End
    } else {
        return None;
    };
    ends_token(byte_at(line, 3)).then_some(kind)
}

/// Returns the byte at a position, or `END` after the text.
fn byte_at(text: &str, pos: usize) -> u8 {
    text.as_bytes().get(pos).copied().unwrap_or(END)
}

/// The byte after the end of the text. The text itself has no NUL character.
const END: u8 = 0;

/// Pandoc takes the other Unicode spaces as text.
fn is_blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n')
}

/// Returns `true` for a byte that ends an indicator: a blank or the end.
fn ends_token(b: u8) -> bool {
    b == END || is_blank(b)
}

fn is_flow_indicator(b: u8) -> bool {
    matches!(b, b',' | b'[' | b']' | b'{' | b'}')
}

/// Returns the number of spaces at the start of a text.
fn indentation(text: &str) -> usize {
    text.len() - text.trim_start_matches(' ').len()
}

/// Removes the spaces and the tabs at the start of a text.
fn skip_blanks(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

/// The properties in front of a node.
#[derive(Default)]
struct Props {
    anchor: Option<usize>,
    tag: Option<String>,
    /// The position after the last property, which is the position of an empty
    /// node. It is 0 without a property.
    end: usize,
}

impl Props {
    /// Adds the properties of a later line. Returns `false` when both have
    /// an anchor or both have a tag.
    fn add(&mut self, more: Props) -> bool {
        if (self.anchor.is_some() && more.anchor.is_some())
            || (self.tag.is_some() && more.tag.is_some())
        {
            return false;
        }
        self.anchor = self.anchor.or(more.anchor);
        self.tag = self.tag.take().or(more.tag);
        self.end = more.end;
        true
    }

    fn is_empty(&self) -> bool {
        self.end == 0
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Eol,
    Comment,
    Colon,
    Flow,
}

/// Writes a character in single quotes, with the escapes that Pandoc uses.
fn shown(c: char) -> String {
    match c {
        '\'' => "'\\''".to_string(),
        '\\' => "'\\\\'".to_string(),
        '\t' => "'\\t'".to_string(),
        c if is_printable(c) => format!("'{c}'"),
        c => format!("U+{:04X}", u32::from(c)),
    }
}

#[derive(Clone, Copy)]
enum FlowKind {
    Sequence,
    Mapping,
}

#[derive(Default)]
struct FlowState {
    indent: usize,
    open: Vec<(FlowKind, usize)>,
    violation: Option<Fault>,
    /// `true` in a collection in the place of a key. Pandoc reports its errors
    /// with the texts of the block context.
    key: bool,
}

struct AnchorDefinition<'a> {
    name: &'a str,
    pos: usize,
    shadowed: Option<usize>,
}

struct Parser<'a, 'b> {
    text: &'a str,
    lines: &'b LineIndex<'a>,
    pos: usize,
    max_depth: usize,
    nodes: Vec<Raw>,
    anchors: HashMap<&'a str, usize>,
    anchor_definitions: Vec<AnchorDefinition<'a>>,
    /// The properties in front of a node, for its first key when the node is
    /// a block mapping.
    key_props: Option<Props>,
    flow: FlowState,
    handles: Handles,
}

impl<'a, 'b> Parser<'a, 'b> {
    fn new(text: &'a str, lines: &'b LineIndex<'a>, pos: usize, limits: Limits) -> Self {
        Parser {
            text,
            lines,
            pos,
            max_depth: limits.max_depth,
            nodes: Vec::new(),
            anchors: HashMap::new(),
            anchor_definitions: Vec::new(),
            key_props: None,
            flow: FlowState::default(),
            handles: Handles::new(),
        }
    }

    fn node(&mut self, pos: usize, kind: RawKind) -> NodeId {
        self.nodes.push(Raw {
            pos,
            tag: None,
            anchors: Vec::new(),
            kind,
        });
        self.nodes.len() - 1
    }

    fn scalar(&mut self, pos: usize, text: String, style: Style) -> NodeId {
        self.node(pos, RawKind::Scalar { text, style })
    }

    fn empty_scalar(&mut self, pos: usize) -> NodeId {
        self.scalar(pos, String::new(), Style::Plain)
    }

    fn define_anchor(&mut self, name: &'a str) -> usize {
        let id = self.anchor_definitions.len();
        self.anchor_definitions.push(AnchorDefinition {
            name,
            pos: self.pos,
            shadowed: self.anchors.insert(name, id),
        });
        id
    }

    /// Goes back to the start of `node`, which is the last complete node, and
    /// forgets the node and its anchors.
    fn rewind(&mut self, start: usize, node: NodeId) {
        while let Some(anchor) = self.anchor_definitions.pop_if(|anchor| anchor.pos > start) {
            match anchor.shadowed {
                Some(id) => self.anchors.insert(anchor.name, id),
                None => self.anchors.remove(anchor.name),
            };
        }
        self.nodes.truncate(node);
        self.pos = start;
    }

    fn rest(&self) -> &'a str {
        self.text.get(self.pos..).unwrap_or("")
    }

    fn slice(&self, start: usize, end: usize) -> &'a str {
        self.text.get(start..end).unwrap_or("")
    }

    /// The rest of the line at the position.
    fn line(&self) -> &'a str {
        first_line(self.rest())
    }

    /// The byte at the position, or `END`.
    fn peek(&self) -> u8 {
        byte_at(self.text, self.pos)
    }

    /// The byte after a one-byte character at the position, or `END`.
    fn peek_second(&self) -> u8 {
        byte_at(self.text, self.pos + 1)
    }

    fn peek_char(&self) -> Option<char> {
        self.rest().chars().next()
    }

    /// Moves over one byte of an indicator.
    fn bump(&mut self) {
        crate::steps::add(1);
        self.pos += 1;
    }

    fn eof(&self) -> bool {
        self.pos >= self.text.len()
    }

    fn at_comment_or_eol(&self) -> bool {
        matches!(self.peek(), END | b'\n' | b'#')
    }

    fn at_dash_item(&self) -> bool {
        self.peek() == b'-' && ends_token(self.peek_second())
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), b' ' | b'\t') {
            self.bump();
        }
    }

    fn skip_to_eol(&mut self) {
        let len = self.line().len();
        crate::steps::add(len);
        self.pos += len;
    }

    fn skip_blank_lines(&mut self) {
        loop {
            let start = self.pos;
            self.skip_spaces();
            if self.peek() == b'#' {
                self.skip_to_eol();
            }
            match self.peek() {
                b'\n' => self.pos += 1,
                END => return,
                _ => {
                    self.pos = start;
                    return;
                }
            }
        }
    }

    fn after_space(&self) -> bool {
        self.pos
            .checked_sub(1)
            .is_none_or(|before| is_blank(byte_at(self.text, before)))
    }

    /// Returns the number of spaces at the position. The position must be at
    /// the start of a line with content. A tab in the indentation is an error.
    fn indent_here(&self) -> Result<usize> {
        let n = indentation(self.rest());
        if byte_at(self.text, self.pos + n) == b'\t' {
            return Err(self.tab_error(self.pos + n));
        }
        Ok(n)
    }

    fn tab_error(&self, pos: usize) -> Fault {
        self.error(pos, "tabs cannot be used for indentation")
    }

    /// After enough spaces, a tab separates a scalar or a flow collection, but
    /// a tab cannot indent a block collection.
    fn enter_line(&mut self, parent: isize) -> Result<usize> {
        let start = self.pos;
        let n = indentation(self.rest());
        self.pos += n;
        if self.peek() == b'\t' && n as isize > parent {
            self.skip_spaces();
            if !(self.at_block_collection() || self.at_comment_or_eol()) {
                return Ok(n);
            }
        }
        self.pos = start;
        self.indent_here()?;
        self.pos += n;
        Ok(n)
    }

    fn column(&self, pos: usize) -> usize {
        self.lines.mark(pos).column.saturating_sub(1)
    }

    fn error(&self, pos: usize, message: impl Into<String>) -> Fault {
        self.lines.error(pos, message)
    }

    fn error_here(&self, message: &str) -> Fault {
        self.error(self.pos, message)
    }

    fn check_depth(&self, depth: usize) -> Result<()> {
        if depth > self.max_depth {
            Err(self.error_here("the YAML metadata is nested too deeply"))
        } else {
            Ok(())
        }
    }

    /// Goes to the next line. When there is other text, the position stays at
    /// that text and the result is an error.
    fn finish_line(&mut self) -> std::result::Result<(), ()> {
        self.skip_spaces();
        if self.peek() == b'#' && self.after_space() {
            self.skip_to_eol();
        }
        match self.peek() {
            END => Ok(()),
            b'\n' => {
                self.pos += 1;
                Ok(())
            }
            _ => Err(()),
        }
    }

    fn unexpected_here(&self) -> Fault {
        match self.peek_char() {
            Some(c) => self.error(self.pos, format!("unexpected {}", shown(c))),
            None => self.error_here("unexpected end of input"),
        }
    }

    /// Reads one document. `explicit` is `true` after a `---` marker, with
    /// the position after the marker. Returns `None` for a bare document
    /// with no content.
    fn document(&mut self, explicit: bool) -> Result<Option<NodeId>> {
        let mut context = Context::Block;
        if explicit {
            self.skip_spaces();
            if !self.at_comment_or_eol() {
                context = Context::Marker;
            }
        }
        if context == Context::Block {
            let after_marker = self.pos;
            if explicit {
                let _ = self.finish_line();
            }
            self.skip_blank_lines();
            if self.eof() {
                return Ok(explicit.then(|| self.empty_scalar(after_marker)));
            }
            self.enter_line(-1)?;
        }
        let root = self.block_node(-1, context, 0)?;
        self.skip_blank_lines();
        if !self.eof() {
            self.pos += self.indent_here()?;
            return Err(self.unexpected_line(None));
        }
        Ok(Some(root))
    }
}

/// Where a block node starts.
#[derive(Clone, Copy, PartialEq)]
enum Context {
    /// At the start of its own line.
    Block,
    /// At the start of its own line, as the value of a mapping key. After
    /// properties alone on that line, a list can start at the indentation
    /// of the key.
    BelowKey,
    /// On the line of its mapping key.
    AfterKey,
    /// On the line of a `---` marker.
    Marker,
}

impl Context {
    fn own_line(self) -> bool {
        matches!(self, Context::Block | Context::BelowKey)
    }
}

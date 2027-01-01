use super::decimal::{Decimal, number_end};
use super::fast::MAX_DEPTH;
use super::haskell::show_double;
use super::swar::{
    HIGHS, plain_end, starts_with_6, starts_with_10, starts_with_13, starts_with_16,
    starts_with_17, starts_with_37,
};
use super::unescape::unescape;
use crate::{OrderedMap, PANDOC_API_VERSION};

const VERSIONS: &[u8] = br#"{"pandoc-api-version":[1,"#;
/// The start of each document that the encoder writes.
const START: &[u8; 29] = br#"{"pandoc-api-version":[1,24],"#;
const _: () = assert!(matches!(PANDOC_API_VERSION, [1, 24]));

#[derive(Clone, Copy)]
enum Part {
    Nothing,
    String,
    Int,
    Width,
    Bool,
    Attr,
    ShortCaption,
    Inlines,
    Blocks,
    Cell,
    MetaValue,
    MetaMap,
    Pair,
    Link,
    Code,
    Span,
    Math,
    Quoted,
    Cite,
    QuoteType,
    MathType,
    Citation,
    Header,
    Div,
    OrderedList,
    DefItem,
    Figure,
    Table,
    ListAttributes,
    ListStyle,
    ListDelim,
    Caption,
    ColSpec,
    ColWidth,
    Alignment,
    Row,
    Rows,
    TableBody,
    StringList,
    PairList,
    BlockList,
    InlineList,
    Citations,
    ColSpecs,
    TableBodies,
    DefList,
    RowList,
    CellList,
    MetaList,
}

#[derive(Clone, Copy)]
enum NodeSet {
    OtherInlines,
    OtherBlocks,
    MetaValue,
    QuoteType,
    MathType,
    CitationMode,
    ListStyle,
    ListDelim,
    ColWidth,
    Alignment,
}

const PLAIN_CELL: &[u8; 37] = br#"[["",[],[]],{"t":"AlignDefault"},1,1,"#;

fn lookup_node(set: NodeSet, name: &str) -> Option<Part> {
    Some(match set {
        NodeSet::OtherInlines => match name {
            "Emph" | "Strong" | "Underline" | "Strikeout" | "Superscript" | "Subscript"
            | "SmallCaps" => Part::Inlines,
            "Code" => Part::Code,
            "Link" | "Image" => Part::Link,
            "Note" => Part::Blocks,
            "Span" => Part::Span,
            "Math" => Part::Math,
            "Quoted" => Part::Quoted,
            "Cite" => Part::Cite,
            "RawInline" => Part::Pair,
            "LineBreak" => Part::Nothing,
            _ => return None,
        },
        NodeSet::OtherBlocks => match name {
            "Header" => Part::Header,
            "BulletList" => Part::BlockList,
            "CodeBlock" => Part::Code,
            "Div" => Part::Div,
            "OrderedList" => Part::OrderedList,
            "BlockQuote" => Part::Blocks,
            "DefinitionList" => Part::DefList,
            "Figure" => Part::Figure,
            "RawBlock" => Part::Pair,
            "HorizontalRule" => Part::Nothing,
            "LineBlock" => Part::InlineList,
            "Table" => Part::Table,
            _ => return None,
        },
        NodeSet::MetaValue => crate::match_name! { name,
            "MetaInlines" => Part::Inlines,
            "MetaString" => Part::String,
            "MetaList" => Part::MetaList,
            "MetaMap" => Part::MetaMap,
            "MetaBlocks" => Part::Blocks,
            "MetaBool" => Part::Bool,
            _ => return None,
        },
        NodeSet::QuoteType => {
            if matches!(name, "SingleQuote" | "DoubleQuote") {
                Part::Nothing
            } else {
                return None;
            }
        }
        NodeSet::MathType => {
            if matches!(name, "DisplayMath" | "InlineMath") {
                Part::Nothing
            } else {
                return None;
            }
        }
        NodeSet::CitationMode => {
            if matches!(name, "AuthorInText" | "SuppressAuthor" | "NormalCitation") {
                Part::Nothing
            } else {
                return None;
            }
        }
        NodeSet::ListStyle => {
            if crate::is_name!(
                name,
                "DefaultStyle"
                    | "Example"
                    | "Decimal"
                    | "LowerRoman"
                    | "UpperRoman"
                    | "LowerAlpha"
                    | "UpperAlpha"
            ) {
                Part::Nothing
            } else {
                return None;
            }
        }
        NodeSet::ListDelim => {
            if matches!(name, "DefaultDelim" | "Period" | "OneParen" | "TwoParens") {
                Part::Nothing
            } else {
                return None;
            }
        }
        NodeSet::ColWidth => match name {
            "ColWidth" => Part::Width,
            "ColWidthDefault" => Part::Nothing,
            _ => return None,
        },
        NodeSet::Alignment => {
            if matches!(
                name,
                "AlignDefault" | "AlignLeft" | "AlignRight" | "AlignCenter"
            ) {
                Part::Nothing
            } else {
                return None;
            }
        }
    })
}

/// Returns `true` when `bytes` is a complete, canonical Pandoc AST JSON
/// document within the limit `max_depth`. The decoder and then the encoder give
/// the same bytes for such a document. A document with more than 128 levels of
/// arrays and objects gives `false` for each `max_depth`.
///
/// The function accepts no byte order mark, no white space between the values
/// and no bytes after the document. When a newline can follow the document,
/// remove the newline before the call.
pub fn is_canonical_pandoc_json(bytes: &[u8], max_depth: usize) -> bool {
    bytes.starts_with(START) && canonical_fields(bytes, max_depth).is_some()
}

/// Changes `bytes` to the text that the decoder and then the encoder give for
/// it, and returns the offset of that text. Only the API version can differ
/// from the text of [`is_canonical_pandoc_json`]. Returns `None` and changes
/// nothing when another part differs.
#[doc(hidden)]
pub fn rewrite_canonical_pandoc_json(bytes: &mut [u8], max_depth: usize) -> Option<usize> {
    let fields = canonical_fields(bytes, max_depth)?;
    let start = fields.checked_sub(START.len())?;
    bytes.get_mut(start..fields)?.copy_from_slice(START);
    Some(start)
}

/// The offset of the key `meta` in a document that is canonical from there on.
fn canonical_fields(bytes: &[u8], max_depth: usize) -> Option<usize> {
    let mut validator = Validator {
        bytes,
        high: 0,
        word: *br#"{"t":"Str","c":""#,
        space: *br#""},{"t":"Space"}"#,
    };
    let room = max_depth.min(MAX_DEPTH);
    let (fields, end) = validator.document(room)?;
    let whole =
        end == bytes.len() && (validator.high & HIGHS == 0 || std::str::from_utf8(bytes).is_ok());
    whole.then_some(fields)
}

struct Validator<'a> {
    bytes: &'a [u8],
    high: u64,
    /// On arm64, the compiler makes each 8-byte word of a constant with four
    /// instructions. One instruction loads both words of a field.
    word: [u8; 16],
    space: [u8; 16],
}

impl<'a> Validator<'a> {
    /// The offset of the key `meta` and the offset after the document.
    fn document(&mut self, room: usize) -> Option<(usize, usize)> {
        let room = room.checked_sub(1)?;
        let mut pos = self.eat_all(0, VERSIONS)?;
        pos = self
            .eat_all(pos, b"23")
            .or_else(|| self.eat_all(pos, b"24"))?;
        while let Some(next) = self.eat(pos, b',') {
            pos = self.int(next)?;
        }
        let fields = self.eat_all(pos, b"],")?;
        pos = self.eat_all(fields, br#""meta":"#)?;
        pos = self.meta_map(pos, room)?;
        pos = self.eat_all(pos, br#","blocks":"#)?;
        pos = self.blocks(pos, room)?;
        Some((fields, self.eat(pos, b'}')?))
    }

    #[inline(always)]
    fn eat(&self, pos: usize, byte: u8) -> Option<usize> {
        (self.bytes.get(pos) == Some(&byte)).then_some(pos + 1)
    }

    fn eat_all(&self, pos: usize, text: &[u8]) -> Option<usize> {
        let found = self.bytes.get(pos..)?.starts_with(text);
        found.then_some(pos + text.len())
    }

    fn part(&mut self, pos: usize, room: usize, part: Part) -> Option<usize> {
        match part {
            Part::Nothing => Some(pos),
            Part::String => self.string(pos),
            Part::Int => self.int(pos),
            Part::Width => self.width(pos),
            Part::Bool => self.boolean(pos),
            Part::Attr => self.attr(pos, room),
            Part::ShortCaption => self.short_caption(pos, room),
            Part::Inlines => self.inlines(pos, room),
            Part::Blocks => self.blocks(pos, room),
            Part::Cell => self.cell(pos, room),
            Part::MetaValue => self.node(pos, room, NodeSet::MetaValue),
            Part::MetaMap => self.meta_map(pos, room),
            Part::Pair => self.array(pos, room, &[Part::String, Part::String]),
            Part::Link => self.array(pos, room, &[Part::Attr, Part::Inlines, Part::Pair]),
            Part::Code => self.array(pos, room, &[Part::Attr, Part::String]),
            Part::Span => self.array(pos, room, &[Part::Attr, Part::Inlines]),
            Part::Math => self.array(pos, room, &[Part::MathType, Part::String]),
            Part::Quoted => self.array(pos, room, &[Part::QuoteType, Part::Inlines]),
            Part::Cite => self.array(pos, room, &[Part::Citations, Part::Inlines]),
            Part::QuoteType => self.node(pos, room, NodeSet::QuoteType),
            Part::MathType => self.node(pos, room, NodeSet::MathType),
            Part::Citation => self.citation(pos, room),
            Part::Header => self.array(pos, room, &[Part::Int, Part::Attr, Part::Inlines]),
            Part::Div => self.array(pos, room, &[Part::Attr, Part::Blocks]),
            Part::OrderedList => self.array(pos, room, &[Part::ListAttributes, Part::BlockList]),
            Part::DefItem => self.array(pos, room, &[Part::Inlines, Part::BlockList]),
            Part::Figure => self.array(pos, room, &[Part::Attr, Part::Caption, Part::Blocks]),
            Part::Table => self.array(
                pos,
                room,
                &[
                    Part::Attr,
                    Part::Caption,
                    Part::ColSpecs,
                    Part::Rows,
                    Part::TableBodies,
                    Part::Rows,
                ],
            ),
            Part::ListAttributes => {
                self.array(pos, room, &[Part::Int, Part::ListStyle, Part::ListDelim])
            }
            Part::ListStyle => self.node(pos, room, NodeSet::ListStyle),
            Part::ListDelim => self.node(pos, room, NodeSet::ListDelim),
            Part::Caption => self.array(pos, room, &[Part::ShortCaption, Part::Blocks]),
            Part::ColSpec => self.array(pos, room, &[Part::Alignment, Part::ColWidth]),
            Part::ColWidth => self.node(pos, room, NodeSet::ColWidth),
            Part::Alignment => self.node(pos, room, NodeSet::Alignment),
            Part::Row => self.array(pos, room, &[Part::Attr, Part::CellList]),
            Part::Rows => self.array(pos, room, &[Part::Attr, Part::RowList]),
            Part::TableBody => self.array(
                pos,
                room,
                &[Part::Attr, Part::Int, Part::RowList, Part::RowList],
            ),
            Part::StringList => self.list(pos, room, Part::String),
            Part::PairList => self.list(pos, room, Part::Pair),
            Part::BlockList => self.list(pos, room, Part::Blocks),
            Part::InlineList => self.list(pos, room, Part::Inlines),
            Part::Citations => self.list(pos, room, Part::Citation),
            Part::ColSpecs => self.list(pos, room, Part::ColSpec),
            Part::TableBodies => self.list(pos, room, Part::TableBody),
            Part::DefList => self.list(pos, room, Part::DefItem),
            Part::RowList => self.list(pos, room, Part::Row),
            Part::CellList => self.list(pos, room, Part::Cell),
            Part::MetaList => self.list(pos, room, Part::MetaValue),
        }
    }

    #[inline(never)]
    fn list(&mut self, mut pos: usize, room: usize, item: Part) -> Option<usize> {
        let room = room.checked_sub(1)?;
        pos = self.eat(pos, b'[')?;
        if let Some(end) = self.eat(pos, b']') {
            return Some(end);
        }
        loop {
            pos = self.part(pos, room, item)?;
            match self.bytes.get(pos)? {
                b',' => pos += 1,
                b']' => return Some(pos + 1),
                _ => return None,
            }
        }
    }

    #[inline(never)]
    fn array(&mut self, mut pos: usize, room: usize, parts: &[Part]) -> Option<usize> {
        let room = room.checked_sub(1)?;
        let mut before = b'[';
        for &part in parts {
            pos = self.eat(pos, before)?;
            pos = self.part(pos, room, part)?;
            before = b',';
        }
        self.eat(pos, b']')
    }

    #[inline(never)]
    fn citation(&mut self, mut pos: usize, room: usize) -> Option<usize> {
        let room = room.checked_sub(1)?;
        pos = self.eat_all(pos, br#"{"citationId":"#)?;
        pos = self.string(pos)?;
        pos = self.eat_all(pos, br#","citationPrefix":"#)?;
        pos = self.inlines(pos, room)?;
        pos = self.eat_all(pos, br#","citationSuffix":"#)?;
        pos = self.inlines(pos, room)?;
        pos = self.eat_all(pos, br#","citationMode":"#)?;
        pos = self.node(pos, room, NodeSet::CitationMode)?;
        pos = self.eat_all(pos, br#","citationNoteNum":"#)?;
        pos = self.int(pos)?;
        pos = self.eat_all(pos, br#","citationHash":"#)?;
        pos = self.int(pos)?;
        self.eat(pos, b'}')
    }

    #[inline(never)]
    fn cell(&mut self, pos: usize, room: usize) -> Option<usize> {
        if room >= 3 && starts_with_37(self.bytes.get(pos..)?, PLAIN_CELL) {
            let end = self.blocks(pos + PLAIN_CELL.len(), room - 1)?;
            self.eat(end, b']')
        } else {
            self.array(
                pos,
                room,
                &[
                    Part::Attr,
                    Part::Alignment,
                    Part::Int,
                    Part::Int,
                    Part::Blocks,
                ],
            )
        }
    }

    #[inline(never)]
    fn node(&mut self, pos: usize, room: usize, set: NodeSet) -> Option<usize> {
        let room = room.checked_sub(1)?;
        let tail = self.bytes.get(pos..)?;
        if !starts_with_6(tail, br#"{"t":""#) {
            return None;
        }
        let tail = &tail[6..];
        let q = tail.iter().take(16).position(|&b| b == b'"')?;
        let name = std::str::from_utf8(&tail[..q]).ok()?;
        let part = lookup_node(set, name)?;
        let rest = &tail[q..];
        let end = pos + 6 + q;
        if let Part::Nothing = part {
            return (rest.get(1) == Some(&b'}')).then_some(end + 2);
        }
        if !starts_with_6(rest, br#"","c":"#) {
            return None;
        }
        let end = self.part(end + 6, room, part)?;
        self.eat(end, b'}')
    }

    #[inline(never)]
    fn blocks(&mut self, mut pos: usize, room: usize) -> Option<usize> {
        let room = room.checked_sub(1)?;
        pos = self.eat(pos, b'[')?;
        if let Some(end) = self.eat(pos, b']') {
            return Some(end);
        }
        loop {
            let tail = self.bytes.get(pos..)?;
            let start = if starts_with_16(tail, br#"{"t":"Para","c":"#) {
                16
            } else if starts_with_17(tail, br#"{"t":"Plain","c":"#) {
                17
            } else {
                0
            };
            pos = if start == 0 {
                self.node(pos, room, NodeSet::OtherBlocks)?
            } else {
                let end = self.inlines(pos + start, room.checked_sub(1)?)?;
                self.eat(end, b'}')?
            };
            match self.bytes.get(pos)? {
                b',' => pos += 1,
                b']' => return Some(pos + 1),
                _ => return None,
            }
        }
    }

    #[inline(never)]
    fn inlines(&mut self, mut pos: usize, room: usize) -> Option<usize> {
        let room = room.checked_sub(1)?;
        pos = self.eat(pos, b'[')?;
        if let Some(end) = self.eat(pos, b']') {
            return Some(end);
        }
        if room == 0 {
            return None;
        }
        let bytes = self.bytes;
        let mut high = 0;
        loop {
            let tail = bytes.get(pos..)?;
            if starts_with_16(tail, &self.word) {
                let end = plain_end(bytes, pos + 16, &mut high);
                let after = bytes.get(end..)?;
                pos = if starts_with_16(after, &self.space) {
                    end + 16
                } else if after.starts_with(b"\"}") {
                    end + 2
                } else {
                    let end = self.string(pos + 15)?;
                    self.eat(end, b'}')?
                };
            } else if starts_with_13(tail, br#"{"t":"Space"}"#) {
                pos += 13;
            } else if starts_with_17(tail, br#"{"t":"SoftBreak"}"#) {
                pos += 17;
            } else {
                pos = self.node(pos, room, NodeSet::OtherInlines)?;
            }
            match bytes.get(pos)? {
                b',' => pos += 1,
                b']' => {
                    self.high |= high;
                    return Some(pos + 1);
                }
                _ => return None,
            }
        }
    }

    #[inline(never)]
    fn attr(&mut self, pos: usize, room: usize) -> Option<usize> {
        if room >= 2 && starts_with_10(self.bytes.get(pos..)?, br#"["",[],[]]"#) {
            return Some(pos + 10);
        }
        self.array(pos, room, &[Part::String, Part::StringList, Part::PairList])
    }

    #[inline(never)]
    fn string(&mut self, pos: usize) -> Option<usize> {
        let mut pos = self.eat(pos, b'"')?;
        loop {
            pos = plain_end(self.bytes, pos, &mut self.high);
            pos += match self.bytes.get(pos..)? {
                [b'"', ..] => return Some(pos + 1),
                [b'\\', b'"' | b'\\' | b'n' | b'r' | b't', ..] => 2,
                [b'\\', b'u', b'0', b'0', b'0', b'9' | b'a' | b'd', ..] => return None,
                [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    b'0' | b'1',
                    b'0'..=b'9' | b'a'..=b'f',
                    ..,
                ] => 6,
                _ => return None,
            };
        }
    }

    fn number(&self, pos: usize) -> Option<(usize, &'a str)> {
        let end = number_end(self.bytes, pos)?;
        let text = std::str::from_utf8(&self.bytes[pos..end]).ok()?;
        Some((end, text))
    }

    #[inline(never)]
    fn int(&self, pos: usize) -> Option<usize> {
        if let [b'0'..=b'9', b',' | b']' | b'}', ..] = self.bytes.get(pos..)? {
            return Some(pos + 1);
        }
        let (end, text) = self.number(pos)?;
        (text != "-0" && text.parse::<i64>().is_ok()).then_some(end)
    }

    #[inline(never)]
    fn width(&self, pos: usize) -> Option<usize> {
        if let Some((end, text)) = self.number(pos) {
            let value = Decimal::parse(text).to_f64();
            return (value.is_finite() && show_double(value) == text).then_some(end);
        }
        self.eat_all(pos, b"null")
            .or_else(|| self.eat_all(pos, br#""+inf""#))
            .or_else(|| self.eat_all(pos, br#""-inf""#))
    }

    #[inline(never)]
    fn boolean(&self, pos: usize) -> Option<usize> {
        self.eat_all(pos, b"true")
            .or_else(|| self.eat_all(pos, b"false"))
    }

    #[inline(never)]
    fn short_caption(&mut self, pos: usize, room: usize) -> Option<usize> {
        self.eat_all(pos, b"null")
            .or_else(|| self.inlines(pos, room))
    }

    #[inline(never)]
    fn meta_map(&mut self, mut pos: usize, room: usize) -> Option<usize> {
        let room = room.checked_sub(1)?;
        pos = self.eat(pos, b'{')?;
        if let Some(end) = self.eat(pos, b'}') {
            return Some(end);
        }
        let mut keys = OrderedMap::new();
        loop {
            let end = self.string(pos)?;
            let key = unescape(std::str::from_utf8(&self.bytes[pos + 1..end - 1]).ok()?)?;
            if keys.insert(key, ()).is_some() {
                return None;
            }
            pos = self.eat(end, b':')?;
            pos = self.node(pos, room, NodeSet::MetaValue)?;
            let Some(next) = self.eat(pos, b',') else {
                return self.eat(pos, b'}');
            };
            pos = next;
        }
    }
}

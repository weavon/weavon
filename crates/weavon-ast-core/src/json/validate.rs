//! A check for canonical Pandoc AST JSON in one pass.
//!
//! When [`is_canonical_pandoc_json`] returns `true`, the decoder accepts the
//! bytes, and the encoder writes the same bytes again. The caller can then copy
//! the input. For all other input the result is `false`, and the caller uses the
//! decoder and the encoder.

use super::decimal::{Decimal, number_end};
use super::haskell::show_double;
use super::swar::{
    HIGHS, plain_end, starts_with_6, starts_with_10, starts_with_13, starts_with_16,
    starts_with_17, starts_with_37,
};
use super::unescape::unescape;
use crate::{API_VERSION, Text};

/// The limit of the recursion, as in the one-pass decoder.
const MAX_DEPTH: usize = 128;

const START: &[u8] = br#"{"pandoc-api-version":[1,23,1,2],"meta":"#;
const _: () = assert!(
    API_VERSION[0] == 1 && API_VERSION[1] == 23 && API_VERSION[2] == 1 && API_VERSION[3] == 2
);

/// One part of the canonical text.
enum Part {
    /// No content. The constructor has only a name.
    Nothing,
    String,
    Int,
    /// The number of a `ColWidth`.
    Width,
    Bool,
    Attr,
    /// The short caption, which can be `null`.
    ShortCaption,
    Inlines,
    Blocks,
    Cell,
    MetaValue,
    MetaMap,
    /// A list with a different number of items in each document.
    List(&'static Part),
    /// An array with these parts.
    Array(&'static [Part]),
    /// An object. Each part has the text before it.
    Object(&'static [(&'static str, Part)]),
    /// One of these constructors.
    Node(&'static [(&'static str, Part)]),
}

use Part::{Array, Attr, Blocks, Inlines, Int, List, Node, Nothing, Object};

const PAIR: Part = Array(&[Part::String, Part::String]);
const LINK: Part = Array(&[Attr, Inlines, PAIR]);
const CODE: Part = Array(&[Attr, Part::String]);

/// The inline constructors that [`Validator::inlines`] does not read itself.
const INLINE: &[(&str, Part)] = &[
    ("Emph", Inlines),
    ("Strong", Inlines),
    ("Code", CODE),
    ("Link", LINK),
    ("Note", Blocks),
    ("Span", Array(&[Attr, Inlines])),
    ("Math", Array(&[MATH_TYPE, Part::String])),
    ("Quoted", Array(&[QUOTE_TYPE, Inlines])),
    ("Cite", Array(&[List(&CITATION), Inlines])),
    ("Image", LINK),
    ("RawInline", PAIR),
    ("LineBreak", Nothing),
    ("Underline", Inlines),
    ("Strikeout", Inlines),
    ("Superscript", Inlines),
    ("Subscript", Inlines),
    ("SmallCaps", Inlines),
];
const QUOTE_TYPE: Part = Node(&[("SingleQuote", Nothing), ("DoubleQuote", Nothing)]);
const MATH_TYPE: Part = Node(&[("DisplayMath", Nothing), ("InlineMath", Nothing)]);
const CITATION: Part = Object(&[
    (r#"{"citationId":"#, Part::String),
    (r#","citationPrefix":"#, Inlines),
    (r#","citationSuffix":"#, Inlines),
    (r#","citationMode":"#, CITATION_MODE),
    (r#","citationNoteNum":"#, Int),
    (r#","citationHash":"#, Int),
]);
const CITATION_MODE: Part = Node(&[
    ("AuthorInText", Nothing),
    ("SuppressAuthor", Nothing),
    ("NormalCitation", Nothing),
]);

/// The block constructors that [`Validator::blocks`] does not read itself.
const BLOCK: &[(&str, Part)] = &[
    ("Header", Array(&[Int, Attr, Inlines])),
    ("BulletList", List(&Blocks)),
    ("CodeBlock", CODE),
    ("Div", Array(&[Attr, Blocks])),
    ("OrderedList", Array(&[LIST_ATTRIBUTES, List(&Blocks)])),
    ("BlockQuote", Blocks),
    ("DefinitionList", List(&Array(&[Inlines, List(&Blocks)]))),
    ("Figure", Array(&[Attr, CAPTION, Blocks])),
    ("RawBlock", PAIR),
    ("HorizontalRule", Nothing),
    ("LineBlock", List(&Inlines)),
    (
        "Table",
        Array(&[
            Attr,
            CAPTION,
            List(&COL_SPEC),
            ROWS,
            List(&TABLE_BODY),
            ROWS,
        ]),
    ),
];
const LIST_ATTRIBUTES: Part = Array(&[
    Int,
    Node(&[
        ("DefaultStyle", Nothing),
        ("Example", Nothing),
        ("Decimal", Nothing),
        ("LowerRoman", Nothing),
        ("UpperRoman", Nothing),
        ("LowerAlpha", Nothing),
        ("UpperAlpha", Nothing),
    ]),
    Node(&[
        ("DefaultDelim", Nothing),
        ("Period", Nothing),
        ("OneParen", Nothing),
        ("TwoParens", Nothing),
    ]),
]);
const CAPTION: Part = Array(&[Part::ShortCaption, Blocks]);
const COL_SPEC: Part = Array(&[
    ALIGNMENT,
    Node(&[("ColWidth", Part::Width), ("ColWidthDefault", Nothing)]),
]);
const ALIGNMENT: Part = Node(&[
    ("AlignDefault", Nothing),
    ("AlignLeft", Nothing),
    ("AlignRight", Nothing),
    ("AlignCenter", Nothing),
]);
const ROW: Part = Array(&[Attr, List(&Part::Cell)]);
const ROWS: Part = Array(&[Attr, List(&ROW)]);
const TABLE_BODY: Part = Array(&[Attr, Int, List(&ROW), List(&ROW)]);
const CELL: Part = Array(&[Attr, ALIGNMENT, Int, Int, Blocks]);
/// The text of [`CELL`] before the blocks, for a cell with no special property.
const PLAIN_CELL: &[u8; 37] = br#"[["",[],[]],{"t":"AlignDefault"},1,1,"#;

const META_VALUE: &[(&str, Part)] = &[
    ("MetaInlines", Inlines),
    ("MetaString", Part::String),
    ("MetaList", List(&Part::MetaValue)),
    ("MetaMap", Part::MetaMap),
    ("MetaBlocks", Blocks),
    ("MetaBool", Part::Bool),
];

/// Returns `true` when `bytes` is a complete, canonical Pandoc AST JSON
/// document in the limit `max_depth`. The decoder and then the encoder give
/// the same bytes for such a document.
///
/// The function accepts no byte order mark, no white space between the values
/// and no bytes after the document. When a newline can follow the document,
/// remove the newline before the call.
pub fn is_canonical_pandoc_json(bytes: &[u8], max_depth: usize) -> bool {
    let mut validator = Validator {
        bytes,
        high: 0,
        word: *br#"{"t":"Str","c":""#,
        space: *br#""},{"t":"Space"}"#,
    };
    let room = max_depth.min(MAX_DEPTH);
    validator.document(room) == Some(bytes.len())
        && (validator.high & HIGHS == 0 || std::str::from_utf8(bytes).is_ok())
}

/// Each method reads a value at `pos` and returns the index after the value.
/// It returns `None` when the value is not canonical, or when it needs more
/// than `room` levels of arrays and objects.
struct Validator<'a> {
    bytes: &'a [u8],
    /// The bits of all words that hold a part of a string. A bit of [`HIGHS`]
    /// shows that the document possibly has a byte that is not ASCII.
    high: u64,
    /// The text before a word, and the text between a word and the comma after
    /// a space. A comparison with a constant needs four times the instructions
    /// of a comparison with these fields.
    word: [u8; 16],
    space: [u8; 16],
}

impl<'a> Validator<'a> {
    fn document(&mut self, room: usize) -> Option<usize> {
        let room = room.checked_sub(1)?;
        let mut pos = self.eat_all(0, START)?;
        pos = self.meta_map(pos, room)?;
        pos = self.eat_all(pos, br#","blocks":"#)?;
        pos = self.blocks(pos, room)?;
        self.eat(pos, b'}')
    }

    #[inline(always)]
    fn eat(&self, pos: usize, byte: u8) -> Option<usize> {
        (self.bytes.get(pos) == Some(&byte)).then_some(pos + 1)
    }

    fn eat_all(&self, pos: usize, text: &[u8]) -> Option<usize> {
        let found = self.bytes.get(pos..)?.starts_with(text);
        found.then_some(pos + text.len())
    }

    fn part(&mut self, pos: usize, room: usize, part: &'static Part) -> Option<usize> {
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
            Part::MetaValue => self.node(pos, room, META_VALUE),
            Part::MetaMap => self.meta_map(pos, room),
            Part::List(item) => self.list(pos, room, item),
            Part::Array(parts) => self.array(pos, room, parts),
            Part::Object(fields) => self.object(pos, room, fields),
            Part::Node(names) => self.node(pos, room, names),
        }
    }

    #[inline(never)]
    fn list(&mut self, mut pos: usize, room: usize, item: &'static Part) -> Option<usize> {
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
    fn array(&mut self, mut pos: usize, room: usize, parts: &'static [Part]) -> Option<usize> {
        let room = room.checked_sub(1)?;
        let mut before = b'[';
        for part in parts {
            pos = self.eat(pos, before)?;
            pos = self.part(pos, room, part)?;
            before = b',';
        }
        self.eat(pos, b']')
    }

    #[inline(never)]
    fn object(
        &mut self,
        mut pos: usize,
        room: usize,
        fields: &'static [(&'static str, Part)],
    ) -> Option<usize> {
        let room = room.checked_sub(1)?;
        for (text, part) in fields {
            pos = self.eat_all(pos, text.as_bytes())?;
            pos = self.part(pos, room, part)?;
        }
        self.eat(pos, b'}')
    }

    #[inline(never)]
    fn cell(&mut self, pos: usize, room: usize) -> Option<usize> {
        if room >= 3 && starts_with_37(self.bytes.get(pos..)?, PLAIN_CELL) {
            let end = self.blocks(pos + PLAIN_CELL.len(), room - 1)?;
            self.eat(end, b']')
        } else {
            self.part(pos, room, &CELL)
        }
    }

    /// Reads `{"t":NAME}` or `{"t":NAME,"c":PART}` with a name from `names`.
    #[inline(never)]
    fn node(
        &mut self,
        pos: usize,
        room: usize,
        names: &'static [(&'static str, Part)],
    ) -> Option<usize> {
        let room = room.checked_sub(1)?;
        let tail = self.bytes.get(pos..)?;
        if !starts_with_6(tail, br#"{"t":""#) {
            return None;
        }
        let tail = &tail[6..];
        let (name, part) = names.iter().find(|(name, _)| {
            name.as_bytes().first() == tail.first()
                && tail.get(name.len()) == Some(&b'"')
                && tail.starts_with(name.as_bytes())
        })?;
        let rest = &tail[name.len()..];
        let end = pos + 6 + name.len();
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
                self.node(pos, room, BLOCK)?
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
                pos = self.node(pos, room, INLINE)?;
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
        self.array(pos, room, &[Part::String, List(&Part::String), List(&PAIR)])
    }

    /// Reads a string with the escapes that the encoder writes.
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

    /// Reads a number and returns the index after it and its text.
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

    /// Reads the metadata. Each key must be greater than the key before it.
    #[inline(never)]
    fn meta_map(&mut self, mut pos: usize, room: usize) -> Option<usize> {
        let room = room.checked_sub(1)?;
        pos = self.eat(pos, b'{')?;
        if let Some(end) = self.eat(pos, b'}') {
            return Some(end);
        }
        let mut previous: Option<Text> = None;
        loop {
            let end = self.string(pos)?;
            let key = unescape(std::str::from_utf8(&self.bytes[pos + 1..end - 1]).ok()?)?;
            if previous.is_some_and(|previous| previous >= key) {
                return None;
            }
            previous = Some(key);
            pos = self.eat(end, b':')?;
            pos = self.node(pos, room, META_VALUE)?;
            let Some(next) = self.eat(pos, b',') else {
                return self.eat(pos, b'}');
            };
            pos = next;
        }
    }
}

//! The encoder from the document model to JSON text, with the bytes of `aeson`.

mod blocks;
mod figure_v1_22;
mod inlines;
mod task;

use std::collections::BTreeMap;

use super::haskell::show_double;
use crate::{
    API_VERSION, Alignment, Attr, Block, Caption, Cell, Citation, CitationMode, ColSpec, ColWidth,
    Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Meta, MetaValue,
    Pandoc, QuoteType, Row, Table, TableBody, TableFoot, TableHead, Target, Text,
};
use task::{STRING_PART, Task, run, step};

/// A type that the encoder can write as JSON bytes (always valid UTF-8).
pub trait Encode {
    /// Appends the JSON bytes of the value.
    fn encode(&self, out: &mut Vec<u8>);
}

/// Appends a JSON string literal to a `String`. Only `"`, `\` and control characters get escapes.
pub fn write_string(out: &mut String, text: &str) {
    out.push('"');
    if !super::swar::has_special(text.as_bytes()) {
        out.push_str(text);
    } else {
        write_escaped_str_slow(out, text);
    }
    out.push('"');
}

#[cold]
#[inline(never)]
fn write_escaped_str_slow(out: &mut String, text: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut next = super::swar::find_special(bytes, 0);
    while let Some(index) = next {
        out.push_str(text.get(start..index).unwrap_or_default());
        let byte = bytes[index];
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            _ => {
                out.push_str("\\u00");
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 0xf)]));
            }
        }
        start = index + 1;
        next = super::swar::find_special(bytes, start);
    }
    out.push_str(text.get(start..).unwrap_or_default());
}

/// Appends a JSON string literal to a byte buffer.
fn write_string_bytes(out: &mut Vec<u8>, text: &str) {
    out.push(b'"');
    write_escaped_bytes(out, text);
    out.push(b'"');
}

/// Appends the escaped characters of a JSON string literal, without the
/// quotes. Each escape belongs to one ASCII byte, so the text of two parts
/// is the text of the whole.
fn write_escaped_bytes(out: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    if !super::swar::has_special(bytes) {
        out.extend_from_slice(bytes);
        return;
    }
    write_escaped_bytes_slow(out, text);
}

#[cold]
#[inline(never)]
fn write_escaped_bytes_slow(out: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    let Some(mut index) = super::swar::find_special(bytes, 0) else {
        out.extend_from_slice(bytes);
        return;
    };
    let mut start = 0;
    loop {
        let byte = bytes[index];
        let escape: &[u8] = match byte {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            _ => b"",
        };
        out.extend_from_slice(&bytes[start..index]);
        if escape.is_empty() {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            out.extend_from_slice(&[
                b'\\',
                b'u',
                b'0',
                b'0',
                HEX[usize::from(byte >> 4)],
                HEX[usize::from(byte & 0xf)],
            ]);
        } else {
            out.extend_from_slice(escape);
        }
        start = index + 1;
        match super::swar::find_special(bytes, start) {
            Some(next) => index = next,
            None => break,
        }
    }
    out.extend_from_slice(&bytes[start..]);
}

impl Encode for Text {
    fn encode(&self, out: &mut Vec<u8>) {
        write_string_bytes(out, self);
    }
}

impl Encode for i64 {
    fn encode(&self, out: &mut Vec<u8>) {
        if (0..=9).contains(self) {
            out.push(b'0' + *self as u8);
            return;
        }
        let mut buffer = [0u8; 20];
        let mut at = buffer.len();
        let mut rest = self.unsigned_abs();
        loop {
            at -= 1;
            buffer[at] = b'0' + (rest % 10) as u8;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        if *self < 0 {
            out.push(b'-');
        }
        out.extend_from_slice(&buffer[at..]);
    }
}

impl Encode for f64 {
    fn encode(&self, out: &mut Vec<u8>) {
        if self.is_nan() {
            out.extend_from_slice(b"null");
        } else if self.is_infinite() {
            out.extend_from_slice(if *self > 0.0 {
                b"\"+inf\""
            } else {
                b"\"-inf\""
            });
        } else {
            out.extend_from_slice(show_double(*self).as_bytes());
        }
    }
}

impl Encode for bool {
    fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(if *self { b"true" } else { b"false" });
    }
}

impl<T: Encode> Encode for Vec<T> {
    fn encode(&self, out: &mut Vec<u8>) {
        self.as_slice().encode(out);
    }
}

impl<T: Encode> Encode for [T] {
    fn encode(&self, out: &mut Vec<u8>) {
        out.push(b'[');
        for (index, item) in self.iter().enumerate() {
            if index > 0 {
                out.push(b',');
            }
            item.encode(out);
        }
        out.push(b']');
    }
}

impl<T: Encode> Encode for Option<T> {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Some(value) => value.encode(out),
            None => out.extend_from_slice(b"null"),
        }
    }
}

impl<A: Encode, B: Encode> Encode for (A, B) {
    fn encode(&self, out: &mut Vec<u8>) {
        out.push(b'[');
        self.0.encode(out);
        out.push(b',');
        self.1.encode(out);
        out.push(b']');
    }
}

/// Appends the items of an array, separated by commas.
macro_rules! array {
    ($out:expr, $first:expr $(, $rest:expr)* $(,)?) => {{
        $out.push(b'[');
        $first.encode($out);
        $( $out.push(b','); $rest.encode($out); )*
        $out.push(b']');
    }};
}

/// Appends `{"t":"TAG"` and, when there is content, `,"c":` and the content.
#[inline]
fn open_tag(out: &mut Vec<u8>, tag: &str) {
    out.extend_from_slice(b"{\"t\":\"");
    out.extend_from_slice(tag.as_bytes());
    out.push(b'"');
}

#[inline]
fn tag_only(out: &mut Vec<u8>, tag: &str) {
    open_tag(out, tag);
    out.push(b'}');
}

#[inline]
fn tag_with<T: Encode + ?Sized>(out: &mut Vec<u8>, tag: &str, content: &T) {
    open_tag(out, tag);
    out.extend_from_slice(b",\"c\":");
    content.encode(out);
    out.push(b'}');
}

impl Encode for Attr {
    #[inline]
    fn encode(&self, out: &mut Vec<u8>) {
        if self.is_empty() {
            out.extend_from_slice(b"[\"\",[],[]]");
            return;
        }
        out.push(b'[');
        self.id.encode(out);
        out.push(b',');
        self.classes.encode(out);
        out.push(b',');
        out.push(b'[');
        for (index, (key, value)) in self.attributes.iter().enumerate() {
            if index > 0 {
                out.push(b',');
            }
            out.push(b'[');
            write_string_bytes(out, key);
            out.push(b',');
            write_string_bytes(out, value);
            out.push(b']');
        }
        out.extend_from_slice(b"]]");
    }
}

impl Encode for Target {
    fn encode(&self, out: &mut Vec<u8>) {
        array!(out, self.url, self.title);
    }
}

impl Encode for Format {
    fn encode(&self, out: &mut Vec<u8>) {
        write_string_bytes(out, &self.0);
    }
}

impl Encode for ListAttributes {
    fn encode(&self, out: &mut Vec<u8>) {
        array!(out, self.start, self.style, self.delim);
    }
}

/// Implements `Encode` for an enumeration that `aeson` writes as `{"t": NAME}`.
macro_rules! encode_enum {
    ($type:ident { $($variant:ident),+ $(,)? }) => {
        impl Encode for $type {
            #[inline]
            fn encode(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(match self {
                    $($type::$variant => concat!("{\"t\":\"", stringify!($variant), "\"}").as_bytes(),)+
                });
            }
        }
    };
}

encode_enum!(ListNumberStyle {
    DefaultStyle,
    Example,
    Decimal,
    LowerRoman,
    UpperRoman,
    LowerAlpha,
    UpperAlpha
});
encode_enum!(ListNumberDelim {
    DefaultDelim,
    Period,
    OneParen,
    TwoParens
});
encode_enum!(QuoteType {
    SingleQuote,
    DoubleQuote
});
encode_enum!(MathType {
    DisplayMath,
    InlineMath
});
encode_enum!(CitationMode {
    AuthorInText,
    SuppressAuthor,
    NormalCitation
});
encode_enum!(Alignment {
    AlignLeft,
    AlignRight,
    AlignCenter,
    AlignDefault
});

impl Encode for ColWidth {
    #[inline]
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            ColWidth::ColWidth(width) => {
                out.extend_from_slice(b"{\"t\":\"ColWidth\",\"c\":");
                width.encode(out);
                out.push(b'}');
            }
            ColWidth::ColWidthDefault => out.extend_from_slice(b"{\"t\":\"ColWidthDefault\"}"),
        }
    }
}

impl Encode for ColSpec {
    fn encode(&self, out: &mut Vec<u8>) {
        array!(out, self.align, self.width);
    }
}

/// Implements `Encode` with the explicit stack for a type that can nest.
macro_rules! encode_with_stack {
    ($($type:ty => $task:expr;)+) => {
        $(
            impl Encode for $type {
                fn encode(&self, out: &mut Vec<u8>) {
                    run(($task)(self), out);
                }
            }
        )+
    };
}

encode_with_stack! {
    Block => Task::Block;
    Inline => Task::Inline;
    MetaValue => Task::Meta;
    Citation => Task::Citation;
    Table => Task::Table;
    Caption => Task::Caption;
    TableHead => Task::Head;
    TableFoot => Task::Foot;
    BTreeMap<Text, MetaValue> => Task::MetaMap;
    Row => Task::Row;
    Cell => Task::Cell;
    TableBody => Task::Body;
}

impl Encode for Meta {
    fn encode(&self, out: &mut Vec<u8>) {
        run(Task::MetaMap(&self.0), out);
    }
}

impl Encode for Pandoc {
    fn encode(&self, out: &mut Vec<u8>) {
        // The callback never fails, so the result is always `Ok`.
        let _ = encode_pandoc(self, out, usize::MAX, false, |_| Ok(()));
    }
}

/// Appends the Pandoc 1.22.2.1 JSON bytes of `doc` to `out`, downgrading every
/// `Block::Figure` across the entire document tree.
pub fn encode_pandoc_v1_22(doc: &Pandoc, out: &mut Vec<u8>) {
    let _ = encode_pandoc(doc, out, usize::MAX, true, |_| Ok(()));
}

/// The buffer size from which [`encode_pandoc_to`] writes to its sink.
const FLUSH_SIZE: usize = 64 << 10;

/// Writes the JSON text of `doc` to `writer` in pieces of about 64 KiB, so
/// that the whole text is never in memory. The bytes are those of
/// [`Encode::encode`].
pub fn encode_pandoc_to<W: std::io::Write + ?Sized>(
    doc: &Pandoc,
    writer: &mut W,
) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(FLUSH_SIZE + STRING_PART + 1024);
    encode_pandoc(doc, &mut out, FLUSH_SIZE, false, |out| {
        if out.len() >= FLUSH_SIZE {
            writer.write_all(out)?;
            out.clear();
        }
        Ok(())
    })?;
    writer.write_all(&out)
}

const _: () = assert!(
    API_VERSION[0] == 1 && API_VERSION[1] == 23 && API_VERSION[2] == 1 && API_VERSION[3] == 2
);

/// Appends the JSON bytes of `doc` to `out`, and calls `flush` after each
/// step of the encoder.
fn encode_pandoc(
    doc: &Pandoc,
    out: &mut Vec<u8>,
    flush_limit: usize,
    legacy_1_22: bool,
    mut flush: impl FnMut(&mut Vec<u8>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut stack = if doc.meta.0.is_empty() {
        if legacy_1_22 {
            out.extend_from_slice(b"{\"pandoc-api-version\":[1,22,2,1],\"meta\":{},\"blocks\":");
        } else {
            out.extend_from_slice(b"{\"pandoc-api-version\":[1,23,1,2],\"meta\":{},\"blocks\":");
        }
        vec![Task::Lit(b"}"), Task::Blocks(&doc.blocks)]
    } else {
        if legacy_1_22 {
            out.extend_from_slice(b"{\"pandoc-api-version\":[1,22,2,1],\"meta\":");
        } else {
            out.extend_from_slice(b"{\"pandoc-api-version\":[1,23,1,2],\"meta\":");
        }
        vec![
            Task::Lit(b"}"),
            Task::Blocks(&doc.blocks),
            Task::Lit(b",\"blocks\":"),
            Task::MetaMap(&doc.meta.0),
        ]
    };
    while let Some(task) = stack.pop() {
        step(task, &mut stack, out, flush_limit, legacy_1_22);
        flush(out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json<T: Encode + ?Sized>(value: &T) -> String {
        let mut out = Vec::new();
        value.encode(&mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn numbers_use_the_aeson_forms() {
        assert_eq!(json(&i64::MIN), "-9223372036854775808");
        assert_eq!(json(&0i64), "0");
        assert_eq!(json(&f64::NAN), "null");
        assert_eq!(json(&f64::INFINITY), "\"+inf\"");
        assert_eq!(json(&f64::NEG_INFINITY), "\"-inf\"");
        assert_eq!(json(&-0.0f64), "-0.0");
        assert_eq!(json(&1e23f64), "9.999999999999999e22");
    }

    /// A writer that keeps the size of the largest write.
    #[derive(Default)]
    struct Sizes {
        bytes: Vec<u8>,
        largest: usize,
    }

    impl std::io::Write for Sizes {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.largest = self.largest.max(buf.len());
            self.bytes.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_streaming_encoder_writes_long_strings_in_parts() {
        // 256 KiB strings with escapes, a control character on each part
        // boundary and characters of 2, 3 and 4 bytes.
        let unit = "ab\"c\\\n\u{1}\u{e9}\u{20ac}\u{1f600}xyz";
        let long: String = unit.repeat((256 << 10) / unit.len() + 1);
        let controls: String = "\u{1}".repeat(256 << 10);
        let text = |value: &str| Text::from(value);
        let mut meta = BTreeMap::new();
        meta.insert(text("big"), MetaValue::MetaString(text(&long)));
        let many_words: Vec<Inline> = (0..40_000)
            .flat_map(|index| [Inline::Str(text(&format!("w{index}"))), Inline::Space])
            .collect();
        let many_classes: Vec<Text> = (0..100_000).map(|i| text(&format!("c{i}"))).collect();
        let many_attrs: Vec<(Text, Text)> = (0..5_000)
            .map(|i| (text(&format!("k{i}")), text(&format!("v{i}"))))
            .collect();
        let doc = Pandoc {
            meta: Meta(meta),
            blocks: vec![
                Block::CodeBlock(Box::new((Attr::default(), text(&long)))),
                Block::RawBlock(Box::new((Format(text("html")), text(&controls)))),
                Block::Div(Box::new((
                    Attr {
                        id: text("many"),
                        classes: many_classes,
                        attributes: many_attrs,
                    },
                    vec![],
                ))),
                Block::Para(vec![
                    Inline::Str(text(&long)),
                    Inline::Code(Box::new((Attr::default(), text(&controls)))),
                    Inline::Math(MathType::InlineMath, text(&long)),
                    Inline::RawInline(Box::new((Format(text("tex")), text(&long)))),
                ]),
                Block::Para(many_words),
                Block::CodeBlock(Box::new((Attr::default(), text("short")))),
            ],
        };
        let mut sizes = Sizes::default();
        encode_pandoc_to(&doc, &mut sizes).unwrap();
        assert_eq!(sizes.bytes, json(&doc).into_bytes());
        // The buffer holds less than one flush and one part of `\u00XX`.
        assert!(
            sizes.largest < FLUSH_SIZE + 6 * STRING_PART + 64,
            "{}",
            sizes.largest
        );
    }

    #[test]
    fn strings_escape_only_quotes_backslashes_and_controls() {
        let text = "a\u{1}\u{1f}\u{7f}\u{8}\u{c}\n\t<>&\u{e9}/\\\"\r";
        let escaped = "\"a\\u0001\\u001f\u{7f}\\u0008\\u000c\\n\\t<>&\u{e9}/\\\\\\\"\\r\"";
        assert_eq!(json(&Text::from(text)), escaped);
        let mut out = String::from("[");
        write_string(&mut out, text);
        assert_eq!(out, format!("[{escaped}"));
    }

    #[test]
    fn streaming_table_with_four_escaped_8k_attrs_respects_buffer_bound() {
        let escaped_8k = Text::from("\u{1}".repeat(STRING_PART));
        let big_attr = || Attr::new(escaped_8k.clone(), Vec::new(), Vec::new());
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Table(Box::new(Table {
                attr: big_attr(),
                caption: Caption::default(),
                col_specs: vec![],
                head: TableHead {
                    attr: big_attr(),
                    rows: vec![Row {
                        attr: big_attr(),
                        cells: vec![Cell {
                            attr: big_attr(),
                            content: vec![Block::Plain(vec![Inline::Str(escaped_8k.clone())])],
                            ..Default::default()
                        }],
                    }],
                },
                bodies: vec![TableBody {
                    attr: big_attr(),
                    row_head_columns: 0,
                    head: vec![],
                    body: vec![Row {
                        attr: big_attr(),
                        cells: vec![Cell {
                            attr: big_attr(),
                            content: vec![Block::Plain(vec![Inline::Str(escaped_8k.clone())])],
                            ..Default::default()
                        }],
                    }],
                }],
                foot: TableFoot {
                    attr: big_attr(),
                    rows: vec![],
                },
            }))],
        };
        let mut sizes = Sizes::default();
        encode_pandoc_to(&doc, &mut sizes).unwrap();
        assert_eq!(sizes.bytes, json(&doc).into_bytes());
        assert!(
            sizes.largest < FLUSH_SIZE + 6 * STRING_PART + 64,
            "streaming write {} exceeded bound {}",
            sizes.largest,
            FLUSH_SIZE + 6 * STRING_PART + 64
        );
    }

    #[test]
    fn nested_tables_and_notes_encode_on_64kib_stack() {
        // Unoptimized Windows MSVC debug frames carry x64 shadow space and
        // larger locals; keep the strict 64 KiB cap on Unix and release builds.
        let stack_size = if cfg!(all(windows, debug_assertions)) {
            256 * 1024
        } else {
            64 * 1024
        };
        let handle = std::thread::Builder::new()
            .stack_size(stack_size)
            .spawn(|| {
                // 10 nested tables.
                let mut block = Block::Plain(vec![Inline::Str(Text::from("leaf"))]);
                for _ in 0..10 {
                    block = Block::Table(Box::new(Table {
                        attr: Attr::default(),
                        caption: Caption::default(),
                        col_specs: vec![],
                        head: TableHead::default(),
                        bodies: vec![TableBody {
                            attr: Attr::default(),
                            row_head_columns: 0,
                            head: vec![],
                            body: vec![Row {
                                attr: Attr::default(),
                                cells: vec![Cell {
                                    content: vec![block],
                                    ..Default::default()
                                }],
                            }],
                        }],
                        foot: TableFoot::default(),
                    }));
                }
                let table_doc = Pandoc {
                    meta: Meta::default(),
                    blocks: vec![block],
                };
                let table_json = json(&table_doc);
                assert!(table_json.contains("\"leaf\""));

                // 10 nested notes.
                let mut note_block = Block::Para(vec![Inline::Str(Text::from("deep"))]);
                for _ in 0..10 {
                    note_block = Block::Para(vec![Inline::Note(vec![note_block])]);
                }
                let note_doc = Pandoc {
                    meta: Meta::default(),
                    blocks: vec![note_block],
                };
                let note_json = json(&note_doc);
                assert!(note_json.contains("\"deep\""));

                // Also verify deep BlockQuote / BulletList / Emph nesting on 64 KiB stack.
                let mut bq = Block::Para(vec![Inline::Str(Text::from("q"))]);
                for _ in 0..32 {
                    bq = Block::BlockQuote(vec![bq]);
                }
                let mut list = Block::Para(vec![Inline::Str(Text::from("l"))]);
                for _ in 0..32 {
                    list = Block::BulletList(vec![vec![list]]);
                }
                let mut emph = Inline::Str(Text::from("e"));
                for _ in 0..32 {
                    emph = Inline::Emph(vec![emph]);
                }
                let misc_doc = Pandoc {
                    meta: Meta::default(),
                    blocks: vec![bq, list, Block::Para(vec![emph])],
                };
                let misc_json = json(&misc_doc);
                assert!(misc_json.contains("\"q\""));
                assert!(misc_json.contains("\"l\""));
                assert!(misc_json.contains("\"e\""));
            })
            .expect("spawn 64 KiB stack thread");
        handle.join().expect("64 KiB stack encoding succeeded");
    }
}

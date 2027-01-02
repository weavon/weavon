//! The encoder from the document model to JSON text, with the bytes of `aeson`.

mod figure_v1_22;
mod out;
mod tree;
mod words;

use std::slice::from_ref;

use super::haskell::show_double;
use crate::{
    Alignment, Attr, Block, Caption, Cell, Citation, CitationMode, ColSpec, ColSpecs, ColWidth,
    Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Meta, MetaValue,
    OrderedMap, PANDOC_API_VERSION, Pandoc, QuoteType, Row, Table, TableBody, TableFoot, TableHead,
    Target, Text,
};
use out::Out;
use tree::{Encoder, Part, encode_part, encode_rows};

/// A type that the encoder can write as JSON bytes (always valid UTF-8).
pub trait Encode {
    fn write_to(&self, out: &mut Out<'_>);

    /// Appends the JSON bytes of the value.
    fn encode(&self, out: &mut Vec<u8>) {
        Out::append(out, |out| self.write_to(out));
    }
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
    let mut escaped = Vec::with_capacity(text.len() + 16);
    Out::append(&mut escaped, |out| write_escaped_bytes_slow(out, text));
    out.push_str(std::str::from_utf8(&escaped).unwrap_or_default());
}

/// Appends a JSON string literal to a byte buffer.
fn write_string_bytes(out: &mut Out<'_>, text: &str) {
    out.text(b"\"");
    write_escaped_word(out, text);
    out.text(b"\"");
}

/// Appends the escaped characters of a JSON string literal, without the
/// quotes. Each escape belongs to one ASCII byte, so the text of two parts
/// is the text of the whole.
#[inline(never)]
fn write_escaped_bytes(out: &mut Out<'_>, text: &str) {
    write_escaped_word(out, text);
}

/// The body of [`write_escaped_bytes`]. It is inlined, because the encoder runs
/// it for each word.
#[inline(always)]
fn write_escaped_word(out: &mut Out<'_>, text: &str) {
    let bytes = text.as_bytes();
    if !super::swar::has_special(bytes) {
        out.extend_from_slice(bytes);
        return;
    }
    write_escaped_bytes_slow(out, text);
}

#[cold]
#[inline(never)]
fn write_escaped_bytes_slow(out: &mut Out<'_>, text: &str) {
    let mut rest = text.as_bytes();
    while let Some((block, after)) = rest.split_first_chunk() {
        let special = super::swar::special_bits(u64::from_le_bytes(*block));
        let plain = special.trailing_zeros() as usize / 8;
        out.start_of(block, plain);
        if plain == block.len() {
            rest = after;
            continue;
        }
        write_escape(out, block[plain]);
        rest = &rest[plain + 1..];
    }
    for &byte in rest {
        if super::swar::is_special(byte) {
            write_escape(out, byte);
        } else {
            out.push(byte);
        }
    }
}

fn write_escape(out: &mut Out<'_>, byte: u8) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let short = match byte {
        b'"' | b'\\' => byte,
        b'\n' => b'n',
        b'\r' => b'r',
        b'\t' => b't',
        _ => {
            let (high, low) = (HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 0xf)]);
            out.text(&[b'\\', b'u', b'0', b'0', high, low]);
            return;
        }
    };
    out.text(&[b'\\', short]);
}

impl Encode for Text {
    fn write_to(&self, out: &mut Out<'_>) {
        write_string_bytes(out, self);
    }
}

impl Encode for i64 {
    fn write_to(&self, out: &mut Out<'_>) {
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
            out.text(b"-");
        }
        out.extend_from_slice(&buffer[at..]);
    }
}

impl Encode for f64 {
    fn write_to(&self, out: &mut Out<'_>) {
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
    fn write_to(&self, out: &mut Out<'_>) {
        out.extend_from_slice(if *self { b"true" } else { b"false" });
    }
}

impl<T: Encode> Encode for Vec<T> {
    fn write_to(&self, out: &mut Out<'_>) {
        self.as_slice().write_to(out);
    }
}

impl<T: Encode> Encode for [T] {
    fn write_to(&self, out: &mut Out<'_>) {
        out.push(b'[');
        for (index, item) in self.iter().enumerate() {
            if index > 0 {
                out.push(b',');
            }
            item.write_to(out);
        }
        out.push(b']');
    }
}

impl<T: Encode> Encode for Option<T> {
    fn write_to(&self, out: &mut Out<'_>) {
        match self {
            Some(value) => value.write_to(out),
            None => out.extend_from_slice(b"null"),
        }
    }
}

impl<A: Encode, B: Encode> Encode for (A, B) {
    fn write_to(&self, out: &mut Out<'_>) {
        out.push(b'[');
        self.0.write_to(out);
        out.push(b',');
        self.1.write_to(out);
        out.push(b']');
    }
}

impl<V: Encode> Encode for OrderedMap<V> {
    fn write_to(&self, out: &mut Out<'_>) {
        out.push(b'{');
        for (index, (key, value)) in self.iter().enumerate() {
            if index > 0 {
                out.push(b',');
            }
            key.write_to(out);
            out.push(b':');
            value.write_to(out);
        }
        out.push(b'}');
    }
}

/// Appends the items of an array, separated by commas.
macro_rules! array {
    ($out:expr, $first:expr $(, $rest:expr)* $(,)?) => {{
        $out.push(b'[');
        $first.write_to($out);
        $( $out.push(b','); $rest.write_to($out); )*
        $out.push(b']');
    }};
}

impl Encode for Attr {
    #[inline]
    fn write_to(&self, out: &mut Out<'_>) {
        if self.is_empty() {
            out.text(b"[\"\",[],[]]");
            return;
        }
        out.text(b"[");
        self.id.write_to(out);
        out.text(b",");
        self.classes.write_to(out);
        out.text(b",");
        self.attributes.write_to(out);
        out.text(b"]");
    }
}

impl Encode for Target {
    fn write_to(&self, out: &mut Out<'_>) {
        array!(out, self.url, self.title);
    }
}

impl Encode for Format {
    fn write_to(&self, out: &mut Out<'_>) {
        write_string_bytes(out, &self.0);
    }
}

impl Encode for ListAttributes {
    fn write_to(&self, out: &mut Out<'_>) {
        array!(out, self.start, self.style, self.delim);
    }
}

/// Gives each enumeration that `aeson` writes as `{"t": NAME}`, with its
/// variants, to the macro `$each`.
#[doc(hidden)]
#[macro_export]
macro_rules! json_enums {
    ($each:ident) => {
        $each!(ListNumberStyle {
            DefaultStyle,
            Example,
            Decimal,
            LowerRoman,
            UpperRoman,
            LowerAlpha,
            UpperAlpha
        });
        $each!(ListNumberDelim {
            DefaultDelim,
            Period,
            OneParen,
            TwoParens
        });
        $each!(QuoteType {
            SingleQuote,
            DoubleQuote
        });
        $each!(MathType {
            DisplayMath,
            InlineMath
        });
        $each!(CitationMode {
            AuthorInText,
            SuppressAuthor,
            NormalCitation
        });
        $each!(Alignment {
            AlignLeft,
            AlignRight,
            AlignCenter,
            AlignDefault
        });
    };
}

/// Implements `Encode` for an enumeration that `aeson` writes as `{"t": NAME}`.
macro_rules! encode_enum {
    ($type:ident { $($variant:ident),+ $(,)? }) => {
        impl Encode for $type {
            #[inline]
            fn write_to(&self, out: &mut Out<'_>) {
                out.extend_from_slice(match self {
                    $($type::$variant => concat!("{\"t\":\"", stringify!($variant), "\"}").as_bytes(),)+
                });
            }
        }
    };
}

crate::json_enums!(encode_enum);

impl Encode for ColWidth {
    #[inline]
    fn write_to(&self, out: &mut Out<'_>) {
        match self {
            ColWidth::ColWidth(width) => {
                out.extend_from_slice(b"{\"t\":\"ColWidth\",\"c\":");
                width.write_to(out);
                out.push(b'}');
            }
            ColWidth::ColWidthDefault => out.extend_from_slice(b"{\"t\":\"ColWidthDefault\"}"),
        }
    }
}

impl Encode for ColSpec {
    fn write_to(&self, out: &mut Out<'_>) {
        array!(out, self.align, self.width);
    }
}

impl Encode for ColSpecs {
    fn write_to(&self, out: &mut Out<'_>) {
        self.as_slice().write_to(out);
    }
}

/// Implements `Encode` with the explicit stack for a type that can nest.
macro_rules! encode_with_stack {
    ($($type:ty => |$value:ident| $part:expr;)+) => {
        $(
            impl Encode for $type {
                fn write_to(&self, out: &mut Out<'_>) {
                    let $value = self;
                    encode_part($part, out);
                }
            }
        )+
    };
}

encode_with_stack! {
    Block => |block| Part::Blocks(from_ref(block));
    Inline => |inline| Part::Inlines(from_ref(inline));
    MetaValue => |meta| Part::Metas(from_ref(meta));
    Citation => |citation| Part::Citations(from_ref(citation));
    Table => |table| Part::Table(table);
    Caption => |caption| Part::Caption(caption);
    Row => |row| Part::Rows(from_ref(row));
    Cell => |cell| Part::Cells(from_ref(cell));
    TableBody => |body| Part::Bodies(from_ref(body));
    Meta => |meta| Part::MetaMap(&meta.0);
}

impl Encode for TableHead {
    fn write_to(&self, out: &mut Out<'_>) {
        encode_rows(&self.attr, &self.rows, out);
    }
}

impl Encode for TableFoot {
    fn write_to(&self, out: &mut Out<'_>) {
        encode_rows(&self.attr, &self.rows, out);
    }
}

impl Encode for Pandoc {
    fn write_to(&self, out: &mut Out<'_>) {
        encode_pandoc(self, out, false);
    }
}

/// Appends the Pandoc 1.22.2.1 JSON bytes of `doc` to `out`, downgrading every
/// `Block::Figure` across the entire document tree.
pub fn encode_pandoc_v1_22(doc: &Pandoc, out: &mut Vec<u8>) {
    Out::append(out, |out| encode_pandoc(doc, out, true));
}

/// Writes the JSON text of `doc` to `writer` in pieces of about 64 KiB, so
/// that the whole text is never in memory. The bytes are those of
/// [`Encode::encode`].
pub fn encode_pandoc_to<W: std::io::Write + ?Sized>(
    doc: &Pandoc,
    mut writer: &mut W,
) -> std::io::Result<()> {
    Out::stream(&mut writer, |out| encode_pandoc(doc, out, false))
}

/// Appends the JSON text of `doc` up to its first block.
pub fn encode_head(doc: &Pandoc, out: &mut Vec<u8>) {
    Out::append(out, |out| encode_head_to(doc, out, false));
}

/// Appends the JSON text of `blocks` with a comma after each block but the last.
pub fn encode_blocks(blocks: &[Block], out: &mut Vec<u8>) {
    Out::append(out, |out| encode_part(Part::Blocks(blocks), out));
}

/// The JSON text of a document after its last block.
pub const TAIL: &[u8] = b"]}";

const _: () = assert!(matches!(PANDOC_API_VERSION, [1, 24]));

fn encode_head_to(doc: &Pandoc, out: &mut Out<'_>, legacy_1_22: bool) {
    out.extend_from_slice(if legacy_1_22 {
        b"{\"pandoc-api-version\":[1,22,2,1],\"meta\":"
    } else {
        b"{\"pandoc-api-version\":[1,24],\"meta\":"
    });
    Encoder::new(out, legacy_1_22).run(Part::MetaMap(&doc.meta.0));
    out.extend_from_slice(b",\"blocks\":[");
}

fn encode_pandoc(doc: &Pandoc, out: &mut Out<'_>, legacy_1_22: bool) {
    encode_head_to(doc, out, legacy_1_22);
    Encoder::new(out, legacy_1_22).run(Part::Blocks(&doc.blocks));
    out.extend_from_slice(TAIL);
}

#[cfg(test)]
mod tests {
    use super::*;

    const LARGEST_PIECE: usize = 72 << 10;
    const LONG: usize = 8 << 10;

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
        let mut meta = OrderedMap::new();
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
        assert!(sizes.largest <= LARGEST_PIECE, "{}", sizes.largest);
    }

    #[test]
    fn a_piece_can_end_at_each_place_of_the_text() {
        let word = |text: &str| Inline::Str(Text::from(text));
        let tail = vec![
            Block::BulletList(vec![
                vec![],
                vec![Block::Plain(vec![word("a"), Inline::Space])],
            ]),
            Block::Para(vec![
                Inline::Emph(vec![Inline::Note(vec![Block::Para(vec![word("\"")])])]),
                Inline::Link(Box::new((
                    Attr::new("id", vec!["c".into()], vec![("k".into(), "v,".into())]),
                    vec![Inline::LineBreak],
                    Target {
                        url: "u,".into(),
                        title: "".into(),
                    },
                ))),
            ]),
            Block::Table(Box::default()),
        ];
        let tail_length = json(&tail).len();
        for length in 0..tail_length + 64 {
            let filler = Text::from("x".repeat((68 << 10) - length));
            let mut blocks = vec![Block::Para(vec![Inline::Str(filler)])];
            blocks.extend(tail.iter().cloned());
            let doc = Pandoc {
                meta: Meta::default(),
                blocks,
            };
            let mut sizes = Sizes::default();
            encode_pandoc_to(&doc, &mut sizes).unwrap();
            assert!(sizes.bytes == json(&doc).into_bytes(), "{length}");
        }
    }

    #[test]
    fn the_streaming_encoder_stops_after_an_error_of_the_writer() {
        struct Full(usize);
        impl std::io::Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                self.0 += 1;
                Err(std::io::ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(vec![Inline::Str(Text::from("word"))]); 20_000],
        };
        for doc in [doc, Pandoc::default()] {
            let mut full = Full(0);
            let error = encode_pandoc_to(&doc, &mut full).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
            assert_eq!(full.0, 1);
        }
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

    fn plain_json(inlines: &[Inline]) -> String {
        let items: Vec<String> = inlines
            .iter()
            .map(|inline| match inline {
                Inline::Str(text) => {
                    let escape = |c: char| match c {
                        '"' | '\\' => format!("\\{c}"),
                        '\n' => "\\n".to_owned(),
                        '\r' => "\\r".to_owned(),
                        '\t' => "\\t".to_owned(),
                        '\0'..='\u{1f}' => format!("\\u{:04x}", u32::from(c)),
                        _ => c.to_string(),
                    };
                    let text: String = text.chars().map(escape).collect();
                    format!("{{\"t\":\"Str\",\"c\":\"{text}\"}}")
                }
                Inline::Space => "{\"t\":\"Space\"}".to_owned(),
                Inline::SoftBreak => "{\"t\":\"SoftBreak\"}".to_owned(),
                Inline::LineBreak => "{\"t\":\"LineBreak\"}".to_owned(),
                Inline::Emph(inner) => {
                    format!("{{\"t\":\"Emph\",\"c\":{}}}", plain_json(inner))
                }
                other => unreachable!("{other:?}"),
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    fn assert_plain_json(inlines: Vec<Inline>) {
        let expected = format!(
            "{{\"pandoc-api-version\":[1,24],\"meta\":{{}},\"blocks\":[{{\"t\":\"Para\",\"c\":{}}}]}}",
            plain_json(&inlines)
        );
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Para(inlines)],
        };
        assert_eq!(json(&doc), expected);
        let mut streamed = Vec::new();
        encode_pandoc_to(&doc, &mut streamed).unwrap();
        assert_eq!(String::from_utf8(streamed).unwrap(), expected);
    }

    #[test]
    fn each_character_is_correct_at_each_place_of_a_word() {
        let letters = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let special =
            ('\0'..='\u{7f}').chain(['\u{80}', '\u{e9}', '\u{a0}', '\u{2028}', '\u{1f600}']);
        let mut words = vec![Inline::Str(Text::default())];
        for c in special {
            for length in (0..=33).chain([48]) {
                for place in 0..=length {
                    let (before, after) = letters[..length].split_at(place);
                    words.push(Inline::Str(Text::from(format!("{before}{c}{after}"))));
                    if (length + place) % 3 != 0 {
                        words.push(Inline::Space);
                    }
                }
            }
        }
        words.extend((0..=100).map(|length| Inline::Str(Text::from("x".repeat(length)))));
        words.push(Inline::Str(Text::from(
            "long \"text\" ".repeat(3 * LONG / 12),
        )));
        assert_plain_json(words);
    }

    #[test]
    fn mixed_inlines_of_each_length_have_the_correct_commas() {
        let kinds = [
            Inline::Space,
            Inline::Str(Text::from("a")),
            Inline::SoftBreak,
            Inline::Str(Text::from("four")),
            Inline::Str(Text::from("twenty-four bytes long..")),
            Inline::Space,
            Inline::Str(Text::from("a \"quote\"")),
            Inline::LineBreak,
            Inline::Str(Text::from("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}")),
            Inline::Str(Text::default()),
            Inline::Emph(vec![Inline::Str(Text::from("in")), Inline::Space]),
            Inline::Emph(vec![]),
        ];
        let mut state = 7_usize;
        let mut random = |below: usize| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
            (state >> 8) % below
        };
        for length in 0..=200 {
            let widest = 3 + length % (kinds.len() - 2);
            assert_plain_json((0..length).map(|_| kinds[random(widest)].clone()).collect());
        }
        assert_plain_json((0..20_000).map(|_| kinds[random(5)].clone()).collect());
    }

    #[test]
    fn the_text_follows_the_bytes_of_the_buffer_and_stays_in_its_capacity() {
        for words in [0, 1, 40, 3_000] {
            let doc = Pandoc {
                meta: Meta::default(),
                blocks: vec![Block::Para(vec![Inline::Str(Text::from("word")); words])],
            };
            let text = json(&doc);
            for before in ["", "[", &"x".repeat(100_000)] {
                let mut out = Vec::with_capacity(before.len() + text.len() + (4 << 10));
                out.extend_from_slice(before.as_bytes());
                let start = out.as_ptr();
                doc.encode(&mut out);
                assert_eq!(out.as_ptr(), start);
                assert_eq!(out, format!("{before}{text}").as_bytes());
            }
        }
    }

    #[test]
    fn streaming_table_with_four_escaped_8k_attrs_respects_buffer_bound() {
        let escaped_8k = Text::from("\u{1}".repeat(LONG));
        let big_attr = || Attr::new(escaped_8k.clone(), Vec::new(), Vec::new());
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Table(Box::new(Table {
                attr: big_attr(),
                caption: Caption::default(),
                col_specs: ColSpecs::default(),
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
        assert!(sizes.largest <= LARGEST_PIECE, "{}", sizes.largest);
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
                        col_specs: ColSpecs::default(),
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

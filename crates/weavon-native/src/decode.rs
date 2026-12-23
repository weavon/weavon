use std::slice::Iter;

use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, Citation, CitationMode, ColSpec, ColWidth, Format,
    Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Meta, MetaValue, Pandoc,
    QuoteType, Row, Table, TableBody, TableFoot, TableHead, Target, Text,
};

use crate::value::{Value, align_from, delim_from, math_from, mode_from, quote_from, style_from};

enum Shape {
    List,
    Tuple,
    Con(&'static str),
    Rec(&'static str),
}

pub(crate) struct Decoder<'a> {
    rest: Iter<'a, Value>,
    levels_left: usize,
    failed: bool,
}

pub(crate) fn decode<'a, T>(
    value: &'a Value,
    levels: usize,
    read: fn(&mut Decoder<'a>) -> T,
) -> Option<T> {
    let mut decoder = Decoder {
        rest: std::slice::from_ref(value).iter(),
        levels_left: levels,
        failed: false,
    };
    let part = read(&mut decoder);
    (!decoder.failed).then_some(part)
}

impl<'a> Decoder<'a> {
    fn next(&mut self) -> Option<&'a Value> {
        let value = if self.failed { None } else { self.rest.next() };
        self.failed = value.is_none();
        value
    }

    fn take<T>(&mut self, read: fn(&'a Value) -> Option<T>) -> Option<T> {
        let part = self.next().and_then(read);
        self.failed = part.is_none();
        part
    }

    fn open(&mut self, shape: Shape) -> Iter<'a, Value> {
        let parts = match (self.next(), shape) {
            (Some(Value::List(parts)), Shape::List) | (Some(Value::Tuple(parts)), Shape::Tuple) => {
                parts
            }
            (Some(Value::Con(found, parts)), Shape::Con(name))
            | (Some(Value::Rec(found, parts)), Shape::Rec(name))
                if found == name =>
            {
                parts
            }
            _ => {
                self.failed = true;
                &[][..]
            }
        };
        std::mem::replace(&mut self.rest, parts.iter())
    }

    fn con<T>(&mut self, placeholder: T, read: fn(&mut Self, &str) -> Option<T>) -> T {
        let (name, args) = match self.next() {
            Some(Value::Con(name, args)) => (name.as_str(), args.as_slice()),
            _ => ("", &[][..]),
        };
        let rest = std::mem::replace(&mut self.rest, args.iter());
        let part = read(self, name);
        self.failed |= part.is_none();
        self.close(rest);
        part.unwrap_or(placeholder)
    }

    fn node<T>(&mut self, placeholder: T, read: fn(&mut Self, &str) -> Option<T>) -> T {
        self.failed |= self.levels_left == 0;
        self.levels_left = self.levels_left.saturating_sub(1);
        let part = self.con(placeholder, read);
        self.levels_left += 1;
        part
    }

    fn close(&mut self, rest: Iter<'a, Value>) {
        self.failed |= !self.rest.as_slice().is_empty();
        self.rest = rest;
    }

    fn within<T>(&mut self, shape: Shape, read: fn(&mut Self) -> T) -> T {
        let rest = self.open(shape);
        let part = read(self);
        self.close(rest);
        part
    }

    fn list<T>(&mut self, read: fn(&mut Self) -> T) -> Vec<T> {
        let rest = self.open(Shape::List);
        let mut parts = Vec::with_capacity(self.rest.as_slice().len());
        while !self.failed && !self.rest.as_slice().is_empty() {
            parts.push(read(self));
        }
        self.close(rest);
        parts
    }

    fn text(&mut self) -> Text {
        self.take(string).unwrap_or_default()
    }

    fn int(&mut self) -> i64 {
        self.take(int).unwrap_or_default()
    }

    fn variant<T>(&mut self, from: fn(&str) -> Option<T>, placeholder: T) -> T {
        let variant = self.take(nullary).and_then(from);
        self.failed = variant.is_none();
        variant.unwrap_or(placeholder)
    }

    fn attr(&mut self) -> Attr {
        self.within(Shape::Tuple, |this| Attr {
            id: this.text(),
            classes: this.list(Self::text),
            attributes: this
                .list(|this| this.within(Shape::Tuple, |this| (this.text(), this.text()))),
        })
    }

    fn target(&mut self) -> Target {
        self.within(Shape::Tuple, |this| Target {
            url: this.text(),
            title: this.text(),
        })
    }

    fn format(&mut self) -> Format {
        Format(self.within(Shape::Con("Format"), Self::text))
    }

    pub(crate) fn pandoc(&mut self) -> Pandoc {
        self.within(Shape::Con("Pandoc"), |this| Pandoc {
            meta: this.within(Shape::Rec("Meta"), |this| {
                Meta(this.within(Shape::Con("unMeta"), Self::meta_map))
            }),
            blocks: this.blocks(),
        })
    }

    fn meta_map(&mut self) -> std::collections::BTreeMap<Text, MetaValue> {
        let pairs = self.within(Shape::Con("fromList"), |this| {
            this.list(|this| this.within(Shape::Tuple, |this| (this.text(), this.meta_value())))
        });
        let mut map = std::collections::BTreeMap::new();
        for (key, value) in pairs {
            map.insert(key, value);
        }
        map
    }

    fn meta_value(&mut self) -> MetaValue {
        self.node(MetaValue::MetaBool(false), |this, name| {
            Some(weavon_ast::match_name! { name,
                "MetaMap" => MetaValue::MetaMap(this.meta_map()),
                "MetaList" => MetaValue::MetaList(this.list(Self::meta_value)),
                "MetaBool" => MetaValue::MetaBool(this.variant(bool_from, false)),
                "MetaString" => MetaValue::MetaString(this.text()),
                "MetaInlines" => MetaValue::MetaInlines(this.inlines()),
                "MetaBlocks" => MetaValue::MetaBlocks(this.blocks()),
                _ => return None,
            })
        })
    }

    pub(crate) fn blocks(&mut self) -> Vec<Block> {
        self.list(Self::block)
    }

    fn block_lists(&mut self) -> Vec<Vec<Block>> {
        self.list(Self::blocks)
    }

    pub(crate) fn block(&mut self) -> Block {
        self.node(Block::HorizontalRule, |this, name| {
            Some(weavon_ast::match_name! { name,
                "Plain" => Block::Plain(this.inlines()),
                "Para" => Block::Para(this.inlines()),
                "LineBlock" => Block::LineBlock(this.list(Self::inlines)),
                "CodeBlock" => Block::code_block(this.attr(), this.text()),
                "RawBlock" => Block::raw_block(this.format(), this.text()),
                "BlockQuote" => Block::BlockQuote(this.blocks()),
                "OrderedList" => Block::ordered_list(
                    this.within(Shape::Tuple, |this| ListAttributes {
                        start: this.int(),
                        style: this.variant(style_from, ListNumberStyle::DefaultStyle),
                        delim: this.variant(delim_from, ListNumberDelim::DefaultDelim),
                    }),
                    this.block_lists(),
                ),
                "BulletList" => Block::BulletList(this.block_lists()),
                "DefinitionList" => Block::DefinitionList(this.list(|this| {
                    this.within(Shape::Tuple, |this| (this.inlines(), this.block_lists()))
                })),
                "Header" => Block::header(this.int(), this.attr(), this.inlines()),
                "HorizontalRule" => Block::HorizontalRule,
                "Table" => Block::Table(Box::new(Table {
                    attr: this.attr(),
                    caption: this.caption(),
                    col_specs: this.list(Self::col_spec),
                    head: this.within(Shape::Con("TableHead"), |this| TableHead {
                        attr: this.attr(),
                        rows: this.rows(),
                    }),
                    bodies: this.list(Self::table_body),
                    foot: this.within(Shape::Con("TableFoot"), |this| TableFoot {
                        attr: this.attr(),
                        rows: this.rows(),
                    }),
                })),
                "Figure" => Block::figure(this.attr(), this.caption(), this.blocks()),
                "Div" => Block::div(this.attr(), this.blocks()),
                _ => return None,
            })
        })
    }

    fn caption(&mut self) -> Caption {
        self.within(Shape::Con("Caption"), |this| {
            let short = this.con(None, |this, name| match name {
                "Just" => Some(Some(this.inlines())),
                "Nothing" => Some(None),
                _ => None,
            });
            Caption {
                short,
                long: this.blocks(),
            }
        })
    }

    fn col_spec(&mut self) -> ColSpec {
        self.within(Shape::Tuple, |this| {
            let align = this.align();
            let width = this.con(ColWidth::ColWidthDefault, |this, name| match name {
                "ColWidth" => this.take(double).map(ColWidth::ColWidth),
                "ColWidthDefault" => Some(ColWidth::ColWidthDefault),
                _ => None,
            });
            ColSpec { align, width }
        })
    }

    fn align(&mut self) -> Alignment {
        self.variant(align_from, Alignment::AlignDefault)
    }

    fn table_body(&mut self) -> TableBody {
        self.within(Shape::Con("TableBody"), |this| TableBody {
            attr: this.attr(),
            row_head_columns: this.within(Shape::Con("RowHeadColumns"), Self::int),
            head: this.rows(),
            body: this.rows(),
        })
    }

    fn rows(&mut self) -> Vec<Row> {
        self.list(|this| {
            this.within(Shape::Con("Row"), |this| Row {
                attr: this.attr(),
                cells: this.list(Self::cell),
            })
        })
    }

    fn cell(&mut self) -> Cell {
        self.within(Shape::Con("Cell"), |this| Cell {
            attr: this.attr(),
            align: this.align(),
            row_span: this.within(Shape::Con("RowSpan"), Self::int),
            col_span: this.within(Shape::Con("ColSpan"), Self::int),
            content: this.blocks(),
        })
    }

    pub(crate) fn inlines(&mut self) -> Vec<Inline> {
        self.list(Self::inline)
    }

    pub(crate) fn inline(&mut self) -> Inline {
        self.node(Inline::Space, |this, name| {
            Some(weavon_ast::match_name! { name,
                "Str" => Inline::Str(this.text()),
                "Emph" => Inline::Emph(this.inlines()),
                "Underline" => Inline::Underline(this.inlines()),
                "Strong" => Inline::Strong(this.inlines()),
                "Strikeout" => Inline::Strikeout(this.inlines()),
                "Superscript" => Inline::Superscript(this.inlines()),
                "Subscript" => Inline::Subscript(this.inlines()),
                "SmallCaps" => Inline::SmallCaps(this.inlines()),
                "Quoted" => Inline::Quoted(
                    this.variant(quote_from, QuoteType::SingleQuote),
                    this.inlines(),
                ),
                "Cite" => Inline::cite(this.list(Self::citation), this.inlines()),
                "Code" => Inline::code(this.attr(), this.text()),
                "Space" => Inline::Space,
                "SoftBreak" => Inline::SoftBreak,
                "LineBreak" => Inline::LineBreak,
                "Math" => Inline::Math(this.variant(math_from, MathType::InlineMath), this.text()),
                "RawInline" => Inline::raw_inline(this.format(), this.text()),
                "Link" => Inline::link(this.attr(), this.inlines(), this.target()),
                "Image" => Inline::image(this.attr(), this.inlines(), this.target()),
                "Note" => Inline::Note(this.blocks()),
                "Span" => Inline::span(this.attr(), this.inlines()),
                _ => return None,
            })
        })
    }

    fn citation(&mut self) -> Citation {
        self.within(Shape::Rec("Citation"), |this| Citation {
            id: this.within(Shape::Con("citationId"), Self::text),
            prefix: this.within(Shape::Con("citationPrefix"), Self::inlines),
            suffix: this.within(Shape::Con("citationSuffix"), Self::inlines),
            mode: this.within(Shape::Con("citationMode"), |this| {
                this.variant(mode_from, CitationMode::NormalCitation)
            }),
            note_num: this.within(Shape::Con("citationNoteNum"), Self::int),
            hash: this.within(Shape::Con("citationHash"), Self::int),
        })
    }
}

fn bool_from(name: &str) -> Option<bool> {
    match name {
        "True" => Some(true),
        "False" => Some(false),
        _ => None,
    }
}

fn nullary(value: &Value) -> Option<&str> {
    match value {
        Value::Con(name, args) if args.is_empty() => Some(name),
        _ => None,
    }
}

fn string(value: &Value) -> Option<Text> {
    match value {
        Value::Str(text) => Some(text.clone()),
        Value::List(items) => {
            let mut out = Text::default();
            for item in items {
                let Value::Char(c) = item else {
                    return None;
                };
                out.push(*c);
            }
            Some(out)
        }
        _ => None,
    }
}

/// Reads an `Int` as `Read Int` does: an integer that is too large wraps.
fn int(value: &Value) -> Option<i64> {
    let Value::Num { negative, digits } = value else {
        return None;
    };
    let lower = digits.to_ascii_lowercase();
    let (radix, body) = if let Some(hex) = lower.strip_prefix("0x") {
        (16, hex)
    } else if let Some(octal) = lower.strip_prefix("0o") {
        (8, octal)
    } else {
        (10, lower.as_str())
    };
    let mut result: i64 = 0;
    for c in body.chars() {
        let digit = c.to_digit(radix)?;
        result = result
            .wrapping_mul(i64::from(radix))
            .wrapping_add(i64::from(digit));
    }
    Some(if *negative {
        result.wrapping_neg()
    } else {
        result
    })
}

/// Reads a `Double` as `Read Double` does.
fn double(value: &Value) -> Option<f64> {
    let (negative, magnitude) = match value {
        Value::Num { negative, digits } => (*negative, digits.as_str()),
        Value::Con(name, args) if args.is_empty() => (false, name.as_str()),
        _ => return None,
    };
    let number = match magnitude {
        "Infinity" => f64::INFINITY,
        "NaN" => f64::NAN,
        _ if is_radix_literal(magnitude) => radix_double(magnitude)?,
        _ if magnitude.starts_with(|c: char| c.is_ascii_digit()) => magnitude.parse().ok()?,
        _ => return None,
    };
    Some(if negative { -number } else { number })
}

/// Converts a hexadecimal or octal literal to the nearest `Double`, as
/// `fromRational` does. The radix is a power of two, so the value is the first
/// 128 bits, with one sticky bit for the dropped digits, times a power of two.
fn radix_double(literal: &str) -> Option<f64> {
    let (radix, body) = match literal.get(..2).map(str::to_ascii_lowercase).as_deref() {
        Some("0x") => (16_u32, literal.get(2..)?),
        Some("0o") => (8, literal.get(2..)?),
        _ => return None,
    };
    if body.is_empty() {
        return None;
    }
    let bits = radix.trailing_zeros();
    let mut top: u128 = 0;
    let mut dropped: i32 = 0;
    let mut sticky = false;
    for c in body.chars() {
        let digit = c.to_digit(radix)?;
        if dropped == 0 && top.leading_zeros() >= bits {
            top = (top << bits) | u128::from(digit);
        } else {
            dropped = dropped.saturating_add(bits as i32);
            sticky |= digit != 0;
        }
    }
    Some((top | u128::from(sticky)) as f64 * 2f64.powi(dropped))
}

fn is_radix_literal(digits: &str) -> bool {
    let lower = digits.get(..2).map(str::to_ascii_lowercase);
    matches!(lower.as_deref(), Some("0x" | "0o"))
}

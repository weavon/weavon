//! The generic form of a Haskell value, and the conversion from the document tree.
//!
//! The writer turns the tree into a [`Value`] and prints it. The reader parses
//! text into a [`Value`] and decodes it (see `decode.rs`).

use std::collections::BTreeMap;

use weavon_ast::json::{show_double, show_string};
use weavon_ast::slicing::EditExt as _;
use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, Citation, CitationMode, ColSpec, ColWidth, Format,
    Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, Meta, MetaValue, Pandoc,
    QuoteType, Row, Table, TableBody, TableFoot, TableHead, Target, Text,
};
use weavon_core::shared::text_from;

/// A Haskell value as `show` writes it and `read` reads it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// A constructor and its arguments, for example `Str "a"` or `Space`.
    Con(Text, Vec<Value>),
    Rec(Text, Vec<Value>),
    /// A list.
    List(Vec<Value>),
    /// A tuple.
    Tuple(Vec<Value>),
    /// A string. The text has no escapes.
    Str(Text),
    /// A character literal. Only the reader makes it, for a string as a list of characters.
    Char(char),
    /// A number. `digits` has no sign, for example `5`, `2.5`, `1.0e-3` or `Infinity`.
    Num {
        negative: bool,
        digits: Text,
    },
}

impl Value {
    pub(crate) fn field(&self) -> Option<(&str, &Value)> {
        match self {
            Value::Con(name, args) => Some((name, args.first()?)),
            _ => None,
        }
    }

    /// Returns `true` when the value needs no parentheses as a constructor argument.
    pub(crate) fn is_atom(&self) -> bool {
        match self {
            Value::Con(_, args) => args.is_empty(),
            Value::Num { negative, .. } => !negative,
            Value::Rec(..) | Value::List(_) | Value::Tuple(_) | Value::Str(_) | Value::Char(_) => {
                true
            }
        }
    }
}

/// Declares the constructor names of an enumeration in both directions.
macro_rules! enum_names {
    ($ty:ident, $to:ident, $from:ident: $($variant:ident),+ $(,)?) => {
        pub(crate) fn $to(value: $ty) -> &'static str {
            match value {
                $($ty::$variant => stringify!($variant),)+
            }
        }

        pub(crate) fn $from(name: &str) -> Option<$ty> {
            match name {
                $(stringify!($variant) => Some($ty::$variant),)+
                _ => None,
            }
        }
    };
}

enum_names!(ListNumberStyle, style_name, style_from: DefaultStyle, Example, Decimal, LowerRoman, UpperRoman, LowerAlpha, UpperAlpha);
enum_names!(ListNumberDelim, delim_name, delim_from: DefaultDelim, Period, OneParen, TwoParens);
enum_names!(QuoteType, quote_name, quote_from: SingleQuote, DoubleQuote);
enum_names!(MathType, math_name, math_from: DisplayMath, InlineMath);
enum_names!(CitationMode, mode_name, mode_from: AuthorInText, SuppressAuthor, NormalCitation);
enum_names!(Alignment, align_name, align_from: AlignLeft, AlignRight, AlignCenter, AlignDefault);

/// The tree is deeper than the nesting limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooDeep;

pub(crate) struct Builder {
    max_depth: usize,
    depth: usize,
    too_deep: bool,
    stack: Vec<Value>,
}

impl Builder {
    pub(crate) fn new(max_depth: usize) -> Self {
        Self {
            max_depth,
            depth: 0,
            too_deep: false,
            stack: Vec::new(),
        }
    }

    pub(crate) fn build<T: ?Sized>(
        &mut self,
        part: &T,
        push: fn(&mut Self, &T),
    ) -> Result<Value, TooDeep> {
        push(self, part);
        self.finish()
    }

    fn finish(&mut self) -> Result<Value, TooDeep> {
        match self.stack.pop() {
            Some(value) if !self.too_deep => Ok(value),
            _ => Err(TooDeep),
        }
    }

    fn enter(&mut self) -> bool {
        let open = !self.too_deep && self.depth < self.max_depth;
        if open {
            self.depth += 1;
        } else {
            self.too_deep = true;
            self.list(self.stack.len());
        }
        open
    }

    fn leave(&mut self, name: &str, count: usize) {
        self.depth -= 1;
        self.con(name, count);
    }

    fn args(&mut self, count: usize) -> Vec<Value> {
        self.stack
            .split_from(self.stack.len().saturating_sub(count))
    }

    fn con(&mut self, name: &str, count: usize) {
        let args = self.args(count);
        self.stack.push(Value::Con(text_from(name), args));
    }

    fn record(&mut self, name: &str, count: usize) {
        let fields = self.args(count);
        self.stack.push(Value::Rec(text_from(name), fields));
    }

    fn tuple(&mut self, count: usize) {
        let items = self.args(count);
        self.stack.push(Value::Tuple(items));
    }

    fn list(&mut self, from: usize) {
        let items = self.stack.split_from(from);
        self.stack.push(Value::List(items));
    }

    fn each<T>(&mut self, items: &[T], push: fn(&mut Self, &T)) {
        let from = self.stack.len();
        for item in items {
            if self.too_deep {
                break;
            }
            push(self, item);
        }
        self.list(from);
    }

    fn text(&mut self, text: &Text) {
        let shown = if self.too_deep {
            Text::default()
        } else {
            show_string(text).into()
        };
        self.stack.push(Value::Con(shown, Vec::new()));
    }

    fn int(&mut self, value: i64) {
        self.stack.push(Value::Num {
            negative: value < 0,
            digits: value.unsigned_abs().to_string().into(),
        });
    }

    fn double(&mut self, value: f64) {
        let shown = show_double(value);
        let digits = shown.trim_start_matches('-');
        self.stack.push(Value::Num {
            negative: digits.len() < shown.len(),
            digits: text_from(digits),
        });
    }

    fn pair(&mut self, (key, value): &(Text, Text)) {
        self.text(key);
        self.text(value);
        self.tuple(2);
    }

    fn attr(&mut self, attr: &Attr) {
        self.text(&attr.id);
        self.each(&attr.classes, Self::text);
        self.each(&attr.attributes, Self::pair);
        self.tuple(3);
    }

    fn target(&mut self, target: &Target) {
        self.text(&target.url);
        self.text(&target.title);
        self.tuple(2);
    }

    fn format(&mut self, format: &Format) {
        self.text(&format.0);
        self.con("Format", 1);
    }

    pub(crate) fn pandoc(&mut self, doc: &Pandoc) {
        self.meta(&doc.meta);
        self.blocks(&doc.blocks);
        self.con("Pandoc", 2);
    }

    pub(crate) fn meta(&mut self, meta: &Meta) {
        self.meta_map(&meta.0);
        self.con("unMeta", 1);
        self.record("Meta", 1);
    }

    fn meta_map(&mut self, map: &BTreeMap<Text, MetaValue>) {
        let from = self.stack.len();
        for (key, value) in map {
            if self.too_deep {
                break;
            }
            self.text(key);
            self.meta_value(value);
            self.tuple(2);
        }
        self.list(from);
        self.con("fromList", 1);
    }

    fn meta_value(&mut self, value: &MetaValue) {
        if !self.enter() {
            return;
        }
        let name = match value {
            MetaValue::MetaMap(map) => {
                self.meta_map(map);
                "MetaMap"
            }
            MetaValue::MetaList(items) => {
                self.each(items, Self::meta_value);
                "MetaList"
            }
            MetaValue::MetaBool(flag) => {
                self.con(if *flag { "True" } else { "False" }, 0);
                "MetaBool"
            }
            MetaValue::MetaString(text) => {
                self.text(text);
                "MetaString"
            }
            MetaValue::MetaInlines(inlines) => {
                self.inlines(inlines);
                "MetaInlines"
            }
            MetaValue::MetaBlocks(blocks) => {
                self.blocks(blocks);
                "MetaBlocks"
            }
        };
        self.leave(name, 1);
    }

    pub(crate) fn blocks(&mut self, blocks: &[Block]) {
        self.each(blocks, Self::block);
    }

    pub(crate) fn block(&mut self, block: &Block) {
        if !self.enter() {
            return;
        }
        let (name, count) = match block {
            Block::Plain(inlines) => {
                self.inlines(inlines);
                ("Plain", 1)
            }
            Block::Para(inlines) => {
                self.inlines(inlines);
                ("Para", 1)
            }
            Block::LineBlock(lines) => {
                self.each(lines, |this, line| this.inlines(line));
                ("LineBlock", 1)
            }
            Block::CodeBlock(b) => {
                self.attr(&b.0);
                self.text(&b.1);
                ("CodeBlock", 2)
            }
            Block::RawBlock(b) => {
                self.format(&b.0);
                self.text(&b.1);
                ("RawBlock", 2)
            }
            Block::BlockQuote(blocks) => {
                self.blocks(blocks);
                ("BlockQuote", 1)
            }
            Block::OrderedList(b) => {
                let (
                    ListAttributes {
                        start,
                        style,
                        delim,
                    },
                    items,
                ) = &**b;
                self.int(*start);
                self.con(style_name(*style), 0);
                self.con(delim_name(*delim), 0);
                self.tuple(3);
                self.each(items, |this, item| this.blocks(item));
                ("OrderedList", 2)
            }
            Block::BulletList(items) => {
                self.each(items, |this, item| this.blocks(item));
                ("BulletList", 1)
            }
            Block::DefinitionList(items) => {
                self.each(items, |this, (term, definitions)| {
                    this.inlines(term);
                    this.each(definitions, |this, blocks| this.blocks(blocks));
                    this.tuple(2);
                });
                ("DefinitionList", 1)
            }
            Block::Header(b) => {
                self.int(b.0);
                self.attr(&b.1);
                self.inlines(&b.2);
                ("Header", 3)
            }
            Block::HorizontalRule => ("HorizontalRule", 0),
            Block::Table(table) => {
                self.table(table);
                ("Table", 6)
            }
            Block::Figure(b) => {
                self.attr(&b.0);
                self.caption(&b.1);
                self.blocks(&b.2);
                ("Figure", 3)
            }
            Block::Div(b) => {
                self.attr(&b.0);
                self.blocks(&b.1);
                ("Div", 2)
            }
        };
        self.leave(name, count);
    }

    fn caption(&mut self, caption: &Caption) {
        match &caption.short {
            Some(inlines) => {
                self.inlines(inlines);
                self.con("Just", 1);
            }
            None => self.con("Nothing", 0),
        }
        self.blocks(&caption.long);
        self.con("Caption", 2);
    }

    fn table(&mut self, table: &Table) {
        let Table {
            attr,
            caption,
            col_specs,
            head,
            bodies,
            foot,
        } = table;
        self.attr(attr);
        self.caption(caption);
        self.each(col_specs, |this, ColSpec { align, width }| {
            this.con(align_name(*align), 0);
            match width {
                ColWidth::ColWidth(width) => {
                    this.double(*width);
                    this.con("ColWidth", 1);
                }
                ColWidth::ColWidthDefault => this.con("ColWidthDefault", 0),
            }
            this.tuple(2);
        });
        let TableHead { attr, rows } = head;
        self.rows(attr, rows, "TableHead");
        self.each(bodies, |this, body| {
            let TableBody {
                attr,
                row_head_columns,
                head,
                body,
            } = body;
            this.attr(attr);
            this.int(*row_head_columns);
            this.con("RowHeadColumns", 1);
            this.each(head, Self::row);
            this.each(body, Self::row);
            this.con("TableBody", 4);
        });
        let TableFoot { attr, rows } = foot;
        self.rows(attr, rows, "TableFoot");
    }

    fn rows(&mut self, attr: &Attr, rows: &[Row], name: &str) {
        self.attr(attr);
        self.each(rows, Self::row);
        self.con(name, 2);
    }

    fn row(&mut self, Row { attr, cells }: &Row) {
        self.attr(attr);
        self.each(cells, |this, cell| {
            let Cell {
                attr,
                align,
                row_span,
                col_span,
                content,
            } = cell;
            this.attr(attr);
            this.con(align_name(*align), 0);
            this.int(*row_span);
            this.con("RowSpan", 1);
            this.int(*col_span);
            this.con("ColSpan", 1);
            this.blocks(content);
            this.con("Cell", 5);
        });
        self.con("Row", 2);
    }

    fn inlines(&mut self, inlines: &[Inline]) {
        self.each(inlines, Self::inline);
    }

    pub(crate) fn inline(&mut self, inline: &Inline) {
        if !self.enter() {
            return;
        }
        let (name, count) = match inline {
            Inline::Str(text) => {
                self.text(text);
                ("Str", 1)
            }
            Inline::Emph(inlines)
            | Inline::Underline(inlines)
            | Inline::Strong(inlines)
            | Inline::Strikeout(inlines)
            | Inline::Superscript(inlines)
            | Inline::Subscript(inlines)
            | Inline::SmallCaps(inlines) => {
                self.inlines(inlines);
                let name = match inline {
                    Inline::Emph(_) => "Emph",
                    Inline::Underline(_) => "Underline",
                    Inline::Strong(_) => "Strong",
                    Inline::Strikeout(_) => "Strikeout",
                    Inline::Superscript(_) => "Superscript",
                    Inline::Subscript(_) => "Subscript",
                    _ => "SmallCaps",
                };
                (name, 1)
            }
            Inline::Quoted(kind, inlines) => {
                self.con(quote_name(*kind), 0);
                self.inlines(inlines);
                ("Quoted", 2)
            }
            Inline::Cite(b) => {
                self.each(&b.0, Self::citation);
                self.inlines(&b.1);
                ("Cite", 2)
            }
            Inline::Code(b) => {
                self.attr(&b.0);
                self.text(&b.1);
                ("Code", 2)
            }
            Inline::Space => ("Space", 0),
            Inline::SoftBreak => ("SoftBreak", 0),
            Inline::LineBreak => ("LineBreak", 0),
            Inline::Math(kind, text) => {
                self.con(math_name(*kind), 0);
                self.text(text);
                ("Math", 2)
            }
            Inline::RawInline(b) => {
                self.format(&b.0);
                self.text(&b.1);
                ("RawInline", 2)
            }
            Inline::Link(b) | Inline::Image(b) => {
                self.attr(&b.0);
                self.inlines(&b.1);
                self.target(&b.2);
                let link = matches!(inline, Inline::Link(_));
                (if link { "Link" } else { "Image" }, 3)
            }
            Inline::Note(blocks) => {
                self.blocks(blocks);
                ("Note", 1)
            }
            Inline::Span(b) => {
                self.attr(&b.0);
                self.inlines(&b.1);
                ("Span", 2)
            }
        };
        self.leave(name, count);
    }

    fn citation(&mut self, citation: &Citation) {
        let Citation {
            id,
            prefix,
            suffix,
            mode,
            note_num,
            hash,
        } = citation;
        self.text(id);
        self.con("citationId", 1);
        self.inlines(prefix);
        self.con("citationPrefix", 1);
        self.inlines(suffix);
        self.con("citationSuffix", 1);
        self.con(mode_name(*mode), 0);
        self.con("citationMode", 1);
        self.int(*note_num);
        self.con("citationNoteNum", 1);
        self.int(*hash);
        self.con("citationHash", 1);
        self.record("Citation", 6);
    }
}

/// Writes a value on one line, as the Haskell function `show` does.
pub(crate) fn show_value(value: &Value, in_argument: bool, out: &mut String) {
    match value {
        Value::Con(name, args) if args.is_empty() => out.push_str(name),
        Value::Con(name, args) => {
            parenthesize(in_argument, out, |out| {
                out.push_str(name);
                for arg in args {
                    out.push(' ');
                    show_value(arg, true, out);
                }
            });
        }
        Value::Rec(name, fields) => {
            parenthesize(in_argument, out, |out| {
                out.push_str(name);
                out.push_str(" {");
                for (index, (field, value)) in fields.iter().filter_map(Value::field).enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(field);
                    out.push_str(" = ");
                    show_value(value, false, out);
                }
                out.push('}');
            });
        }
        Value::List(items) => show_sequence('[', ']', items, out),
        Value::Tuple(items) => show_sequence('(', ')', items, out),
        Value::Str(text) => out.push_str(&show_string(text)),
        Value::Char(c) => out.push_str(&show_string(&c.to_string())),
        Value::Num { negative, digits } => {
            parenthesize(in_argument && *negative, out, |out| {
                if *negative {
                    out.push('-');
                }
                out.push_str(digits);
            });
        }
    }
}

fn parenthesize(needed: bool, out: &mut String, body: impl FnOnce(&mut String)) {
    if needed {
        out.push('(');
    }
    body(out);
    if needed {
        out.push(')');
    }
}

fn show_sequence(open: char, close: char, items: &[Value], out: &mut String) {
    out.push(open);
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        show_value(item, false, out);
    }
    out.push(close);
}

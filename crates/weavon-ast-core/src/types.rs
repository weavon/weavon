use crate::{ColSpecs, OrderedMap};

use compact_str::CompactString;

/// The string type of the document model.
///
/// Use this alias for each string that the tree holds. Short strings (up to
/// 24 bytes on 64-bit targets) are stored inline without a heap allocation.
pub type Text = CompactString;

/// Converts a string slice to a [`Text`] through one shared function, so that a
/// cold call site does not inline `CompactString::new`.
#[inline(never)]
pub fn text_from(s: &str) -> Text {
    Text::new(s)
}

/// The version of the document model, as `pandoc -t json` writes it.
pub const PANDOC_API_VERSION: &[i64] = &[1, 24];

/// A document: metadata and a list of blocks.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pandoc {
    /// The document metadata.
    pub meta: Meta,
    /// The document body.
    pub blocks: Vec<Block>,
}

/// Document metadata: a map from a field name to a value, in the order of the fields.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Meta(pub OrderedMap<MetaValue>);

impl Meta {
    /// Returns the value of a metadata field.
    pub fn get(&self, key: &str) -> Option<&MetaValue> {
        self.0.get(key)
    }

    /// Sets a metadata field and returns the value that it replaces.
    pub fn insert(&mut self, key: impl Into<Text>, value: MetaValue) -> Option<MetaValue> {
        self.0.insert(key.into(), value)
    }

    /// Returns `true` when there are no metadata fields.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A metadata value.
#[derive(Debug, Clone, PartialEq)]
pub enum MetaValue {
    /// A map from a field name to a value.
    MetaMap(OrderedMap<MetaValue>),
    /// A list of values.
    MetaList(Vec<MetaValue>),
    /// A Boolean value.
    MetaBool(bool),
    /// A plain string.
    MetaString(Text),
    /// Inline content.
    MetaInlines(Vec<Inline>),
    /// Block content.
    MetaBlocks(Vec<Block>),
}

/// A block element.
#[derive(Debug, PartialEq)]
pub enum Block {
    /// Plain text that is not a paragraph.
    Plain(Vec<Inline>),
    /// A paragraph.
    Para(Vec<Inline>),
    /// A block of lines. Each item is one line.
    LineBlock(Vec<Vec<Inline>>),
    /// A code block with attributes.
    CodeBlock(Box<(Attr, Text)>),
    /// A raw block in the given format.
    RawBlock(Box<(Format, Text)>),
    /// A block quote.
    BlockQuote(Vec<Block>),
    /// An ordered list: the list attributes and the items.
    OrderedList(Box<(ListAttributes, Vec<Vec<Block>>)>),
    /// A bullet list. Each item is a list of blocks.
    BulletList(Vec<Vec<Block>>),
    /// A definition list. Each item is a term and its definitions.
    DefinitionList(Vec<(Vec<Inline>, Vec<Vec<Block>>)>),
    /// A heading: the level, the attributes and the text.
    Header(Box<(i64, Attr, Vec<Inline>)>),
    /// A horizontal rule.
    HorizontalRule,
    /// A table.
    Table(Box<Table>),
    /// A figure: the attributes, the caption and the content.
    Figure(Box<(Attr, Caption, Vec<Block>)>),
    /// A generic block container with attributes.
    Div(Box<(Attr, Vec<Block>)>),
}

impl Block {
    /// Makes a [`Block::CodeBlock`].
    pub fn code_block(attr: Attr, text: Text) -> Self {
        Block::CodeBlock(Box::new((attr, text)))
    }

    /// Makes a [`Block::RawBlock`].
    pub fn raw_block(format: Format, text: Text) -> Self {
        Block::RawBlock(Box::new((format, text)))
    }

    /// Makes a [`Block::OrderedList`].
    pub fn ordered_list(attr: ListAttributes, items: Vec<Vec<Block>>) -> Self {
        Block::OrderedList(Box::new((attr, items)))
    }

    /// Makes a [`Block::Header`].
    pub fn header(level: i64, attr: Attr, inlines: Vec<Inline>) -> Self {
        Block::Header(Box::new((level, attr, inlines)))
    }

    /// Makes a [`Block::Figure`].
    pub fn figure(attr: Attr, caption: Caption, blocks: Vec<Block>) -> Self {
        Block::Figure(Box::new((attr, caption, blocks)))
    }

    /// Makes a [`Block::Div`].
    pub fn div(attr: Attr, blocks: Vec<Block>) -> Self {
        Block::Div(Box::new((attr, blocks)))
    }
}

/// An inline element.
#[derive(Debug)]
pub enum Inline {
    /// Text without spaces.
    Str(Text),
    /// Emphasized text.
    Emph(Vec<Inline>),
    /// Underlined text.
    Underline(Vec<Inline>),
    /// Strongly emphasized text.
    Strong(Vec<Inline>),
    /// Text with a line through it.
    Strikeout(Vec<Inline>),
    /// Superscript text.
    Superscript(Vec<Inline>),
    /// Subscript text.
    Subscript(Vec<Inline>),
    /// Text in small capitals.
    SmallCaps(Vec<Inline>),
    /// Quoted text.
    Quoted(QuoteType, Vec<Inline>),
    /// A citation: the citation data and the fallback text.
    Cite(Box<(Vec<Citation>, Vec<Inline>)>),
    /// Inline code with attributes.
    Code(Box<(Attr, Text)>),
    /// A space between words.
    Space,
    /// A line break in the source that is not a line break in the output.
    SoftBreak,
    /// A hard line break.
    LineBreak,
    /// TeX math.
    Math(MathType, Text),
    /// Raw inline content in the given format.
    RawInline(Box<(Format, Text)>),
    /// A hyperlink: the attributes, the link text and the target.
    Link(Box<(Attr, Vec<Inline>, Target)>),
    /// An image: the attributes, the description and the target.
    Image(Box<(Attr, Vec<Inline>, Target)>),
    /// A footnote or an endnote.
    Note(Vec<Block>),
    /// A generic inline container with attributes.
    Span(Box<(Attr, Vec<Inline>)>),
}

// Derived impls are `#[inline]`, so each crate that clones or compares nodes
// keeps its own copy of them. The impls in this file keep one copy in the
// program.

/// Copies a text through one shared function, because `Text::clone` is long and
/// always inline.
#[inline(never)]
fn copy(text: &Text) -> Text {
    text.clone()
}

/// Copies a list through one shared function for each element type.
#[inline(never)]
pub(crate) fn copy_list<T: Clone>(list: &[T]) -> Vec<T> {
    list.to_vec()
}

/// Compares two lists through one shared function for each element type.
#[inline(never)]
pub(crate) fn same_list<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a == b
}

#[inline(never)]
fn copy_table(table: &Table) -> Box<Table> {
    Box::new(table.clone())
}

/// Copies a list of lists with [`copy_list`].
#[inline(never)]
fn copy_lists<T: Clone>(lists: &[Vec<T>]) -> Vec<Vec<T>> {
    lists.iter().map(|list| copy_list(list)).collect()
}

impl Clone for Block {
    fn clone(&self) -> Self {
        match self {
            Self::Plain(x) => Self::Plain(copy_list(x)),
            Self::Para(x) => Self::Para(copy_list(x)),
            Self::LineBlock(x) => Self::LineBlock(copy_lists(x)),
            Self::CodeBlock(x) => Self::CodeBlock(Box::new((x.0.clone(), copy(&x.1)))),
            Self::RawBlock(x) => Self::RawBlock(Box::new((x.0.clone(), copy(&x.1)))),
            Self::BlockQuote(x) => Self::BlockQuote(copy_list(x)),
            Self::OrderedList(x) => Self::OrderedList(Box::new((x.0, copy_lists(&x.1)))),
            Self::BulletList(x) => Self::BulletList(copy_lists(x)),
            Self::DefinitionList(x) => Self::DefinitionList(
                x.iter()
                    .map(|(term, items)| (copy_list(term), copy_lists(items)))
                    .collect(),
            ),
            Self::Header(x) => Self::Header(Box::new((x.0, x.1.clone(), copy_list(&x.2)))),
            Self::HorizontalRule => Self::HorizontalRule,
            Self::Table(x) => Self::Table(copy_table(x)),
            Self::Figure(x) => Self::Figure(Box::new((x.0.clone(), x.1.clone(), copy_list(&x.2)))),
            Self::Div(x) => Self::Div(Box::new((x.0.clone(), copy_list(&x.1)))),
        }
    }
}

impl Clone for Inline {
    fn clone(&self) -> Self {
        match self {
            Self::Str(x) => Self::Str(x.clone()),
            Self::Emph(x) => Self::Emph(copy_list(x)),
            Self::Underline(x) => Self::Underline(copy_list(x)),
            Self::Strong(x) => Self::Strong(copy_list(x)),
            Self::Strikeout(x) => Self::Strikeout(copy_list(x)),
            Self::Superscript(x) => Self::Superscript(copy_list(x)),
            Self::Subscript(x) => Self::Subscript(copy_list(x)),
            Self::SmallCaps(x) => Self::SmallCaps(copy_list(x)),
            Self::Quoted(kind, x) => Self::Quoted(*kind, copy_list(x)),
            Self::Cite(x) => Self::Cite(Box::new((copy_list(&x.0), copy_list(&x.1)))),
            Self::Code(x) => Self::Code(Box::new((x.0.clone(), copy(&x.1)))),
            Self::Space => Self::Space,
            Self::SoftBreak => Self::SoftBreak,
            Self::LineBreak => Self::LineBreak,
            Self::Math(kind, x) => Self::Math(*kind, copy(x)),
            Self::RawInline(x) => Self::RawInline(Box::new((x.0.clone(), copy(&x.1)))),
            Self::Link(x) => Self::Link(copy_link(x)),
            Self::Image(x) => Self::Image(copy_link(x)),
            Self::Note(x) => Self::Note(copy_list(x)),
            Self::Span(x) => Self::Span(Box::new((x.0.clone(), copy_list(&x.1)))),
        }
    }
}

#[inline(never)]
fn copy_link(link: &(Attr, Vec<Inline>, Target)) -> Box<(Attr, Vec<Inline>, Target)> {
    Box::new((link.0.clone(), copy_list(&link.1), link.2.clone()))
}

impl PartialEq for Inline {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::Emph(a), Self::Emph(b))
            | (Self::Underline(a), Self::Underline(b))
            | (Self::Strong(a), Self::Strong(b))
            | (Self::Strikeout(a), Self::Strikeout(b))
            | (Self::Superscript(a), Self::Superscript(b))
            | (Self::Subscript(a), Self::Subscript(b))
            | (Self::SmallCaps(a), Self::SmallCaps(b)) => same_list(a, b),
            (Self::Quoted(x, a), Self::Quoted(y, b)) => x == y && same_list(a, b),
            (Self::Cite(a), Self::Cite(b)) => same_list(&a.0, &b.0) && same_list(&a.1, &b.1),
            (Self::Code(a), Self::Code(b)) => a == b,
            (Self::Space, Self::Space)
            | (Self::SoftBreak, Self::SoftBreak)
            | (Self::LineBreak, Self::LineBreak) => true,
            (Self::Math(x, a), Self::Math(y, b)) => x == y && a == b,
            (Self::RawInline(a), Self::RawInline(b)) => a == b,
            (Self::Link(a), Self::Link(b)) | (Self::Image(a), Self::Image(b)) => {
                a.0 == b.0 && same_list(&a.1, &b.1) && a.2 == b.2
            }
            (Self::Note(a), Self::Note(b)) => same_list(a, b),
            (Self::Span(a), Self::Span(b)) => a.0 == b.0 && same_list(&a.1, &b.1),
            _ => false,
        }
    }
}

impl Inline {
    /// Makes an [`Inline::Cite`].
    pub fn cite(citations: Vec<Citation>, inlines: Vec<Inline>) -> Self {
        Inline::Cite(Box::new((citations, inlines)))
    }

    /// Makes an [`Inline::Code`].
    pub fn code(attr: Attr, text: Text) -> Self {
        Inline::Code(Box::new((attr, text)))
    }

    /// Makes an [`Inline::RawInline`].
    pub fn raw_inline(format: Format, text: Text) -> Self {
        Inline::RawInline(Box::new((format, text)))
    }

    /// Makes an [`Inline::Link`].
    pub fn link(attr: Attr, inlines: Vec<Inline>, target: Target) -> Self {
        Inline::Link(Box::new((attr, inlines, target)))
    }

    /// Makes an [`Inline::Image`].
    pub fn image(attr: Attr, inlines: Vec<Inline>, target: Target) -> Self {
        Inline::Image(Box::new((attr, inlines, target)))
    }

    /// Makes an [`Inline::Span`].
    pub fn span(attr: Attr, inlines: Vec<Inline>) -> Self {
        Inline::Span(Box::new((attr, inlines)))
    }
}

/// The attributes of an element: an identifier, classes and key-value pairs.
#[derive(Debug, PartialEq, Eq, Default, Hash)]
pub struct Attr {
    /// The identifier. An empty string means no identifier.
    pub id: Text,
    /// The classes.
    pub classes: Vec<Text>,
    /// The key-value pairs, in source order.
    pub attributes: Vec<(Text, Text)>,
}

impl Clone for Attr {
    fn clone(&self) -> Self {
        Self {
            id: copy(&self.id),
            classes: self.classes.iter().map(copy).collect(),
            attributes: self
                .attributes
                .iter()
                .map(|(key, value)| (copy(key), copy(value)))
                .collect(),
        }
    }
}

impl Attr {
    /// Makes an attribute set.
    pub fn new(id: impl Into<Text>, classes: Vec<Text>, attributes: Vec<(Text, Text)>) -> Self {
        Attr {
            id: id.into(),
            classes,
            attributes,
        }
    }

    /// Returns `true` when there is no identifier, no class and no key-value pair.
    pub fn is_empty(&self) -> bool {
        self.id.is_empty() && self.classes.is_empty() && self.attributes.is_empty()
    }

    /// Returns `true` when the classes include `class`.
    pub fn has_class(&self, class: &str) -> bool {
        self.classes.iter().any(|c| c == class)
    }

    /// Returns the value of the first key-value pair with the given key.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// The target of a link or an image: a URL and a title.
#[derive(Debug, PartialEq, Eq, Default, Hash)]
pub struct Target {
    /// The URL.
    pub url: Text,
    /// The title. An empty string means no title.
    pub title: Text,
}

impl Clone for Target {
    fn clone(&self) -> Self {
        Self {
            url: copy(&self.url),
            title: copy(&self.title),
        }
    }
}

impl Target {
    /// Makes a target.
    pub fn new(url: impl Into<Text>, title: impl Into<Text>) -> Self {
        Target {
            url: url.into(),
            title: title.into(),
        }
    }
}

/// The name of an output format, for raw content.
///
/// Two names are equal when they differ only in letter case, as in Pandoc.
#[derive(Debug, Default)]
pub struct Format(pub Text);

impl Clone for Format {
    fn clone(&self) -> Self {
        Self(copy(&self.0))
    }
}

impl Format {
    /// Makes a format name.
    pub fn new(name: impl Into<Text>) -> Self {
        Format(name.into())
    }

    /// Returns the name as written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn eq_ignore_case(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b || crate::case_fold::eq_case_fold(a, b)
    }
}

impl PartialEq for Format {
    fn eq(&self, other: &Self) -> bool {
        eq_ignore_case(self.0.as_str(), other.0.as_str())
    }
}

impl Eq for Format {}

impl PartialEq<str> for Format {
    fn eq(&self, other: &str) -> bool {
        eq_ignore_case(self.0.as_str(), other)
    }
}

impl PartialEq<&str> for Format {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

/// The start number, number style and delimiter of an ordered list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListAttributes {
    /// The number of the first item.
    pub start: i64,
    /// The number style.
    pub style: ListNumberStyle,
    /// The delimiter after or around the number.
    pub delim: ListNumberDelim,
}

impl Default for ListAttributes {
    fn default() -> Self {
        ListAttributes {
            start: 1,
            style: ListNumberStyle::DefaultStyle,
            delim: ListNumberDelim::DefaultDelim,
        }
    }
}

/// The number style of an ordered list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListNumberStyle {
    /// The default style of the output format.
    DefaultStyle,
    /// A numbered example.
    Example,
    /// Decimal numbers.
    Decimal,
    /// Lowercase Roman numerals.
    LowerRoman,
    /// Uppercase Roman numerals.
    UpperRoman,
    /// Lowercase letters.
    LowerAlpha,
    /// Uppercase letters.
    UpperAlpha,
}

/// The delimiter of the numbers in an ordered list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListNumberDelim {
    /// The default delimiter of the output format.
    DefaultDelim,
    /// A period after the number.
    Period,
    /// A parenthesis after the number.
    OneParen,
    /// Parentheses around the number.
    TwoParens,
}

/// The type of quotation marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuoteType {
    /// Single quotation marks.
    SingleQuote,
    /// Double quotation marks.
    DoubleQuote,
}

/// The type of a math element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MathType {
    /// Math on its own line.
    DisplayMath,
    /// Math in a line of text.
    InlineMath,
}

/// One citation in a [`Inline::Cite`] element.
#[derive(Debug, Clone, PartialEq)]
pub struct Citation {
    /// The citation key.
    pub id: Text,
    /// The text before the citation.
    pub prefix: Vec<Inline>,
    /// The text after the citation, for example a locator.
    pub suffix: Vec<Inline>,
    /// The citation mode.
    pub mode: CitationMode,
    /// The number of the note that holds the citation.
    pub note_num: i64,
    /// A hash that makes citations with the same key different.
    pub hash: i64,
}

/// The mode of a citation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CitationMode {
    /// The author name is part of the sentence.
    AuthorInText,
    /// The author name is not shown.
    SuppressAuthor,
    /// A normal citation.
    NormalCitation,
}

/// The alignment of a table column or a table cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Alignment {
    /// Left alignment.
    AlignLeft,
    /// Right alignment.
    AlignRight,
    /// Center alignment.
    AlignCenter,
    /// The default alignment.
    AlignDefault,
}

/// The width of a table column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColWidth {
    /// A fraction of the text width.
    ColWidth(f64),
    /// The default width.
    ColWidthDefault,
}

/// The alignment and width of a table column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColSpec {
    /// The column alignment.
    pub align: Alignment,
    /// The column width.
    pub width: ColWidth,
}

impl Default for ColSpec {
    fn default() -> Self {
        ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        }
    }
}

/// The caption of a table or a figure.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Caption {
    /// The optional short caption.
    pub short: Option<Vec<Inline>>,
    /// The full caption.
    pub long: Vec<Block>,
}

/// A table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Table {
    /// The table attributes.
    pub attr: Attr,
    /// The table caption.
    pub caption: Caption,
    /// One specification for each column.
    pub col_specs: ColSpecs,
    /// The table head.
    pub head: TableHead,
    /// The table bodies.
    pub bodies: Vec<TableBody>,
    /// The table foot.
    pub foot: TableFoot,
}

impl Table {
    /// Returns the rows of the head, of each body and of the foot, in this
    /// order.
    pub fn rows(&self) -> impl Iterator<Item = &Row> + Clone {
        let head = self.head.rows.iter();
        head.chain(self.body_rows()).chain(&self.foot.rows)
    }

    /// Returns the rows of each body. The head rows of a body come before its
    /// other rows.
    pub fn body_rows(&self) -> impl Iterator<Item = &Row> + Clone {
        let bodies = self.bodies.iter();
        bodies.flat_map(|body| body.head.iter().chain(&body.body))
    }

    /// Returns the rows of [`Table::rows`] for changes.
    pub fn rows_mut(&mut self) -> impl Iterator<Item = &mut Row> {
        let bodies = self.bodies.iter_mut();
        let bodies = bodies.flat_map(|body| body.head.iter_mut().chain(&mut body.body));
        let head = self.head.rows.iter_mut();
        head.chain(bodies).chain(&mut self.foot.rows)
    }

    /// Returns the number of rows of [`Table::rows`].
    pub fn row_count(&self) -> usize {
        let bodies = self.bodies.iter();
        let bodies = bodies.map(|body| body.head.len() + body.body.len());
        self.head.rows.len() + bodies.sum::<usize>() + self.foot.rows.len()
    }
}

/// The head of a table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableHead {
    /// The attributes of the head.
    pub attr: Attr,
    /// The rows of the head.
    pub rows: Vec<Row>,
}

/// A body of a table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableBody {
    /// The attributes of the body.
    pub attr: Attr,
    /// The number of row head columns.
    pub row_head_columns: i64,
    /// The intermediate head rows.
    pub head: Vec<Row>,
    /// The body rows.
    pub body: Vec<Row>,
}

/// The foot of a table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableFoot {
    /// The attributes of the foot.
    pub attr: Attr,
    /// The rows of the foot.
    pub rows: Vec<Row>,
}

/// A table row.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    /// The row attributes.
    pub attr: Attr,
    /// The cells of the row.
    pub cells: Vec<Cell>,
}

/// A table cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// The cell attributes.
    pub attr: Attr,
    /// The cell alignment.
    pub align: Alignment,
    /// The number of rows that the cell spans.
    pub row_span: i64,
    /// The number of columns that the cell spans.
    pub col_span: i64,
    /// The cell content.
    pub content: Vec<Block>,
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            attr: Attr::default(),
            align: Alignment::AlignDefault,
            row_span: 1,
            col_span: 1,
            content: Vec::new(),
        }
    }
}

//! The object types of the `pandoc` module and the table of their fields.

use std::sync::OnceLock;

use weavon_ast::{Alignment, CitationMode, ListNumberDelim, ListNumberStyle, MathType, QuoteType};

use super::Field;

/// The type of a node. The elements have the order in which a filter
/// looks for its functions (`src/meta_tables.txt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Div,
    Figure,
    Table,
    HorizontalRule,
    Header,
    DefinitionList,
    BulletList,
    OrderedList,
    BlockQuote,
    RawBlock,
    CodeBlock,
    LineBlock,
    Para,
    Plain,
    Span,
    Note,
    Image,
    Link,
    RawInline,
    Math,
    LineBreak,
    SoftBreak,
    Space,
    Code,
    Cite,
    Quoted,
    SmallCaps,
    Subscript,
    Superscript,
    Strikeout,
    Strong,
    Underline,
    Emph,
    Str,
    Cell,
    Row,
    TableHead,
    TableFoot,
    TableBody,
    Caption,
    Citation,
    ListAttributes,
    Pandoc,
    Attr,
    AttributeList,
    Version,
}

const KINDS: &[Kind] = &[
    Kind::Div,
    Kind::Figure,
    Kind::Table,
    Kind::HorizontalRule,
    Kind::Header,
    Kind::DefinitionList,
    Kind::BulletList,
    Kind::OrderedList,
    Kind::BlockQuote,
    Kind::RawBlock,
    Kind::CodeBlock,
    Kind::LineBlock,
    Kind::Para,
    Kind::Plain,
    Kind::Span,
    Kind::Note,
    Kind::Image,
    Kind::Link,
    Kind::RawInline,
    Kind::Math,
    Kind::LineBreak,
    Kind::SoftBreak,
    Kind::Space,
    Kind::Code,
    Kind::Cite,
    Kind::Quoted,
    Kind::SmallCaps,
    Kind::Subscript,
    Kind::Superscript,
    Kind::Strikeout,
    Kind::Strong,
    Kind::Underline,
    Kind::Emph,
    Kind::Str,
    Kind::Cell,
    Kind::Row,
    Kind::TableHead,
    Kind::TableFoot,
    Kind::TableBody,
    Kind::Caption,
    Kind::Citation,
    Kind::ListAttributes,
    Kind::Pandoc,
    Kind::Attr,
    Kind::AttributeList,
    Kind::Version,
];

fn table() -> &'static str {
    cold!(
        "Div content:B attr:a?\n\
Figure content:B caption:k? attr:a?\n\
Table caption:k colspecs:s head:h bodies:b foot:f attr:a?\n\
HorizontalRule \n\
Header level:n content:I attr:a?\n\
DefinitionList content:D\n\
BulletList content/items:M\n\
OrderedList content/items:M listAttributes:l?\n\
BlockQuote content:B\n\
RawBlock format:r text:t\n\
CodeBlock text:t attr:a?\n\
LineBlock content:L\n\
Para content:I\n\
Plain content:I\n\
Span content:I attr:a?\n\
Note content:B\n\
Image caption:I src:t title:t? attr:a?\n\
Link content:I target:t title:t? attr:a?\n\
RawInline format:r text:t\n\
Math mathtype:m text:t\n\
LineBreak \n\
SoftBreak \n\
Space \n\
Code text/code:t attr:a?\n\
Cite content:I citations:c\n\
Quoted quotetype:q content:I\n\
SmallCaps content:I\n\
Subscript content:I\n\
Superscript content:I\n\
Strikeout content:I\n\
Strong content:I\n\
Underline content:I\n\
Emph content:I\n\
Str text:t\n\
Cell contents/blocks:B alignment/align:g? row_span/rowspan:n?1 col_span/colspan:n?1 attr:a?\n\
Row cells:C? attr:a?\n\
TableHead rows:R? attr:a?\n\
TableFoot rows:R? attr:a?\n\
TableBody body:R? head:R? row_head_columns:n? attr:a?\n\
Caption long:B? short:S?\n\
Citation id:t mode:o prefix:I? suffix:I? note_num:n? hash:n?\n\
ListAttributes start:n?1 style:y? delimiter:d?\n\
Pandoc blocks:B meta:e?\n\
Attr identifier:t classes:x attributes:p\n\
AttributeList \n\
Version \n"
    )
}

/// The start and the length of a text in [`table`].
#[derive(Clone, Copy)]
struct Place(u16, u8);

impl Place {
    fn text(self) -> &'static str {
        let start = usize::from(self.0);
        table()
            .get(start..start + usize::from(self.1))
            .unwrap_or_default()
    }

    #[inline(always)]
    fn is(self, name: &str) -> bool {
        usize::from(self.1) == name.len() && self.text() == name
    }
}

/// The places of one field. The default is 0 for a required parameter, and
/// else the number of the default plus 1.
#[derive(Clone, Copy)]
struct Packed {
    name: Place,
    parameter: Place,
    letter: u8,
    default: u8,
}

/// The name and the first field of each type, and all fields.
struct Layout {
    kinds: [(Place, u8); KINDS.len() + 1],
    fields: Vec<Packed>,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();

fn layout() -> &'static Layout {
    LAYOUT.get_or_init(build_layout)
}

#[inline(never)]
fn build_layout() -> Layout {
    let text = table().as_bytes();
    let none = Place(0, 0);
    let mut kinds = [(none, 0); KINDS.len() + 1];
    let mut fields = Vec::new();
    let (mut at, mut start, mut kind) = (0, 0, 0);
    let mut pending_name = none;
    while at < text.len() {
        let word = Place(start as u16, (at - start) as u8);
        match text[at] {
            b'/' => pending_name = word,
            b':' => {
                let name = if pending_name.1 == 0 {
                    word
                } else {
                    pending_name
                };
                pending_name = none;
                let letter = text.get(at + 1).copied().unwrap_or(0);
                let default = match (text.get(at + 2).copied(), text.get(at + 3).copied()) {
                    (Some(b'?'), Some(b'1')) => 2,
                    (Some(b'?'), _) => 1,
                    _ => 0,
                };
                fields.push(Packed {
                    name,
                    parameter: word,
                    letter,
                    default,
                });
            }
            b' ' if kinds[kind].0.1 == 0 => kinds[kind].0 = word,
            b' ' => {}
            b'\n' => {
                kind += 1;
                kinds[kind].1 = fields.len() as u8;
            }
            _ => {
                at += 1;
                continue;
            }
        }
        at += 1;
        start = at;
    }
    Layout { kinds, fields }
}

/// One field of a type, as [`TABLE`] describes it.
#[derive(Clone, Copy)]
pub(crate) struct Spec {
    pub(crate) name: &'static str,
    pub(crate) parameter: &'static str,
    pub(crate) letter: u8,
    /// The number that an integer has when a script leaves out the parameter.
    /// `None` is a required parameter.
    pub(crate) default: Option<i64>,
}

impl Packed {
    fn spec(self) -> Spec {
        Spec {
            name: self.name.text(),
            parameter: self.parameter.text(),
            letter: self.letter,
            default: self.default.checked_sub(1).map(i64::from),
        }
    }
}

impl Kind {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        let at = layout()
            .kinds
            .iter()
            .position(|(place, _)| place.is(name))?;
        KINDS.get(at).copied()
    }

    /// The name of the constructor, which is the `tag` of an element.
    pub(crate) fn name(self) -> &'static str {
        layout()
            .kinds
            .get(self as usize)
            .map_or("", |(place, _)| place.text())
    }

    /// The type name that `pandoc.utils.type` and the error messages show.
    pub(crate) fn type_name(self) -> &'static str {
        if self.is_block() {
            "Block"
        } else if self.is_inline() {
            "Inline"
        } else {
            self.name()
        }
    }

    pub(crate) fn is_block(self) -> bool {
        self <= Kind::Plain
    }

    pub(crate) fn is_inline(self) -> bool {
        self > Kind::Plain && self <= Kind::Str
    }

    pub(crate) fn is_element(self) -> bool {
        self <= Kind::Str
    }

    fn packed(self) -> &'static [Packed] {
        let layout = layout();
        let first = |at| layout.kinds.get(at).map_or(0, |(_, at)| usize::from(*at));
        let fields = first(self as usize)..first(self as usize + 1);
        layout.fields.get(fields).unwrap_or_default()
    }

    pub(crate) fn fields(self) -> impl Iterator<Item = Spec> {
        self.packed().iter().map(|field| field.spec())
    }

    pub(crate) fn field_count(self) -> usize {
        self.packed().len()
    }

    pub(crate) fn position(self, name: &str) -> Option<(usize, Spec)> {
        let fields = self.packed();
        let at = fields.iter().position(|field| field.name.is(name))?;
        fields.get(at).map(|field| (at, field.spec()))
    }

    /// The field `name` of another element: of a block for a block, and of an
    /// inline for an inline.
    pub(crate) fn field_of_family(self, name: &str) -> Option<Spec> {
        KINDS
            .iter()
            .filter(|kind| kind.is_element() && kind.is_block() == self.is_block())
            .find_map(|kind| kind.position(name))
            .filter(|_| self.is_element())
            .map(|(_, spec)| spec)
    }
}

macro_rules! constructors {
    ($($variant:ident($type:ident) $letter:literal $($name:ident)*;)*) => {
        /// A constructor with no fields of one of the small types. A script
        /// uses its name.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Constructor {
            $($variant($type)),*
        }

        const CONSTRUCTORS: &[Constructor] = &[$($(Constructor::$variant($type::$name)),*),*];
        const NAMES: &str = concat!($($(stringify!($name), " "),*),*);

        impl Constructor {
            fn letter(self) -> u8 {
                match self {
                    $(Constructor::$variant(_) => $letter),*
                }
            }
        }

        // The last constructor of each type is its default.
        $(impl From<&Field> for $type {
            fn from(field: &Field) -> Self {
                match field {
                    Field::Constructor(Constructor::$variant(value)) => *value,
                    _ => [$($type::$name),*][[$($type::$name),*].len() - 1],
                }
            }
        })*
    };
}

constructors! {
    Math(MathType) b'm' DisplayMath InlineMath;
    Quote(QuoteType) b'q' SingleQuote DoubleQuote;
    Mode(CitationMode) b'o' AuthorInText SuppressAuthor NormalCitation;
    Align(Alignment) b'g' AlignLeft AlignRight AlignCenter AlignDefault;
    Style(ListNumberStyle) b'y'
        Example Decimal LowerRoman UpperRoman LowerAlpha UpperAlpha DefaultStyle;
    Delim(ListNumberDelim) b'd' Period OneParen TwoParens DefaultDelim;
}

impl Constructor {
    pub(crate) fn name(self) -> &'static str {
        let at = CONSTRUCTORS.iter().position(|item| *item == self);
        NAMES.split(' ').nth(at.unwrap_or(0)).unwrap_or_default()
    }

    /// Reads the name of a constructor of the type with this letter in the
    /// table of the fields.
    pub(crate) fn read(letter: u8, name: &str) -> Option<Self> {
        (CONSTRUCTORS.iter().zip(NAMES.split(' ')))
            .find(|(item, known)| item.letter() == letter && *known == name)
            .map(|(item, _)| *item)
    }

    /// The constructor that a script gets when it leaves out the parameter.
    pub(crate) fn default_of(letter: u8) -> Option<Self> {
        CONSTRUCTORS
            .iter()
            .rfind(|item| item.letter() == letter)
            .copied()
    }
}

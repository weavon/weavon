//! The object types of the `pandoc` module and the table of their fields.

use weavon_ast::{Alignment, CitationMode, ListNumberDelim, ListNumberStyle, MathType, QuoteType};

use super::Field;

macro_rules! kinds {
    ($($kind:ident $fields:literal)*) => {
        /// The type of a node. The elements have the order in which a filter
        /// looks for its functions (`src/meta_tables.txt`).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub(crate) enum Kind {
            $($kind),*
        }

        const KINDS: &[Kind] = &[$(Kind::$kind),*];

        /// One line for each type: its name, then its fields.
        const TABLE: &str = concat!($(stringify!($kind), "|", $fields, "\n"),*);
    };
}

// A field is `name:T`, or `name/parameter:T` when the parameter of the
// constructor has a different name. The fields have the order of the
// parameters. A script can leave out a parameter with `?`, and `?1` gives it
// the number 1 then. `T` is one of these letters:
//
// a Attr            f TableFoot      m MathType         s list of ColSpec
// b TableBody list  g Alignment      n integer          t text
// c Citation list   h TableHead      o CitationMode     x list of texts
// d ListNumberDelim k Caption        p key-value pairs  y ListNumberStyle
// e Meta            l ListAttributes q QuoteType        B Blocks
// r Format          C list of Cell   D definitions      I Inlines
// L lines           M list items     R list of Row      S Inlines or nil
kinds! {
    Div "content:B attr:a?"
    Figure "content:B caption:k? attr:a?"
    Table "caption:k colspecs:s head:h bodies:b foot:f attr:a?"
    HorizontalRule ""
    Header "level:n content:I attr:a?"
    DefinitionList "content:D"
    BulletList "content/items:M"
    OrderedList "content/items:M listAttributes:l?"
    BlockQuote "content:B"
    RawBlock "format:r text:t"
    CodeBlock "text:t attr:a?"
    LineBlock "content:L"
    Para "content:I"
    Plain "content:I"
    Span "content:I attr:a?"
    Note "content:B"
    Image "caption:I src:t title:t? attr:a?"
    Link "content:I target:t title:t? attr:a?"
    RawInline "format:r text:t"
    Math "mathtype:m text:t"
    LineBreak ""
    SoftBreak ""
    Space ""
    Code "text/code:t attr:a?"
    Cite "content:I citations:c"
    Quoted "quotetype:q content:I"
    SmallCaps "content:I"
    Subscript "content:I"
    Superscript "content:I"
    Strikeout "content:I"
    Strong "content:I"
    Underline "content:I"
    Emph "content:I"
    Str "text:t"
    Cell "contents/blocks:B alignment/align:g? row_span/rowspan:n?1 col_span/colspan:n?1 attr:a?"
    Row "cells:C? attr:a?"
    TableHead "rows:R? attr:a?"
    TableFoot "rows:R? attr:a?"
    TableBody "body:R? head:R? row_head_columns:n? attr:a?"
    Caption "long:B? short:S?"
    Citation "id:t mode:o prefix:I? suffix:I? note_num:n? hash:n?"
    ListAttributes "start:n?1 style:y? delimiter:d?"
    Pandoc "blocks:B meta:e?"
    Attr "identifier:t classes:x attributes:p"
    AttributeList ""
    Version ""
}

/// The start and the length of a text in [`TABLE`].
#[derive(Clone, Copy)]
struct Place(u16, u8);

impl Place {
    fn text(self) -> &'static str {
        let start = usize::from(self.0);
        weavon_data::cold::get(weavon_data::cold::LUA_TREE_KINDS)
            .get(start..start + usize::from(self.1))
            .unwrap_or_default()
    }

    #[inline(always)]
    fn is(self, name: &str) -> bool {
        usize::from(self.1) == name.len() && self.text() == name
    }
}

#[cfg(test)]
#[test]
fn cold_lua_tree_kinds_matches_compile_time_table() {
    assert_eq!(
        weavon_data::cold::get(weavon_data::cold::LUA_TREE_KINDS),
        TABLE
    );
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
    fields: [Packed; FIELD_COUNT],
}

const FIELD_COUNT: usize = {
    let (mut at, mut count) = (0, 0);
    while at < TABLE.len() {
        count += (TABLE.as_bytes()[at] == b':') as usize;
        at += 1;
    }
    count
};

/// The table as places, so that a call of a constructor reads no text.
static LAYOUT: Layout = {
    let text = TABLE.as_bytes();
    let none = Place(0, 0);
    let mut kinds = [(none, 0); KINDS.len() + 1];
    let mut fields = [Packed {
        name: none,
        parameter: none,
        letter: 0,
        default: 0,
    }; FIELD_COUNT];
    let (mut at, mut start, mut kind, mut field) = (0, 0, 0, 0);
    while at < text.len() {
        let word = Place(start as u16, (at - start) as u8);
        match text[at] {
            b'/' => fields[field].name = word,
            b':' => {
                if fields[field].name.1 == 0 {
                    fields[field].name = word;
                }
                fields[field].parameter = word;
                fields[field].letter = text[at + 1];
                fields[field].default = match (text[at + 2], text[at + 3]) {
                    (b'?', b'1') => 2,
                    (b'?', _) => 1,
                    _ => 0,
                };
                field += 1;
            }
            b'|' => kinds[kind].0 = word,
            b' ' => {}
            b'\n' => {
                kind += 1;
                kinds[kind].1 = field as u8;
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
};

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
        let at = LAYOUT.kinds.iter().position(|(place, _)| place.is(name))?;
        KINDS.get(at).copied()
    }

    /// The name of the constructor, which is the `tag` of an element.
    pub(crate) fn name(self) -> &'static str {
        LAYOUT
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
        let first = |at| LAYOUT.kinds.get(at).map_or(0, |(_, at)| usize::from(*at));
        let fields = first(self as usize)..first(self as usize + 1);
        LAYOUT.fields.get(fields).unwrap_or_default()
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

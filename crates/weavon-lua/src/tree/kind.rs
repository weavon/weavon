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
        const TABLE: &str = concat!($(stringify!($kind), " ", $fields, "\n"),*);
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

const STARTS: [u16; KINDS.len() + 1] = {
    let mut starts = [0; KINDS.len() + 1];
    let (mut at, mut line) = (0, 0);
    while at < TABLE.len() {
        if TABLE.as_bytes()[at] == b'\n' {
            line += 1;
            starts[line] = at as u16 + 1;
        }
        at += 1;
    }
    starts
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

impl Kind {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        // Each call of a constructor comes here, so this does not split the lines.
        let is_named = |start: &u16| {
            let line = TABLE.get(usize::from(*start)..).unwrap_or_default();
            (line.strip_prefix(name)).is_some_and(|rest| rest.starts_with(' '))
        };
        let at = STARTS.iter().position(is_named)?;
        KINDS.get(at).copied()
    }

    fn line(self) -> (&'static str, &'static str) {
        let at = self as usize;
        let bound = |at: usize| STARTS.get(at).map_or(0, |start| usize::from(*start));
        TABLE
            .get(bound(at)..bound(at + 1).saturating_sub(1))
            .and_then(|line| line.split_once(' '))
            .unwrap_or_default()
    }

    /// The name of the constructor, which is the `tag` of an element.
    pub(crate) fn name(self) -> &'static str {
        self.line().0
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

    pub(crate) fn fields(self) -> impl Iterator<Item = Spec> {
        self.line().1.split_terminator(' ').map(|field| {
            let (names, types) = field.split_once(':').unwrap_or_default();
            let (name, parameter) = names.split_once('/').unwrap_or((names, names));
            let default = types.contains('?').then(|| i64::from(types.ends_with('1')));
            Spec {
                name,
                parameter,
                letter: types.bytes().next().unwrap_or_default(),
                default,
            }
        })
    }

    pub(crate) fn position(self, name: &str) -> Option<(usize, Spec)> {
        self.fields()
            .enumerate()
            .find(|(_, spec)| spec.name == name)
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

//! The TeX math expression tree shared by the renderers.

use weavon_ast::Text;

pub(crate) use crate::class::Class;

/// A space command: the MathML width and the text of the inline list.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Space {
    pub(crate) width: Text,
    /// `None`: the inline list cannot show the space.
    pub(crate) text: Option<Text>,
}

/// An accent command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    /// The text of the MathML `<mo accent="true">`.
    pub(crate) mathml: &'static str,
    /// The combining character that the inline list appends to a single
    /// identifier. `None`: the inline list cannot show the accent.
    pub(crate) inline: Option<&'static str>,
    /// The mark is below the body.
    pub(crate) under: bool,
}

/// The element that the inline list puts around each styled item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wrap {
    Plain,
    Emph,
    Strong,
    StrongEmph,
    Code,
}

/// A math alphabet or a text style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Alphabet {
    Normal,
    Bold,
    BoldFont,
    DoubleStruck,
    Script,
    UprightBold,
    BoldScript,
    BoldFraktur,
    BoldItalic,
    Fraktur,
    Italic,
    Sans,
    SansItalic,
    BoldSans,
    SansBoldItalic,
    Monospace,
}

impl Alphabet {
    /// The `mathvariant` value of an italic identifier.
    pub(crate) const fn ident(self) -> &'static str {
        match self {
            Self::Bold | Self::BoldFont => "bold-italic",
            _ => self.other(),
        }
    }

    /// The `mathvariant` value of each other item.
    pub(crate) const fn other(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Bold | Self::BoldFont | Self::UprightBold => "bold",
            Self::DoubleStruck => "double-struck",
            Self::Script => "script",
            Self::BoldScript => "bold-script",
            Self::BoldFraktur => "bold-fraktur",
            Self::BoldItalic => "bold-italic",
            Self::Fraktur => "fraktur",
            Self::Italic => "italic",
            Self::Sans => "sans-serif",
            Self::SansItalic => "sans-serif-italic",
            Self::BoldSans => "bold-sans-serif",
            Self::SansBoldItalic => "sans-serif-bold-italic",
            Self::Monospace => "monospace",
        }
    }

    pub(crate) const fn wrap(self) -> Wrap {
        match self {
            Self::Normal | Self::DoubleStruck | Self::Script | Self::Fraktur | Self::Sans => {
                Wrap::Plain
            }
            Self::Italic | Self::SansItalic => Wrap::Emph,
            Self::Bold
            | Self::BoldFont
            | Self::UprightBold
            | Self::BoldScript
            | Self::BoldFraktur
            | Self::BoldSans => Wrap::Strong,
            Self::BoldItalic | Self::SansBoldItalic => Wrap::StrongEmph,
            Self::Monospace => Wrap::Code,
        }
    }

    /// The inline list holds the characters of the alphabet, not the plain
    /// characters.
    pub(crate) const fn inline_chars(self) -> bool {
        matches!(
            self,
            Self::DoubleStruck
                | Self::Script
                | Self::BoldScript
                | Self::BoldFraktur
                | Self::Fraktur
        )
    }

    /// True for font-family commands (`\mathrm`, `\mathbf`, `\mathsf`, etc.)
    /// that break out of an enclosing font-family command; false for bold
    /// modifiers (`\bm`, `\boldsymbol`, `\pmb`).
    pub(crate) const fn font_command(self) -> bool {
        !matches!(self, Self::Bold)
    }
}

/// The column alignment of a table.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Aligns {
    /// Each column has this alignment.
    All(&'static str),
    /// Each column of the first row has this alignment; a later column is
    /// centred.
    FirstRow(&'static str),
    /// Right and left by turns. The two columns of a pair have no padding
    /// between them when the number of columns is even.
    Pairs,
    /// These alignments by turns.
    Cycle(&'static [&'static str]),
    /// The alignment of each column, and whether the column has no padding
    /// on that side. A later column is centred.
    Columns(Vec<(&'static str, bool)>),
}

/// A row of a table: the cells.
pub(crate) type Row = Vec<Vec<Exp>>;

/// One expression.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Exp {
    /// A number, for example `3.14`.
    Num(Text),
    /// A symbol or an identifier of one class.
    Sym(Class, Text),
    /// A group in braces.
    Group(Vec<Exp>),
    /// A piece of text with a space at an edge, and the space next to it.
    /// Unlike a group in braces, a container keeps it as one group.
    PaddedText(Vec<Exp>),
    /// A base with a subscript, a superscript or both.
    Scripts {
        base: Box<Exp>,
        sub: Option<Box<Exp>>,
        sup: Option<Box<Exp>>,
        /// `Some(true)` after `\limits`, `Some(false)` after `\nolimits`.
        limits: Option<bool>,
    },
    /// A fraction. `line` is false for a fraction with no line.
    Frac {
        num: Box<Exp>,
        den: Box<Exp>,
        line: bool,
    },
    /// A square root.
    Sqrt(Box<Exp>),
    /// A root with an index: the body, then the index.
    Root(Box<Exp>, Box<Exp>),
    /// `\left ... \right`. `None` is the empty delimiter `.`.
    Fenced {
        open: Option<Text>,
        body: Vec<Exp>,
        close: Option<Text>,
    },
    /// `\middle` with its delimiter.
    Middle(Text),
    /// An accent above or below the body.
    Accent { body: Box<Exp>, mark: Mark },
    /// An expression above or below a base, for example `\overset`.
    Stack {
        base: Box<Exp>,
        under: Option<Box<Exp>>,
        over: Option<Box<Exp>>,
    },
    /// A space command.
    Space(Space),
    /// Text from `\text`. `None`: the text takes the alphabet around it.
    Text(Option<Alphabet>, Text),
    /// A subtree in a math alphabet.
    Styled(Alphabet, Vec<Exp>),
    /// A base that takes its scripts above and below in display math, for
    /// example `\operatorname*` with a name that is not plain text.
    Limits(Box<Exp>),
    /// A delimiter with a fixed size, for example `\big(`: the size in percent.
    Sized(&'static str, Box<Exp>),
    /// `<mstyle displaystyle="...">`, for example `\dfrac`.
    Display(bool, Box<Exp>),
    /// `<menclose>` with its notation, for example `\boxed`.
    Enclose(&'static str, Box<Exp>),
    /// `\phantom`.
    Phantom(Box<Exp>),
    /// A table from an environment or `\\substack`. `cells_in_mrow`: a cell
    /// that does not hold one item is in `<mrow>` (`\\substack`).
    Table {
        aligns: Aligns,
        rows: Vec<Row>,
        cells_in_mrow: bool,
    },
}

impl Exp {
    /// Reports whether the item is an empty symbol in place of a base. An
    /// empty function name, as `\mathop{}` gives, is a name.
    pub(crate) fn is_empty_base(&self) -> bool {
        match self {
            Exp::Sym(class, text) => {
                text.is_empty() && !matches!(class, Class::Func | Class::FuncLimits)
            }
            _ => false,
        }
    }
}

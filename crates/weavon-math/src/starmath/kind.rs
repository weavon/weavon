use super::{styled_quote, tex_accent};
use crate::render::{has_limits, prime_count};
use crate::starmath_symbols::{greek, named};
use crate::tree::{Class, Exp};

/// The kind of a list item, for the spaces and the empty operands `{}`
/// around it. Pandoc puts a space between two items when the table
/// [`SPACE`] says so for the left kind and the right kind.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// An identifier or a number.
    Ordinary,
    /// A Greek letter, for example `%ialpha`.
    Greek,
    /// A named symbol that is not an operator, for example `partial`.
    Symbol,
    /// The dots, for example `dotslow`.
    Dots,
    /// An item with no space on either side: `infinity`, `emptyset` and
    /// the TeX of an accent that Pandoc writes in TeX.
    Glued,
    /// A binary operator with a name, for example `plusminus`, and `/`.
    BinaryOperator,
    /// A relation with a name or in ASCII, for example `approx` or `=`.
    Relation,
    /// A relation without a name, for example `∼`.
    UnnamedRelation,
    /// `+`.
    Plus,
    /// `-`.
    Minus,
    /// A punctuation mark, for example `,`.
    Comma,
    /// `!`.
    Bang,
    /// A function name, for example `sin` or `func tan`.
    Function,
    /// An opening delimiter, for example `(`.
    Open,
    /// A closing delimiter, for example `)`.
    Close,
    /// A symbol with scripts.
    Scripts,
    /// A fraction.
    Fraction,
    /// A root.
    Root,
    /// A `\left`/`\right` pair.
    Fenced,
    /// A styled item, for example `bold nitalic x`.
    Styled,
    /// An upright item, for example `nitalic d`.
    Upright,
    /// An item in a font, for example `font sans nitalic x`.
    Font,
    /// Styled text, for example `bold {"ab"}`.
    StyledText,
    /// Text in quotes.
    Text,
    /// A wide space: `~`.
    Quad,
    /// A large operator, for example `sum`.
    LargeOperator,
    /// An opening brace without its pair.
    OpenBrace,
    /// A closing brace without its pair.
    CloseBrace,
    /// An accent, for example `hat x`.
    Accent,
    /// A group in braces.
    Group,
    /// A table (`matrix { ... }`).
    Table,
    /// `\mid`.
    Bar,
    /// A large operator with scripts in a line, for example `sum_1`.
    ScriptedOperator,
    /// An operator with scripts above and below, for example `sum from 1`.
    LimitsOperator,
    /// The opening side of a pair of fences in a list: `left lline `.
    LeftFence,
    /// The closing side of a pair of fences in a list: ` right rline`.
    RightFence,
}

impl Kind {
    /// The row of the kind in [`SPACE`]: the kind on the left of a space.
    fn row(self) -> usize {
        match self {
            Kind::Ordinary | Kind::Font => 0,
            Kind::Greek => 1,
            Kind::Symbol => 2,
            Kind::Dots
            | Kind::BinaryOperator
            | Kind::Relation
            | Kind::Plus
            | Kind::Comma
            | Kind::Bang
            | Kind::Quad
            | Kind::LargeOperator
            | Kind::LimitsOperator => 3,
            Kind::Glued
            | Kind::Fraction
            | Kind::Root
            | Kind::Text
            | Kind::Group
            | Kind::Table
            | Kind::StyledText => 4,
            Kind::UnnamedRelation | Kind::Open | Kind::LeftFence => 5,
            Kind::Minus => 6,
            Kind::Function | Kind::Scripts | Kind::Styled => 7,
            Kind::Close | Kind::CloseBrace => 8,
            Kind::Fenced | Kind::RightFence => 9,
            Kind::OpenBrace => 10,
            Kind::Accent => 11,
            Kind::Bar => 12,
            Kind::ScriptedOperator => 13,
            Kind::Upright => 14,
        }
    }

    /// The column of the kind in [`SPACE`]: the kind on the right of a space.
    fn column(self) -> usize {
        match self {
            Kind::Ordinary | Kind::Greek | Kind::Scripts | Kind::ScriptedOperator | Kind::Font => 0,
            Kind::Symbol | Kind::Accent => 1,
            Kind::Dots | Kind::BinaryOperator | Kind::Relation | Kind::Plus | Kind::Bang => 2,
            Kind::Glued
            | Kind::UnnamedRelation
            | Kind::Close
            | Kind::Text
            | Kind::LargeOperator
            | Kind::Group
            | Kind::RightFence => 3,
            Kind::Minus => 4,
            Kind::Comma => 5,
            Kind::Function
            | Kind::Styled
            | Kind::LimitsOperator
            | Kind::Upright
            | Kind::StyledText => 6,
            Kind::Open | Kind::OpenBrace => 7,
            Kind::Root => 8,
            Kind::Fenced | Kind::LeftFence => 9,
            Kind::Quad => 10,
            Kind::CloseBrace => 11,
            Kind::Bar => 12,
            Kind::Fraction => 13,
            Kind::Table => 14,
        }
    }

    pub(super) fn space_before(self, right: Kind) -> bool {
        SPACE[self.row()] & (1 << right.column()) != 0
    }

    /// True for a kind with a space after it before each other kind.
    pub(super) fn spaced(self) -> bool {
        self.row() == 3
    }

    /// True for an operator that gets `{}` for a missing operand.
    pub(super) fn infix(self) -> bool {
        matches!(
            self,
            Kind::BinaryOperator | Kind::Relation | Kind::UnnamedRelation
        )
    }

    /// True when a `+` or a `-` after the kind has no left operand.
    pub(super) fn ends_operand(self) -> bool {
        !matches!(
            self,
            Kind::Relation
                | Kind::UnnamedRelation
                | Kind::Open
                | Kind::OpenBrace
                | Kind::Comma
                | Kind::LargeOperator
        )
    }
}

/// For each row kind, the column kinds with a space between them. Bit `n`
/// is column `n` of [`Kind::column`]. The table comes from Pandoc: the
/// pairs of `tests/starmath.tsv`.
const SPACE: [u16; 15] = [
    0b000011101010110, // identifier
    0b000011101110111, // Greek letter
    0b000000011010101, // named symbol
    0b111111111111111, // spaced operator
    0b000000000010100, // fraction
    0b000000000000100, // open delimiter
    0b000000001010101, // minus
    0b000011101010111, // function
    0b100000001010111, // close delimiter
    0b100001001010111, // fenced
    0b000000000000100, // open brace
    0b000000111010101, // accent
    0b000000000010100, // bar
    0b010011101010111, // large operator with scripts
    0b000011101010111, // upright item
];

/// The kind of an item that is not a fence of a pair.
pub(super) fn kind(item: &Exp, display: bool) -> Kind {
    match item {
        Exp::Num(_) => Kind::Ordinary,
        Exp::Sym(class, text) => symbol_kind(*class, text),
        Exp::Scripts { base, limits, .. }
            if unnamed_operator(base) && limits.unwrap_or_else(|| display && has_limits(base)) =>
        {
            Kind::Glued
        }
        Exp::Scripts { base, limits, .. } => match kind(base, display) {
            Kind::LargeOperator | Kind::Function
                if limits.unwrap_or_else(|| display && has_limits(base))
                    && matches!(&**base, Exp::Sym(_, text) if weavon_ast::is_name!(text.as_str(), "∑" | "∏" | "⋃" | "⋂" | "∫" | "lim" | "limsup" | "liminf")) =>
            {
                Kind::LimitsOperator
            }
            Kind::LargeOperator => Kind::ScriptedOperator,
            _ if matches!(&**base, Exp::Sym(Class::Op, text) if prime_count(text) == 0) => {
                Kind::ScriptedOperator
            }
            Kind::Glued if matches!(&**base, Exp::Accent { mark, .. } if tex_accent(mark.mathml).is_some()) => {
                Kind::Glued
            }
            Kind::Function => Kind::Function,
            _ => Kind::Scripts,
        },
        Exp::Styled(style, items) if style.ident() == "normal" && items.len() == 1 => {
            match &items[..] {
                [Exp::Sym(Class::Text, _)] => Kind::Text,
                _ => Kind::Upright,
            }
        }
        Exp::Styled(style, _) if matches!(style.ident(), "sans-serif" | "monospace") => Kind::Font,
        Exp::Styled(style, items) if style.ident() == "normal" && styled_quote(items).is_some() => {
            Kind::Text
        }
        Exp::Text(Some(_), _) => Kind::StyledText,
        Exp::PaddedText(items) => items
            .iter()
            .find(|item| matches!(item, Exp::Text(..)))
            .map_or(Kind::Text, |text| kind(text, display)),
        Exp::Accent { mark, .. } if tex_accent(mark.mathml).is_some() || mark.mathml == "_" => {
            Kind::Glued
        }

        Exp::Group(_) => Kind::Group,
        Exp::Table { .. } => Kind::Table,
        Exp::Text(..) | Exp::Stack { .. } | Exp::Enclose(..) => Kind::Text,
        Exp::Frac { .. } => Kind::Fraction,
        Exp::Sqrt(_) | Exp::Root(..) => Kind::Root,
        Exp::Fenced { .. } => Kind::Fenced,
        Exp::Middle(_) => Kind::BinaryOperator,
        Exp::Accent { .. } | Exp::Phantom(_) => Kind::Accent,
        Exp::Space(_) => Kind::Quad,
        Exp::Styled(..) => Kind::Styled,
        Exp::Limits(body) | Exp::Sized(_, body) => kind(body, display),
        Exp::Display(on, body) => kind(body, *on),
    }
}

fn symbol_kind(class: Class, text: &str) -> Kind {
    if greek(text).is_some() {
        return Kind::Greek;
    }
    match (class, text) {
        (_, "/") => Kind::BinaryOperator,
        (_, "∣") => Kind::Bar,
        (_, "!") => Kind::Bang,
        (_, "∞" | "∅") => Kind::Glued,
        (_, "⊥") => Kind::Relation,
        (_, "…" | "⋯" | "⋮") => Kind::Dots,
        (Class::Bin, "+") => Kind::Plus,
        (Class::Bin, "−") => Kind::Minus,
        (Class::Bin, _) if named(text).is_some() => Kind::BinaryOperator,
        (Class::Rel, _) if named(text).is_some() || text.is_ascii() => Kind::Relation,
        (Class::Rel, _) => Kind::UnnamedRelation,
        (Class::Punct, _) => Kind::Comma,
        (Class::Func | Class::FuncLimits, _) => Kind::Function,
        (Class::Open, "{") => Kind::OpenBrace,
        (Class::Open, _) => Kind::Open,
        (Class::Close, "}") => Kind::CloseBrace,
        (Class::Close, _) => Kind::Close,
        (Class::Op, "∑" | "∫") => Kind::LargeOperator,
        _ if named(text).is_some() => Kind::Symbol,
        _ => Kind::Ordinary,
    }
}

/// True for a large operator without a StarMath name, for example `∐`.
/// Pandoc writes its scripts in a line also in display math.
pub(super) fn unnamed_operator(base: &Exp) -> bool {
    matches!(base, Exp::Sym(Class::Op, text) if !matches!(text.as_str(), "∑" | "∏" | "⋃" | "⋂" | "∫"))
}

use super::groups::ENVIRONMENTS;
use super::text_commands::push_text_command_tokens;
use super::tokens::Tokens;
use crate::symbols;

/// A parse failure: the character offset of the problem in the formula after
/// macro expansion, and its description. Boxed to 8 bytes so `Parsed<T>` stays
/// register-sized across the recursive parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParseFailure(Box<ParseFailureInner>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParseFailureInner {
    column: usize,
    message: String,
}

impl ParseFailure {
    #[cold]
    #[inline(never)]
    pub(crate) fn new(column: usize, message: String) -> Self {
        Self(Box::new(ParseFailureInner { column, message }))
    }

    pub(crate) fn message(&self) -> &str {
        &self.0.message
    }

    pub(crate) fn into_parts(self) -> (usize, String) {
        let inner = *self.0;
        (inner.column, inner.message)
    }
}

pub(super) type Parsed<T> = Result<T, ParseFailure>;

/// The part of a list of tokens that a letter after `#` stands for.
fn part(name: u8) -> Option<Tokens> {
    Some(match name {
        b'S' => Tokens::Skipped,
        b'O' => Tokens::Operator,
        b'D' => Tokens::Digit,
        b'A' => Tokens::Atom,
        b'H' => Tokens::Reference,
        b'U' => Tokens::Unit,
        b'N' => Tokens::Number,
        _ => return None,
    })
}

/// Appends `template`. `#` and a letter stand for a [`part`]. `#T` stands for
/// the names of the text commands, and `#E` for those of the environments.
fn expand(out: &mut String, template: &str) {
    let mut pieces = template.split('#');
    out.push_str(pieces.next().unwrap_or_default());
    for piece in pieces {
        let name = piece.as_bytes().first().copied().unwrap_or_default();
        match name {
            b'T' => push_text_command_tokens(out),
            b'E' => {
                out.push('"');
                out.push_str(&ENVIRONMENTS.replace(' ', "\", \""));
                out.push('"');
            }
            _ => expand(out, part(name).map_or("", symbols::template)),
        }
        out.push_str(piece.get(1..).unwrap_or_default());
    }
}

/// The place in a list in braces where the oracle stops.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lead {
    /// At the start of the list.
    Start,
    /// At the start of the list, after white space.
    SpacedStart,
    /// At the start of the list, after a comment or a command that the
    /// oracle reads as white space.
    Skipped,
    /// After an item.
    After,
    /// At the start of a later row of `\substack`.
    AfterRow,
}

/// The kind of list in braces.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Braces {
    Group,
    /// A row of `\substack`.
    Substack,
    /// The top level of the argument of `\operatorname`. The oracle names
    /// neither the commands that it reads as white space nor
    /// `\operatorname`.
    OperatorName,
}

/// The place in the width of `\hspace` where the oracle stops.
#[derive(Clone, Copy)]
pub(super) enum WidthPart {
    /// Before the number. `spaced`: after white space.
    Start { spaced: bool },
    /// After a minus sign before any digit.
    AfterMinus,
    /// After a digit before the decimal point.
    Number,
    /// After the decimal point.
    Dot,
    /// After a digit after the decimal point.
    Fraction,
    /// After white space between the number and unit.
    SpacedUnit,
    /// After the unit.
    Close,
}

/// The place in the argument of `\num` where the oracle stops.
#[derive(Clone, Copy)]
pub(super) enum NumberPart {
    Start,
    /// After white space at the start.
    SpacedStart,
    /// After an item.
    After,
    /// After white space at the end.
    Spaced,
}

/// The place in the column description of `array` where the oracle stops.
#[derive(Clone, Copy)]
pub(super) enum ColumnPart {
    /// At the start of a group.
    Start,
    /// At the start of a group, after white space.
    SpacedStart,
    /// After a column.
    After,
}

/// What comes before the first cell of a row of a table.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowStart {
    /// The opening of an environment without a column description.
    Opening,
    /// A control word, such as `\cr` or `\hline`, directly before.
    Word,
    /// `\\`, and comments after it.
    RowEnd,
    /// Anything else, such as white space.
    Skip,
}

/// What the oracle reads after a command and what it skips.
#[derive(Clone, Copy)]
pub(super) enum Follow {
    Brace,
    /// A star or a brace, after `\tag`.
    StarOrBrace,
    /// An option in brackets or a brace, after `\hyperref`.
    OptionOrBrace,
    /// An option in brackets, after `\\` in `equation`.
    Option,
    /// Nothing more.
    Nothing,
}

/// What the oracle can read before an argument, as a list of expected
/// tokens names it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Before {
    /// Nothing, after a delimiter of `\genfrac` without braces.
    Nothing,
    /// White space, of which the input has none before the argument.
    WhiteSpace,
    /// More white space, after some.
    Space,
    /// White space, comments and the commands that the oracle reads as
    /// white space.
    Skip,
}

/// The kind of argument.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Slot {
    /// A delimiter of `\genfrac`.
    Delimiter,
    /// The line thickness or the style of `\genfrac`.
    Option,
    /// Math, such as the numerator of `\frac`.
    Math,
    /// An option in brackets or math, after `\surd` and `\xleftarrow`.
    OptionOrMath,
    /// The argument of `\mathbin` and the other class commands.
    Class,
}

#[derive(Clone, Copy)]
pub(super) enum Expect {
    Space,
    Delimiter,
    /// The delimiter after `\big` and the other size commands.
    SizedDelimiter,
    Columns,
    Braced {
        lead: Lead,
        braces: Braces,
    },
    /// The argument of `\operatorname` without a star at the end of the
    /// input. `spaced`: after white space.
    OperatorNameArgument {
        spaced: bool,
    },
    /// A delimiter of `\genfrac` in braces. `read`: after the character.
    /// `spaced`: after white space.
    BracedDelimiter {
        read: bool,
        spaced: bool,
    },
    /// After a recognized delimiter token inside braces in `\genfrac`.
    BracedDelimiterSkip,
    /// After an incomplete text command name at EOF inside `\text{...}`.
    TextCommandPrefix,
    EndAfter,
    EndStart,
    Modulo,
    Cell,
    /// The start of the first cell of a row.
    RowStart(RowStart),
    LaterCell,
    EquationStart,
    EquationAfter,
    Dollar,
    DoubleDollar,
    BracketMathClose,
    /// A list in brackets, such as the index of `\sqrt`.
    Bracket {
        lead: Lead,
    },
    Argument {
        before: Before,
        slot: Slot,
    },
    Script,
    /// The argument of `\text` and its relatives, without a brace.
    TextArgument,
    Text,
    /// At the end of the input in a text group with no pending text.
    TextStart,
    EofAfterTextWord,
    EofAfterTextSymbol,
    EofAfterEmptyGroup,
    EofAfterTextSpace,
    EofAfterSpaceCommand,
    EofAfterTextBackslash,
    Bare(&'static str),
    /// The width of `\hspace`.
    Width(WidthPart),
    /// The argument of `\num`.
    Number(NumberPart),
    /// The brace after a command and what the oracle skips. `letter`:
    /// directly after the name.
    Follow {
        letter: bool,
        next: Follow,
    },
    Style,
    /// After a style command and white space.
    SpacedStyle,
    /// The name of an environment. `spaced`: after white space.
    Environment {
        spaced: bool,
    },
    /// The column description of `array`.
    Column(ColumnPart),
}

#[cold]
#[inline(never)]
pub(super) fn expecting(kind: Expect) -> String {
    let mut s = String::from("expecting ");
    let tokens = match kind {
        Expect::Space
        | Expect::Follow {
            letter: false,
            next: Follow::Nothing,
        } => Tokens::OnlySkipped,
        Expect::Delimiter => Tokens::Delimiter,
        Expect::SizedDelimiter => Tokens::SizedDelimiter,
        Expect::Columns => Tokens::Columns,
        Expect::Braced { lead, braces } => {
            push_braced(&mut s, lead, braces);
            return s;
        }
        Expect::OperatorNameArgument { spaced: false } => Tokens::OperatorName,
        Expect::OperatorNameArgument { spaced: true } => Tokens::SpacedOperatorName,
        Expect::BracedDelimiter { read, spaced } => match (read, spaced) {
            (false, false) => Tokens::DelimiterStart,
            (false, true) => Tokens::SpacedDelimiterStart,
            (true, false) => Tokens::DelimiterEnd,
            (true, true) => Tokens::SpacedDelimiterEnd,
        },
        Expect::BracedDelimiterSkip => Tokens::SkippedDelimiterEnd,
        Expect::TextCommandPrefix => {
            s.push_str("text, ");
            Tokens::OnlySkipped
        }
        Expect::EndAfter => Tokens::EndAfter,
        Expect::EndStart => Tokens::EndStart,
        Expect::Modulo => Tokens::Modulo,
        Expect::Cell => Tokens::Cell,
        Expect::RowStart(start) => match start {
            RowStart::Opening => Tokens::RowOpening,
            RowStart::Word => Tokens::RowWord,
            RowStart::RowEnd => Tokens::RowEnd,
            RowStart::Skip => Tokens::RowSkip,
        },
        Expect::LaterCell => Tokens::LaterCell,
        Expect::EquationStart => Tokens::EquationStart,
        Expect::EquationAfter => Tokens::EquationAfter,
        Expect::Dollar => Tokens::Dollar,
        Expect::DoubleDollar => Tokens::DoubleDollar,
        Expect::BracketMathClose => Tokens::BracketMathClose,
        Expect::Bracket { lead } => match lead {
            Lead::Start => Tokens::BracketStart,
            Lead::SpacedStart => Tokens::SpacedBracketStart,
            _ => Tokens::BracketAfter,
        },
        Expect::Argument { before, slot } => {
            match before {
                Before::Nothing => {}
                Before::WhiteSpace => s.push_str("white space, "),
                Before::Space => s.push_str("space, "),
                Before::Skip => expand(&mut s, "#S, "),
            }
            match slot {
                Slot::Delimiter => Tokens::SlotDelimiter,
                Slot::Option => Tokens::SlotOption,
                Slot::Math => Tokens::SlotMath,
                Slot::OptionOrMath => Tokens::SlotOptionOrMath,
                Slot::Class => Tokens::SlotClass,
            }
        }
        Expect::Script => Tokens::Script,
        Expect::TextArgument => Tokens::TextArgument,
        Expect::Text => Tokens::Text,
        Expect::TextStart | Expect::EofAfterSpaceCommand => Tokens::TextStart,
        Expect::EofAfterTextWord => Tokens::AfterTextWord,
        Expect::EofAfterTextSymbol => Tokens::AfterTextSymbol,
        Expect::EofAfterEmptyGroup => Tokens::AfterEmptyGroup,
        Expect::EofAfterTextSpace => Tokens::AfterTextSpace,
        Expect::EofAfterTextBackslash => Tokens::AfterTextBackslash,
        Expect::Bare(name) => {
            s.push_str(name);
            return s;
        }
        Expect::Width(part) => match part {
            WidthPart::Start { spaced: true } => Tokens::SpacedWidth,
            WidthPart::Start { spaced: false } => Tokens::WidthStart,
            WidthPart::AfterMinus => Tokens::WidthAfterMinus,
            WidthPart::Number => Tokens::WidthNumber,
            WidthPart::Dot => Tokens::WidthDot,
            WidthPart::Fraction => Tokens::WidthFraction,
            WidthPart::SpacedUnit => Tokens::WidthUnit,
            WidthPart::Close => Tokens::WidthClose,
        },
        Expect::Number(part) => match part {
            NumberPart::Start => Tokens::NumberStart,
            NumberPart::SpacedStart => Tokens::SpacedNumberStart,
            NumberPart::After => Tokens::NumberAfter,
            NumberPart::Spaced => Tokens::SpacedNumberEnd,
        },
        Expect::Follow { letter, next } => {
            if letter {
                s.push_str("letter, ");
            }
            match next {
                Follow::Brace => Tokens::Brace,
                Follow::StarOrBrace => Tokens::StarOrBrace,
                Follow::OptionOrBrace => Tokens::OptionOrBrace,
                Follow::Option => Tokens::OptionStart,
                Follow::Nothing => Tokens::OnlySkipped,
            }
        }
        Expect::Style => Tokens::Style,
        Expect::SpacedStyle => Tokens::SpacedStyle,
        Expect::Environment { spaced: true } => Tokens::SpacedEnvironment,
        Expect::Environment { spaced: false } => Tokens::Environment,
        Expect::Column(part) => match part {
            ColumnPart::Start => Tokens::ColumnStart,
            ColumnPart::SpacedStart => Tokens::SpacedColumnStart,
            ColumnPart::After => Tokens::ColumnAfter,
        },
    };
    expand(&mut s, symbols::template(tokens));
    s
}

fn push_braced(s: &mut String, lead: Lead, braces: Braces) {
    let named = braces != Braces::OperatorName;
    s.push_str(match lead {
        Lead::Start => "white space, ",
        Lead::SpacedStart => "space, ",
        _ => "",
    });
    let start = matches!(lead, Lead::Start | Lead::SpacedStart | Lead::Skipped);
    let parts = [
        (lead == Lead::AfterRow, r##"#S, "[", "##),
        (named && start, "#S, "),
        (true, r##""\\", "{", "##),
        (named, r##""\\operatorname", "##),
        (true, "#A"),
        (braces == Braces::Substack, r##", "\\\\", "\\cr""##),
        (lead != Lead::Start, ", white space"),
        (true, r##" or "}""##),
    ];
    for (_, part) in parts.iter().filter(|(on, _)| *on) {
        expand(s, part);
    }
}

use super::groups::ENVIRONMENTS;
use super::text_commands::push_text_command_tokens;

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

/// The tokens that the oracle skips, as the whole list.
const SKIP_ONLY: &str = r##""%", "\\label", "\\tag", "\\nonumber", whitespace or "\\allowbreak""##;

/// The text of a part of [`expand`].
fn part(name: u8) -> &'static str {
    match name {
        b'S' => r##""%", "\\label", "\\tag", "\\nonumber", whitespace, "\\allowbreak""##,
        b'O' => {
            r##""!", "'", "''", "'''", "''''", "*", "+", ",", "-", ".", "/", ":", ":=", ";", "<", "=", ">", "?", "@", "~""##
        }
        b'D' => r##"digit, ".", #O, "_", "^", "'", "\\left", "\\lVert""##,
        b'A' => "letter, #D, #H, #T",
        b'H' => r##""\\hyperref", "``", "''", "`", "~""##,
        b'U' => r##""em", "pt", "in", "cm", "mm", "ex", "mu", "pc" or "bp""##,
        b'N' => r##""+-", "+", "-", ",", "i", "x", " ""##,
        _ => "",
    }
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
            _ => expand(out, part(name)),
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
    let template = match kind {
        Expect::Space
        | Expect::Follow {
            letter: false,
            next: Follow::Nothing,
        } => SKIP_ONLY,
        Expect::Delimiter => {
            r##"#S, "\\", ".", "<", ">", "/", "\\backslash", "\\uparrow", "\\downarrow", "\\updownarrow", "\\Uparrow", "\\Downarrow" or "\\Updownarrow""##
        }
        Expect::SizedDelimiter => r##"#S, "\\" or #O"##,
        Expect::Columns => r##"#S, white space or "{""##,
        Expect::Braced { lead, braces } => {
            push_braced(&mut s, lead, braces);
            ""
        }
        Expect::OperatorNameArgument { spaced: false } => r##"letter, #S, "*", #O, "\\" or "{""##,
        Expect::OperatorNameArgument { spaced: true } => r##"#S, "*", #O, "\\" or "{""##,
        Expect::BracedDelimiter { read, spaced } => match (read, spaced) {
            (false, false) => r##"white space, "\\" or "}""##,
            (false, true) => r##"space, "\\", white space or "}""##,
            (true, false) => r##"white space or "}""##,
            (true, true) => r##"space or "}""##,
        },
        Expect::BracedDelimiterSkip => r##"#S, white space or "}""##,
        Expect::TextCommandPrefix => {
            s.push_str("text, ");
            SKIP_ONLY
        }
        Expect::EndAfter => r##""\\", "{", "\\operatorname", #A or end of input"##,
        Expect::EndStart => r##"#S, "\\", "{", "\\operatorname", #A or end of input"##,
        Expect::Modulo => r##"#S, "\\", "{", "\\operatorname", letter, #D, #H or #T"##,
        Expect::Cell => {
            r##""\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #A, "&" or white space"##
        }
        Expect::RowStart(start) => match start {
            RowStart::Opening => {
                r##"#S, white space, "\\hline", "\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #A or "&""##
            }
            RowStart::Word => {
                r##"letter, #S, "\\hline", "\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #D, #H, #T, "&" or white space"##
            }
            RowStart::RowEnd => {
                r##""%", "[", "\\label", "\\tag", "\\nonumber", whitespace, "\\allowbreak", "\\hline", "\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #A, "&" or white space"##
            }
            RowStart::Skip => {
                r##"#S, "\\hline", "\\", "\\end", "\\\\", "\\cr", "{", "\\operatorname", #A, "&" or white space"##
            }
        },
        Expect::LaterCell => r##""&", "\\\\", "\\cr", white space or "\\end""##,
        Expect::EquationStart => {
            r##"#S, white space, "\\end", "\\", "\\\\", "\\cr", "{", "\\operatorname", letter, #D, #H or #T"##
        }
        Expect::EquationAfter => {
            r##""\\", "\\\\", "\\cr", "{", "\\operatorname", #A, white space or "\\end""##
        }
        Expect::Dollar => r##""\\", "{", "\\operatorname", #A or "$""##,
        Expect::DoubleDollar => r##""\\", "{", "\\operatorname", #A or "$$""##,
        Expect::BracketMathClose => r##""\\", "{", "\\operatorname", #A or "\\]""##,
        Expect::Bracket { lead } => match lead {
            Lead::Start => {
                r##"white space, "\\", "]", "{", "\\operatorname", letter, #D, #H or #T"##
            }
            Lead::SpacedStart => r##"space, "\\", "]", "{", "\\operatorname", #A or white space"##,
            _ => r##""\\", "]", "{", "\\operatorname", #A or white space"##,
        },
        Expect::Argument { before, slot } => {
            s.push_str(match before {
                Before::Nothing | Before::Skip => "",
                Before::WhiteSpace => "white space, ",
                Before::Space => "space, ",
            });
            if before == Before::Skip {
                expand(&mut s, "#S, ");
            }
            match slot {
                Slot::Delimiter => r##""{", "\\" or #O"##,
                Slot::Option => r##""{", #O or "\\""##,
                Slot::Math => r##"#O, "\\" or "{""##,
                Slot::OptionOrMath => r##""[", #O, "\\" or "{""##,
                Slot::Class => {
                    r##""{", letter, digit, ".", #O, "_", "^", "'", "\\left", "\\lVert", "\\", #H or #T"##
                }
            }
        }
        Expect::Script => {
            r##"#S, "\\operatorname", "{", letter, digit, #O, "_", "^", "'", "\\left", "\\lVert", "\\", #H or #T"##
        }
        Expect::TextArgument => r##"#S, "{", #T or "\\""##,
        Expect::Text => r##"text, "}", "\\", "{", "$$", "$", "\\(" or "\\[""##,
        Expect::TextStart | Expect::EofAfterSpaceCommand => {
            r##""}", text, "\\", "{", "$$", "$", "\\(" or "\\[""##
        }
        Expect::EofAfterTextWord => {
            r##"letter, white space, "{", text, "}", "\\", "$$", "$", "\\(" or "\\[""##
        }
        Expect::EofAfterTextSymbol => {
            r##"white space, "{", text, "}", "\\", "$$", "$", "\\(" or "\\[""##
        }
        Expect::EofAfterEmptyGroup => r##""{", text, "}", "\\", "$$", "$", "\\(" or "\\[""##,
        Expect::EofAfterTextSpace => r##"space, "{", text, "}", "\\", "$$", "$", "\\(" or "\\[""##,
        Expect::EofAfterTextBackslash => r##"text, " ", "!", ",", ":", ";" or ">""##,
        Expect::Bare(name) => {
            s.push_str(name);
            ""
        }
        Expect::Width(part) => match part {
            WidthPart::Start { spaced: true } => {
                "space, \"-\", digit or \".\"\n  expected a number"
            }
            WidthPart::Start { spaced: false } => {
                "white space, \"-\", digit or \".\"\n  expected a number"
            }
            WidthPart::AfterMinus => "#S, digit or \".\"\n  expected a number",
            WidthPart::Number => r##"digit, ".", white space, #U"##,
            WidthPart::Dot => "digit",
            WidthPart::Fraction => "digit, white space, #U",
            WidthPart::SpacedUnit => "space, #U",
            WidthPart::Close => r##"#S, white space or "}""##,
        },
        Expect::Number(part) => match part {
            NumberPart::Start => r##"white space, #N or "}""##,
            NumberPart::SpacedStart => r##"space, #N, white space or "}""##,
            NumberPart::After => r##"#N, white space or "}""##,
            NumberPart::Spaced => r##"space or "}""##,
        },
        Expect::Follow { letter, next } => {
            if letter {
                s.push_str("letter, ");
            }
            match next {
                Follow::Brace => r##"#S or "{""##,
                Follow::StarOrBrace => r##"#S, "*" or "{""##,
                Follow::OptionOrBrace => r##"#S, "[" or "{""##,
                Follow::Option => r##"#S or "[""##,
                Follow::Nothing => SKIP_ONLY,
            }
        }
        Expect::Style => r##"letter, #S, "{", "\\operatorname", #D, "\\", #H or #T"##,
        Expect::SpacedStyle => r##"#S, "{", "\\operatorname", letter, #D, "\\", #H or #T"##,
        Expect::Environment { spaced: true } => "space or #E",
        Expect::Environment { spaced: false } => "white space or #E",
        Expect::Column(part) => match part {
            ColumnPart::Start => r##"white space, letter, "|", "@", "!", ">", "<", "*" or "}""##,
            ColumnPart::SpacedStart => {
                r##"space, letter, "|", "@", "!", ">", "<", "*", white space or "}""##
            }
            ColumnPart::After => r##"letter, "|", "@", "!", ">", "<", "*", white space or "}""##,
        },
    };
    expand(&mut s, template);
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

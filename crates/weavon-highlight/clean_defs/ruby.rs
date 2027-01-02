//! Clean-room Ruby, from the Ruby documentation and black-box runs of the
//! oracle. `Org Mode` includes the context `Ruby` and falls through to
//! `Expr`. After a value, `%`, `/` and `?` are operators; elsewhere they
//! start a literal.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::RUBY)
        .weak_delims("?!")
        .list("access control", ACCESS_CONTROL)
        .list("attribute definitions", "attr_accessor attr_reader attr_writer")
        .list("control flow", CONTROL_FLOW)
        .list("words before a value", WORDS_BEFORE_VALUE)
        .list("kernel methods", KERNEL_METHODS)
        .list("keywords", "alias undef")
        .list("pseudo variables", "__FILE__ __LINE__ caller false nil self super true");
        "Ruby", Normal {
            Re("^=begin(?:\\s|$)") => Comment, Push("Block Comment");
            Re("^__END__$") => ControlFlow, Push("Data");
            include "Expr";
        }
        "Expr", Normal {
            Spaces => Normal;
            Char('#') => Comment, Push("Comment");
            Re(r#"<<[~-](?=['"`]?\w)"#) => Operator, Push("Indented Heredoc Word");
            Re(r#"<<(?=['"`]?\w)"#) => Operator, Push("Heredoc Word");
            Char('"') => String, Push("Double Quoted");
            Re(r"'(?:\\.|[^'\\])'") => Char;
            Char('\'') => VerbatimString, Push("Single Quoted");
            Char('`') => Information, Push("Command");
            use percent_literals;
            Char('/') => SpecialString, Push("Regex");
            Re(r"\?\\.") => SpecialChar;
            Re(r"\?(?=[^\s\\])") => SpecialChar, Push("Character");
            Re("0[xX][0-9A-Fa-f_]+|0[bB][01_]+|0[oO][0-7_]+|0[0-7_]+") => BaseN, AFTER;
            Re(r"[0-9][0-9_]*(?:\.[0-9][0-9_]*(?:[eE][-+]?[0-9]+)?|[eE][-+]?[0-9]+)") => Float, AFTER;
            Re("[0-9][0-9_]*") => DecVal, Push("Number Suffix");
            Re(r"@@?[A-Za-z_]\w*") => Other, AFTER;
            Re(r"\$(?:[A-Za-z_]\w*|[0-9]+|-\w|[^\sA-Za-z0-9_-])") => Variable, AFTER;
            Re(r#":(?:[A-Za-z_]\w*[?!=]?|"[^"]*")"#) => Warning, AFTER;
            Re(r"[A-Za-z_]\w*[?!]?:(?!:)") => Warning, AFTER;
            words "words before a value" ControlFlow;
            Kw("control flow") => ControlFlow, AFTER;
            Kw("keywords") => Keyword, AFTER;
            Kw("pseudo variables") => DecVal, AFTER;
            Kw("access control") => Attribute, AFTER;
            Kw("attribute definitions") => Other, AFTER;
            Kw("kernel methods") => Function, AFTER;
            Re(r"[A-Z][A-Z0-9_]*\b") => Constant, AFTER;
            Re(r"[A-Z]\w*") => DataType, AFTER;
            Re(r"[a-z_]\w*[?!]?") => Normal, AFTER;
            Re(r"\.[A-Za-z_]\w*[?!]?") => Attribute, AFTER;
            Re(r"\.\.\.?") => Operator;
            Char('.') => Attribute, Push("Member");
            Str("::") => Operator, Push("Scope");
            AnyOf("[]") => Keyword, AFTER;
            Char('}') => Operator, AFTER;
            AnyOf("@$") => Error;
            AnyOf(")") => Normal, AFTER;
            Re(r"[-+*/%=<>!&|^~?:{]") => Operator;
            Re(r"\S") => Normal;
        }
        "After Value", Normal {
            Spaces => Normal;
            Re(r"[%/?](?!=)|<<") => Operator, Pop(1);
            leave Pop(1);
        }
        "Member", Normal {
            Spaces => Normal;
            Char('#') => Comment, PopPush(1, "Comment");
            Char('.') => Attribute;
            Re(r"[A-Za-z_]\w*[?!]?") => Attribute, PopPush(1, "After Value");
            otherwise PopPush(1, "After Value");
        }
        "Number Suffix", Normal {
            Re(r"[ri]\b") => BuiltIn, PopPush(1, "After Value");
            otherwise PopPush(1, "After Value");
            end Pop(1);
        }
        "Character", Char { Re(".") => Char, PopPush(1, "After Value"); end Pop(1); }
        "Scope", Normal {
            Re(r"[a-z_]\w*[?!]?") => Attribute, PopPush(1, "After Value");
            otherwise PopPush(1, "After Value");
            end Pop(1);
        }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "Block Comment", Comment {
            Re("^=end(?:\\s.*)?$") => Comment, Pop(1);
            Spaces => Comment;
            include "##Comments";
        }
        "Data", Normal {  }
        "Double Quoted", String {
            Char('"') => String, PopPush(1, "After String");
            use interpolation;
            Re(r"\\.") => SpecialChar;
        }
        "After String", Normal {
            Re(":(?!:)") => Warning, PopPush(1, "After Value");
            otherwise PopPush(1, "After Value");
            end Pop(1);
        }
        "Single Quoted", VerbatimString {
            Re(r"\\[\\']") => String;
            Char('\'') => VerbatimString, PopPush(1, "After Value");
        }
        "Command", Information {
            Re(r"\\.") => Information;
            Char('`') => Information, PopPush(1, "After Value");
        }
        "Regex", SpecialString {
            Re("/[a-z]*") => SpecialString, PopPush(1, "After Value");
            use interpolation;
            Re(r"\\.") => SpecialChar;
        }
        "Interpolation", Normal {
            Char('}') => SpecialChar, Pop(1);
            Char('{') => Operator, Push("Braces");
            include "Expr";
        }
        "Braces", Normal {
            Char('}') => Operator, PopPush(1, "After Value");
            Char('{') => Operator, Push("Braces");
            include "Expr";
        }
    };
    percent_contexts(heredoc_contexts(lang)).build()
}

/// An escape sequence hides the end of the text, as in Pandoc.
fn heredoc_contexts(lang: Lang) -> Lang {
    let word = |c: Ctx, body, raw_body| {
        c.rule(M::Re("'([^']*)'"), ControlFlow, PopPush(1, raw_body))
            .rule(M::Re(r#"["`]([^"`]*)["`]"#), ControlFlow, PopPush(1, body))
            .rule(M::Re(r"(\w+)"), ControlFlow, PopPush(1, body))
            .fallthrough(Pop(1))
            .line_end(Pop(1))
    };
    let end = |c: Ctx| {
        c.dynamic()
            .rule_with(M::Re("^%1$"), ControlFlow, Pop(1), opts().dynamic())
    };
    let indented_end = |c: Ctx| {
        c.dynamic()
            .rule_with(M::Re(r"^\s+(?=%1$)"), Documentation, Stay, opts().dynamic())
            .rule_with(
                M::Re("%1$"),
                ControlFlow,
                Pop(1),
                opts().dynamic().first_non_space(),
            )
    };
    contexts! { lang;
        "Heredoc Word", Normal { use word("Heredoc", "Raw Heredoc"); }
        "Indented Heredoc Word", Normal { use word("Indented Heredoc", "Raw Indented Heredoc"); }
        "Heredoc", Documentation { use end; use heredoc_text; }
        "Raw Heredoc", Documentation { use end; }
        "Indented Heredoc", Documentation { use indented_end; use heredoc_text; }
        "Raw Indented Heredoc", Documentation { use indented_end; }
        "Open Heredoc", Documentation { use heredoc_text; }
    }
}

fn heredoc_text(c: Ctx) -> Ctx {
    rules! { c;
        use interpolation;
        Re(r"\\(?:u\{[^}]*\}|.)") => SpecialChar, PopPush(1, "Open Heredoc");
        Re(r"#(?:@@?|\$)\w+") => SpecialChar;
        Char('#') => String;
    }
}

/// The switch after a value.
const AFTER: super::Switch = Push("After Value");

fn interpolation(c: Ctx) -> Ctx {
    c.rule(M::Str("#{"), SpecialChar, Push("Interpolation"))
}

/// `%q(...)`, `%w[...]`, `%i[...]` hold verbatim text; `%Q`, `%` and
/// `%r` interpolate.
fn percent_literals(c: Ctx) -> Ctx {
    PERCENT.iter().fold(c, |c, (open, context)| {
        c.rule(M::Re(open), Other, Push(context))
    })
}

const PERCENT: [(&str, &str); 12] = [
    (r"%[qwiWI]\(", "Verbatim Parentheses"),
    (r"%[qwiWI]\[", "Verbatim Brackets"),
    (r"%[qwiWI]\{", "Verbatim Braces"),
    (r"%[qwiWI]<", "Verbatim Angles"),
    (r"%Q?\(", "String Parentheses"),
    (r"%Q?\[", "String Brackets"),
    (r"%Q?\{", "String Braces"),
    (r"%Q?<", "String Angles"),
    (r"%r\(", "Regex Parentheses"),
    (r"%r\[", "Regex Brackets"),
    (r"%r\{", "Regex Braces"),
    (r"%r<", "Regex Angles"),
];

fn percent_contexts(lang: Lang) -> Lang {
    // The open and close characters, the literal contexts, and the
    // contexts of a nested pair of the same characters.
    const CLOSE: [(char, char, &str, &str, &str, &str); 4] = [
        (
            '(',
            ')',
            "Verbatim Parentheses",
            "String Parentheses",
            "Verbatim Nested Parentheses",
            "String Nested Parentheses",
        ),
        (
            '[',
            ']',
            "Verbatim Brackets",
            "String Brackets",
            "Verbatim Nested Brackets",
            "String Nested Brackets",
        ),
        (
            '{',
            '}',
            "Verbatim Braces",
            "String Braces",
            "Verbatim Nested Braces",
            "String Nested Braces",
        ),
        (
            '<',
            '>',
            "Verbatim Angles",
            "String Angles",
            "Verbatim Nested Angles",
            "String Nested Angles",
        ),
    ];
    const REGEX: [(&str, &str, &str); 4] = [
        ("Regex Parentheses", r"\)", "Regex Flags"),
        ("Regex Brackets", r"\]", "Regex Flags"),
        ("Regex Braces", r"\}", "Regex Flags"),
        ("Regex Angles", ">", "Regex Flags"),
    ];
    let lang = CLOSE.iter().fold(
        lang,
        |lang, &(open, close, verbatim, string, verbatim_nested, string_nested)| {
            contexts! { lang;
                verbatim, VerbatimString {
                    Re(r"\\.") => VerbatimString;
                    Char(open) => VerbatimString, Push(verbatim_nested);
                    Char(close) => Other, PopPush(1, "After Value");
                }
                verbatim_nested, VerbatimString {
                    Re(r"\\.") => VerbatimString;
                    Char(open) => VerbatimString, Push(verbatim_nested);
                    Char(close) => VerbatimString, Pop(1);
                }
                string, String {
                    Char(open) => String, Push(string_nested);
                    Char(close) => Other, PopPush(1, "After Value");
                    use interpolation;
                    Re(r"\\.") => SpecialChar;
                }
                string_nested, String {
                    Char(open) => String, Push(string_nested);
                    Char(close) => String, Pop(1);
                    use interpolation;
                    Re(r"\\.") => SpecialChar;
                }
            }
        },
    );
    REGEX
        .iter()
        .fold(lang, |lang, (name, close, flags)| {
            contexts! { lang;
                name, String {
                    Re(close) => Other, PopPush(1, flags);
                    use interpolation;
                    Re(r"\\.") => SpecialChar;
                }
            }
        })
        .context("Regex Flags", Normal, |c| {
            c.rule(M::Re("[a-z]+"), SpecialString, PopPush(1, "After Value"))
                .fallthrough(PopPush(1, "After Value"))
        })
}

const ACCESS_CONTROL: &str = "private private_class_method protected public public_class_method";

const CONTROL_FLOW: &str = "
    END break case class def defined? end in module next redo retry return yield
";

const WORDS_BEFORE_VALUE: &str = "
    BEGIN and begin do else elsif ensure for if not or rescue then unless until when while
";

const KERNEL_METHODS: &str = "
    abort at_exit autoload autoload? binding block_given? catch chomp chop eval exec exit exit!
    extend fail fork format gets global_variables gsub include iterator? lambda load local_variables
    loop method_missing open p prepend print printf proc putc puts raise rand readline readlines
    refine require require_relative select set_trace_func sleep sprintf srand sub syscall system
    test throw trace_var trap untrace_var using warn
";

//! Clean-room Elixir, from the Elixir documentation and black-box runs of
//! the oracle. `Elixir/EEx` and `Elixir/HEEx` include the context
//! `Normal`; `do`, `end` and `fn` push no context, so that EEx sees `%>`.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::ELIXIR)
        .weak_delims("?!")
        .list("builtins", "__CALLER__ __DIR__ __ENV__ __MODULE__ __STACKTRACE__")
        .list("control flow", "catch cond else if raise reraise rescue throw try unless")
        .list("imports", "alias import require use")
        .list("keywords", KEYWORDS)
        .list("special values", "false nil true");
        "Normal", Normal {
            Char('#') => Comment, Push("Comment");
            Re(r#"@(?:moduledoc|typedoc|doc)\s+(?:~[A-Z])?""""#) => Normal, Push("Doc Heredoc");
            Re(r#"@(?:moduledoc|typedoc|doc)\s+""#) => Normal, Push("Doc String");
            Char('@') => Normal, Push("Attribute");
            Str("~H\"\"\"") => String, Push("HEEx Heredoc");
            Str("~H\"") => String, Push("HEEx String");
            include "Sigils";
            Str("\"\"\"") => String, Push("Heredoc");
            Re(r#""(?:[^"\\]|\\.)*":(?!:)"#) => Variable;
            Char('"') => String, Push("String");
            Char('\'') => VerbatimString, Push("Charlist");
            Str("::") => Operator;
            Str(":\"") => Variable, Push("Atom String");
            Re(r"[A-Za-z_]\w*[?!]?:(?!:)") => Variable;
            Re(r":[A-Za-z_]\w*[?!]?|:(?=[^\s:])") => Variable;
            Re(r"\?(?:\\.|[^\s\\])") => Char;
            Re("0x[0-9A-Fa-f_]+|0b[01_]+|0o[0-7_]+") => BaseN;
            Re(r"[0-9][0-9_]*\.[0-9][0-9_]*(?:[eE][-+]?[0-9]+)?") => Float;
            Re("[0-9][0-9_]*") => DecVal;
            Re(r"(?:def|defp|defmacro|defmacrop|defguard|defguardp)\b") => Keyword, Push("Definition Name");
            words "keywords" Keyword, "control flow" ControlFlow, "imports" Import, "builtins" BuiltIn;
            words "special values" Variable;
            Re(r"_+(?:[a-z]\w*)?") => Comment;
            Re(r"[a-z]\w*[?!]?(?=\()") => Function;
            Re(r"[A-Za-z]\w*[?!]?") => Normal;
            Str("..") => Operator;
            Re("<<|>>") => Normal;
            Str("=>") => Operator;
            Re(OPERATOR) => Error;
        }
        // After `@`, all text up to a name, a space or the line end is
        // plain: `@1"z` is one plain run, `@-x` ends after `-`.
        "Attribute", Normal {
            Re(r"\b_*[a-z]\w*[?!]?") => Normal, Pop(1);
            Re(r"\s") => Normal, Pop(1), lookahead;
            end Pop(1);
        }
        "Definition Name", Normal {
            Spaces => Normal;
            Re(r"[a-z_]\w*[?!]?") => Function, Pop(1);
            leave Pop(1);
        }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "Interpolation", Normal {
            Char('}') => Function, Pop(1);
            Char('{') => Normal, Push("Braces");
            include "Normal";
        }
        "Braces", Normal {
            Char('}') => Normal, Pop(1);
            Char('{') => Normal, Push("Braces");
            include "Normal";
        }
        "String", String {
            Char('"') => String, Pop(1);
            use interpolation;
            Re(r"\\.") => SpecialChar;
        }
        "Heredoc", String { Str("\"\"\"") => String, Pop(1); }
        "Charlist", VerbatimString {
            Re(r"\\.") => VerbatimString;
            Char('\'') => VerbatimString, Pop(1);
        }
        "Atom String", Variable {
            Char('"') => Variable, Pop(1);
            use interpolation;
            Re(r"\\.") => Variable;
        }
        "Doc Heredoc", Documentation { Str("\"\"\"") => Documentation, Pop(1); use interpolation; }
        "Doc String", Documentation {
            Char('"') => Documentation, Pop(1);
            use interpolation;
            Re(r"\\.") => Documentation;
        }
        "HEEx Heredoc", Normal { Str("\"\"\"") => String, Pop(1); include "##Elixir/HEEx"; }
        "HEEx String", Normal { Char('"') => String, Pop(1); include "##Elixir/HEEx"; }
        // A sigil with a lower-case letter shows interpolation.
        "Sigils", Normal {
            Re(r#"~[a-z]("""|''')"#) => String, Push("Sigil Heredoc");
            Re(r#"~[A-Z]("""|''')"#) => String, Push("Raw Sigil Heredoc");
            for (open, interpolating, raw) in (SIGIL_PAIRS.iter()) {
                Re(open.0) => String, Push(interpolating);
                Re(open.1) => String, Push(raw);
            };
            Re(r#"~[a-z]([/|"'])"#) => String, Push("Sigil Same");
            Re(r#"~[A-Z]([/|"'])"#) => String, Push("Raw Sigil Same");
        }
        "Sigil Heredoc", String { dynamic; use sigil_end(r"%1[a-zA-Z]*"); use interpolation; }
        "Raw Sigil Heredoc", String { dynamic; use sigil_end(r"%1[a-zA-Z]*"); }
        "Sigil Same", String { dynamic; use sigil_end(r"%1[a-zA-Z]*"); use interpolation; }
        "Raw Sigil Same", String { dynamic; use sigil_end(r"%1[a-zA-Z]*"); }
    };
    SIGIL_CLOSERS
        .iter()
        .fold(lang, |lang, (interpolating, raw, close)| {
            contexts! { lang;
                interpolating, String { use sigil_end(close); use interpolation; }
                raw, String { use sigil_end(close); }
            }
        })
        .build()
}

/// The open patterns of the sigils with a pair of brackets and the names
/// of their contexts.
const SIGIL_PAIRS: [((&str, &str), &str, &str); 4] = [
    (
        (r"~[a-z]\(", r"~[A-Z]\("),
        "Sigil Parentheses",
        "Raw Sigil Parentheses",
    ),
    (
        (r"~[a-z]\[", r"~[A-Z]\["),
        "Sigil Brackets",
        "Raw Sigil Brackets",
    ),
    (
        (r"~[a-z]\{", r"~[A-Z]\{"),
        "Sigil Braces",
        "Raw Sigil Braces",
    ),
    ((r"~[a-z]<", r"~[A-Z]<"), "Sigil Angles", "Raw Sigil Angles"),
];

/// The contexts of the sigils with a pair of brackets, and the end of each.
const SIGIL_CLOSERS: [(&str, &str, &str); 4] = [
    ("Sigil Parentheses", "Raw Sigil Parentheses", r"\)[a-zA-Z]*"),
    ("Sigil Brackets", "Raw Sigil Brackets", r"\][a-zA-Z]*"),
    ("Sigil Braces", "Raw Sigil Braces", r"\}[a-zA-Z]*"),
    ("Sigil Angles", "Raw Sigil Angles", r">[a-zA-Z]*"),
];

/// The end of a sigil, with its modifier letters. An escape does not end
/// it.
fn sigil_end(c: Ctx, close: &'static str) -> Ctx {
    let dynamic = close.contains('%');
    let o = if dynamic { opts().dynamic() } else { opts() };
    c.rule(M::Re(r"\\."), String, Stay)
        .rule_with(M::Re(close), String, Pop(1), o)
}

fn interpolation(c: Ctx) -> Ctx {
    c.rule(M::Str("#{"), Function, Push("Interpolation"))
}

/// The operators, which the oracle shows as errors.
const OPERATOR: &str = concat!(
    r"<\|>|\|>|~>|<-|->|===|!==|==|!=|=~|&&|\|\||<>|\+\+|--|//|\*\*|\\\\|<=|>=",
    r"|[|&*=+\-<>^/!]"
);

const KEYWORDS: &str = "
    after and case def defdelegate defexception defguard defguardp defimpl defmacro defmacrop
    defmodule defoverridable defp defprotocol defrecord defstruct do end fn for in not or quote
    receive super unquote unquote_splicing when with
";

//! Clean-room LaTeX, from the LaTeX documentation and black-box runs of
//! the oracle. `Doxygen` includes the start context for formulas. A
//! command ends at a character that is not a letter or `@`; `\def\bar` is
//! one command.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::LATEX)
        .weak_delims("\\")
        .list("builtins", BUILTINS)
        .list("keywords", KEYWORDS)
        .list("references", REFERENCES);
        "Normal", Normal {
            Char('%') => Comment, Push("Comment");
            use environment(MATH_ENVIRONMENTS, "Math Begin");
            use environment(ALIGNAT_ENVIRONMENTS, "Alignat Begin");
            use environment(VERBATIM_ENVIRONMENTS, "Verbatim Begin");
            use environment(OPTION_ENVIRONMENTS, "Verbatim Option Begin");
            use environment("lstlisting", "Listing Begin");
            use environment("minted", "Minted Begin");
            use environment("comment", "Comment Begin");
            use environment(TABLE_ENVIRONMENTS, "Table Begin");
            Re(r"\\iffalse(?![A-Za-z@])") => Comment, Push("False Branch");
            Re(r"\\(?:begin|end)(?![A-Za-z@])") => Keyword, Push("Environment");
            Str("$$") => SpecialString, Push("Display Math");
            Char('$') => SpecialString, Push("Inline Math");
            Str("\\(") => SpecialString, Push("Parenthesis Math");
            Str("\\[") => SpecialString, Push("Bracket Math");
            Kw("builtins") => BuiltIn, Push("Argument");
            Kw("references") => Keyword, Push("Argument");
            Kw("keywords") => Keyword, Push("Star");
            Re(r"\\(?:(?:provide|re)?new|provide)command\*?(?![A-Za-z@])") => Function, Push("Argument");
            Re(r"\\(?:footnote|[hv]space)\*") => Function;
            Re(COMMAND) => Function;
        }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "Environment", Normal {
            Spaces => Normal;
            Char('{') => Normal, PopPush(1, "Environment Name");
            otherwise Pop(1);
        }
        "Environment Name", Extension {
            Char('}') => Normal, Pop(1);
            Re(r"[A-Za-z]+\*?") => Extension, PopPush(1, "Environment Name End");
            Re(".") => Error, Pop(1);
        }
        "Environment Name End", Extension { Char('}') => Normal, Pop(1); Re("[^}]+") => Error; }
        "Star", Keyword { Char('*') => Keyword, Pop(1); leave Pop(1); }
        "Argument", Normal {
            Spaces => Normal;
            Char('[') => Normal, Push("Optional");
            Char('{') => Normal, PopPush(1, "Argument Content");
            otherwise Pop(1);
        }
        "Optional", Normal { Char(']') => Normal, Pop(1); include "Normal"; }
        "Argument Content", Extension { Char('}') => Normal, Pop(1); }
        "Display Math", SpecialString {
            Str("$$") => SpecialString, Pop(1);
            Char('$') => Error;
            use math;
        }
        "Inline Math", SpecialString { Char('$') => SpecialString, Pop(1); use math; }
        "Parenthesis Math", SpecialString { Str("\\)") => SpecialString, Pop(1); use math; }
        "Bracket Math", SpecialString { Str("\\]") => SpecialString, Pop(1); use math; }
        "Math Begin", Normal { use name("Math Environment"); }
        "Verbatim Begin", Normal { use name("Verbatim Environment"); }
        "Verbatim Option Begin", Normal { use option_name("Verbatim Environment"); }
        "Alignat Begin", Normal {
            Re(r"\}\{[^}]*\}") => Normal, PopPush(1, "Math Environment");
            include "Math Begin";
        }
        "Table Begin", Normal { use name("Table"); }
        "Table", Normal {
            Char('&') => Operator;
            pattern format!(r"\\end(?=\s*\{{(?:{})\}})", alternation(TABLE_ENVIRONMENTS)) => Keyword, PopPush(1, "Environment");
            Re(r"\\end(?![A-Za-z@])") => Keyword;
            include "Normal";
        }
        "False Branch", Comment { Re(r"\\fi(?![A-Za-z@])") => Comment, Pop(1); }
        "Comment Begin", Normal { use name("Comment Environment"); }
        "Math Environment", SpecialString {
            ahead format!(r"\\end\s*\{{(?:{})\}}", alternation(&[MATH_ENVIRONMENTS, ALIGNAT_ENVIRONMENTS].join(" "))) => SpecialString, Pop(1);
            Char('$') => Error;
            use math;
        }
        "Verbatim Environment", VerbatimString {
            ahead format!(r"\\end\s*\{{(?:{})\}}", alternation(&[VERBATIM_ENVIRONMENTS, OPTION_ENVIRONMENTS, "lstlisting minted"].join(" "))) => VerbatimString, Pop(1);
        }
        "Comment Environment", Comment { Re(r"\\end\s*\{comment\}") => Comment, Pop(1), lookahead; }
    };
    let lang = contexts! { lang;
        "Math Text Start", Normal {
            Spaces => Normal;
            Char('{') => Normal, PopPush(1, "Math Text");
            Re(r"[^\s{]+") => SpecialChar;
        }
        "Math Text", Normal {
            Char('}') => Normal, Pop(1);
            Char('{') => Normal, Push("Math Text");
            Char('%') => Comment, Push("Comment");
            Char('$') => SpecialString, Push("Inline Math");
            Re(COMMAND) => SpecialChar;
        }
    };
    embedded(lang).build()
}

/// A listing with a known language has the code of the language only after
/// the next `}`, which is often the `}` of its `\end`.
fn embedded(lang: Lang) -> Lang {
    let lang = contexts! { lang;
        "Minted Begin", Normal {
            Spaces => Normal;
            Char('{') => Normal;
            Re(r"[^}\s]+") => Extension;
            for language in (LANGUAGES.iter()) {
                pattern format!(r"\}}(?:\[[^\]]*\])?\{{(?i:{})\}}", language.names) => Normal, PopPush(1, language.rest);
            };
            Re(r"\}(?:\[[^\]]*\])?(?:\{[^}]*\})?") => Normal, PopPush(1, "Unknown Rest");
        }
        "Listing Begin", Normal {
            Re(r"\}\s*\[") => Normal, PopPush(1, "Listing Options");
            use option_name("Verbatim Environment");
        }
        "Listing Options", Normal {
            for language in (LANGUAGES.iter()) {
                pattern format!(r"\blanguage\s*=\s*(?i:{})(?=\s*(?:[,\]]|$))", language.names) => Normal, PopPush(1, language.options);
            };
            Re(r"\blanguage\s*=") => Normal, PopPush(1, "Unknown Options");
            Char(']') => Normal, PopPush(1, "Verbatim Environment");
        }
        "Plain", Normal {  }
        "Unknown Options", Normal { AnyOf("]}") => Normal, PopPush(1, "Unknown Rest"); }
        "Unknown Rest", Normal { use rest("Verbatim Environment"); }
    };
    LANGUAGES.iter().fold(lang, |lang, language| {
        contexts! { lang;
            language.options, Normal { Char('}') => Normal, PopPush(1, language.rest); }
            language.rest, Normal { use rest(language.body); }
            language.body, Normal {
                use |c| {
                    let c = c
                        .rule_with(
                            M::Re(r"\\end\s*\{(?:minted|lstlisting)\}"),
                            Normal,
                            Pop(1),
                            opts().lookahead(),
                        )
                        .include(language.syntax);
                    match super::markdown::fallthrough(language.syntax) {
                        Some(target) => c.fallthrough(Push(target)),
                        None => c,
                    }
                };
            }
        }
    })
}

fn rest(c: Ctx, body: &'static str) -> Ctx {
    rules! { c;
        Spaces => Normal;
        Re(r"\S.*$") => Error;
        end PopPush(1, body);
        empty PopPush(1, body);
    }
}

/// A command, or a backslash with one other character.
const COMMAND: &str =
    r"\\(?:[A-Za-z@](?:[A-Za-z@]|\\(?=[A-Za-z@]|$)(?!(?:begin|end)(?![A-Za-z@])))*\+?|.|$)";

/// Math: a command is a special character.
fn math(c: Ctx) -> Ctx {
    rules! { c;
        Char('%') => Comment, Push("Comment");
        Re(r"\\(?:begin|end)(?![A-Za-z@])") => Keyword, Push("Environment");
        Re(r"\\(?:text(?:bf|it|md|normal|rm|sc|sf|sl|tt|up)?|mbox|(?:short)?intertext|emph)(?![A-Za-z@])") => SpecialChar, Push("Math Text Start");
        Re(COMMAND) => SpecialChar;
    }
}

/// The `\begin` of one of the environments `names`.
fn environment(c: Ctx, names: &str, begin: &'static str) -> Ctx {
    c.rule_pattern(
        format!(r"\\begin(?=\s*\{{(?:{})\}})", alternation(names)),
        Keyword,
        Push(begin),
    )
}

/// The name argument of `\begin`, then the body.
fn name(c: Ctx, body: &'static str) -> Ctx {
    rules! { c;
        Spaces => Normal;
        Char('{') => Normal;
        Re(r"[^}\s]+") => Extension;
        Char('}') => Normal, PopPush(1, body);
    }
}

fn option_name(c: Ctx, body: &'static str) -> Ctx {
    name(
        c.rule(M::Re(r"\}\s*\[[^\]]*\]"), Normal, PopPush(1, body)),
        body,
    )
}

/// The words as alternatives of a regular expression.
fn alternation(words: &str) -> std::string::String {
    let words: Vec<&str> = words.split_whitespace().collect();
    words.join("|").replace('*', r"\*")
}

struct Language {
    names: &'static str,
    options: &'static str,
    rest: &'static str,
    body: &'static str,
    /// `Plain` is for the languages that Pandoc knows but does not highlight.
    syntax: &'static str,
}

macro_rules! languages {
    ($($label:literal, $names:literal, $syntax:literal;)*) => {
        &[$(Language {
            names: $names,
            options: concat!($label, " Options"),
            rest: concat!($label, " Rest"),
            body: concat!($label, " Code"),
            syntax: $syntax,
        }),*]
    };
}

const LANGUAGES: &[Language] = languages! {
    "Ada", "ada", "##Ada";
    "AWK", "awk", "##AWK";
    "Bash", "bash|sh|shell|zsh|ksh", "##Bash";
    "C", "c", "##C";
    "Clojure", "clojure", "##Clojure";
    "CMake", "cmake", "##CMake";
    "C++", r"c\+\+|cpp", "##C++";
    "C#", "csharp|cs", "##C#";
    "CSS", "css", "##CSS";
    "D", "d", "##D";
    "Dart", "dart", "##Dart";
    "Diff", "diff", "##Diff";
    "Eiffel", "eiffel", "##Eiffel";
    "Elixir", "elixir", "##Elixir";
    "Erlang", "erlang", "##Erlang";
    "Fortran (Free Format)", "fortran", "##Fortran (Free Format)";
    "GLSL", "glsl", "##GLSL";
    "Go", "go|golang", "##Go";
    "Groovy", "groovy", "##Groovy";
    "Haskell", "haskell|hs", "##Haskell";
    "HTML", "html", "##HTML";
    "INI Files", "ini", "##INI Files";
    "Java", "java", "##Java";
    "JavaScript", "javascript|js", "Normal##JavaScript";
    "JSON", "json", "##JSON";
    "Julia", "julia", "##Julia";
    "LaTeX", "latex|tex", "Normal";
    "Common Lisp", "lisp", "##Common Lisp";
    "LLVM", "llvm", "##LLVM";
    "Lua", "lua", "##Lua";
    "Makefile", "make|makefile", "##Makefile";
    "Markdown", "markdown|md", "##Markdown";
    "Mathematica", "mathematica", "##Mathematica";
    "Matlab", "matlab", "##Matlab";
    "Modula-2", "modula-2", "##Modula-2";
    "Nim", "nim", "##Nim";
    "Objective-C", "objectivec", "##Objective-C";
    "Objective Caml", "ocaml", "##Objective Caml";
    "Octave", "octave", "##Octave";
    "Pascal", "pascal|delphi", "##Pascal";
    "Perl", "perl|pl/i", "##Perl";
    "PHP/PHP", "php", "##PHP/PHP";
    "PostScript", "postscript", "##PostScript";
    "POV-Ray", "pov", "##POV-Ray";
    "PowerShell", "powershell", "##PowerShell";
    "Python", "python|py", "##Python";
    "QML", "qml", "Normal##QML";
    "Ruby", "ruby|rb", "##Ruby";
    "Rust", "rust|rs", "##Rust";
    "SASS", "sass", "##SASS";
    "Scala", "scala", "##Scala";
    "Scheme", "scheme", "##Scheme";
    "scilab", "scilab", "##scilab";
    "SCSS", "scss", "##SCSS";
    "SML", "sml", "##SML";
    "SQL", "sql", "##SQL";
    "Tcl/Tk", "tcl", "##Tcl/Tk";
    "Tcsh", "tcsh|csh", "##Tcsh";
    "TOML", "toml", "##TOML";
    "TypeScript", "typescript|ts", "Normal##TypeScript";
    "Verilog", "verilog", "##Verilog";
    "VHDL", "vhdl", "##VHDL";
    "XML", "xml", "##XML";
    "xslt", "xslt", "##xslt";
    "YAML", "yaml", "##YAML";
    "Plain", "abap|bibtex|dtd|gap|gnuplot|idl|inform|kotlin|less|nasm|prolog|rexx|swift", "Plain";
};

/// The builtin commands; each takes an extension argument.
const BUILTINS: &str = r"
    \bibliography \bibliographystyle \documentclass \include \includegraphics \usepackage
";

/// The keyword commands without an extension argument.
const KEYWORDS: &str = r"
    \chapter \paragraph \part \section \subparagraph \subsection \subsubsection
";

/// The keyword commands with an extension argument.
const REFERENCES: &str = r"
    \Cref \autocite \autoref \cite \citeauthor \citep \citet \citeyear \cref \eqref \footcite \label
    \nocite \pageref \parencite \ref \textcite
";

const ALIGNAT_ENVIRONMENTS: &str = "alignat alignat* xalignat xxalignat";

const TABLE_ENVIRONMENTS: &str = "
    longtable longtable* mpsupertabular supertabular tabular tabular* tabularx tabularx* xtabular
";

const MATH_ENVIRONMENTS: &str = "
    Bmatrix IEEEeqnarray IEEEeqnarray* Vmatrix smallmatrix vmatrix align align* bmatrix cases
    displaymath eqnarray eqnarray* equation equation* flalign flalign* gather gather* math multline
    multline* pmatrix
";

const VERBATIM_ENVIRONMENTS: &str = "boxedverbatim verbatim verbatim*";

const OPTION_ENVIRONMENTS: &str = "BVerbatim LVerbatim Verbatim Verbatim*";

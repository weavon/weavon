//! Clean-room LaTeX, from the LaTeX documentation and black-box runs of
//! the oracle. `Doxygen` includes the start context for formulas. A
//! command ends at a character that is not a letter or `@`; `\def\bar` is
//! one command.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

#[cold]
pub(crate) fn syntax() -> Syntax {
    let lang = Lang::new(super::LATEX)
        .weak_delims("\\")
        .list("builtins", BUILTINS)
        .list("keywords", KEYWORDS)
        .list("references", REFERENCES)
        .context("Normal", Normal, |c| {
            let c = c.rule(M::Char('%'), Comment, Push("Comment"));
            let c = environment(c, MATH_ENVIRONMENTS, "Math Begin");
            let c = environment(c, ALIGNAT_ENVIRONMENTS, "Alignat Begin");
            let c = environment(c, VERBATIM_ENVIRONMENTS, "Verbatim Begin");
            let c = environment(c, OPTION_ENVIRONMENTS, "Verbatim Option Begin");
            let c = environment(c, &["lstlisting"], "Listing Begin");
            let c = environment(c, &["minted"], "Minted Begin");
            let c = environment(c, &["comment"], "Comment Begin");
            let c = environment(c, TABLE_ENVIRONMENTS, "Table Begin");
            c.rule(
                M::Re(r"\\iffalse(?![A-Za-z@])"),
                Comment,
                Push("False Branch"),
            )
            .rule(
                M::Re(r"\\(?:begin|end)(?![A-Za-z@])"),
                Keyword,
                Push("Environment"),
            )
            .rule(M::Str("$$"), SpecialString, Push("Display Math"))
            .rule(M::Char('$'), SpecialString, Push("Inline Math"))
            .rule(M::Str("\\("), SpecialString, Push("Parenthesis Math"))
            .rule(M::Str("\\["), SpecialString, Push("Bracket Math"))
            .rule(M::Kw("builtins"), BuiltIn, Push("Argument"))
            .rule(M::Kw("references"), Keyword, Push("Argument"))
            .rule(M::Kw("keywords"), Keyword, Push("Star"))
            .rule(
                M::Re(r"\\(?:(?:provide|re)?new|provide)command\*?(?![A-Za-z@])"),
                Function,
                Push("Argument"),
            )
            .rule(M::Re(r"\\(?:footnote|[hv]space)\*"), Function, Stay)
            .rule(M::Re(COMMAND), Function, Stay)
        })
        .context("Comment", Comment, |c| {
            c.rule(M::Spaces, Comment, Stay)
                .include("##Comments")
                .line_end(Pop(1))
        })
        .context("Environment", Normal, |c| {
            c.rule(M::Spaces, Normal, Stay)
                .rule(M::Char('{'), Normal, PopPush(1, "Environment Name"))
                .fallthrough(Pop(1))
        })
        .context("Environment Name", Extension, |c| {
            c.rule(M::Char('}'), Normal, Pop(1))
                .rule(
                    M::Re(r"[A-Za-z]+\*?"),
                    Extension,
                    PopPush(1, "Environment Name End"),
                )
                .rule(M::Re("."), Error, Pop(1))
        })
        .context("Environment Name End", Extension, |c| {
            c.rule(M::Char('}'), Normal, Pop(1))
                .rule(M::Re("[^}]+"), Error, Stay)
        })
        .context("Star", Keyword, |c| {
            c.rule(M::Char('*'), Keyword, Pop(1))
                .fallthrough(Pop(1))
                .line_end(Pop(1))
        })
        .context("Argument", Normal, |c| {
            c.rule(M::Spaces, Normal, Stay)
                .rule(M::Char('['), Normal, Push("Optional"))
                .rule(M::Char('{'), Normal, PopPush(1, "Argument Content"))
                .fallthrough(Pop(1))
        })
        .context("Optional", Normal, |c| {
            c.rule(M::Char(']'), Normal, Pop(1)).include("Normal")
        })
        .context("Argument Content", Extension, |c| {
            c.rule(M::Char('}'), Normal, Pop(1))
        })
        .context("Display Math", SpecialString, |c| {
            math(
                c.rule(M::Str("$$"), SpecialString, Pop(1))
                    .rule(M::Char('$'), Error, Stay),
            )
        })
        .context("Inline Math", SpecialString, |c| {
            math(c.rule(M::Char('$'), SpecialString, Pop(1)))
        })
        .context("Parenthesis Math", SpecialString, |c| {
            math(c.rule(M::Str("\\)"), SpecialString, Pop(1)))
        })
        .context("Bracket Math", SpecialString, |c| {
            math(c.rule(M::Str("\\]"), SpecialString, Pop(1)))
        })
        .context("Math Begin", Normal, |c| name(c, "Math Environment"))
        .context("Verbatim Begin", Normal, |c| {
            name(c, "Verbatim Environment")
        })
        .context("Verbatim Option Begin", Normal, |c| {
            option_name(c, "Verbatim Environment")
        })
        .context("Alignat Begin", Normal, |c| {
            c.rule(
                M::Re(r"\}\{[^}]*\}"),
                Normal,
                PopPush(1, "Math Environment"),
            )
            .include("Math Begin")
        })
        .context("Table Begin", Normal, |c| name(c, "Table"))
        .context("Table", Normal, |c| {
            c.rule(M::Char('&'), Operator, Stay)
                .rule_pattern(
                    format!(r"\\end(?=\s*\{{(?:{})\}})", alternation(TABLE_ENVIRONMENTS)),
                    Keyword,
                    PopPush(1, "Environment"),
                )
                .rule(M::Re(r"\\end(?![A-Za-z@])"), Keyword, Stay)
                .include("Normal")
        })
        .context("False Branch", Comment, |c| {
            c.rule(M::Re(r"\\fi(?![A-Za-z@])"), Comment, Pop(1))
        })
        .context("Comment Begin", Normal, |c| name(c, "Comment Environment"))
        .context("Math Environment", SpecialString, |c| {
            let c = c.lookahead_pattern(
                format!(
                    r"\\end\s*\{{(?:{})\}}",
                    alternation(&[MATH_ENVIRONMENTS, ALIGNAT_ENVIRONMENTS].concat())
                ),
                SpecialString,
                Pop(1),
            );
            math(c.rule(M::Char('$'), Error, Stay))
        })
        .context("Verbatim Environment", VerbatimString, |c| {
            c.lookahead_pattern(
                format!(
                    r"\\end\s*\{{(?:{})\}}",
                    alternation(
                        &[
                            VERBATIM_ENVIRONMENTS,
                            OPTION_ENVIRONMENTS,
                            &["lstlisting", "minted"]
                        ]
                        .concat()
                    )
                ),
                VerbatimString,
                Pop(1),
            )
        })
        .context("Comment Environment", Comment, |c| {
            c.rule_with(
                M::Re(r"\\end\s*\{comment\}"),
                Comment,
                Pop(1),
                opts().lookahead(),
            )
        });
    let lang = lang
        .context("Math Text Start", Normal, |c| {
            c.rule(M::Spaces, Normal, Stay)
                .rule(M::Char('{'), Normal, PopPush(1, "Math Text"))
                .rule(M::Re(r"[^\s{]+"), SpecialChar, Stay)
        })
        .context("Math Text", Normal, |c| {
            c.rule(M::Char('}'), Normal, Pop(1))
                .rule(M::Char('{'), Normal, Push("Math Text"))
                .rule(M::Char('%'), Comment, Push("Comment"))
                .rule(M::Char('$'), SpecialString, Push("Inline Math"))
                .rule(M::Re(COMMAND), SpecialChar, Stay)
        });
    embedded(lang).build()
}

/// The contexts of `minted` and `lstlisting`. A listing with a known
/// language has the code of the language only after the next `}`, which is
/// often the `}` of its `\end`.
#[cold]
fn embedded(lang: Lang) -> Lang {
    let lang = lang
        .context("Minted Begin", Normal, |c| {
            let c = c
                .rule(M::Spaces, Normal, Stay)
                .rule(M::Char('{'), Normal, Stay)
                .rule(M::Re(r"[^}\s]+"), Extension, Stay);
            LANGUAGES
                .iter()
                .fold(c, |c, language| {
                    c.rule_pattern(
                        format!(r"\}}(?:\[[^\]]*\])?\{{(?i:{})\}}", language.names),
                        Normal,
                        PopPush(1, language.rest),
                    )
                })
                .rule(
                    M::Re(r"\}(?:\[[^\]]*\])?(?:\{[^}]*\})?"),
                    Normal,
                    PopPush(1, "Unknown Rest"),
                )
        })
        .context("Listing Begin", Normal, |c| {
            option_name(
                c.rule(M::Re(r"\}\s*\["), Normal, PopPush(1, "Listing Options")),
                "Verbatim Environment",
            )
        })
        .context("Listing Options", Normal, |c| {
            LANGUAGES
                .iter()
                .fold(c, |c, language| {
                    c.rule_pattern(
                        format!(
                            r"\blanguage\s*=\s*(?i:{})(?=\s*(?:[,\]]|$))",
                            language.names
                        ),
                        Normal,
                        PopPush(1, language.options),
                    )
                })
                .rule(
                    M::Re(r"\blanguage\s*="),
                    Normal,
                    PopPush(1, "Unknown Options"),
                )
                .rule(M::Char(']'), Normal, PopPush(1, "Verbatim Environment"))
        })
        .context("Plain", Normal, |c| c)
        .context("Unknown Options", Normal, |c| {
            c.rule(M::AnyOf("]}"), Normal, PopPush(1, "Unknown Rest"))
        })
        .context("Unknown Rest", Normal, |c| rest(c, "Verbatim Environment"));
    LANGUAGES.iter().fold(lang, |lang, language| {
        lang.context(language.options, Normal, |c| {
            c.rule(M::Char('}'), Normal, PopPush(1, language.rest))
        })
        .context(language.rest, Normal, |c| rest(c, language.body))
        .context(language.body, Normal, |c| {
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
        })
    })
}

/// Text on the line before the code, which is an error.
#[cold]
fn rest(c: Ctx, body: &'static str) -> Ctx {
    c.rule(M::Spaces, Normal, Stay)
        .rule(M::Re(r"\S.*$"), Error, Stay)
        .line_end(PopPush(1, body))
        .line_empty(PopPush(1, body))
}

/// A command, or a backslash with one other character.
const COMMAND: &str =
    r"\\(?:[A-Za-z@](?:[A-Za-z@]|\\(?=[A-Za-z@]|$)(?!(?:begin|end)(?![A-Za-z@])))*\+?|.|$)";

/// Math: a command is a special character.
#[cold]
fn math(c: Ctx) -> Ctx {
    c.rule(M::Char('%'), Comment, Push("Comment"))
        .rule(
            M::Re(r"\\(?:begin|end)(?![A-Za-z@])"),
            Keyword,
            Push("Environment"),
        )
        .rule(
            M::Re(r"\\(?:text(?:bf|it|md|normal|rm|sc|sf|sl|tt|up)?|mbox|(?:short)?intertext|emph)(?![A-Za-z@])"),
            SpecialChar,
            Push("Math Text Start"),
        )
        .rule(M::Re(COMMAND), SpecialChar, Stay)
}

/// The `\begin` of one of the environments `names`.
#[cold]
fn environment(c: Ctx, names: &[&str], begin: &'static str) -> Ctx {
    c.rule_pattern(
        format!(r"\\begin(?=\s*\{{(?:{})\}})", alternation(names)),
        Keyword,
        Push(begin),
    )
}

/// The name argument of `\begin`, then the body.
#[cold]
fn name(c: Ctx, body: &'static str) -> Ctx {
    c.rule(M::Spaces, Normal, Stay)
        .rule(M::Char('{'), Normal, Stay)
        .rule(M::Re(r"[^}\s]+"), Extension, Stay)
        .rule(M::Char('}'), Normal, PopPush(1, body))
}

/// The name argument of `\begin` with an option, then the body.
#[cold]
fn option_name(c: Ctx, body: &'static str) -> Ctx {
    name(
        c.rule(M::Re(r"\}\s*\[[^\]]*\]"), Normal, PopPush(1, body)),
        body,
    )
}

/// The words as alternatives of a regular expression.
fn alternation(words: &[&str]) -> std::string::String {
    let escaped: Vec<std::string::String> = words.iter().map(|w| w.replace('*', r"\*")).collect();
    escaped.join("|")
}

/// A language of `minted` and `lstlisting`.
struct Language {
    names: &'static str,
    /// The option of a listing after the language.
    options: &'static str,
    /// The rest of the line before the code.
    rest: &'static str,
    body: &'static str,
    /// The embedded syntax. `Plain` is for the languages that Pandoc knows
    /// but does not highlight.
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
const BUILTINS: &[&str] = &[
    "\\bibliography",
    "\\bibliographystyle",
    "\\documentclass",
    "\\include",
    "\\includegraphics",
    "\\usepackage",
];

/// The keyword commands without an extension argument.
const KEYWORDS: &[&str] = &[
    "\\chapter",
    "\\paragraph",
    "\\part",
    "\\section",
    "\\subparagraph",
    "\\subsection",
    "\\subsubsection",
];

/// The keyword commands with an extension argument.
const REFERENCES: &[&str] = &[
    "\\Cref",
    "\\autocite",
    "\\autoref",
    "\\cite",
    "\\citeauthor",
    "\\citep",
    "\\citet",
    "\\citeyear",
    "\\cref",
    "\\eqref",
    "\\footcite",
    "\\label",
    "\\nocite",
    "\\pageref",
    "\\parencite",
    "\\ref",
    "\\textcite",
];

/// The math environments with a column argument.
const ALIGNAT_ENVIRONMENTS: &[&str] = &["alignat", "alignat*", "xalignat", "xxalignat"];

const TABLE_ENVIRONMENTS: &[&str] = &[
    "longtable",
    "longtable*",
    "mpsupertabular",
    "supertabular",
    "tabular",
    "tabular*",
    "tabularx",
    "tabularx*",
    "xtabular",
];

const MATH_ENVIRONMENTS: &[&str] = &[
    "Bmatrix",
    "IEEEeqnarray",
    "IEEEeqnarray*",
    "Vmatrix",
    "smallmatrix",
    "vmatrix",
    "align",
    "align*",
    "bmatrix",
    "cases",
    "displaymath",
    "eqnarray",
    "eqnarray*",
    "equation",
    "equation*",
    "flalign",
    "flalign*",
    "gather",
    "gather*",
    "math",
    "multline",
    "multline*",
    "pmatrix",
];

/// The verbatim environments without an option.
const VERBATIM_ENVIRONMENTS: &[&str] = &["boxedverbatim", "verbatim", "verbatim*"];

const OPTION_ENVIRONMENTS: &[&str] = &["BVerbatim", "LVerbatim", "Verbatim", "Verbatim*"];

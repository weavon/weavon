//! Clean-room Bash, from the Bash reference manual and black-box runs of
//! the oracle. A command line starts in a statement context; the first
//! word is in command position (`Command`, the fallthrough target of
//! `Org Mode`), and the words after it are arguments. `Dockerfile` falls
//! through to `BashOneLine`, which ends at the line end. `Zsh` includes
//! the list `unixcommands`: the words that the oracle highlights as a
//! command, from a black-box run over a candidate list (the programs of a
//! Unix system and a dictionary). The lists are in alphabetical order.

use super::{Ctx, Lang, M, Switch, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

mod keywords;

use keywords::{BUILTINS, CONTROL_FLOW, UNIX_COMMANDS};

/// The look-ahead of the end of a command word.
macro_rules! word_end {
    () => {
        r"(?![^\s;|&<>()!+,*?~])"
    };
}

macro_rules! command_word_part {
    () => {
        r#"\\.|\$(?![\w@?$!#*({'"-])|\{(?![^\s{}]*,[^\s{}]*\})"#
    };
}

macro_rules! keyword_end {
    () => {
        r"(?![^\s;|&<>()!+,*?~\\])"
    };
}

/// The names of the contexts of command position and of arguments. Inside
/// backticks, a backtick ends the arguments instead of opening a new
/// substitution.
struct Names {
    command: &'static str,
    word: &'static str,
    arguments: &'static str,
    backtick: bool,
}

const PLAIN: Names = Names {
    command: "Command",
    word: "Command Word",
    arguments: "Arguments",
    backtick: false,
};

const IN_BACKTICKS: Names = Names {
    command: "Backtick Command",
    word: "Backtick Command Word",
    arguments: "Backtick Arguments",
    backtick: true,
};

/// A statement after which a Markdown fence stays open: a function
/// definition, or a test with more text on its line.
pub(super) const KEEPS_FENCE: &str = concat!(
    r"\s*(?:(?:if|then|elif|else|while|until|do|!)\s)*(?:function",
    keyword_end!(),
    r#"|[^\s;|&<>()`"'$\\#=]+\(\)|\[\[?\s(?!(?:[^\s]|\s(?!\]))*\s\]\]?\s*$))"#
);

#[cold]
pub(crate) fn syntax() -> Syntax {
    let lang = Lang::new(super::BASH)
        .weak_delims("-./:%^@[]{}=")
        .additional_delims("`")
        .list("builtins", BUILTINS)
        .list("control flow", CONTROL_FLOW)
        .list("unixcommands", UNIX_COMMANDS)
        .context("Start", Normal, |c| statement(c, "Command"))
        .context("BashOneLine", Normal, |c| {
            statement(c, "Command").line_end(Pop(1))
        })
        .context("Group", Normal, |c| {
            statement(c.rule(M::Char('}'), Keyword, Pop(1)), "Command")
        })
        .context("Subshell", Normal, |c| {
            statement(c.rule(M::Char(')'), Keyword, Pop(1)), "Command")
        })
        .context("Command Substitution", Normal, |c| {
            statement(c.rule(M::Char(')'), Variable, Pop(1)), "Command")
        })
        .context("Process Substitution", Normal, |c| {
            statement(c.rule(M::Char(')'), Operator, Pop(1)), "Command")
        })
        .context("Backtick", Normal, |c| {
            statement(c.rule(M::Char('`'), Keyword, Pop(1)), "Backtick Command")
        })
        .context("Case Body", Normal, |c| {
            let c = c.rule(M::Re(";;&?|;&"), ControlFlow, Pop(1)).rule(
                M::Re(concat!("esac", keyword_end!())),
                ControlFlow,
                Pop(2),
            );
            statement(c, "Command")
        })
        .context("Comment", Comment, |c| {
            c.rule(M::Spaces, Comment, Stay)
                .include("##Comments")
                .line_end(Pop(1))
        });
    let lang = command(lang, &PLAIN);
    let lang = command(lang, &IN_BACKTICKS);
    let lang = redirect_and_assignment_contexts(arguments(lang));
    let lang = compound_contexts(lang);
    let lang = test_contexts(test_contexts(lang, &SINGLE_TEST), &DOUBLE_TEST);
    let lang = word_run_contexts(expansion_contexts(lang));
    quote_and_heredoc_contexts(lang).build()
}

fn redirect_and_assignment_contexts(lang: Lang) -> Lang {
    lang.context("Redirect Target", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule_with(M::Char('#'), Normal, Pop(1), opts().lookahead())
            .rule(M::Re(PLAIN_WORD), Normal, PopPush(1, "Rest Of Word"))
            .rule_with(M::AnyOf("*?[{"), Normal, Pop(1), opts().lookahead())
            .fallthrough(PopPush(1, "Rest Of Word"))
            .line_end(Pop(1))
    })
    .context("File Descriptor", Normal, |c| {
        c.rule(
            M::Re(r"[0-9]+(?=-?(?![^\s;|&<>()`]))"),
            DecVal,
            PopPush(1, "Close Descriptor"),
        )
        .fallthrough(PopPush(1, "Redirect Target"))
        .line_end(Pop(1))
    })
    .context("Close Descriptor", Normal, |c| {
        c.rule(M::Char('-'), Keyword, Pop(1))
            .fallthrough(Pop(1))
            .line_end(Pop(1))
    })
    .context("Option", Attribute, |c| {
        bracket_and_brace_list(quotes(expansions(c)))
            .rule(M::Char('='), Operator, PopPush(1, "Rest Of Word"))
            .rule(M::LineContinue('\\'), DataType, Stay)
            .rule(M::Re(r"\\."), DataType, Stay)
            .rule(M::Char('$'), Normal, Stay)
            .rule(M::Re(OPTION_TEXT), Attribute, Stay)
            .rule(M::AnyOf("[{"), Attribute, Stay)
            .fallthrough(Pop(1))
            .line_end(Pop(1))
    })
    .context("Rest Of Word", Normal, |c| {
        words(c.rule_with(M::Re(r"[\s;|&<>()`]"), Normal, Pop(1), opts().lookahead()))
            .line_end(Pop(1))
    })
    .context("Glob Tail", Normal, |c| {
        c.rule(M::Re(PLAIN_WORD), Normal, Pop(1))
            .fallthrough(Pop(1))
            .line_end(Pop(1))
    })
    .context("Braced Glob Tail", Normal, |c| {
        c.rule(M::Re(BRACED_PLAIN_WORD), Normal, Pop(1))
            .fallthrough(Pop(1))
            .line_end(Pop(1))
    })
    // `name=value`, `name+=value`, `name[i]=value`.
    .context("Assignment", Normal, |c| {
        c.rule(M::Re(r"\+?="), Operator, PopPush(1, "Assignment Value"))
            .rule(M::Char('['), Operator, PopPush(1, "Assignment Index"))
            .fallthrough(Pop(1))
            .line_end(Pop(1))
    })
    .context("Assignment Index", Normal, |c| {
        expansions(
            c.rule(M::Re(r"\]\+?="), Operator, PopPush(1, "Assignment Value"))
                .rule(M::Char(']'), Operator, Pop(1))
                .rule(M::Re("[0-9]+"), DecVal, Stay),
        )
        .line_end(Pop(1))
    })
    .context("Assignment Value", Normal, |c| {
        let c = c.rule_with(M::Re(r"[\s;|&)]"), Normal, Pop(1), opts().lookahead());
        words(
            redirections(c)
                .rule(M::Char('('), Variable, Push("Array"))
                .rule(M::Char('`'), Keyword, Push("Backtick")),
        )
        .line_end(Pop(1))
    })
    .context("Array", Normal, |c| {
        words(
            c.rule(M::Char(')'), Variable, Pop(1))
                .rule(M::Char('`'), Keyword, Push("Backtick")),
        )
    })
    .context("Function Name", Function, |c| {
        c.rule(
            M::Re(r#"\s*[^\s;|&<>()`"'$\\#{}]+(?:\(\))?"#),
            Function,
            Pop(1),
        )
        .fallthrough(Pop(1))
        .line_end(Pop(1))
    })
    .context("Declare", Normal, |c| {
        c.rule(M::Re(r"[A-Za-z_]\w*(?=\+?=)"), Variable, Push("Assignment"))
            .rule(M::Re(r"[A-Za-z_]\w*"), Variable, Push("Rest Of Word"))
            .include("Arguments")
            .line_end(Pop(1))
    })
    .context("Read", Normal, |c| {
        c.rule(M::Re(r"[A-Za-z_]\w*"), Variable, Push("Rest Of Word"))
            .include("Arguments")
            .line_end(Pop(1))
    })
    .context("Return", Normal, |c| {
        c.rule(M::Re("[0-9]+"), DecVal, Stay)
            .include("Arguments")
            .line_end(Pop(1))
    })
}

fn compound_contexts(lang: Lang) -> Lang {
    lang
        // `for name in words`: a word other than `in` after the name is
        // in command position.
        .context("For", Normal, |c| {
            c.rule(M::Str("(("), Keyword, PopPush(1, "Arithmetic Command"))
                .rule(M::Spaces, Normal, Stay)
                .rule(
                    M::Re(concat!(r"[A-Za-z_]\w*", word_end!())),
                    Normal,
                    PopPush(1, "For In"),
                )
                .fallthrough(PopPush(1, "Arguments"))
                .line_end(Pop(1))
        })
        .context("For In", Normal, |c| {
            c.rule(M::Spaces, Normal, Stay)
                .rule(
                    M::Re(concat!("in", keyword_end!())),
                    Keyword,
                    PopPush(1, "Arguments"),
                )
                .fallthrough(PopPush(1, "Command"))
                .line_end(Pop(1))
        })
        // The word of `case` has no option, glob, brace or separator.
        .context("Case Word", Normal, |c| {
            let c = c
                .rule(M::Spaces, Normal, Stay)
                .rule(
                    M::Re(concat!("in", keyword_end!())),
                    Keyword,
                    PopPush(1, "Case Patterns"),
                )
                .rule(M::Char('`'), Keyword, Push("Backtick"));
            quotes(expansions(c))
                .rule(M::Re(r"\\."), DataType, Stay)
                .rule(M::Re(r#"[^\s`"'$\\]+"#), Normal, Stay)
                .line_end(Pop(1))
        })
        .context("Case Patterns", SpecialString, |c| {
            quotes(expansions(
                c.rule(M::Spaces, Normal, Stay)
                    .rule(M::Char('#'), Comment, Push("Comment"))
                    .rule(M::LineContinue('\\'), DataType, Stay)
                    .rule(M::Re(r"\\."), DataType, Stay)
                    .rule(
                        M::Re(concat!("esac", keyword_end!())),
                        ControlFlow,
                        PopPush(1, "Command"),
                    )
                    .rule(M::Char(')'), Keyword, Push("Case Body"))
                    .rule(M::AnyOf("(|"), Keyword, Stay)
                    .rule(M::AnyOf("*?"), Preprocessor, Stay),
            ))
        })
        .context("Test Regex Start", Normal, |c| {
            c.rule(M::Spaces, Normal, Stay)
                .fallthrough(PopPush(1, "Test Regex"))
                .line_end(Pop(1))
        })
        .context("Test Regex", SpecialString, |c| {
            c.rule_with(
                M::Re(r"\s"),
                Normal,
                PopPush(2, DOUBLE_TEST.end),
                opts().lookahead(),
            )
            .rule(M::Char('$'), Operator, Stay)
            .rule(M::AnyOf("^.*+?|()[]{}"), Preprocessor, Stay)
            .line_end(Pop(1))
        })
}

struct Test {
    double: bool,
    start: &'static str,
    /// After `!` or `(`, a `!` is an operand.
    after_not: &'static str,
    unary_operand: &'static str,
    after_operand: &'static str,
    second_operand: &'static str,
    end: &'static str,
    word_to_after_operand: &'static str,
    word_to_second_operand: &'static str,
    word_to_end: &'static str,
}

const SINGLE_TEST: Test = Test {
    double: false,
    start: "Test",
    after_not: "Test After Not",
    unary_operand: "Test Unary Operand",
    after_operand: "Test After Operand",
    second_operand: "Test Second Operand",
    end: "Test End",
    word_to_after_operand: "Test Word To After Operand",
    word_to_second_operand: "Test Word To Second Operand",
    word_to_end: "Test Word To End",
};

const DOUBLE_TEST: Test = Test {
    double: true,
    start: "Double Test",
    after_not: "Double Test After Not",
    unary_operand: "Double Test Unary Operand",
    after_operand: "Double Test After Operand",
    second_operand: "Double Test Second Operand",
    end: "Double Test End",
    word_to_after_operand: "Double Test Word To After Operand",
    word_to_second_operand: "Double Test Word To Second Operand",
    word_to_end: "Double Test Word To End",
};

#[cold]
fn test_contexts(lang: Lang, t: &'static Test) -> Lang {
    // In `[[ ... ]]`, `-f x` is an operand, so `[[ -f x -a y ]]` has no error.
    let after_unary = if t.double {
        t.word_to_after_operand
    } else {
        t.word_to_end
    };
    lang.context(t.start, Normal, move |c| {
        test_shared(c, t)
            .rule(
                M::Re(concat!("!", word_end!())),
                Other,
                PopPush(1, t.after_not),
            )
            .rule(M::Re(TEST_UNARY), Other, PopPush(1, t.unary_operand))
            .fallthrough(PopPush(1, t.word_to_after_operand))
    })
    .context(t.after_not, Normal, move |c| {
        test_shared(c, t)
            .rule(M::Re(TEST_UNARY), Other, PopPush(1, t.unary_operand))
            .fallthrough(PopPush(1, t.word_to_after_operand))
    })
    .context(t.unary_operand, Normal, move |c| {
        test_shared(c, t).fallthrough(PopPush(1, after_unary))
    })
    .context(t.after_operand, Normal, move |c| {
        let c = if t.double {
            c.rule(M::Str("=~"), Other, Push("Test Regex Start")).rule(
                M::Re(DOUBLE_TEST_BINARY),
                Other,
                PopPush(1, t.second_operand),
            )
        } else {
            c.rule(M::Re(TEST_BINARY), Other, PopPush(1, t.second_operand))
        };
        test_shared(c, t).fallthrough(PopPush(1, t.word_to_second_operand))
    })
    .context(t.second_operand, Normal, move |c| {
        test_shared(c, t).fallthrough(PopPush(1, t.word_to_end))
    })
    .context(t.end, Normal, move |c| {
        let c = test_close(c, t);
        let c = if t.double {
            c.rule(M::Re(r"&&|\|\|"), Keyword, PopPush(1, t.start))
                .rule(M::Char(')'), Operator, Stay)
        } else {
            c.rule(
                M::Re(concat!("-[ao]", word_end!())),
                Other,
                PopPush(1, t.start),
            )
        };
        c.rule(M::Re(r"\S+"), Error, Pop(1)).line_end(Pop(1))
    })
    .context(t.word_to_after_operand, Normal, move |c| {
        test_word(c, t.after_operand)
    })
    .context(t.word_to_second_operand, Normal, move |c| {
        test_word(c, t.second_operand)
    })
    .context(t.word_to_end, Normal, move |c| test_word(c, t.end))
}

#[cold]
fn test_shared(c: Ctx, t: &'static Test) -> Ctx {
    let c = test_close(c, t);
    if t.double {
        c.rule(M::Re(r"&&|\|\|"), Keyword, PopPush(1, t.start))
            .rule(M::Char('('), Operator, PopPush(1, t.after_not))
            .rule(M::Char(')'), Operator, Stay)
    } else {
        c.rule(M::AnyOf("()<>"), Error, Stay)
            .rule(M::Re(SEPARATOR), Keyword, Pop(1))
    }
    .line_end(Pop(1))
}

#[cold]
fn test_close(c: Ctx, t: &'static Test) -> Ctx {
    let c = c.rule(M::Spaces, Normal, Stay);
    if t.double {
        c.rule(M::Re(concat!(r"\]\]", word_end!())), Keyword, Pop(1))
    } else {
        c.rule(M::Re(concat!(r"\]", word_end!())), BuiltIn, Pop(1))
    }
}

#[cold]
fn test_word(c: Ctx, next: &'static str) -> Ctx {
    words(
        c.rule_with(
            M::Re(r"[\s;|&<>()]"),
            Normal,
            PopPush(1, next),
            opts().lookahead(),
        )
        .rule(M::Char('`'), Keyword, Push("Backtick")),
    )
    .line_end(Pop(1))
}

fn expansion_contexts(lang: Lang) -> Lang {
    lang.context("Arithmetic Command", Normal, |c| {
        arithmetic(c.rule(M::Str("))"), Keyword, PopPush(1, "Arguments")).rule(
            M::Char(';'),
            Keyword,
            Stay,
        ))
    })
    .context("Arithmetic Expansion", Normal, |c| {
        arithmetic(c.rule(M::Str("))"), Variable, Pop(1)))
    })
    .context("Arithmetic Parentheses", Normal, |c| {
        arithmetic(c.rule(M::Char(')'), Normal, Pop(1)))
    })
    .context("Base Number", Normal, |c| {
        c.rule(M::Re("[0-9A-Za-z@_]+"), BaseN, Pop(1))
            .fallthrough(Pop(1))
    })
    // `${...}`: a `#` or `!` before the name is an operator.
    .context("Parameter", Variable, |c| {
        c.rule(M::Re(r"#|!(?!\})"), Operator, PopPush(1, "Parameter Name"))
            .fallthrough(PopPush(1, "Parameter Name"))
    })
    .context("Parameter Name", Variable, |c| {
        c.rule(M::Char('}'), Variable, Pop(1))
            .rule(
                M::Re(r"[A-Za-z_]\w*|[0-9]+|[@*#?$!-]"),
                Variable,
                PopPush(1, "Parameter Operator"),
            )
            .fallthrough(PopPush(1, "Parameter Operator"))
    })
    .context("Parameter Operator", Normal, |c| {
        c.rule(M::Char('}'), Variable, Pop(1))
            .rule(M::Re(r"\[[@*]\]"), Operator, Stay)
            .rule(M::Char('['), Operator, Push("Parameter Index Start"))
            .rule(M::Re(":?[-=+?]"), Operator, PopPush(1, "Parameter Word"))
            .rule(M::Re("##?|%%?"), Operator, PopPush(1, "Parameter Pattern"))
            .rule(M::Re("//|/[#%]?"), Operator, PopPush(1, "Parameter Search"))
            .rule(
                M::Re(r"\^\^?|,,?"),
                Operator,
                PopPush(1, "Parameter Case Pattern"),
            )
            .rule(M::Char(':'), Operator, PopPush(1, "Parameter Slice"))
            .rule(M::AnyOf("@*"), Operator, PopPush(1, "Parameter Name"))
            .rule(M::Re("[^}]+"), Error, Stay)
    })
    .context("Parameter Index Start", Normal, |c| {
        c.rule(M::Re("[0-9]+"), DecVal, PopPush(1, "Parameter Index"))
            .fallthrough(PopPush(1, "Parameter Index"))
    })
    .context("Parameter Index", Normal, |c| {
        quotes(expansions(c.rule(M::Char(']'), Operator, Pop(1)).rule(
            M::LineContinue('\\'),
            DataType,
            Stay,
        )))
    })
    // After a `/` or a glob in a word or a pattern, the line end ends the
    // expansion.
    .context("Parameter Word", Normal, |c| {
        braced_words(c.rule(M::Char('}'), Variable, Pop(1)).rule_with(
            M::Re(BRACED_PATH_OR_GLOB),
            Normal,
            PopPush(1, "Parameter Path Word"),
            opts().lookahead(),
        ))
    })
    .context("Parameter Path Word", Normal, |c| {
        braced_words(c.rule(M::Char('}'), Variable, Pop(1))).line_end(Pop(1))
    })
    .context("Parameter Pattern", Normal, |c| {
        parameter_pattern(
            c.rule(M::Re(r"\\."), DataType, Stay),
            PopPush(1, "Parameter Path Pattern"),
        )
    })
    .context("Parameter Path Pattern", Normal, |c| {
        parameter_pattern(c, Stay).line_end(Pop(1))
    })
    .context("Parameter Search", SpecialString, |c| {
        search_pattern(c.rule(M::Char('/'), Operator, PopPush(1, "Parameter Word")))
    })
    .context("Parameter Case Pattern", SpecialString, search_pattern)
    .context("Parameter Slice", Normal, |c| {
        expansions(
            c.rule(M::Char('}'), Variable, Pop(1))
                .rule(M::Re("[0-9]+"), DecVal, Stay)
                .rule(M::Char(':'), Operator, Stay)
                .rule(M::LineContinue('\\'), DataType, Stay),
        )
    })
}

fn quote_and_heredoc_contexts(lang: Lang) -> Lang {
    lang.context("Double Quoted", String, |c| {
        expansions(
            c.rule(M::Char('"'), String, Pop(1))
                .rule(M::Re(r#"\\[$"\\`]"#), DataType, Stay)
                .rule(M::Char('`'), Keyword, Push("Backtick")),
        )
    })
    .context("Single Quoted", String, |c| {
        c.rule(M::Char('\''), String, Pop(1))
    })
    .context("ANSI String", String, |c| {
        c.rule(M::Re(r"\\."), DataType, Stay)
            .rule(M::Char('\''), String, Pop(1))
    })
    .context("Brace List", DataType, |c| {
        c.rule(M::Char(','), Operator, Stay)
            .rule(M::Char('}'), DataType, Pop(1))
    })
    .context("Brace Range", Normal, |c| {
        c.rule(M::Str(".."), DataType, Stay)
            .rule(M::Re("[0-9]+"), DecVal, Stay)
            .rule(M::Char('}'), DataType, Pop(1))
    })
    .context("Glob Class", SpecialString, |c| {
        c.rule(M::Char(']'), Preprocessor, PopPush(1, "Glob Tail"))
            .rule(M::Char('-'), Preprocessor, Stay)
            .rule(M::Re(r"\\."), DataType, Stay)
    })
    // A here document: the rest of its first line holds arguments, the
    // next lines are the body up to the line of the delimiter.
    .context("Heredoc", String, |c| heredoc(c, r"^%1$", "Heredoc Body"))
    .context("Heredoc Tabs", String, |c| {
        heredoc(c, r"^\t*%1$", "Heredoc Body")
    })
    .context("Heredoc Quoted", String, |c| {
        heredoc(c, r"^%1$", "Heredoc Quoted Body")
    })
    .context("Heredoc Tabs Quoted", String, |c| {
        heredoc(c, r"^\t*%1$", "Heredoc Quoted Body")
    })
    .context("Heredoc Body", String, |c| {
        expansions(c.rule(M::Re(r"\\[$\\`]"), DataType, Stay).rule(
            M::Char('`'),
            Keyword,
            Push("Backtick"),
        ))
        .line_end(Pop(1))
    })
    .context("Heredoc Quoted Body", String, |c| c.line_end(Pop(1)))
    .context("Heredoc Line", Normal, |c| {
        c.rule(M::Char(')'), Normal, Stay)
            .rule(M::Re(SEPARATOR), Keyword, PopPush(1, "Heredoc Statement"))
            .include("Arguments")
            .line_end(Pop(1))
    })
    .context("Heredoc Statement", Normal, |c| {
        statement(c, "Command").line_end(Pop(1))
    })
}

/// The rules of a statement context: at a word that no rule matches, a
/// command starts.
#[cold]
fn statement(c: Ctx, command: &'static str) -> Ctx {
    c.rule(M::Spaces, Normal, Stay)
        .rule(M::Char('#'), Comment, Push("Comment"))
        .rule(M::LineContinue('\\'), DataType, Stay)
        .rule(M::Re(";;&?|;&"), ControlFlow, Stay)
        .rule(M::Re(SEPARATOR), Keyword, Stay)
        .rule(M::Char(')'), Error, Stay)
        .fallthrough(Push(command))
}

/// The command position: the first word of a command.
#[cold]
fn command(lang: Lang, names: &'static Names) -> Lang {
    let args = names.arguments;
    let to_args = PopPush(1, args);
    let to_word = PopPush(1, names.word);
    // A command word with quotes: the quoted parts are strings, the other
    // parts are an extension (`"a", b` gives `,` the extension).
    let lang = lang.context(names.word, Normal, move |c| {
        expansions(quotes(c))
            .rule(M::Re(r#"(?:[^\s;|&<>()`"'$\\#]|\\.)+"#), Extension, Stay)
            .fallthrough(to_args)
            .line_end(Pop(1))
    });
    lang.context(names.command, Normal, move |c| {
        let c = c
            .rule(M::Spaces, Normal, Stay)
            .rule(M::LineContinue('\\'), DataType, Stay)
            .rule(M::Char('#'), Comment, PopPush(1, "Comment"));
        let c = if names.backtick {
            c.rule_with(M::Char('`'), Keyword, Pop(1), opts().lookahead())
        } else {
            c.rule_with(M::Char('`'), Keyword, to_args, opts().lookahead())
        };
        let c = c
            .rule_with(M::Re(r"[;|&)]"), Normal, Pop(1), opts().lookahead())
            .rule(M::Str("! "), Other, Stay);
        redirections(c)
            .rule(
                M::Re(concat!(
                    "(?:if|then|else|elif|while|until|do|break|continue)",
                    keyword_end!()
                )),
                ControlFlow,
                Pop(1),
            )
            .rule(
                M::Re(concat!("(?:fi|done)", keyword_end!())),
                ControlFlow,
                Pop(1),
            )
            .rule(
                M::Re(concat!("return", keyword_end!())),
                ControlFlow,
                PopPush(1, "Return"),
            )
            .rule(
                M::Re(concat!("(?:for|select)", keyword_end!())),
                ControlFlow,
                PopPush(1, "For"),
            )
            .rule(
                M::Re(concat!("case", keyword_end!())),
                ControlFlow,
                PopPush(1, "Case Word"),
            )
            .rule(M::Re(concat!("esac", keyword_end!())), Error, Pop(1))
            .rule(M::Re(concat!("in", keyword_end!())), Error, Pop(1))
            .rule(
                M::Re(concat!("function", keyword_end!())),
                Keyword,
                PopPush(1, "Function Name"),
            )
            .rule(
                M::Re(concat!(r"\[\[", word_end!())),
                Keyword,
                PopPush(1, DOUBLE_TEST.start),
            )
            .rule(M::Str("(("), Keyword, PopPush(1, "Arithmetic Command"))
            .rule(
                M::Re(concat!(r"\{", word_end!())),
                Keyword,
                PopPush(1, "Group"),
            )
            .rule(M::Char('('), Keyword, PopPush(1, "Subshell"))
            .rule(M::Re(concat!(r"\}", word_end!())), Error, to_args)
            .rule(M::Re(r#"[^\s;|&<>()`"'$\\#=]+\(\)"#), Function, Pop(1))
            .rule(
                M::Re(r"[A-Za-z_]\w*(?=\+?=|\[)"),
                Variable,
                Push("Assignment"),
            )
            .rule(
                M::Re(r#"(?:[^\s;|&<>()`"'$\\#]|\\.)+(?=["'])"#),
                Extension,
                to_word,
            )
            .rule(
                M::Re(concat!(
                    "(?:local|export|declare|readonly|typeset)",
                    word_end!()
                )),
                BuiltIn,
                PopPush(1, "Declare"),
            )
            .rule(
                M::Re(concat!("read", word_end!())),
                BuiltIn,
                PopPush(1, "Read"),
            )
            .rule(M::Re(r"\[(?=\s|$)"), BuiltIn, PopPush(1, SINGLE_TEST.start))
            .rule(M::Re(concat!("coproc", keyword_end!())), BuiltIn, Stay)
            .rule(M::Re(concat!("[.:]", keyword_end!())), BuiltIn, to_args)
            .rule(
                M::Re(concat!("let", word_end!())),
                BuiltIn,
                PopPush(1, "Let"),
            )
            .rule(M::Kw("builtins"), BuiltIn, to_args)
            .rule(M::Kw("unixcommands"), Function, to_args)
            .rule(M::Kw("control flow"), ControlFlow, to_args)
            .rule_with(M::Re(r#"["']"#), Normal, to_word, opts().lookahead())
            .rule_with(
                M::Re(r#"\$[\w{(@?#$!*'"-]"#),
                Normal,
                to_args,
                opts().lookahead(),
            )
            .rule_with(M::Re(BRACE_LIST), Normal, to_args, opts().lookahead())
            .rule(M::Re(COMMAND_WORD), Extension, to_args)
            .line_end(Pop(1))
    })
}

/// The arguments of a command, in both kinds: outside and inside
/// backticks.
#[cold]
fn arguments(lang: Lang) -> Lang {
    lang.context("Arguments", Normal, |c| {
        argument_rules(c.rule(M::Char('`'), Keyword, Push("Backtick")))
    })
    .context("Let", Normal, |c| {
        argument_rules(
            c.rule(M::Re("[0-9]+#"), DataType, Push("Base Number"))
                .rule(M::Re("[0-9]+"), DecVal, Stay)
                .rule(M::Re(r"[A-Za-z_]\w*"), Variable, Stay)
                .rule(M::Re(r"[-+*/%=!^~?:,\[\]]+"), Operator, Stay),
        )
    })
    .context("Backtick Arguments", Normal, |c| {
        argument_rules(c.rule_with(M::Char('`'), Keyword, Pop(1), opts().lookahead()))
    })
}

#[cold]
fn argument_rules(c: Ctx) -> Ctx {
    let c = c
        .rule_with(M::Char(')'), Normal, Pop(1), opts().lookahead())
        .rule(M::LineContinue('\\'), DataType, Stay)
        .rule_with(M::Re(";;&?|;&"), ControlFlow, Pop(1), opts().lookahead())
        .rule(M::Re(SEPARATOR), Keyword, Pop(1))
        .rule(M::Char('#'), Comment, Push("Comment"))
        .rule(M::Char('('), Error, PopPush(1, "Subshell"));
    words(redirections(c).rule(M::Char('-'), Attribute, Push("Option"))).line_end(Pop(1))
}

#[cold]
fn redirections(c: Ctx) -> Ctx {
    c.rule(M::Re(r"[<>]\("), Operator, Push("Process Substitution"))
        .rule(M::Str("<<<"), Operator, Stay)
        .rule(
            M::Re(r"<<-\s*'([^']+)'"),
            Operator,
            Push("Heredoc Tabs Quoted"),
        )
        .rule(
            M::Re(r#"<<-\s*"([^"]+)""#),
            Operator,
            Push("Heredoc Tabs Quoted"),
        )
        .rule(M::Re(r"<<-\s*\\?([\w-]+)"), Operator, Push("Heredoc Tabs"))
        .rule(M::Re(r"<<\s*'([^']+)'"), Operator, Push("Heredoc Quoted"))
        .rule(M::Re(r#"<<\s*"([^"]+)""#), Operator, Push("Heredoc Quoted"))
        .rule(M::Re(r"<<\s*\\?([\w-]+)"), Operator, Push("Heredoc"))
        .rule(M::Re("[0-9]+(?=[<>])"), DecVal, Stay)
        .rule(M::Re("[<>]&"), Operator, Push("File Descriptor"))
        .rule(
            M::Re(r"&>>?|>>|<>|>\||[<>]"),
            Operator,
            Push("Redirect Target"),
        )
}

#[cold]
fn words(c: Ctx) -> Ctx {
    let c = brace_list(glob_class(quotes(expansions(c)))).rule(
        M::Re(r"\{(?=[^\s{},]*\.\.[^\s{},]*\})"),
        DataType,
        Push("Brace Range"),
    );
    word_parts(c, PATH, "Glob Tail", PATHLESS_RUN)
}

/// Inside `${...}`, `[` and `{` open nothing.
#[cold]
fn braced_words(c: Ctx) -> Ctx {
    word_parts(
        quotes(expansions(c)),
        BRACED_PATH,
        "Braced Glob Tail",
        BRACED_PATHLESS_RUN,
    )
}

#[cold]
fn word_parts(c: Ctx, path: &'static str, glob_tail: &'static str, run: PathlessRun) -> Ctx {
    c.rule(M::LineContinue('\\'), DataType, Stay)
        .rule(M::Re(path), Normal, Stay)
        .rule(M::AnyOf("*?"), Preprocessor, Push(glob_tail))
        .rule(M::Char('['), Normal, run.after_bracket)
        .rule_with(M::Re(run.start), Normal, Push(run.name), opts().lookahead())
}

#[cold]
fn word_run_contexts(lang: Lang) -> Lang {
    [PATHLESS_RUN, BRACED_PATHLESS_RUN]
        .into_iter()
        .fold(lang, |lang, run| {
            lang.context(run.name, Normal, move |c| {
                c.rule(M::Re(run.chars), Normal, Stay)
                    .rule(M::Re(r"\\."), DataType, Stay)
                    .fallthrough(Pop(1))
                    .line_end(Pop(1))
            })
        })
}

#[cold]
fn search_pattern(c: Ctx) -> Ctx {
    quotes(expansions(
        c.rule(M::Char('}'), Variable, Pop(1))
            .rule(M::LineContinue('\\'), DataType, Stay)
            .rule(M::Re(r"\\."), DataType, Stay)
            .rule(M::AnyOf("*?"), Preprocessor, Stay),
    ))
}

#[cold]
fn parameter_pattern(c: Ctx, after_path: Switch) -> Ctx {
    quotes(expansions(
        c.rule(M::Char('}'), Variable, Pop(1))
            .rule(M::AnyOf("*?"), Preprocessor, after_path)
            .rule(M::Char('/'), Normal, after_path)
            .rule(M::LineContinue('\\'), DataType, Stay),
    ))
}

#[cold]
fn bracket_and_brace_list(c: Ctx) -> Ctx {
    brace_list(glob_class(c))
}

#[cold]
fn glob_class(c: Ctx) -> Ctx {
    c.rule(M::Re(GLOB_CLASS), Preprocessor, Push("Glob Class"))
}

#[cold]
fn brace_list(c: Ctx) -> Ctx {
    c.rule(M::Re(BRACE_LIST), DataType, Push("Brace List"))
}

/// Parameter, command and arithmetic expansion.
#[cold]
fn expansions(c: Ctx) -> Ctx {
    c.rule(M::Str("$(("), Variable, Push("Arithmetic Expansion"))
        .rule(M::Str("$("), Variable, Push("Command Substitution"))
        .rule(M::Str("${"), Variable, Push("Parameter"))
        .rule(M::Re(r"\$(?:[A-Za-z_]\w*|[0-9@?$!#*_-])"), Variable, Stay)
}

#[cold]
fn quotes(c: Ctx) -> Ctx {
    c.rule(M::Str("$'"), String, Push("ANSI String"))
        .rule(M::Str("$\""), String, Push("Double Quoted"))
        .rule(M::Char('"'), String, Push("Double Quoted"))
        .rule(M::Char('\''), String, Push("Single Quoted"))
}

#[cold]
fn arithmetic(c: Ctx) -> Ctx {
    let c = c.rule(M::Char('`'), Keyword, Push("Backtick"));
    quotes(expansions(c))
        .rule(M::Char('('), Normal, Push("Arithmetic Parentheses"))
        .rule(M::Re("[0-9]+#"), DataType, Push("Base Number"))
        .rule(M::Re("[0-9]+"), DecVal, Stay)
        .rule(M::Re(r"\$?[A-Za-z_]\w*|\$[0-9#?@*$!-]"), Variable, Stay)
        .rule(M::Re(r"[-+*/%<>=!&|^~?:,\[\]]+"), Operator, Stay)
        .rule(M::Char('#'), Error, Stay)
}

#[cold]
fn heredoc(c: Ctx, end: &'static str, body: &'static str) -> Ctx {
    c.dynamic()
        .rule_with(M::Re(end), Operator, Pop(1), opts().dynamic())
        .rule_with(M::Re("^."), String, Push(body), opts().lookahead())
        .rule_with(M::Re("."), Normal, Push("Heredoc Line"), opts().lookahead())
}

/// A command separator.
const SEPARATOR: &str = r"\|\||&&|\|&|[|;]|&(?!>)";

/// An option can contain escaped characters. A bracket or brace can start an expansion.
const OPTION_TEXT: &str = r#"(?:[^\s;|&<>()`"'$\\/{\[=*?]|\\.)+"#;

macro_rules! plain_brace {
    () => {
        r"\{(?![^\s{}]*,[^\s{}]*\}|[^\s{},]*\.\.[^\s{},]*\})"
    };
}

struct PathlessRun {
    name: &'static str,
    start: &'static str,
    chars: &'static str,
    /// A `[` that opens no glob class joins the plain text after it.
    after_bracket: Switch,
}

const PATHLESS_RUN: PathlessRun = PathlessRun {
    name: "Pathless Run",
    start: concat!(r#"[^\s;|&<>()`"'$*?\[\\{]|\\.|"#, plain_brace!()),
    chars: concat!(r#"(?:[^\s;|&<>()`"'$*?\[\\{]|"#, plain_brace!(), ")+"),
    after_bracket: Push("Pathless Run"),
};

const BRACED_PATHLESS_RUN: PathlessRun = PathlessRun {
    name: "Braced Pathless Run",
    start: r#"[^\s;|&<>()`"'$*?\[\\}]|\\."#,
    chars: r#"[^\s;|&<>()`"'$*?\[\\}]+"#,
    after_bracket: Stay,
};

const COMMAND_WORD: &str = concat!(
    r#"(?:[^\s;|&<>()`"'$\\#{]|"#,
    command_word_part!(),
    r#")(?:[^\s;|&<>()`"'$\\{]|"#,
    command_word_part!(),
    ")*"
);

const GLOB_CLASS: &str = r#"\[(?=(?:\\.|[^\]\s;|&<>()'`"\\])+\])\^?"#;

const BRACE_LIST: &str = r"\{(?=[^\s{}]*,[^\s{}]*\})";

const TEST_UNARY: &str = concat!("-[abcdefghknoprstuvwxzGLNORS]", word_end!());

const TEST_BINARY: &str = concat!(
    "(?:!=|==|=~|=|-nt|-ot|-ef|-eq|-ne|-lt|-le|-gt|-ge)",
    word_end!()
);

const DOUBLE_TEST_BINARY: &str = concat!(
    "(?:!=|==|=|<|>|-nt|-ot|-ef|-eq|-ne|-lt|-le|-gt|-ge)",
    word_end!()
);

macro_rules! plain_char {
    () => {
        r#"(?:[^\s;|&<>()`"'$*?\[\\{]|\{(?![^\s{}]*,[^\s{}]*\}))"#
    };
}

macro_rules! braced_plain_char {
    () => {
        r#"[^\s;|&<>()`"'$*?\[\\}]"#
    };
}

macro_rules! plain_unit {
    ($($char:tt)+) => {
        concat!("(?:", $($char)+, r"|\\.)")
    };
}

/// The escapes of a word with a `/` are plain text.
const PATH: &str = concat!(
    r"\[?",
    plain_unit!(plain_char!()),
    "*/",
    plain_unit!(plain_char!()),
    "*"
);

const BRACED_PATH: &str = concat!(
    plain_unit!(braced_plain_char!()),
    "*/",
    plain_unit!(braced_plain_char!()),
    "*"
);

const BRACED_PATH_OR_GLOB: &str = concat!("[*?]|", plain_unit!(braced_plain_char!()), "*/");

/// After a glob and in a redirection target, escapes are plain text, except
/// an escape at the start.
const PLAIN_WORD: &str = concat!(plain_char!(), plain_unit!(plain_char!()), "*");

const BRACED_PLAIN_WORD: &str =
    concat!(braced_plain_char!(), plain_unit!(braced_plain_char!()), "*");

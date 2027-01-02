//! Clean-room Bash, from the Bash reference manual and black-box runs of
//! the oracle. A command line starts in a statement context; the first
//! word is in command position (`Command`, the fallthrough target of
//! `Org Mode`), and the words after it are arguments. `Dockerfile` falls
//! through to `BashOneLine`, which ends at the line end. `Zsh` includes
//! the list `unixcommands`: the words that the oracle highlights as a
//! command, from a black-box run over a candidate list (the programs of a
//! Unix system and a dictionary). The lists are in alphabetical order.

use super::{Ctx, Lang, M, Switch, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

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

mod conditions;
mod keywords;

use conditions::{DOUBLE_TEST, SINGLE_TEST};
use keywords::{BUILTINS, CONTROL_FLOW, UNIX_COMMANDS};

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

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::BASH)
        .weak_delims("-./:%^@[]{}=")
        .additional_delims("`")
        .list("builtins", BUILTINS)
        .list("control flow", CONTROL_FLOW)
        .list("unixcommands", UNIX_COMMANDS);
        "Start", Normal { use statement("Command"); }
        "BashOneLine", Normal { use statement("Command"); end Pop(1); }
        "Group", Normal { Char('}') => Keyword, Pop(1); use statement("Command"); }
        "Subshell", Normal { Char(')') => Keyword, Pop(1); use statement("Command"); }
        "Command Substitution", Normal { Char(')') => Variable, Pop(1); use statement("Command"); }
        "Process Substitution", Normal { Char(')') => Operator, Pop(1); use statement("Command"); }
        "Backtick", Normal { Char('`') => Keyword, Pop(1); use statement("Backtick Command"); }
        "Case Body", Normal {
            Re(";;&?|;&") => ControlFlow, Pop(1);
            Re(concat!("esac", keyword_end!())) => ControlFlow, Pop(2);
            use statement("Command");
        }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
    };
    let lang = command(lang, &PLAIN);
    let lang = command(lang, &IN_BACKTICKS);
    let lang = redirect_and_assignment_contexts(arguments(lang));
    let lang = compound_contexts(lang);
    let lang = conditions::contexts(lang);
    let lang = word_run_contexts(expansion_contexts(lang));
    quote_and_heredoc_contexts(lang).build()
}

fn redirect_and_assignment_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "Redirect Target", Normal {
            Spaces => Normal;
            Char('#') => Normal, Pop(1), lookahead;
            Re(PLAIN_WORD) => Normal, PopPush(1, "Rest Of Word");
            AnyOf("*?[{") => Normal, Pop(1), lookahead;
            otherwise PopPush(1, "Rest Of Word");
            end Pop(1);
        }
        "File Descriptor", Normal {
            Re(r"[0-9]+(?=-?(?![^\s;|&<>()`]))") => DecVal, PopPush(1, "Close Descriptor");
            otherwise PopPush(1, "Redirect Target");
            end Pop(1);
        }
        "Close Descriptor", Normal { Char('-') => Keyword, Pop(1); leave Pop(1); }
        "Option", Attribute {
            use expansions;
            use quotes;
            use bracket_and_brace_list;
            Char('=') => Operator, PopPush(1, "Rest Of Word");
            LineContinue('\\') => DataType;
            Re(r"\\.") => DataType;
            Char('$') => Normal;
            Re(OPTION_TEXT) => Attribute;
            AnyOf("[{") => Attribute;
            leave Pop(1);
        }
        "Rest Of Word", Normal {
            Re(r"[\s;|&<>()`]") => Normal, Pop(1), lookahead;
            use words;
            end Pop(1);
        }
        "Glob Tail", Normal { Re(PLAIN_WORD) => Normal, Pop(1); leave Pop(1); }
        "Braced Glob Tail", Normal { Re(BRACED_PLAIN_WORD) => Normal, Pop(1); leave Pop(1); }
        // `name=value`, `name+=value`, `name[i]=value`.
        "Assignment", Normal {
            Re(r"\+?=") => Operator, PopPush(1, "Assignment Value");
            Char('[') => Operator, PopPush(1, "Assignment Index");
            leave Pop(1);
        }
        "Assignment Index", Normal {
            Re(r"\]\+?=") => Operator, PopPush(1, "Assignment Value");
            Char(']') => Operator, Pop(1);
            Re("[0-9]+") => DecVal;
            use expansions;
            end Pop(1);
        }
        "Assignment Value", Normal {
            Re(r"[\s;|&)]") => Normal, Pop(1), lookahead;
            use redirections;
            Char('(') => Variable, Push("Array");
            Char('`') => Keyword, Push("Backtick");
            use words;
            end Pop(1);
        }
        "Array", Normal {
            Char(')') => Variable, Pop(1);
            Char('`') => Keyword, Push("Backtick");
            use words;
        }
        "Function Name", Function {
            Re(r#"\s*[^\s;|&<>()`"'$\\#{}]+(?:\(\))?"#) => Function, Pop(1);
            leave Pop(1);
        }
        "Declare", Normal {
            Re(r"[A-Za-z_]\w*(?=\+?=)") => Variable, Push("Assignment");
            Re(r"[A-Za-z_]\w*") => Variable, Push("Rest Of Word");
            include "Arguments";
            end Pop(1);
        }
        "Read", Normal {
            Re(r"[A-Za-z_]\w*") => Variable, Push("Rest Of Word");
            include "Arguments";
            end Pop(1);
        }
        "Return", Normal { Re("[0-9]+") => DecVal; include "Arguments"; end Pop(1); }
    }
}

fn compound_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        // `for name in words`: a word other than `in` after the name is
        // in command position.
        "For", Normal {
            Str("((") => Keyword, PopPush(1, "Arithmetic Command");
            Spaces => Normal;
            Re(concat!(r"[A-Za-z_]\w*", word_end!())) => Normal, PopPush(1, "For In");
            otherwise PopPush(1, "Arguments");
            end Pop(1);
        }
        "For In", Normal {
            Spaces => Normal;
            Re(concat!("in", keyword_end!())) => Keyword, PopPush(1, "Arguments");
            otherwise PopPush(1, "Command");
            end Pop(1);
        }
        // The word of `case` has no option, glob, brace or separator.
        "Case Word", Normal {
            Spaces => Normal;
            Re(concat!("in", keyword_end!())) => Keyword, PopPush(1, "Case Patterns");
            Char('`') => Keyword, Push("Backtick");
            use expansions;
            use quotes;
            Re(r"\\.") => DataType;
            Re(r#"[^\s`"'$\\]+"#) => Normal;
            end Pop(1);
        }
        "Case Patterns", SpecialString {
            Spaces => Normal;
            Char('#') => Comment, Push("Comment");
            LineContinue('\\') => DataType;
            Re(r"\\.") => DataType;
            Re(concat!("esac", keyword_end!())) => ControlFlow, PopPush(1, "Command");
            Char(')') => Keyword, Push("Case Body");
            AnyOf("(|") => Keyword;
            AnyOf("*?") => Preprocessor;
            use expansions;
            use quotes;
        }
        "Test Regex Start", Normal {
            Spaces => Normal;
            otherwise PopPush(1, "Test Regex");
            end Pop(1);
        }
        "Test Regex", SpecialString {
            Re(r"\s") => Normal, PopPush(2, DOUBLE_TEST.end), lookahead;
            Char('$') => Operator;
            AnyOf("^.*+?|()[]{}") => Preprocessor;
            end Pop(1);
        }
    }
}

fn expansion_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "Arithmetic Command", Normal {
            Str("))") => Keyword, PopPush(1, "Arguments");
            Char(';') => Keyword;
            use arithmetic;
        }
        "Arithmetic Expansion", Normal { Str("))") => Variable, Pop(1); use arithmetic; }
        "Arithmetic Parentheses", Normal { Char(')') => Normal, Pop(1); use arithmetic; }
        "Base Number", Normal { Re("[0-9A-Za-z@_]+") => BaseN, Pop(1); otherwise Pop(1); }
        // `${...}`: a `#` or `!` before the name is an operator.
        "Parameter", Variable {
            Re(r"#|!(?!\})") => Operator, PopPush(1, "Parameter Name");
            otherwise PopPush(1, "Parameter Name");
        }
        "Parameter Name", Variable {
            Char('}') => Variable, Pop(1);
            Re(r"[A-Za-z_]\w*|[0-9]+|[@*#?$!-]") => Variable, PopPush(1, "Parameter Operator");
            otherwise PopPush(1, "Parameter Operator");
        }
        "Parameter Operator", Normal {
            Char('}') => Variable, Pop(1);
            Re(r"\[[@*]\]") => Operator;
            Char('[') => Operator, Push("Parameter Index Start");
            Re(":?[-=+?]") => Operator, PopPush(1, "Parameter Word");
            Re("##?|%%?") => Operator, PopPush(1, "Parameter Pattern");
            Re("//|/[#%]?") => Operator, PopPush(1, "Parameter Search");
            Re(r"\^\^?|,,?") => Operator, PopPush(1, "Parameter Case Pattern");
            Char(':') => Operator, PopPush(1, "Parameter Slice");
            AnyOf("@*") => Operator, PopPush(1, "Parameter Name");
            Re("[^}]+") => Error;
        }
        "Parameter Index Start", Normal {
            Re("[0-9]+") => DecVal, PopPush(1, "Parameter Index");
            otherwise PopPush(1, "Parameter Index");
        }
        "Parameter Index", Normal {
            Char(']') => Operator, Pop(1);
            LineContinue('\\') => DataType;
            use expansions;
            use quotes;
        }
        // After a `/` or a glob in a word or a pattern, the line end ends the
        // expansion.
        "Parameter Word", Normal {
            Char('}') => Variable, Pop(1);
            Re(BRACED_PATH_OR_GLOB) => Normal, PopPush(1, "Parameter Path Word"), lookahead;
            use braced_words;
        }
        "Parameter Path Word", Normal {
            Char('}') => Variable, Pop(1);
            use braced_words;
            end Pop(1);
        }
        "Parameter Pattern", Normal {
            Re(r"\\.") => DataType;
            use parameter_pattern(PopPush(1, "Parameter Path Pattern"));
        }
        "Parameter Path Pattern", Normal { use parameter_pattern(Stay); end Pop(1); }
        "Parameter Search", SpecialString {
            Char('/') => Operator, PopPush(1, "Parameter Word");
            use search_pattern;
        }
        "Parameter Case Pattern", SpecialString { use search_pattern; }
        "Parameter Slice", Normal {
            Char('}') => Variable, Pop(1);
            Re("[0-9]+") => DecVal;
            Char(':') => Operator;
            LineContinue('\\') => DataType;
            use expansions;
        }
    }
}

fn quote_and_heredoc_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "Double Quoted", String {
            Char('"') => String, Pop(1);
            Re(r#"\\[$"\\`]"#) => DataType;
            Char('`') => Keyword, Push("Backtick");
            use expansions;
        }
        "Single Quoted", String { Char('\'') => String, Pop(1); }
        "ANSI String", String { Re(r"\\.") => DataType; Char('\'') => String, Pop(1); }
        "Brace List", DataType { Char(',') => Operator; Char('}') => DataType, Pop(1); }
        "Brace Range", Normal {
            Str("..") => DataType;
            Re("[0-9]+") => DecVal;
            Char('}') => DataType, Pop(1);
        }
        "Glob Class", SpecialString {
            Char(']') => Preprocessor, PopPush(1, "Glob Tail");
            Char('-') => Preprocessor;
            Re(r"\\.") => DataType;
        }
        // A here document: the rest of its first line holds arguments, the
        // next lines are the body up to the line of the delimiter.
        "Heredoc", String { use heredoc(r"^%1$", "Heredoc Body"); }
        "Heredoc Tabs", String { use heredoc(r"^\t*%1$", "Heredoc Body"); }
        "Heredoc Quoted", String { use heredoc(r"^%1$", "Heredoc Quoted Body"); }
        "Heredoc Tabs Quoted", String { use heredoc(r"^\t*%1$", "Heredoc Quoted Body"); }
        "Heredoc Body", String {
            Re(r"\\[$\\`]") => DataType;
            Char('`') => Keyword, Push("Backtick");
            use expansions;
            end Pop(1);
        }
        "Heredoc Quoted Body", String { end Pop(1); }
        "Heredoc Line", Normal {
            Char(')') => Normal;
            Re(SEPARATOR) => Keyword, PopPush(1, "Heredoc Statement");
            include "Arguments";
            end Pop(1);
        }
        "Heredoc Statement", Normal { use statement("Command"); end Pop(1); }
    }
}

/// The rules of a statement context: at a word that no rule matches, a
/// command starts.
fn statement(c: Ctx, command: &'static str) -> Ctx {
    rules! { c;
        Spaces => Normal;
        Char('#') => Comment, Push("Comment");
        LineContinue('\\') => DataType;
        Re(";;&?|;&") => ControlFlow;
        Re(SEPARATOR) => Keyword;
        Char(')') => Error;
        otherwise Push(command);
    }
}

/// The command position: the first word of a command.
fn command(lang: Lang, names: &'static Names) -> Lang {
    let args = names.arguments;
    let to_args = PopPush(1, args);
    let to_word = PopPush(1, names.word);
    // A command word with quotes: the quoted parts are strings, the other
    // parts are an extension (`"a", b` gives `,` the extension).
    let lang = contexts! { lang;
        names.word, Normal {
            use quotes;
            use expansions;
            Re(r#"(?:[^\s;|&<>()`"'$\\#]|\\.)+"#) => Extension;
            otherwise to_args;
            end Pop(1);
        }
    };
    contexts! { lang;
        names.command, Normal {
            Spaces => Normal;
            LineContinue('\\') => DataType;
            Char('#') => Comment, PopPush(1, "Comment");
            if names.backtick => {
                Char('`') => Keyword, Pop(1), lookahead;
            } else {
                Char('`') => Keyword, to_args, lookahead;
            };
            Re(r"[;|&)]") => Normal, Pop(1), lookahead;
            Str("! ") => Other;
            use redirections;
            Re(concat!("(?:if|then|else|elif|while|until|do|break|continue)", keyword_end!())) => ControlFlow, Pop(1);
            Re(concat!("(?:fi|done)", keyword_end!())) => ControlFlow, Pop(1);
            Re(concat!("return", keyword_end!())) => ControlFlow, PopPush(1, "Return");
            Re(concat!("(?:for|select)", keyword_end!())) => ControlFlow, PopPush(1, "For");
            Re(concat!("case", keyword_end!())) => ControlFlow, PopPush(1, "Case Word");
            Re(concat!("esac", keyword_end!())) => Error, Pop(1);
            Re(concat!("in", keyword_end!())) => Error, Pop(1);
            Re(concat!("function", keyword_end!())) => Keyword, PopPush(1, "Function Name");
            Re(concat!(r"\[\[", word_end!())) => Keyword, PopPush(1, DOUBLE_TEST.start);
            Str("((") => Keyword, PopPush(1, "Arithmetic Command");
            Re(concat!(r"\{", word_end!())) => Keyword, PopPush(1, "Group");
            Char('(') => Keyword, PopPush(1, "Subshell");
            Re(concat!(r"\}", word_end!())) => Error, to_args;
            Re(r#"[^\s;|&<>()`"'$\\#=]+\(\)"#) => Function, Pop(1);
            Re(r"[A-Za-z_]\w*(?=\+?=|\[)") => Variable, Push("Assignment");
            Re(r#"(?:[^\s;|&<>()`"'$\\#]|\\.)+(?=["'])"#) => Extension, to_word;
            Re(concat!("(?:local|export|declare|readonly|typeset)", word_end!())) => BuiltIn, PopPush(1, "Declare");
            Re(concat!("read", word_end!())) => BuiltIn, PopPush(1, "Read");
            Re(r"\[(?=\s|$)") => BuiltIn, PopPush(1, SINGLE_TEST.start);
            Re(concat!("coproc", keyword_end!())) => BuiltIn;
            Re(concat!("[.:]", keyword_end!())) => BuiltIn, to_args;
            Re(concat!("let", word_end!())) => BuiltIn, PopPush(1, "Let");
            Kw("builtins") => BuiltIn, to_args;
            Kw("unixcommands") => Function, to_args;
            Kw("control flow") => ControlFlow, to_args;
            Re(r#"["']"#) => Normal, to_word, lookahead;
            Re(r#"\$[\w{(@?#$!*'"-]"#) => Normal, to_args, lookahead;
            Re(BRACE_LIST) => Normal, to_args, lookahead;
            Re(COMMAND_WORD) => Extension, to_args;
            end Pop(1);
        }
    }
}

/// The arguments of a command, in both kinds: outside and inside
/// backticks.
fn arguments(lang: Lang) -> Lang {
    contexts! { lang;
        "Arguments", Normal { Char('`') => Keyword, Push("Backtick"); use argument_rules; }
        "Let", Normal {
            Re("[0-9]+#") => DataType, Push("Base Number");
            Re("[0-9]+") => DecVal;
            Re(r"[A-Za-z_]\w*") => Variable;
            Re(r"[-+*/%=!^~?:,\[\]]+") => Operator;
            use argument_rules;
        }
        "Backtick Arguments", Normal {
            Char('`') => Keyword, Pop(1), lookahead;
            use argument_rules;
        }
    }
}

fn argument_rules(c: Ctx) -> Ctx {
    rules! { c;
        Char(')') => Normal, Pop(1), lookahead;
        LineContinue('\\') => DataType;
        Re(";;&?|;&") => ControlFlow, Pop(1), lookahead;
        Re(SEPARATOR) => Keyword, Pop(1);
        Char('#') => Comment, Push("Comment");
        Char('(') => Error, PopPush(1, "Subshell");
        use redirections;
        Char('-') => Attribute, Push("Option");
        use words;
        end Pop(1);
    }
}

fn redirections(c: Ctx) -> Ctx {
    rules! { c;
        Re(r"[<>]\(") => Operator, Push("Process Substitution");
        Str("<<<") => Operator;
        Re(r"<<-\s*'([^']+)'") => Operator, Push("Heredoc Tabs Quoted");
        Re(r#"<<-\s*"([^"]+)""#) => Operator, Push("Heredoc Tabs Quoted");
        Re(r"<<-\s*\\?([\w-]+)") => Operator, Push("Heredoc Tabs");
        Re(r"<<\s*'([^']+)'") => Operator, Push("Heredoc Quoted");
        Re(r#"<<\s*"([^"]+)""#) => Operator, Push("Heredoc Quoted");
        Re(r"<<\s*\\?([\w-]+)") => Operator, Push("Heredoc");
        Re("[0-9]+(?=[<>])") => DecVal;
        Re("[<>]&") => Operator, Push("File Descriptor");
        Re(r"&>>?|>>|<>|>\||[<>]") => Operator, Push("Redirect Target");
    }
}

fn words(c: Ctx) -> Ctx {
    rules! { c;
        use expansions;
        use quotes;
        use glob_class;
        use brace_list;
        Re(r"\{(?=[^\s{},]*\.\.[^\s{},]*\})") => DataType, Push("Brace Range");
        use word_parts(PATH, "Glob Tail", PATHLESS_RUN);
    }
}

/// Inside `${...}`, `[` and `{` open nothing.
fn braced_words(c: Ctx) -> Ctx {
    rules! { c;
        use expansions;
        use quotes;
        use word_parts(BRACED_PATH, "Braced Glob Tail", BRACED_PATHLESS_RUN);
    }
}

fn word_parts(c: Ctx, path: &'static str, glob_tail: &'static str, run: PathlessRun) -> Ctx {
    rules! { c;
        LineContinue('\\') => DataType;
        Re(path) => Normal;
        AnyOf("*?") => Preprocessor, Push(glob_tail);
        Char('[') => Normal, run.after_bracket;
        Re(run.start) => Normal, Push(run.name), lookahead;
    }
}

fn word_run_contexts(lang: Lang) -> Lang {
    [PATHLESS_RUN, BRACED_PATHLESS_RUN]
        .into_iter()
        .fold(lang, |lang, run| {
            contexts! { lang;
                run.name, Normal { Re(run.chars) => Normal; Re(r"\\.") => DataType; leave Pop(1); }
            }
        })
}

fn search_pattern(c: Ctx) -> Ctx {
    rules! { c;
        Char('}') => Variable, Pop(1);
        LineContinue('\\') => DataType;
        Re(r"\\.") => DataType;
        AnyOf("*?") => Preprocessor;
        use expansions;
        use quotes;
    }
}

fn parameter_pattern(c: Ctx, after_path: Switch) -> Ctx {
    rules! { c;
        Char('}') => Variable, Pop(1);
        AnyOf("*?") => Preprocessor, after_path;
        Char('/') => Normal, after_path;
        LineContinue('\\') => DataType;
        use expansions;
        use quotes;
    }
}

fn bracket_and_brace_list(c: Ctx) -> Ctx {
    brace_list(glob_class(c))
}

fn glob_class(c: Ctx) -> Ctx {
    c.rule(M::Re(GLOB_CLASS), Preprocessor, Push("Glob Class"))
}

fn brace_list(c: Ctx) -> Ctx {
    c.rule(M::Re(BRACE_LIST), DataType, Push("Brace List"))
}

/// Parameter, command and arithmetic expansion.
fn expansions(c: Ctx) -> Ctx {
    rules! { c;
        Str("$((") => Variable, Push("Arithmetic Expansion");
        Str("$(") => Variable, Push("Command Substitution");
        Str("${") => Variable, Push("Parameter");
        Re(r"\$(?:[A-Za-z_]\w*|[0-9@?$!#*_-])") => Variable;
    }
}

fn quotes(c: Ctx) -> Ctx {
    rules! { c;
        Str("$'") => String, Push("ANSI String");
        Str("$\"") => String, Push("Double Quoted");
        Char('"') => String, Push("Double Quoted");
        Char('\'') => String, Push("Single Quoted");
    }
}

fn arithmetic(c: Ctx) -> Ctx {
    rules! { c;
        Char('`') => Keyword, Push("Backtick");
        use expansions;
        use quotes;
        Char('(') => Normal, Push("Arithmetic Parentheses");
        Re("[0-9]+#") => DataType, Push("Base Number");
        Re("[0-9]+") => DecVal;
        Re(r"\$?[A-Za-z_]\w*|\$[0-9#?@*$!-]") => Variable;
        Re(r"[-+*/%<>=!&|^~?:,\[\]]+") => Operator;
        Char('#') => Error;
    }
}

fn heredoc(c: Ctx, end: &'static str, body: &'static str) -> Ctx {
    rules! { c;
        dynamic;
        Re(end) => Operator, Pop(1), dynamic;
        Re("^.") => String, Push(body), lookahead;
        Re(".") => Normal, Push("Heredoc Line"), lookahead;
    }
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

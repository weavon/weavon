//! Clean-room Python, from the Python language reference and black-box runs
//! of the oracle. The word lists hold the words that the oracle highlights
//! with each attribute.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::{self, *};

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::PYTHON)
        .additional_delims("#")
        .list("builtins", BUILTINS)
        .list("control flow", CONTROL_FLOW)
        .list("exceptions", EXCEPTIONS)
        .list("imports", "as from import")
        .list("keywords", "and class def del global in is lambda nonlocal not or")
        .list("qt", "SIGNAL SLOT connect")
        .list("special methods", SPECIAL_METHODS)
        .list("special variables", SPECIAL_VARIABLES);
        // A string at the start of a statement is a comment. Inside
        // brackets a line cannot start a statement.
        "Normal", Normal {
            Re(TRIPLE) => Comment, Push("Docstring"), first_non_space;
            Re(SINGLE) => Comment, Push("Docstring Line"), first_non_space;
            include "Code";
        }
        "Brackets", Normal { AnyOf(")]}") => Normal, Pop(1); include "Code"; }
        "Code", Normal {
            Char('#') => Comment, Push("Comment");
            AnyOf("([{") => Normal, Push("Brackets");
            include "Raw Openings";
            Re(UPPER_RAW_F_TRIPLE) => VerbatimString, Push("Upper Raw F-String Triple");
            Re(UPPER_RAW_F) => VerbatimString, Push("Upper Raw F-String");
            Re(F_TRIPLE) => SpecialString, Push("F-String Triple");
            Re(F) => SpecialString, Push("F-String");
            Re(UPPER_RAW_TRIPLE) => VerbatimString, Push("Upper Raw String Triple");
            Re(UPPER_RAW) => VerbatimString, Push("Upper Raw String");
            Re(BYTES_TRIPLE) => String, Push("Bytes Triple");
            Re(BYTES) => String, Push("Bytes");
            Re(PLAIN_TRIPLE) => String, Push("String Triple");
            Re(PLAIN) => String, Push("String");
            Re(r"@[a-zA-Z_][\w.]*") => Attribute, Stay, first_non_space;
            Re(COMPLEX) => Other, Push("Number End");
            Re("0[xX](?:_?[0-9a-fA-F])+") => BaseN, Push("Number End");
            Re("0[oO](?:_?[0-7])+") => BaseN, Push("Number End");
            Re("0[bB](?:_?[01])+") => BaseN, Push("Number End");
            Re(FLOAT) => Float, Push("Number End");
            Re("(?:[1-9](?:_?[0-9])*|0(?:_?0)*)[lL]?") => DecVal, Push("Number End");
            Re(SOFT_KEYWORD) => ControlFlow, Stay, first_non_space;
            words "keywords" Keyword, "control flow" ControlFlow, "imports" Import, "special variables" Variable;
            words "builtins" BuiltIn, "exceptions" Preprocessor, "special methods" Function;
            words "qt" Extension;
            Re(r"[a-zA-Z_]\w*") => Normal;
            Str(":=") => Operator;
            Str("->") => Operator;
            AnyOf("!%&*+-/;<=>@^|~") => Operator;
            LineContinue('\\') => Operator;
        }
        "Number End", Normal { Re(r"\w+") => Error, Pop(1); leave Pop(1); }
        "Comment", Comment {
            Spaces => Comment;
            include "##Comments";
            Ident => Comment;
            end Pop(1);
        }
        // A docstring processes escapes as a string does, also with the
        // prefix `r`.
        "Docstring", Comment {
            dynamic;
            include "Escape";
            use close(Comment);
            include "##Comments";
        }
        "Docstring Line", Comment {
            dynamic;
            include "Escape";
            use close(Comment);
            include "##Comments";
            use single;
        }
        "String", String {
            dynamic;
            use close(String);
            include "String Body";
            use single;
        }
        "String Triple", String { dynamic; use close(String); include "String Body"; }
        "Upper Raw String", VerbatimString {
            dynamic;
            use close(VerbatimString);
            include "Upper Raw Body";
            use single;
        }
        "Upper Raw String Triple", VerbatimString {
            dynamic;
            use close(VerbatimString);
            include "Upper Raw Body";
        }
        "Bytes", String {
            dynamic;
            include "Byte Escape";
            use close(String);
            use single;
        }
        "Bytes Triple", String { dynamic; include "Byte Escape"; use close(String); }
        "F-String", SpecialString {
            dynamic;
            use close(SpecialString);
            include "F Body";
            use single;
        }
        "F-String Triple", SpecialString { dynamic; use close(SpecialString); include "F Body"; }
        "Upper Raw F-String", VerbatimString {
            dynamic;
            use close(VerbatimString);
            include "Upper Raw F Body";
            use single;
        }
        "Upper Raw F-String Triple", VerbatimString {
            dynamic;
            use close(VerbatimString);
            include "Upper Raw F Body";
        }
        // The next line of at least four characters after a string without
        // its closing quote starts with an error, which ends at a bracket
        // or after the indentation.
        "Unfinished String", Error {
            Re(r"^\s{4,}") => Error, Pop(1);
            Re(r#"^[^()\[\]"']{4}[^()\[\]"']*(?:["'].*)?"#) => Error, Pop(1);
        }
    };
    raw_strings(string_body_contexts(lang)).build()
}

fn string_body_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        // A backslash that starts no escape is an error; the character
        // after it stays text.
        "Escape", Normal {
            Re(r"\\N\{[^}]*\}") => Char;
            Re(r"\\u[0-9a-fA-F]{4}") => Char;
            Re(r"\\U[0-9a-fA-F]{8}") => Char;
            include "Byte Escape";
        }
        "Byte Escape", Normal {
            Re(r"\\x[0-9a-fA-F]{2}") => Char;
            Re(r"\\[0-7]{1,3}") => Char;
            LineContinue('\\') => Operator;
            Re(r#"\\[abfnrtv'"\\]"#) => Char;
            Char('\\') => Error;
        }
        "String Body", Normal {
            include "Escape";
            Re(FORMAT) => SpecialChar;
            Str("{{") => SpecialChar;
            Str("}}") => SpecialChar;
            Re(FIELD) => SpecialChar;
        }
        // A raw string with an upper-case `R` shows no regular expression.
        "Upper Raw Body", Normal {
            LineContinue('\\') => VerbatimString;
            Re(r"\\.") => VerbatimString;
        }
        "Upper Raw F Body", Normal {
            Str("{{") => Char;
            Str("}}") => Char;
            Char('{') => SpecialChar, Push("F Field");
            Char('}') => Error;
            include "Upper Raw Body";
        }
        "F Body", Normal {
            include "Escape";
            Str("{{") => Char;
            Str("}}") => Char;
            Char('{') => SpecialChar, Push("F Field");
            Char('}') => Error;
        }
        "Raw F Fields", Normal {
            Str("{{") => Char;
            Str("}}") => Char;
            Char('{') => SpecialChar, Push("F Field");
            Char('}') => Error;
        }
        "F Field", Normal {
            Re(FIELD_END) => SpecialChar, Pop(1);
            Re(r"[,:]|\.(?![0-9])") => SpecialChar;
            include "Code";
        }
    }
}

/// The text is a regular expression, and its groups and bracket expressions
/// end at the closing quote.
struct Raw {
    open: &'static str,
    quote: &'static str,
    one_line: bool,
    fields: bool,
    text: &'static str,
    body: &'static str,
    group: &'static str,
    extended: &'static str,
    plain: &'static str,
    class: &'static str,
}

macro_rules! raw {
    ($prefix:literal, $quote:literal, $one_line:literal, $fields:literal) => {
        Raw {
            open: concat!("(?:", $prefix, ")", $quote),
            quote: $quote,
            one_line: $one_line,
            fields: $fields,
            text: concat!($prefix, $quote),
            body: concat!($prefix, $quote, " Body"),
            group: concat!($prefix, $quote, " Group"),
            extended: concat!($prefix, $quote, " Extended Group"),
            plain: concat!($prefix, $quote, " Plain Group"),
            class: concat!($prefix, $quote, " Class"),
        }
    };
}

const RAW: [Raw; 8] = [
    raw!("fr|rf", "\"\"\"", false, true),
    raw!("fr|rf", "'''", false, true),
    raw!("fr|rf", "\"", true, true),
    raw!("fr|rf", "'", true, true),
    raw!("rb?|br", "\"\"\"", false, false),
    raw!("rb?|br", "'''", false, false),
    raw!("rb?|br", "\"", true, false),
    raw!("rb?|br", "'", true, false),
];

fn raw_strings(lang: Lang) -> Lang {
    let lang = contexts! { lang;
        "Raw Openings", Normal {
            for raw in (RAW.iter()) { Re(raw.open) => VerbatimString, Push(raw.text); };
        }
    };
    let lang = RAW.iter().fold(lang, raw_contexts);
    contexts! { lang;
        "Raw Escape", Normal {
            Re(r"\\[ABDGKMSWXZbdmswz]") => DecVal;
            include "Raw Character";
            Re(r"\\[0-9]{1,2}|\\g<\w*>") => Variable;
            Re(r"\\(?=[A-Za-z])") => Error;
            Re(r"\\.") => Char;
        }
        "Raw Character", Normal {
            Re(r"\\N\{[^}]*\}") => Char;
            Re(r"\\x[0-9a-fA-F]{2}") => Char;
            Re(r"\\u[0-9a-fA-F]{4}") => Char;
            Re(r"\\U[0-9a-fA-F]{8}") => Char;
            Re(r"\\[0-7]{1,3}") => Char;
            LineContinue('\\') => Char;
            Re(r"\\[afnrtv]") => Char;
        }
    }
}

fn raw_contexts(lang: Lang, raw: &Raw) -> Lang {
    let fields = |c: Ctx| {
        if raw.fields {
            c.include("Raw F Fields")
        } else {
            c
        }
    };
    let nested = |c: Ctx| {
        let c = c.rule_with(
            M::Str(raw.quote),
            VerbatimString,
            Pop(1),
            opts().lookahead(),
        );
        if raw.one_line { c.line_end(Pop(1)) } else { c }
    };
    contexts! { lang;
        raw.text, VerbatimString {
            Str(raw.quote) => VerbatimString, Pop(1);
            if raw.one_line => { use single; };
            include raw.body;
        }
        raw.body, VerbatimString {
            use fields;
            include "Raw Escape";
            Char('.') => DecVal;
            Re(r"\[\^?\]?") => Preprocessor, Push(raw.class);
            Str("(?:") => Normal, Push(raw.plain);
            Re(r"\(\?#[^)]*\)") => Comment;
            Re(r"\(\?P=\w*\)") => Variable;
            Re(r"\(\?[aiLmsux]+\)") => Function;
            Re(r"\((?=\?(?:[=!>]|[-aiLmsux]+:))") => Extension, Push(raw.extended);
            Char('(') => Keyword, Push(raw.group);
            Char(')') => Error;
            Char('|') => ControlFlow;
            Re(r"[*+?]|\{(?:[0-9]+(?:,[0-9]*)?|,[0-9]+)\}") => Operator;
            AnyOf("^$") => DecVal;
        }
        raw.group, VerbatimString {
            Char(')') => Keyword, Pop(1);
            use nested;
            Re(r"\?P<\w*>|\?<") => Function;
            include raw.body;
        }
        raw.extended, VerbatimString {
            Char(')') => Extension, Pop(1);
            use nested;
            Re(r"\?(?:[=!>]|[-aiLmsux]+:)") => Function;
            include raw.body;
        }
        raw.plain, VerbatimString { Char(')') => Normal, Pop(1); use nested; include raw.body; }
        raw.class, Preprocessor {
            Char(']') => Preprocessor, Pop(1);
            use nested;
            use fields;
            Re(r"\[:\w+:\]") => Extension;
            Re(r"\\[BDSWdsw]") => DecVal;
            Re(r"\\b") => Char;
            include "Raw Character";
            Re(r"\\(?=[A-Za-z])") => Error;
            Re(r"\\.") => Char;
        }
    }
}

/// The closing quote of a string context: the capture of the rule that
/// opened it.
fn close(c: Ctx, attr: TokenType) -> Ctx {
    c.rule_with(M::Str("%1"), attr, Pop(1), opts().dynamic())
}

/// A string with one quote ends at the end of the line.
fn single(c: Ctx) -> Ctx {
    c.line_end(PopPush(1, "Unfinished String"))
}

const TRIPLE: &str = r#"[uUrR]?("""|''')"#;
const SINGLE: &str = r#"[uUrR]?("|')"#;
const UPPER_RAW_F_TRIPLE: &str = r#"(?:[fFtT][rR]|[rR][fFtT])("""|''')"#;
const UPPER_RAW_F: &str = r#"(?:[fFtT][rR]|[rR][fFtT])("|')"#;
const F_TRIPLE: &str = r#"[fFtT]("""|''')"#;
const F: &str = r#"[fFtT]("|')"#;
const UPPER_RAW_TRIPLE: &str = r#"(?:[uU]?[rR][bB]?|[bB][rR])("""|''')"#;
const UPPER_RAW: &str = r#"(?:[uU]?[rR][bB]?|[bB][rR])("|')"#;
const BYTES_TRIPLE: &str = r#"[bB]("""|''')"#;
const BYTES: &str = r#"[bB]("|')"#;
const PLAIN_TRIPLE: &str = r#"[uU]?("""|''')"#;
const PLAIN: &str = r#"[uU]?("|')"#;

/// `match` and `case` start a statement only before a subject.
const SOFT_KEYWORD: &str = r"(?:match|case)(?=\s+[^\s=])";

macro_rules! digits {
    () => {
        "[0-9](?:_?[0-9])*"
    };
}

const COMPLEX: &str = concat!(
    "(?:",
    digits!(),
    r"(?:\.(?:",
    digits!(),
    r")?)?|\.",
    digits!(),
    ")",
    "(?:[eE][+-]?",
    digits!(),
    ")?[jJ]"
);

const FLOAT: &str = concat!(
    digits!(),
    r"\.(?:",
    digits!(),
    ")?(?:[eE][+-]?",
    digits!(),
    ")?",
    r"|\.",
    digits!(),
    "(?:[eE][+-]?",
    digits!(),
    ")?",
    "|",
    digits!(),
    "[eE][+-]?",
    digits!()
);

/// A `%` conversion of `printf`-style formatting.
const FORMAT: &str = concat!(
    r"%(?:\([^)\n]*\))?[-#0 +]*(?:\*|[0-9]+)?(?:\.(?:\*|[1-9][0-9]*))?",
    "[hlL]?[diouxXeEfFgGcrs%]"
);

macro_rules! field_end {
    () => {
        concat!(
            r"(?:![rsa])?(?::(?:[^{}]?[<>=^])?[-+ ]?#?0?[0-9]*[,_]?(?:\.[0-9]+)?",
            r"[bcdeEfFgGnosxX%]?)?\}"
        )
    };
}

const FIELD_END: &str = field_end!();

/// A replacement field of `str.format`.
const FIELD: &str = concat!(r"\{(?:\w[\w.\[\]]*)?", field_end!());

const BUILTINS: &str = "
    __import__ abs aiter all anext any apply ascii basestring bin bool breakpoint buffer bytearray
    bytes callable chr classmethod cmp coerce compile complex delattr dict dir divmod enumerate eval
    exec execfile file filter float format frozenset getattr globals hasattr hash help hex id input
    int intern isinstance issubclass iter len list locals long map max memoryview min next object
    oct open ord pow print property range raw_input reduce reload repr reversed round set setattr
    slice sorted staticmethod str sum super tuple type unichr unicode vars xrange zip
";

const CONTROL_FLOW: &str = "
    assert async await break continue elif else except finally for if pass raise return try while
    with yield
";

const EXCEPTIONS: &str = "
    ArithmeticError AssertionError AttributeError BaseException BlockingIOError BrokenPipeError
    BufferError BytesWarning ChildProcessError ConnectionAbortedError ConnectionError
    ConnectionRefusedError ConnectionResetError DeprecationWarning EOFError EncodingWarning
    EnvironmentError Exception FileExistsError FileNotFoundError FloatingPointError FutureWarning
    GeneratorExit IOError ImportError ImportWarning IndentationError IndexError InterruptedError
    IsADirectoryError KeyError KeyboardInterrupt LookupError MemoryError ModuleNotFoundError
    NameError NotADirectoryError NotImplementedError OSError OverflowError PendingDeprecationWarning
    PermissionError ProcessLookupError RecursionError ReferenceError ResourceWarning RuntimeError
    RuntimeWarning StandardError StopAsyncIteration StopIteration SyntaxError SyntaxWarning
    SystemError SystemExit TabError TimeoutError TypeError UnboundLocalError UnicodeDecodeError
    UnicodeEncodeError UnicodeError UnicodeTranslateError UnicodeWarning UserWarning ValueError
    Warning ZeroDivisionError
";

const SPECIAL_METHODS: &str = "
    __abs__ __add__ __aenter__ __aexit__ __aiter__ __and__ __anext__ __await__ __bool__ __bytes__
    __call__ __ceil__ __class_getitem__ __cmp__ __coerce__ __complex__ __contains__ __del__
    __delattr__ __delete__ __delitem__ __delslice__ __dir__ __div__ __divmod__ __enter__ __eq__
    __exit__ __float__ __floor__ __floordiv__ __format__ __ge__ __get__ __getattr__ __getattribute__
    __getitem__ __getslice__ __gt__ __hash__ __hex__ __iadd__ __idiv__ __index__ __init__
    __init_subclass__ __instancecheck__ __int__ __invert__ __isub__ __iter__ __le__ __len__
    __length_hint__ __long__ __lshift__ __lt__ __matmul__ __missing__ __mod__ __mul__ __ne__ __neg__
    __new__ __next__ __nonzero__ __oct__ __or__ __pos__ __pow__ __radd__ __rdiv__ __repr__
    __reversed__ __rmul__ __round__ __rshift__ __rsub__ __set__ __set_name__ __setattr__ __setitem__
    __setslice__ __str__ __sub__ __subclasscheck__ __truediv__ __trunc__ __unicode__ __xor__
";

const SPECIAL_VARIABLES: &str = "
    Ellipsis False None NotImplemented True __all__ __class__ __debug__ __file__ __name__
    __qualname__ __slots__ self
";

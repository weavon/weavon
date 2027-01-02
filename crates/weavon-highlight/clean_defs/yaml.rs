//! Clean-room YAML, from the YAML 1.2 specification and black-box runs of
//! the oracle. A value gets a type only when it is one whole scalar.
//! `Mermaid` and `Org Mode` include the start context and fall through to
//! `Lvl0Text`.

use super::{Ctx, Lang, M, Switch, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::YAML);
        "Normal", Attribute {
            Re("^%.*") => Preprocessor;
            Re("^--- +(?=[|>])") => Preprocessor, Push("Line Header");
            Re(r"^---(?:[ \t]|$)") => Preprocessor, Push("Value");
            Re(r"^\.\.\.$") => Comment, Push("End");
            Re(COLLECTION) => Attribute, Push("Collection"), lookahead;
            include "Collection Rules";
            include "Scalar Rules";
            otherwise Push("Lvl0Text");
        }
        // A block collection lasts to the next document marker, to a flow
        // collection at column 0 or to text that it does not match; an
        // includer then handles that text.
        "Collection", Attribute {
            Re(r"^(?:---(?:[ \t]|$)|\.\.\.$|[\[{])") => Attribute, Pop(1), lookahead;
            include "Collection Rules";
            otherwise Pop(1);
        }
        "Collection Rules", Attribute {
            Re("^\t+") => Alert, Push("Plain");
            Re("\t+") => Alert;
            Spaces => Attribute;
            Re("#.*") => Comment;
            Re(r"-(?:[ \t]|$)") => Keyword;
            Re(r"\?(?: |$)") => Keyword, Push("Complex Key");
            Re(r":(?: |$)") => Keyword, Push("Value");
            Re(PROPERTY) => Other;
            Re(KEY) => Function, Push("Key Colon");
            Char('[') => Keyword, Push("Flow Sequence Start");
            Char('{') => Keyword, Push("Flow Mapping Start");
            AnyOf("\"'") => Attribute, Push("After Quoted"), lookahead;
        }
        "Scalar Rules", Attribute {
            use scalars(&BLOCK_SCALARS, Push("Plain"));
            AnyOf("|>") => Char, Push("Line Header"), first_non_space.lookahead;
            Re(BLOCK_HEADER) => Char, Push("Block Header");
            AnyOf("]}") => Error, Push("Plain");
            Char('%') => Error, Push("Plain");
        }
        "Lvl0Text", Attribute { use plain; end Pop(1); }
        "End", Error {  }
        "Complex Key", Function {
            use quoted;
            Re(r"-(?: |$)") => Keyword;
            Re(r":(?: |$)") => Keyword, PopPush(1, "Value");
            Re(BLOCK_HEADER) => Char, PopPush(1, "Block Header");
            Re(PROPERTY) => Other;
            Spaces => Attribute;
            Re("#.*") => Comment;
            Char('[') => Keyword, Push("Flow Sequence Start");
            Char('{') => Keyword, Push("Flow Mapping Start");
            Re(r"[^:](?:[^:]|:(?! |$))*") => Function;
            end Pop(1);
        }
        "Key Colon", Attribute { Char(':') => Keyword, PopPush(1, "Value"); }
        // The start of a block value.
        "Value", Attribute {
            Re(r":(?: |$)") => Error, PopPush(1, "After Quoted");
            Re(r"-(?: |$)") => Keyword;
            use value;
        }
        "After Quoted", Attribute {
            Re(r":(?: |$)") => Keyword, PopPush(1, "Value");
            Re(BLOCK_HEADER) => Char, PopPush(1, "Line Header End");
            use value;
        }
        "Plain", Attribute { use plain; end Pop(1); }
        "Block Header", Char { use header_end; end Pop(1); }
        // The first line below an indicator that starts its line has no type
        // when it is indented.
        "Line Header", Char { Re(BLOCK_HEADER) => Char, PopPush(1, "Line Header End"); }
        "Line Header End", Char { use header_end; end PopPush(1, "First Line"); }
        "First Line", Normal { Re("^[ \t]+.*") => Normal, Pop(1); otherwise Pop(1); }
        "Flow Sequence Start", Attribute {
            use flow_start;
            use scalars(&FLOW_SCALARS, PopPush(1, "Flow Sequence"));
            Re("[|>][-+0-9]*|%") => Error;
            Char('}') => Error;
            Char(']') => Keyword, Pop(1);
            otherwise PopPush(1, "Flow Sequence");
        }
        "Flow Sequence", Attribute {
            use flow_plain("Flow Sequence Start");
            Char('}') => Error;
            Char(']') => Keyword, Pop(1);
        }
        "Flow Mapping Start", Attribute {
            use flow_start;
            Re("[|>][-+0-9]*|%") => Error;
            Char(']') => Error;
            Char('}') => Keyword, Pop(1);
            otherwise PopPush(1, "Flow Mapping");
        }
        "Flow Mapping", Attribute {
            use flow_plain("Flow Mapping Start");
            Char(']') => Error;
            Char('}') => Keyword, Pop(1);
        }
        "Flow Value Start", Attribute {
            Spaces => Function;
            Re(PROPERTY) => Other;
            AnyOf("\"'[{") => Attribute, PopPush(1, "Flow Value End"), lookahead;
            use scalars(&FLOW_SCALARS, PopPush(1, "Flow Value End"));
            Re("[|>][-+0-9]*") => Error;
            Str("- ") => Error;
            otherwise PopPush(1, "Flow Value");
        }
        "Flow Value End", Attribute {
            Spaces => Attribute;
            Re("#.*") => Comment;
            use quoted_keys("Double Quoted Value Key", "Single Quoted Value Key");
            use quoted;
            Char('[') => Keyword, Push("Flow Sequence Start");
            Char('{') => Keyword, Push("Flow Mapping Start");
            Re(FLOW_KEY) => Function, PopPush(1, "Flow Value Colon");
            otherwise PopPush(1, "Flow Value");
        }
        "Flow Value", Attribute {
            AnyOf("[{") => Attribute, PopPush(1, "Flow Value End"), lookahead;
            Re(r"^[ \t]+") => Attribute;
            Re(r"[ \t]+#.*") => Comment, PopPush(1, "Flow Value End");
            Re(FLOW_ERROR) => Error, PopPush(1, "Flow Value Start");
            AnyOf(",]}") => Attribute, Pop(1), lookahead;
        }
        "Double Quoted", String {
            Re(ESCAPE) => SpecialChar;
            Re(BAD_ESCAPE) => Error;
            Char('"') => String, Pop(1);
        }
        "Double Quoted Key", Function { use double_quoted_key(PopPush(1, "Flow Value Colon")); }
        "Single Quoted Key", Function { use single_quoted_key(PopPush(1, "Flow Value Colon")); }
        "Double Quoted Value Key", Function {
            use double_quoted_key(PopPush(2, "Flow Value Colon"));
        }
        "Single Quoted Value Key", Function {
            use single_quoted_key(PopPush(2, "Flow Value Colon"));
        }
        "Flow Value Colon", Attribute {
            Char(':') => Keyword, PopPush(1, "Flow Value Start");
            leave PopPush(1, "Flow Value");
        }
        "Single Quoted", String { Str("''") => SpecialChar; Char('\'') => String, Pop(1); }
    }
    .build()
}

fn header_end(c: Ctx) -> Ctx {
    c.rule(M::Re("#.*"), Comment, Stay)
        .rule(M::Re(r"\S+"), Error, Stay)
}

/// The rules of a plain scalar: `: ` is an error, and ` #` starts a
/// comment.
fn plain(c: Ctx) -> Ctx {
    c.rule(M::Re(r"[ \t]+#.*"), Comment, Stay).rule(
        M::Re(r":(?:[ \t]|$)"),
        Error,
        PopPush(1, "After Quoted"),
    )
}

fn quoted(c: Ctx) -> Ctx {
    c.rule(M::Char('"'), String, Push("Double Quoted")).rule(
        M::Char('\''),
        String,
        Push("Single Quoted"),
    )
}

fn value(c: Ctx) -> Ctx {
    rules! { c;
        Spaces => Attribute;
        Re("#.*") => Comment;
        use scalars(&BLOCK_SCALARS, PopPush(1, "Plain"));
        use quoted;
        Re(PROPERTY) => Other;
        Re(BLOCK_HEADER) => Char, PopPush(1, "Block Header");
        Char('[') => Keyword, Push("Flow Sequence Start");
        Char('{') => Keyword, Push("Flow Mapping Start");
        AnyOf("]}") => Error, PopPush(1, "Plain");
        Char('%') => Error, PopPush(1, "Plain");
        otherwise PopPush(1, "Plain");
        end Pop(1);
    }
}

fn flow_start(c: Ctx) -> Ctx {
    rules! { c;
        Spaces => Attribute;
        Re("#.*") => Comment;
        Str("- ") => Error;
        Str("? ") => Keyword;
        Re(r":(?: |$)") => Keyword, Push("Flow Value");
        Re(PROPERTY) => Other;
        use quoted_keys("Double Quoted Key", "Single Quoted Key");
        use quoted;
        Char('[') => Keyword, Push("Flow Sequence Start");
        Char('{') => Keyword, Push("Flow Mapping Start");
        Re(FLOW_KEY) => Function, Push("Flow Value Colon");
        Char(',') => Keyword;
    }
}

fn flow_plain(c: Ctx, start: &'static str) -> Ctx {
    rules! { c;
        Re(r"^[ \t]+") => Attribute;
        Re(r"[ \t]+#.*") => Comment, PopPush(1, start);
        Re(FLOW_ERROR) => Error, Push("Flow Value Start");
        Char(',') => Keyword, PopPush(1, start);
        AnyOf("[{") => Attribute, PopPush(1, start), lookahead;
    }
}

/// A quoted scalar before `:` in a flow collection is a key: the quotes,
/// the text and the spaces after it are a function.
fn quoted_keys(c: Ctx, double: &'static str, single: &'static str) -> Ctx {
    c.rule(
        M::Re(r#""(?=(?:[^"\\]|\\.)*"[ \t]*:)"#),
        Function,
        Push(double),
    )
    .rule(M::Re(r"'(?=(?:[^']|'')*'[ \t]*:)"), Function, Push(single))
}

fn double_quoted_key(c: Ctx, close: Switch) -> Ctx {
    rules! { c;
        Re(ESCAPE) => SpecialChar;
        Re(BAD_ESCAPE) => Error;
        Re(r#""[ \t]*"#) => Function, close;
    }
}

fn single_quoted_key(c: Ctx, close: Switch) -> Ctx {
    c.rule(M::Str("''"), SpecialChar, Stay)
        .rule(M::Re(r"'[ \t]*"), Function, close)
}

/// The scalars with a type: each pattern ends with the look-ahead of the
/// end of a whole value.
fn scalars(c: Ctx, patterns: &[&'static str; 4], then: Switch) -> Ctx {
    let [bool_null, float, date, int] = *patterns;
    c.rule(M::Re(bool_null), Char, then)
        .rule(M::Re(float), Float, then)
        .rule(M::Re(date), BaseN, then)
        .rule(M::Re(int), DecVal, then)
}

macro_rules! key {
    () => {
        concat!(
            r#"(?:"(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|[^\s\[\]{}"'#:&*!|>%-](?:[^:]|:(?! |$))*?"#,
            r"|-[^\s:](?:[^:]|:(?! |$))*?)"
        )
    };
}

const KEY: &str = concat!(key!(), r"(?=[ \t]*:(?: |$))[ \t]*");

/// The start of a block collection: a sequence entry, a complex key or a
/// key.
const COLLECTION: &str = concat!("[-?](?: |$)|", key!(), r"(?=[ \t]*:(?: |$))");

const FLOW_KEY: &str = r#"[^\s\[\]{},"'](?:[^\[\]{},:]|:(?! |$))*?(?=[ \t]*:(?: |$))[ \t]*"#;

const FLOW_ERROR: &str = r":(?: (?:[|>][-+0-9]*)?|$)";

const PROPERTY: &str = r"[&*!](?:[^\s,\[\]{}:]|:(?! |$))*";

const BLOCK_HEADER: &str = r"[|>][-+0-9]*[ \t]*";

const ESCAPE: &str =
    r#"\\(?:[0abtnvfre "/\\N_LP]|x[0-9A-Fa-f]{2}|u[0-9A-Fa-f]{4}|U[0-9A-Fa-f]{8}|$)"#;

const BAD_ESCAPE: &str = r"\\(?:[xuU][0-9A-Fa-f]*)?";

macro_rules! block_end {
    () => {
        r"(?=[ \t]*$|[ \t]+#)"
    };
}

macro_rules! flow_end {
    () => {
        r"(?=[ \t]*(?:[,\]}]|$)|[ \t]+#)"
    };
}

macro_rules! bool_null {
    () => {
        concat!(
            "(?:true|True|TRUE|false|False|FALSE|yes|Yes|YES|no|No|NO",
            "|on|On|ON|off|Off|OFF|y|Y|n|N|null|Null|NULL|~)"
        )
    };
}

macro_rules! float {
    () => {
        concat!(
            r"(?:[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN)",
            r"|[-+]?(?:[0-9][0-9_]*\.[0-9_]*|\.[0-9][0-9_]*)(?:[eE][-+]?[0-9]+)?",
            r"|[-+]?[0-9][0-9_]*[eE][-+]?[0-9]+)"
        )
    };
}

macro_rules! date {
    () => {
        concat!(
            r"[0-9]{4}-[0-9]{2}-[0-9]{2}",
            r"(?:(?:[Tt]|[ \t]+)[0-9]{1,2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]*)?",
            r"(?:[ \t]*(?:Z|[-+][0-9]{1,2}(?::[0-9]{2})?))?)?"
        )
    };
}

macro_rules! int {
    () => {
        r"(?:0x[0-9a-fA-F_]+|0o[0-7_]+|0b[01_]+|[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])*)"
    };
}

/// The typed scalars of a block value.
const BLOCK_SCALARS: [&str; 4] = [
    concat!(bool_null!(), block_end!()),
    concat!(float!(), block_end!()),
    concat!(date!(), block_end!()),
    concat!(int!(), block_end!()),
];

/// The typed scalars of an item of a flow collection.
const FLOW_SCALARS: [&str; 4] = [
    concat!(bool_null!(), flow_end!()),
    concat!(float!(), flow_end!()),
    concat!(date!(), flow_end!()),
    concat!(int!(), flow_end!()),
];

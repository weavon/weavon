//! Clean-room YAML, from the YAML 1.2 specification and black-box runs of
//! the oracle. A value gets a type only when it is one whole scalar.
//! `Mermaid` and `Org Mode` include the start context and fall through to
//! `Lvl0Text`.

use super::{Ctx, Lang, M, Switch, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

#[cold]
pub(crate) fn syntax() -> Syntax {
    Lang::new(super::YAML)
        .context("Normal", Attribute, |c| {
            c.rule(M::Re("^%.*"), Preprocessor, Stay)
                .rule(M::Re("^--- +(?=[|>])"), Preprocessor, Push("Line Header"))
                .rule(M::Re(r"^---(?:[ \t]|$)"), Preprocessor, Push("Value"))
                .rule(M::Re(r"^\.\.\.$"), Comment, Push("End"))
                .rule_with(
                    M::Re(COLLECTION),
                    Attribute,
                    Push("Collection"),
                    opts().lookahead(),
                )
                .include("Collection Rules")
                .include("Scalar Rules")
                .fallthrough(Push("Lvl0Text"))
        })
        // A block collection lasts to the next document marker, to a flow
        // collection at column 0 or to text that it does not match; an
        // includer then handles that text.
        .context("Collection", Attribute, |c| {
            c.rule_with(
                M::Re(r"^(?:---(?:[ \t]|$)|\.\.\.$|[\[{])"),
                Attribute,
                Pop(1),
                opts().lookahead(),
            )
            .include("Collection Rules")
            .fallthrough(Pop(1))
        })
        .context("Collection Rules", Attribute, |c| {
            c.rule(M::Re("^\t+"), Alert, Push("Plain"))
                .rule(M::Re("\t+"), Alert, Stay)
                .rule(M::Spaces, Attribute, Stay)
                .rule(M::Re("#.*"), Comment, Stay)
                .rule(M::Re(r"-(?:[ \t]|$)"), Keyword, Stay)
                .rule(M::Re(r"\?(?: |$)"), Keyword, Push("Complex Key"))
                .rule(M::Re(r":(?: |$)"), Keyword, Push("Value"))
                .rule(M::Re(PROPERTY), Other, Stay)
                .rule(M::Re(KEY), Function, Push("Key Colon"))
                .rule(M::Char('['), Keyword, Push("Flow Sequence Start"))
                .rule(M::Char('{'), Keyword, Push("Flow Mapping Start"))
                .rule_with(
                    M::AnyOf("\"'"),
                    Attribute,
                    Push("After Quoted"),
                    opts().lookahead(),
                )
        })
        // The scalars of the start context, which its includers do not use.
        .context("Scalar Rules", Attribute, |c| {
            scalars(c, &BLOCK_SCALARS, Push("Plain"))
                .rule_with(
                    M::AnyOf("|>"),
                    Char,
                    Push("Line Header"),
                    opts().first_non_space().lookahead(),
                )
                .rule(M::Re(BLOCK_HEADER), Char, Push("Block Header"))
                .rule(M::AnyOf("]}"), Error, Push("Plain"))
                .rule(M::Char('%'), Error, Push("Plain"))
        })
        .context("Lvl0Text", Attribute, |c| plain(c).line_end(Pop(1)))
        .context("End", Error, |c| c)
        .context("Complex Key", Function, |c| {
            quoted(c)
                .rule(M::Re(r"-(?: |$)"), Keyword, Stay)
                .rule(M::Re(r":(?: |$)"), Keyword, PopPush(1, "Value"))
                .rule(M::Re(BLOCK_HEADER), Char, PopPush(1, "Block Header"))
                .rule(M::Re(PROPERTY), Other, Stay)
                .rule(M::Spaces, Attribute, Stay)
                .rule(M::Re("#.*"), Comment, Stay)
                .rule(M::Char('['), Keyword, Push("Flow Sequence Start"))
                .rule(M::Char('{'), Keyword, Push("Flow Mapping Start"))
                .rule(M::Re(r"[^:](?:[^:]|:(?! |$))*"), Function, Stay)
                .line_end(Pop(1))
        })
        .context("Key Colon", Attribute, |c| {
            c.rule(M::Char(':'), Keyword, PopPush(1, "Value"))
        })
        // The start of a block value.
        .context("Value", Attribute, |c| {
            value(
                c.rule(M::Re(r":(?: |$)"), Error, PopPush(1, "After Quoted"))
                    .rule(M::Re(r"-(?: |$)"), Keyword, Stay),
            )
        })
        // After a quoted scalar that is not a value, and after an error.
        .context("After Quoted", Attribute, |c| {
            value(
                c.rule(M::Re(r":(?: |$)"), Keyword, PopPush(1, "Value"))
                    .rule(M::Re(BLOCK_HEADER), Char, PopPush(1, "Line Header End")),
            )
        })
        .context("Plain", Attribute, |c| plain(c).line_end(Pop(1)))
        .context("Block Header", Char, |c| header_end(c).line_end(Pop(1)))
        // The first line below an indicator that starts its line has no type
        // when it is indented.
        .context("Line Header", Char, |c| {
            c.rule(M::Re(BLOCK_HEADER), Char, PopPush(1, "Line Header End"))
        })
        .context("Line Header End", Char, |c| {
            header_end(c).line_end(PopPush(1, "First Line"))
        })
        .context("First Line", Normal, |c| {
            c.rule(M::Re("^[ \t]+.*"), Normal, Pop(1))
                .fallthrough(Pop(1))
        })
        .context("Flow Sequence Start", Attribute, |c| {
            let c = scalars(flow_start(c), &FLOW_SCALARS, PopPush(1, "Flow Sequence"));
            c.rule(M::Re("[|>][-+0-9]*|%"), Error, Stay)
                .rule(M::Char('}'), Error, Stay)
                .rule(M::Char(']'), Keyword, Pop(1))
                .fallthrough(PopPush(1, "Flow Sequence"))
        })
        .context("Flow Sequence", Attribute, |c| {
            flow_plain(c, "Flow Sequence Start")
                .rule(M::Char('}'), Error, Stay)
                .rule(M::Char(']'), Keyword, Pop(1))
        })
        .context("Flow Mapping Start", Attribute, |c| {
            flow_start(c)
                .rule(M::Re("[|>][-+0-9]*|%"), Error, Stay)
                .rule(M::Char(']'), Error, Stay)
                .rule(M::Char('}'), Keyword, Pop(1))
                .fallthrough(PopPush(1, "Flow Mapping"))
        })
        .context("Flow Mapping", Attribute, |c| {
            flow_plain(c, "Flow Mapping Start")
                .rule(M::Char(']'), Error, Stay)
                .rule(M::Char('}'), Keyword, Pop(1))
        })
        .context("Flow Value Start", Attribute, |c| {
            let c = c
                .rule(M::Spaces, Function, Stay)
                .rule(M::Re(PROPERTY), Other, Stay)
                .rule_with(
                    M::AnyOf("\"'[{"),
                    Attribute,
                    PopPush(1, "Flow Value End"),
                    opts().lookahead(),
                );
            scalars(c, &FLOW_SCALARS, PopPush(1, "Flow Value End"))
                .rule(M::Re("[|>][-+0-9]*"), Error, Stay)
                .rule(M::Str("- "), Error, Stay)
                .fallthrough(PopPush(1, "Flow Value"))
        })
        // After a closed node or a comment, another node or a key can start.
        .context("Flow Value End", Attribute, |c| {
            quoted(quoted_keys(
                c.rule(M::Spaces, Attribute, Stay)
                    .rule(M::Re("#.*"), Comment, Stay),
                "Double Quoted Value Key",
                "Single Quoted Value Key",
            ))
            .rule(M::Char('['), Keyword, Push("Flow Sequence Start"))
            .rule(M::Char('{'), Keyword, Push("Flow Mapping Start"))
            .rule(M::Re(FLOW_KEY), Function, PopPush(1, "Flow Value Colon"))
            .fallthrough(PopPush(1, "Flow Value"))
        })
        .context("Flow Value", Attribute, |c| {
            c.rule_with(
                M::AnyOf("[{"),
                Attribute,
                PopPush(1, "Flow Value End"),
                opts().lookahead(),
            )
            .rule(M::Re(r"^[ \t]+"), Attribute, Stay)
            .rule(M::Re(r"[ \t]+#.*"), Comment, PopPush(1, "Flow Value End"))
            .rule(M::Re(FLOW_ERROR), Error, PopPush(1, "Flow Value Start"))
            .rule_with(M::AnyOf(",]}"), Attribute, Pop(1), opts().lookahead())
        })
        .context("Double Quoted", String, |c| {
            c.rule(M::Re(ESCAPE), SpecialChar, Stay)
                .rule(M::Re(BAD_ESCAPE), Error, Stay)
                .rule(M::Char('"'), String, Pop(1))
        })
        .context("Double Quoted Key", Function, |c| {
            double_quoted_key(c, PopPush(1, "Flow Value Colon"))
        })
        .context("Single Quoted Key", Function, |c| {
            single_quoted_key(c, PopPush(1, "Flow Value Colon"))
        })
        .context("Double Quoted Value Key", Function, |c| {
            double_quoted_key(c, PopPush(2, "Flow Value Colon"))
        })
        .context("Single Quoted Value Key", Function, |c| {
            single_quoted_key(c, PopPush(2, "Flow Value Colon"))
        })
        .context("Flow Value Colon", Attribute, |c| {
            c.rule(M::Char(':'), Keyword, PopPush(1, "Flow Value Start"))
                .fallthrough(PopPush(1, "Flow Value"))
                .line_end(PopPush(1, "Flow Value"))
        })
        .context("Single Quoted", String, |c| {
            c.rule(M::Str("''"), SpecialChar, Stay)
                .rule(M::Char('\''), String, Pop(1))
        })
        .build()
}

/// The rest of the line after a block scalar indicator.
#[cold]
fn header_end(c: Ctx) -> Ctx {
    c.rule(M::Re("#.*"), Comment, Stay)
        .rule(M::Re(r"\S+"), Error, Stay)
}

/// The rules of a plain scalar: `: ` is an error, and ` #` starts a
/// comment.
#[cold]
fn plain(c: Ctx) -> Ctx {
    c.rule(M::Re(r"[ \t]+#.*"), Comment, Stay).rule(
        M::Re(r":(?:[ \t]|$)"),
        Error,
        PopPush(1, "After Quoted"),
    )
}

#[cold]
fn quoted(c: Ctx) -> Ctx {
    c.rule(M::Char('"'), String, Push("Double Quoted")).rule(
        M::Char('\''),
        String,
        Push("Single Quoted"),
    )
}

/// The rules of a block node that cannot be a key.
#[cold]
fn value(c: Ctx) -> Ctx {
    let c = c
        .rule(M::Spaces, Attribute, Stay)
        .rule(M::Re("#.*"), Comment, Stay);
    quoted(scalars(c, &BLOCK_SCALARS, PopPush(1, "Plain")))
        .rule(M::Re(PROPERTY), Other, Stay)
        .rule(M::Re(BLOCK_HEADER), Char, PopPush(1, "Block Header"))
        .rule(M::Char('['), Keyword, Push("Flow Sequence Start"))
        .rule(M::Char('{'), Keyword, Push("Flow Mapping Start"))
        .rule(M::AnyOf("]}"), Error, PopPush(1, "Plain"))
        .rule(M::Char('%'), Error, PopPush(1, "Plain"))
        .fallthrough(PopPush(1, "Plain"))
        .line_end(Pop(1))
}

/// The rules at the start of an item of a flow collection: properties, keys,
/// quoted scalars and nested collections.
#[cold]
fn flow_start(c: Ctx) -> Ctx {
    let c = c
        .rule(M::Spaces, Attribute, Stay)
        .rule(M::Re("#.*"), Comment, Stay)
        .rule(M::Str("- "), Error, Stay)
        .rule(M::Str("? "), Keyword, Stay)
        .rule(M::Re(r":(?: |$)"), Keyword, Push("Flow Value"))
        .rule(M::Re(PROPERTY), Other, Stay);
    quoted(quoted_keys(c, "Double Quoted Key", "Single Quoted Key"))
        .rule(M::Char('['), Keyword, Push("Flow Sequence Start"))
        .rule(M::Char('{'), Keyword, Push("Flow Mapping Start"))
        .rule(M::Re(FLOW_KEY), Function, Push("Flow Value Colon"))
        .rule(M::Char(','), Keyword, Stay)
}

/// The rules of a plain scalar in a flow collection. `start` is the state
/// after a nested collection or a comment, where a new item can start.
#[cold]
fn flow_plain(c: Ctx, start: &'static str) -> Ctx {
    c.rule(M::Re(r"^[ \t]+"), Attribute, Stay)
        .rule(M::Re(r"[ \t]+#.*"), Comment, PopPush(1, start))
        .rule(M::Re(FLOW_ERROR), Error, Push("Flow Value Start"))
        .rule(M::Char(','), Keyword, PopPush(1, start))
        .rule_with(
            M::AnyOf("[{"),
            Attribute,
            PopPush(1, start),
            opts().lookahead(),
        )
}

/// A quoted scalar before `:` in a flow collection is a key: the quotes,
/// the text and the spaces after it are a function.
#[cold]
fn quoted_keys(c: Ctx, double: &'static str, single: &'static str) -> Ctx {
    c.rule(
        M::Re(r#""(?=(?:[^"\\]|\\.)*"[ \t]*:)"#),
        Function,
        Push(double),
    )
    .rule(M::Re(r"'(?=(?:[^']|'')*'[ \t]*:)"), Function, Push(single))
}

#[cold]
fn double_quoted_key(c: Ctx, close: Switch) -> Ctx {
    c.rule(M::Re(ESCAPE), SpecialChar, Stay)
        .rule(M::Re(BAD_ESCAPE), Error, Stay)
        .rule(M::Re(r#""[ \t]*"#), Function, close)
}

#[cold]
fn single_quoted_key(c: Ctx, close: Switch) -> Ctx {
    c.rule(M::Str("''"), SpecialChar, Stay)
        .rule(M::Re(r"'[ \t]*"), Function, close)
}

/// The scalars with a type: each pattern ends with the look-ahead of the
/// end of a whole value.
#[cold]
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

/// A key of a block mapping, with the spaces before the colon: a quoted
/// scalar or plain text before `: `.
const KEY: &str = concat!(key!(), r"(?=[ \t]*:(?: |$))[ \t]*");

/// The start of a block collection: a sequence entry, a complex key or a
/// key.
const COLLECTION: &str = concat!("[-?](?: |$)|", key!(), r"(?=[ \t]*:(?: |$))");

/// A key in a flow collection, with the spaces before the colon.
const FLOW_KEY: &str = r#"[^\s\[\]{},"'](?:[^\[\]{},:]|:(?! |$))*?(?=[ \t]*:(?: |$))[ \t]*"#;

/// A colon after plain text in a flow collection.
const FLOW_ERROR: &str = r":(?: (?:[|>][-+0-9]*)?|$)";

/// An anchor, an alias or a tag.
const PROPERTY: &str = r"[&*!](?:[^\s,\[\]{}:]|:(?! |$))*";

/// A block scalar indicator with the spaces after it.
const BLOCK_HEADER: &str = r"[|>][-+0-9]*[ \t]*";

/// An escape sequence of a double-quoted scalar.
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

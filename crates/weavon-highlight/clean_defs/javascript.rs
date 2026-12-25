//! Clean-room JavaScript, from the ECMAScript specification and black-box
//! runs of the oracle. The context names that other definitions include
//! (`Normal`, `FindComments`, `JSBase`, `NoRegExp`, ...) are the interface
//! that the embedded definitions of QML, TypeScript and JavaScript React
//! need. The word lists hold the words that the oracle highlights with each
//! attribute.

use super::{Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

mod keywords;

use keywords::{
    CLASS_BUILTIN, CLASS_DOM, CLASS_NODE, CONSOLE_FUNCTIONS, CONTROLFLOW, DOM_CONSTANT,
    DOM_FUNCTIONS, DOM_VARIABLE, FUNCTION_COMMON, JSON_FUNCTIONS, KEYWORDS, MATH_CONSTANT,
    MATH_FUNCTIONS, MODULE, NODE_VARIABLE, NUMBER_CONSTANT, OBJECT_KEYWORDS, PRIMITIVES,
    PROCESS_FUNCTIONS, PROMISE_FUNCTIONS, RESERVED,
};

/// The extensions of the oracle's `javascript` language.
pub(super) const EXTENSIONS: &[&str] = &["*.cjs", "*.js", "*.julius", "*.kwinscript", "*.mjs"];

#[cold]
pub(crate) fn syntax() -> Syntax {
    let lang = Lang::new(super::JAVASCRIPT)
        .list("class_builtin", CLASS_BUILTIN)
        .list("class_dom", CLASS_DOM)
        .list("class_node", CLASS_NODE)
        .list("console_functions", CONSOLE_FUNCTIONS)
        .list("controlflow", CONTROLFLOW)
        .list("dom_constant", DOM_CONSTANT)
        .list("dom_functions", DOM_FUNCTIONS)
        .list("dom_variable", DOM_VARIABLE)
        .list("function_common", FUNCTION_COMMON)
        .list("json_functions", JSON_FUNCTIONS)
        .list("math_constant", MATH_CONSTANT)
        .list("math_functions", MATH_FUNCTIONS)
        .list("module", MODULE)
        .list("node_variable", NODE_VARIABLE)
        .list("number_constant", NUMBER_CONSTANT)
        .list("object keywords", OBJECT_KEYWORDS)
        .list("primitives", PRIMITIVES)
        .list("process_functions", PROCESS_FUNCTIONS)
        .list("promise_functions", PROMISE_FUNCTIONS)
        .list("keywords", &[KEYWORDS, PRIMITIVES].concat())
        .list("reserved", RESERVED)
        // The oracle gives these member names the tokens of other member
        // names, so no word is known to belong to them.
        .list("dom_property", &[])
        .list("eventhandler_property", &[])
        .list_include("functions", "JavaScript", "function_common")
        .list("process_property", &[])
        .list("variable_property", &[])
        // Only the first line can hold a `#!` line.
        .context("Shebang", Normal, |c| {
            c.rule(M::Re("^#!.*"), Comment, Stay)
                .line_end(Push("Normal"))
                .fallthrough(Push("Normal"))
        })
        // The builtin names and `?` are not in `JSBase`: embedders have
        // their own rules for them.
        .context("Normal", Normal, |c| {
            c.include("FindObjects")
                .include("FindBuiltins")
                .rule(M::Str("?."), Operator, Push("MemberName"))
                .rule(M::Str("??"), Operator, Stay)
                .rule(M::Char('?'), Operator, Push("ConditionalExpression"))
                .include("JSBase")
        })
        // Embedders include `JSBaseSomeSymboles` before their own rules for
        // names, `{` and `:`, and `JSBase` after them.
        .context("JSBase", Normal, |c| {
            c.include("JSBaseSomeSymboles")
                .include("FindKeywords")
                .include("FindObjectMembersAndFunctions")
                .rule(M::Kw("math_constant"), Constant, Push("NoRegExp"))
                .rule(M::Kw("number_constant"), Constant, Push("NoRegExp"))
                .rule(M::Kw("dom_constant"), Constant, Push("NoRegExp"))
                .rule(M::Re(IDENT), Normal, Push("NoRegExp"))
                .rule(M::Char('{'), Normal, Push("Object"))
                .include("FindSomeSymbols")
        })
        .context("JSBaseSomeSymboles", Normal, |c| {
            c.include("FindComments")
                .include("FindStrings")
                .include("FindNumbers")
                .include("FindMembers")
                .rule(M::AnyOf(")]"), Normal, Push("NoRegExp"))
                .rule(M::Str("=>"), Keyword, Stay)
                .rule(M::Str("/>"), Operator, Push("NoRegExp"))
                .rule(
                    M::Char('/'),
                    SpecialString,
                    Push("Regular Expression Start"),
                )
        })
        .context("FindSomeSymbols", Normal, |c| {
            c.rule(M::Str("=>"), Keyword, Stay)
                .rule(M::Str("</"), Operator, Stay)
                .rule(M::AnyOf("!%&*+,-:;<=>?^|~"), Operator, Stay)
        })
        .context("FindPrivateOperator", Normal, |c| {
            c.rule(M::Char('#'), Normal, Stay)
        });
    let lang = comment_string_regex_contexts(lang);
    let lang = number_and_keyword_contexts(lang);
    object_member_contexts(lang).build()
}

fn comment_string_regex_contexts(lang: Lang) -> Lang {
    lang.context("FindComments", Normal, |c| {
        c.include("##Doxygen")
            .rule(M::Char2('/', '/'), Comment, Push("Comment"))
            .rule(M::Char2('/', '*'), Comment, Push("Multi/inline Comment"))
    })
    .context("Comment", Comment, |c| {
        c.rule(M::Spaces, Comment, Stay)
            .include("##Comments")
            .rule(M::Ident, Comment, Stay)
            .line_end(Pop(1))
    })
    .context("Multi/inline Comment", Comment, |c| {
        c.rule(M::Spaces, Comment, Stay)
            .rule(M::Char2('*', '/'), Comment, Pop(1))
            .include("##Comments")
            .rule(M::Ident, Comment, Stay)
    })
    .context("FindStrings", Normal, |c| {
        c.rule(M::Char('"'), String, Push("String"))
            .rule(M::Char('\''), String, Push("String SQ"))
            .rule(M::Char('`'), VerbatimString, Push("Template"))
    })
    .context("String", String, |c| {
        c.include("Escape")
            .rule(M::Char('"'), String, Pop(1))
            .line_end(Pop(1))
    })
    .context("String SQ", String, |c| {
        c.include("Escape")
            .rule(M::Char('\''), String, Pop(1))
            .line_end(Pop(1))
    })
    .context("Template", VerbatimString, |c| {
        c.include("Escape")
            .rule(M::Str("${"), SpecialChar, Push("Substitution"))
            .rule(M::Char('`'), VerbatimString, Pop(1))
    })
    .context("Substitution", Normal, |c| {
        c.rule(M::Char('}'), SpecialChar, Pop(1)).include("Normal")
    })
    .context("Escape", Normal, |c| {
        c.rule(M::Re(r"\\u\{[0-9a-fA-F]+\}"), SpecialChar, Stay)
            .rule(M::Re(r"\\u[0-9a-fA-F]{4}"), SpecialChar, Stay)
            .rule(M::Re(r"\\x[0-9a-fA-F]{2}"), SpecialChar, Stay)
            .rule(M::Re(r"\\[ux]"), Error, Stay)
            .rule(M::Re(r"\\."), SpecialChar, Stay)
            .rule(M::LineContinue('\\'), SpecialChar, Stay)
    })
    // Embedders push it at the end of a string, above the string
    // context: it leaves both, and a `/` there starts a regular
    // expression.
    .context("RegExpAfterString", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(
                M::Re("/(?![/*])"),
                SpecialString,
                PopPush(2, "Regular Expression Start"),
            )
            .fallthrough(Pop(2))
            .line_end(Pop(2))
    })
    // A regular expression that is empty at the end of its first line
    // ends there.
    .context("Regular Expression Start", SpecialString, |c| {
        c.fallthrough(PopPush(1, "Regular Expression"))
            .line_end(Pop(1))
    })
    .context("Regular Expression", SpecialString, |c| {
        c.rule(M::Re(r"/\w*"), SpecialString, Pop(1))
            .rule(M::Re(r"\\."), SpecialChar, Stay)
            .rule(
                M::Char('['),
                SpecialChar,
                Push("Regular Expression Character Class"),
            )
            .rule(M::Re(r"\(\??"), SpecialChar, Stay)
            .rule(M::Re(r"[*+?]\??"), SpecialChar, Stay)
            .rule(M::Re(r"\{[0-9]+(?:,[0-9]*)?\}"), SpecialChar, Stay)
            .rule(M::AnyOf(")|^"), SpecialChar, Stay)
            .rule(M::Re(r"\$(?!\{)"), SpecialChar, Stay)
    })
    .context("Regular Expression Character Class", SpecialChar, |c| {
        c.rule(M::Re(r"\\."), SpecialChar, Stay)
            .rule(M::Char(']'), SpecialChar, Pop(1))
    })
    .context("NoRegExp", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(M::Re("/(?![/*])"), Operator, Pop(1))
            .fallthrough(Pop(1))
    })
}

fn number_and_keyword_contexts(lang: Lang) -> Lang {
    lang.context("FindNumbers", Normal, |c| {
        c.rule(
            M::Re("0[xX][0-9a-fA-F](?:_?[0-9a-fA-F])*"),
            BaseN,
            Push("NumericSufix"),
        )
        .rule(M::Re("0[bB][01](?:_?[01])*"), BaseN, Push("NumericSufix"))
        .rule(M::Re("0[oO][0-7](?:_?[0-7])*"), BaseN, Push("NumericSufix"))
        .rule(
            M::Re("0(?=[0-7]*[1-7])[0-7]+(?![0-9])"),
            BaseN,
            Push("NumericSufix"),
        )
        .rule(M::Re("0[0-9]+"), DecVal, Push("NumericSufix"))
        .rule(M::Re(FLOAT), Float, Push("NumberEnd"))
        .rule(M::Re("[1-9](?:_?[0-9])*"), DecVal, Push("NumericSufix"))
        .rule(M::Char('0'), DecVal, Push("NumericSufix"))
    })
    // After a number the line can continue with a division, but a
    // `/` at the start of the next line starts a regular expression.
    .context("NumericSufix", Normal, |c| {
        c.rule(M::Char('n'), Normal, PopPush(1, "NoRegExp"))
            .include("NumericSufixError")
            .fallthrough(PopPush(1, "NoRegExp"))
            .line_end(Pop(1))
    })
    .context("NumberEnd", Normal, |c| {
        c.fallthrough(PopPush(1, "NoRegExp")).line_end(Pop(1))
    })
    .context("NumericSufixError", Normal, |c| {
        c.rule(M::Re(r"[\w$]+"), Error, Pop(1))
    })
    .context("FindKeywords", Normal, |c| {
        c.rule(M::Re(r"default(?=\s*:)"), ControlFlow, Stay)
            .rule(
                M::Re(FUNCTION_DEFINITION),
                Keyword,
                Push("Function Definition"),
            )
            .rule(M::Kw("controlflow"), ControlFlow, Stay)
            .rule(M::Kw("module"), Import, Stay)
            .rule(M::Kw("primitives"), Keyword, Push("NoRegExp"))
            .rule(M::Kw("keywords"), Keyword, Stay)
            .rule(M::Kw("reserved"), Keyword, Stay)
    })
    .context("Function Definition", Function, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(M::Re(IDENT), Function, Pop(1))
    })
    .context("FindBuiltins", Normal, |c| {
        c.rule(M::Kw("class_builtin"), BuiltIn, Push("NoRegExp"))
            .rule(M::Kw("class_dom"), BuiltIn, Push("NoRegExp"))
            .rule(M::Kw("class_node"), BuiltIn, Push("NoRegExp"))
            .rule(M::Kw("dom_variable"), BuiltIn, Push("NoRegExp"))
            .rule(M::Kw("node_variable"), BuiltIn, Push("NoRegExp"))
    })
}

fn object_member_contexts(lang: Lang) -> Lang {
    lang.context("FindObjectMembersAndFunctions", Normal, |c| {
        c.rule(M::Re(GLOBAL_CALL), Preprocessor, Stay)
            .rule(M::Re(CALL), Function, Stay)
    })
    .context("FindMembers", Normal, |c| {
        c.rule(M::Str("?."), Operator, Push("MemberName"))
            .rule(M::Str("..."), Operator, Stay)
            .rule(M::Char('.'), Operator, Push("MemberName"))
    })
    .context("MemberName", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .include("FindPrivateOperator")
            .rule(M::Kw("dom_constant"), Constant, PopPush(1, "NoRegExp"))
            .rule(M::Re(CALL), Function, Pop(1))
            .rule(M::Re(IDENT), Attribute, PopPush(1, "NoRegExp"))
            .fallthrough(Pop(1))
    })
    // `Math.`, `Number.`, `JSON.`, `console.`, `Promise.` and `process.`
    // have their own member names; the DOM objects keep theirs along a
    // member chain.
    .context("FindObjects", Normal, |c| {
        c.rule(M::Re(r"Math(?=\s*\.)"), BuiltIn, Push("MathObject"))
            .rule(M::Re(r"Number(?=\s*\.)"), BuiltIn, Push("NumberObject"))
            .rule(M::Re(r"JSON(?=\s*\.)"), BuiltIn, Push("JsonObject"))
            .rule(M::Re(r"console(?=\s*\.)"), BuiltIn, Push("ConsoleObject"))
            .rule(M::Re(r"Promise(?=\s*\.)"), BuiltIn, Push("PromiseObject"))
            .rule(M::Re(r"process(?=\s*\.)"), BuiltIn, Push("ProcessObject"))
            .rule(M::Re(DOM_OBJECT), BuiltIn, Push("DomObject"))
    })
    // The `.` after `Math`: it replaces the context that includes it.
    .context("FindMemberObjectMath", Normal, |c| {
        c.rule(M::Char('.'), Operator, PopPush(1, "MathMember"))
    })
    .context("MathObject", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .include("FindMemberObjectMath")
            .fallthrough(Pop(1))
    })
    .context("NumberObject", Normal, |c| object_dot(c, "NumberMember"))
    .context("JsonObject", Normal, |c| object_dot(c, "JsonMember"))
    .context("ConsoleObject", Normal, |c| object_dot(c, "ConsoleMember"))
    .context("PromiseObject", Normal, |c| object_dot(c, "PromiseMember"))
    .context("ProcessObject", Normal, |c| object_dot(c, "ProcessMember"))
    .context("PromiseMember", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(M::Kw("promise_functions"), Function, Pop(1))
            .include("MemberName")
    })
    .context("ProcessMember", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(M::Kw("process_functions"), Function, Pop(1))
            .include("MemberName")
    })
    .context("MathMember", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(M::Kw("math_functions"), Function, Pop(1))
            .rule(M::Kw("math_constant"), Constant, PopPush(1, "NoRegExp"))
            .include("MemberName")
    })
    .context("NumberMember", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(M::Kw("number_constant"), Constant, PopPush(1, "NoRegExp"))
            .include("MemberName")
    })
    .context("JsonMember", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(M::Kw("json_functions"), Function, Pop(1))
            .include("MemberName")
    })
    .context("ConsoleMember", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(M::Kw("console_functions"), Function, Pop(1))
            .include("MemberName")
    })
    .context("DomObject", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .rule(M::Char('.'), Operator, PopPush(1, "DomMember"))
            .fallthrough(PopPush(1, "NoRegExp"))
    })
    .context("DomMember", Normal, |c| {
        c.rule(M::Spaces, Normal, Stay)
            .include("FindPrivateOperator")
            .rule(M::Kw("dom_functions"), Function, PopPush(1, "DomObject"))
            .rule(M::Kw("dom_constant"), Constant, PopPush(1, "DomObject"))
            .rule(M::Re(CALL), Function, PopPush(1, "DomObject"))
            .rule(M::Re(IDENT), Attribute, PopPush(1, "DomObject"))
            .fallthrough(Pop(1))
    })
    .context("Object", Normal, |c| {
        c.rule(M::Char('}'), Normal, Pop(1))
            .rule(M::Re(r"default(?=\s*:)"), ControlFlow, Stay)
            .rule(M::Kw("object keywords"), Keyword, Stay)
            .rule(M::Re(MEMBER), DataType, Stay)
            .rule_with(
                M::Re(r"\?[.?]"),
                Normal,
                Push("Optional Value"),
                opts().lookahead(),
            )
            .include("Normal")
    })
    // After `?.` or `??`, the word before the next `:` on the line is not a
    // member name.
    .context("Optional Value", Normal, |c| {
        c.rule_with(M::AnyOf(":}"), Normal, Pop(1), opts().lookahead())
            .rule(M::Char('{'), Normal, PopPush(1, "Object"))
            .rule(M::Str("?."), Operator, Push("MemberName"))
            .rule(M::Str("??"), Operator, Stay)
            .rule(M::Char('?'), Operator, PopPush(1, "ConditionalExpression"))
            .include("Normal")
            .line_end(Pop(1))
    })
    // The `:` ends the expression, and the includer then handles it:
    // JavaScript React starts an element after `: `.
    .context("ConditionalExpression", Normal, |c| {
        c.rule_with(M::Char(':'), Operator, Pop(1), opts().lookahead())
            .include("Normal")
    })
}

fn object_dot(c: super::Ctx, member: &'static str) -> super::Ctx {
    c.rule(M::Spaces, Normal, Stay)
        .rule(M::Char('.'), Operator, PopPush(1, member))
        .fallthrough(Pop(1))
}

/// An identifier: ASCII letters, `_`, `$` and each character above ASCII.
const IDENT: &str = r"[a-zA-Z_$\x{80}-\x{10FFFF}][\w$\x{80}-\x{10FFFF}]*";

const FUNCTION_DEFINITION: &str =
    r"\bfunction(?=\s+[a-zA-Z_$\x{80}-\x{10FFFF}][\w$\x{80}-\x{10FFFF}]*\s*\()";

/// An identifier before a call or a tagged template.
const CALL: &str = r"[a-zA-Z_$\x{80}-\x{10FFFF}][\w$\x{80}-\x{10FFFF}]*(?=\s*[(`])";

/// An identifier before `:` in an object literal or a block.
const MEMBER: &str = r"[a-zA-Z_$\x{80}-\x{10FFFF}][\w$\x{80}-\x{10FFFF}]*(?=\s*:)";

const DOM_OBJECT: &str = r"(?:document|event|navigator|performance|screen|window)(?=\s*\.)";

const GLOBAL_CALL: &str = concat!(
    r"(?:clearInterval|clearTimeout|decodeURI|decodeURIComponent|encodeURI",
    r"|encodeURIComponent|escape|eval|isFinite|isNaN|parseFloat|parseInt|require",
    r"|setInterval|setTimeout|unescape|uneval)(?=\s*\()"
);

/// A decimal number with a fraction or an exponent, also `.5` after a word
/// character. `_` can separate two digits.
const FLOAT: &str = concat!(
    r"\b(?:[0-9](?:_?[0-9])*(?:\.(?:[0-9](?:_?[0-9])*)?(?:[eE][+-]?[0-9](?:_?[0-9])*)?",
    r"|[eE][+-]?[0-9](?:_?[0-9])*)",
    r"|\.[0-9](?:_?[0-9])*(?:[eE][+-]?[0-9](?:_?[0-9])*)?)"
);

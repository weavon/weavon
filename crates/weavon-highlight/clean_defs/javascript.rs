//! Clean-room JavaScript, from the ECMAScript specification and black-box
//! runs of the oracle. The context names that other definitions include
//! (`Normal`, `FindComments`, `JSBase`, `NoRegExp`, ...) are the interface
//! that the embedded definitions of QML, TypeScript and JavaScript React
//! need. The word lists hold the words that the oracle highlights with each
//! attribute.

use super::{Lang, M, Switch::*};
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

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::JAVASCRIPT)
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
        .list("keywords", &[KEYWORDS, PRIMITIVES].join(" "))
        .list("reserved", RESERVED)
        // The oracle gives these member names the tokens of other member
        // names, so no word is known to belong to them.
        .list("dom_property", "")
        .list("eventhandler_property", "")
        .list_include("functions", "JavaScript", "function_common")
        .list("process_property", "")
        .list("variable_property", "");
        // Only the first line can hold a `#!` line.
        "Shebang", Normal { Re("^#!.*") => Comment; leave Push("Normal"); }
        // The builtin names and `?` are not in `JSBase`: embedders have
        // their own rules for them.
        "Normal", Normal {
            include "FindObjects";
            include "FindBuiltins";
            Str("?.") => Operator, Push("MemberName");
            Str("??") => Operator;
            Char('?') => Operator, Push("ConditionalExpression");
            include "JSBase";
        }
        // Embedders include `JSBaseSomeSymboles` before their own rules for
        // names, `{` and `:`, and `JSBase` after them.
        "JSBase", Normal {
            include "JSBaseSomeSymboles";
            include "FindKeywords";
            include "FindObjectMembersAndFunctions";
            Kw("math_constant") => Constant, Push("NoRegExp");
            Kw("number_constant") => Constant, Push("NoRegExp");
            Kw("dom_constant") => Constant, Push("NoRegExp");
            Re(IDENT) => Normal, Push("NoRegExp");
            Char('{') => Normal, Push("Object");
            include "FindSomeSymbols";
        }
        "JSBaseSomeSymboles", Normal {
            include "FindComments";
            include "FindStrings";
            include "FindNumbers";
            include "FindMembers";
            AnyOf(")]") => Normal, Push("NoRegExp");
            Str("=>") => Keyword;
            Str("/>") => Operator, Push("NoRegExp");
            Char('/') => SpecialString, Push("Regular Expression Start");
        }
        "FindSomeSymbols", Normal {
            Str("=>") => Keyword;
            Str("</") => Operator;
            AnyOf("!%&*+,-:;<=>?^|~") => Operator;
        }
        "FindPrivateOperator", Normal { Char('#') => Normal; }
    };
    let lang = comment_string_regex_contexts(lang);
    let lang = number_and_keyword_contexts(lang);
    object_member_contexts(lang).build()
}

fn comment_string_regex_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "FindComments", Normal {
            include "##Doxygen";
            Char2('/', '/') => Comment, Push("Comment");
            Char2('/', '*') => Comment, Push("Multi/inline Comment");
        }
        "Comment", Comment {
            Spaces => Comment;
            include "##Comments";
            Ident => Comment;
            end Pop(1);
        }
        "Multi/inline Comment", Comment {
            Spaces => Comment;
            Char2('*', '/') => Comment, Pop(1);
            include "##Comments";
            Ident => Comment;
        }
        "FindStrings", Normal {
            Char('"') => String, Push("String");
            Char('\'') => String, Push("String SQ");
            Char('`') => VerbatimString, Push("Template");
        }
        "String", String { include "Escape"; Char('"') => String, Pop(1); end Pop(1); }
        "String SQ", String { include "Escape"; Char('\'') => String, Pop(1); end Pop(1); }
        "Template", VerbatimString {
            include "Escape";
            Str("${") => SpecialChar, Push("Substitution");
            Char('`') => VerbatimString, Pop(1);
        }
        "Substitution", Normal { Char('}') => SpecialChar, Pop(1); include "Normal"; }
        "Escape", Normal {
            Re(r"\\u\{[0-9a-fA-F]+\}") => SpecialChar;
            Re(r"\\u[0-9a-fA-F]{4}") => SpecialChar;
            Re(r"\\x[0-9a-fA-F]{2}") => SpecialChar;
            Re(r"\\[ux]") => Error;
            Re(r"\\.") => SpecialChar;
            LineContinue('\\') => SpecialChar;
        }
        // Embedders push it at the end of a string, above the string
        // context: it leaves both, and a `/` there starts a regular
        // expression.
        "RegExpAfterString", Normal {
            Spaces => Normal;
            Re("/(?![/*])") => SpecialString, PopPush(2, "Regular Expression Start");
            leave Pop(2);
        }
        // A regular expression that is empty at the end of its first line
        // ends there.
        "Regular Expression Start", SpecialString {
            otherwise PopPush(1, "Regular Expression");
            end Pop(1);
        }
        "Regular Expression", SpecialString {
            Re(r"/\w*") => SpecialString, Pop(1);
            Re(r"\\.") => SpecialChar;
            Char('[') => SpecialChar, Push("Regular Expression Character Class");
            Re(r"\(\??") => SpecialChar;
            Re(r"[*+?]\??") => SpecialChar;
            Re(r"\{[0-9]+(?:,[0-9]*)?\}") => SpecialChar;
            AnyOf(")|^") => SpecialChar;
            Re(r"\$(?!\{)") => SpecialChar;
        }
        "Regular Expression Character Class", SpecialChar {
            Re(r"\\.") => SpecialChar;
            Char(']') => SpecialChar, Pop(1);
        }
        "NoRegExp", Normal {
            Spaces => Normal;
            Re("/(?![/*])") => Operator, Pop(1);
            otherwise Pop(1);
        }
    }
}

fn number_and_keyword_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "FindNumbers", Normal {
            Re("0[xX][0-9a-fA-F](?:_?[0-9a-fA-F])*") => BaseN, Push("NumericSufix");
            Re("0[bB][01](?:_?[01])*") => BaseN, Push("NumericSufix");
            Re("0[oO][0-7](?:_?[0-7])*") => BaseN, Push("NumericSufix");
            Re("0(?=[0-7]*[1-7])[0-7]+(?![0-9])") => BaseN, Push("NumericSufix");
            Re("0[0-9]+") => DecVal, Push("NumericSufix");
            Re(FLOAT) => Float, Push("NumberEnd");
            Re("[1-9](?:_?[0-9])*") => DecVal, Push("NumericSufix");
            Char('0') => DecVal, Push("NumericSufix");
        }
        // After a number the line can continue with a division, but a
        // `/` at the start of the next line starts a regular expression.
        "NumericSufix", Normal {
            Char('n') => Normal, PopPush(1, "NoRegExp");
            include "NumericSufixError";
            otherwise PopPush(1, "NoRegExp");
            end Pop(1);
        }
        "NumberEnd", Normal { otherwise PopPush(1, "NoRegExp"); end Pop(1); }
        "NumericSufixError", Normal { Re(r"[\w$]+") => Error, Pop(1); }
        "FindKeywords", Normal {
            Re(r"default(?=\s*:)") => ControlFlow;
            Re(FUNCTION_DEFINITION) => Keyword, Push("Function Definition");
            words "controlflow" ControlFlow, "module" Import;
            Kw("primitives") => Keyword, Push("NoRegExp");
            words "keywords" Keyword, "reserved" Keyword;
        }
        "Function Definition", Function { Spaces => Normal; Re(IDENT) => Function, Pop(1); }
        "FindBuiltins", Normal {
            Kw("class_builtin") => BuiltIn, Push("NoRegExp");
            Kw("class_dom") => BuiltIn, Push("NoRegExp");
            Kw("class_node") => BuiltIn, Push("NoRegExp");
            Kw("dom_variable") => BuiltIn, Push("NoRegExp");
            Kw("node_variable") => BuiltIn, Push("NoRegExp");
        }
    }
}

fn object_member_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "FindObjectMembersAndFunctions", Normal {
            Re(GLOBAL_CALL) => Preprocessor;
            Re(CALL) => Function;
        }
        "FindMembers", Normal {
            Str("?.") => Operator, Push("MemberName");
            Str("...") => Operator;
            Char('.') => Operator, Push("MemberName");
        }
        "MemberName", Normal {
            Spaces => Normal;
            include "FindPrivateOperator";
            Kw("dom_constant") => Constant, PopPush(1, "NoRegExp");
            Re(CALL) => Function, Pop(1);
            Re(IDENT) => Attribute, PopPush(1, "NoRegExp");
            otherwise Pop(1);
        }
        // `Math.`, `Number.`, `JSON.`, `console.`, `Promise.` and `process.`
        // have their own member names; the DOM objects keep theirs along a
        // member chain.
        "FindObjects", Normal {
            Re(r"Math(?=\s*\.)") => BuiltIn, Push("MathObject");
            Re(r"Number(?=\s*\.)") => BuiltIn, Push("NumberObject");
            Re(r"JSON(?=\s*\.)") => BuiltIn, Push("JsonObject");
            Re(r"console(?=\s*\.)") => BuiltIn, Push("ConsoleObject");
            Re(r"Promise(?=\s*\.)") => BuiltIn, Push("PromiseObject");
            Re(r"process(?=\s*\.)") => BuiltIn, Push("ProcessObject");
            Re(DOM_OBJECT) => BuiltIn, Push("DomObject");
        }
        // The `.` after `Math`: it replaces the context that includes it.
        "FindMemberObjectMath", Normal { Char('.') => Operator, PopPush(1, "MathMember"); }
        "MathObject", Normal { Spaces => Normal; include "FindMemberObjectMath"; otherwise Pop(1); }
        "NumberObject", Normal { use object_dot("NumberMember"); }
        "JsonObject", Normal { use object_dot("JsonMember"); }
        "ConsoleObject", Normal { use object_dot("ConsoleMember"); }
        "PromiseObject", Normal { use object_dot("PromiseMember"); }
        "ProcessObject", Normal { use object_dot("ProcessMember"); }
        "PromiseMember", Normal {
            Spaces => Normal;
            Kw("promise_functions") => Function, Pop(1);
            include "MemberName";
        }
        "ProcessMember", Normal {
            Spaces => Normal;
            Kw("process_functions") => Function, Pop(1);
            include "MemberName";
        }
        "MathMember", Normal {
            Spaces => Normal;
            Kw("math_functions") => Function, Pop(1);
            Kw("math_constant") => Constant, PopPush(1, "NoRegExp");
            include "MemberName";
        }
        "NumberMember", Normal {
            Spaces => Normal;
            Kw("number_constant") => Constant, PopPush(1, "NoRegExp");
            include "MemberName";
        }
        "JsonMember", Normal {
            Spaces => Normal;
            Kw("json_functions") => Function, Pop(1);
            include "MemberName";
        }
        "ConsoleMember", Normal {
            Spaces => Normal;
            Kw("console_functions") => Function, Pop(1);
            include "MemberName";
        }
        "DomObject", Normal {
            Spaces => Normal;
            Char('.') => Operator, PopPush(1, "DomMember");
            otherwise PopPush(1, "NoRegExp");
        }
        "DomMember", Normal {
            Spaces => Normal;
            include "FindPrivateOperator";
            Kw("dom_functions") => Function, PopPush(1, "DomObject");
            Kw("dom_constant") => Constant, PopPush(1, "DomObject");
            Re(CALL) => Function, PopPush(1, "DomObject");
            Re(IDENT) => Attribute, PopPush(1, "DomObject");
            otherwise Pop(1);
        }
        "Object", Normal {
            Char('}') => Normal, Pop(1);
            Re(r"default(?=\s*:)") => ControlFlow;
            words "object keywords" Keyword;
            Re(MEMBER) => DataType;
            Re(r"\?[.?]") => Normal, Push("Optional Value"), lookahead;
            include "Normal";
        }
        // After `?.` or `??`, the word before the next `:` on the line is not a
        // member name.
        "Optional Value", Normal {
            AnyOf(":}") => Normal, Pop(1), lookahead;
            Char('{') => Normal, PopPush(1, "Object");
            Str("?.") => Operator, Push("MemberName");
            Str("??") => Operator;
            Char('?') => Operator, PopPush(1, "ConditionalExpression");
            include "Normal";
            end Pop(1);
        }
        // The `:` ends the expression, and the includer then handles it:
        // JavaScript React starts an element after `: `.
        "ConditionalExpression", Normal {
            Char(':') => Operator, Pop(1), lookahead;
            include "Normal";
        }
    }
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

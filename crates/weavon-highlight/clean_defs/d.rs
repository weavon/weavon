//! Clean-room D syntax.

use super::{Lang, M, Switch::*, c, common::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::D)
        .list("attributes", ATTRIBUTES)
        .list("builtins", "dstring ptrdiff_t size_t string wstring")
        .list("types", TYPES)
        .list("modifiers", MODIFIERS)
        .list("keywords", KEYWORDS)
        .list("other words", "__FILE__ __LINE__ macro pragma template")
        .list("declarations", "alias class enum interface struct typedef union")
        .list("scope values", "exit failure success");
        "Normal", Normal { include "Code"; }
        "Code", Normal {
            Str("/**/") => Comment;
            Str("///") => Comment, Push("Line Documentation");
            Str("/**") => Comment, Push("Block Documentation");
            Str("/++") => Comment, Push("Nested Documentation");
            Str("/+") => Comment, Push("Nested Comment");
            use slash_comments;
            Re(r"(?:module|import)\b") => Preprocessor, Push("Import");
            Re(r"scope(?=\s*\()") => Keyword, Push("Scope Guard");
            Word("extern") => Information, Push("Condition");
            Word("version") => DecVal, Push("Version");
            use word_list_rules(&[("attributes", Attribute), ("builtins", BuiltIn), ("types", DataType), ("modifiers", Function), ("keywords", Keyword), ("other words", Other), ("declarations", Warning)]);
            Str("q{") => Keyword, Push("Token String");
            Str("q\"(") => Keyword, Push("Quoted Parentheses");
            Str("q\"[") => Keyword, Push("Quoted Brackets");
            Str("q\"<") => Keyword, Push("Quoted Angles");
            Str("q\"{") => Keyword, Push("Quoted Braces");
            Re(r#"q"([A-Za-z_]\w*)$"#) => Keyword, Push("Identifier Delimiter");
            Re(r#"q"([^\w\s])"#) => Keyword, Push("Character Delimiter");
            Str("r\"") => VerbatimString, Push("Raw String");
            Str("x\"") => SpecialString, Push("Hex String");
            Char('"') => String, Push("String");
            Char('\'') => Char, Push("Char");
            Char('\x60') => SpecialString, Push("Backtick String");
            Re(r"0[xX][0-9A-Fa-f_]+(?:\.[0-9A-Fa-f_]*)?[pP][+-]?[0-9_]+[fFL]?i?") => Float;
            Re(r"(?:[0-9][0-9_]*\.(?!\.)[0-9_]*|\.[0-9][0-9_]*)(?:[eE][+-]?[0-9_]+)?[fFL]?i?") => Float;
            Re(r"[0-9][0-9_]*(?:[eE][+-]?[0-9_]+[fFL]?i?|[fF]i?|L?i)") => Float;
            Re(r"(?:0[xX][0-9A-Fa-f_]+|0[bB][01_]+|0[0-7_]+)[uUL]{0,2}") => BaseN;
            Re(r"[0-9][0-9_]*[uUL]{0,2}") => DecVal;
            Str("..") => Normal;
            Re(r"@?[A-Za-z_]\w*") => Normal;
            AnyOf("!%&()*+,-/:;<=>?[]^{|}~") => Operator;
        }
        "Import", Import { Char(';') => Operator, Pop(1); use slash_comments; }
        "Line Documentation", Documentation { end Pop(1); }
        "Block Documentation", Documentation { Str("*/") => Comment, Pop(1); }
        "Nested Documentation", Documentation {
            Str("+/") => Comment, Pop(1);
            Str("/+") => Comment, Push("Nested Comment");
        }
        "Condition", Normal {
            Spaces => Normal;
            Char('(') => Normal, PopPush(1, "Condition Value");
            leave Pop(1);
        }
        "Version", Normal {
            Spaces => Normal;
            Char('(') => Normal, PopPush(1, "Condition Value");
            Char('=') => Normal, PopPush(1, "Version Assignment");
            leave Pop(1);
        }
        "Version Assignment", Normal { Char(';') => Normal, Pop(1); end Pop(1); }
        "Condition Value", Normal { Char(')') => Normal, Pop(1); end Pop(1); }
        "Scope Guard", Normal {
            Spaces => Normal;
            Char('(') => Normal, PopPush(1, "Scope Value");
            leave Pop(1);
        }
        "Scope Value", Normal {
            words "scope values" Attribute;
            Char(')') => Normal, Pop(1);
            end Pop(1);
        }
        "String", String { Re(c::ESCAPE) => SpecialChar; Re(r#""[cwd]?"#) => String, Pop(1); }
        "Hex String", SpecialString {
            Char('"') => SpecialString, Pop(1);
            Re(r"[^\s0-9a-fA-F]") => Error;
        }
        "Token String", Normal {
            Char('}') => Keyword, Pop(1);
            Char('{') => Operator, Push("Token Braces");
            include "Code";
        }
        "Token Braces", Normal {
            Char('}') => Operator, Pop(1);
            Char('{') => Operator, Push("Token Braces");
            include "Code";
        }
        "Identifier Delimiter", VerbatimString {
            dynamic;
            Str("%1\"") => Keyword, Pop(1), dynamic.column(0);
        }
        "Character Delimiter", VerbatimString { dynamic; Str("%1\"") => Keyword, Pop(1), dynamic; }
    };
    let mut lang = lang;
    for (outer, inner, open, close, end) in [
        ("Quoted Parentheses", "Nested Parentheses", '(', ')', ")\""),
        ("Quoted Brackets", "Nested Brackets", '[', ']', "]\""),
        ("Quoted Angles", "Nested Angles", '<', '>', ">\""),
        ("Quoted Braces", "Nested Braces", '{', '}', "}\""),
    ] {
        lang = contexts! { lang;
            outer, VerbatimString {
                Str(end) => Keyword, Pop(1);
                Char(open) => VerbatimString, Push(inner);
            }
            inner, VerbatimString {
                Char(close) => VerbatimString, Pop(1);
                Char(open) => VerbatimString, Push(inner);
            }
        };
    }
    let lang = quoted(lang, "Char", '\'', Char, Some((c::ESCAPE, SpecialChar)));
    let lang = quoted_multiline(lang, "Raw String", '"', VerbatimString, None);
    let lang = quoted_multiline(lang, "Backtick String", '\x60', SpecialString, None);
    nested_comment(slash_comment_contexts(lang), "Nested Comment", "/+", "+/").build()
}

const ATTRIBUTES: &str = "
    assert cast delegate delete false function in is new null super this true typeid
";
const TYPES: &str = "
    bool byte cdouble cent cfloat char creal dchar double float int long real short typeof ubyte
    ucent uint ulong ushort void wchar
";
const MODIFIERS: &str = "
    abstract align auto const debug deprecated export final immutable inout invariant lazy nothrow
    out override package private protected public pure ref scope shared static unittest
";
const KEYWORDS: &str = "
    asm body break case catch continue default do else finally for foreach foreach_reverse goto if
    mixin return switch synchronized throw try while with
";

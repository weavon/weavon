//! Clean-room Kotlin syntax.

use super::{Ctx, Lang, M, Switch::*, common::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::KOTLIN)
        .list("keywords", KEYWORDS)
        .list("types", "Boolean Byte Char Double Float Int Long Nothing Short String Unit")
        .list("control flow", "break catch continue do else finally for if try when while");
        "Normal", Normal {
            Re(r"(?:import|package)\b") => Keyword, Push("Import");
            Word("fun") => Keyword, Push("Function");
            Re(r"(?:class|interface|object)\b") => Keyword, Push("Class Name");
            include "Expression";
        }
        "Expression", Normal {
            Str("/**/") => Comment;
            Str("/*") => Comment, Push("Block Comment");
            Str("//") => Comment, Push("Line Comment");
            Re(r"(?:val|var)\b") => Keyword, Push("Variable");
            use word_list_rules(&[("keywords", Keyword), ("types", Keyword), ("control flow", ControlFlow)]);
            Re(r"@(?:[A-Za-z_]\w*)?") => Attribute, Push("Annotation");
            Str("\"\"\"") => String, Push("Raw String");
            Char('"') => String, Push("String");
            Re(r"'(?:[^'\\]|\\(?:u[0-9A-Fa-f]{4}|[btnr'\x22\\\$]))'") => Char;
            Char('\'') => Error;
            Re(r"`[^`]+`") => Normal;
            include "Numbers";
            Ident => Normal;
            AnyOf(super::c::OPERATORS) => Operator;
        }
        "Numbers", Normal {
            Re(r"0[xX][0-9A-Fa-f_]+(?:\.[0-9A-Fa-f_]*)?[pP][+-]?[0-9_]+[fF]?\b") => Float;
            Re(r"(?:0[xX][0-9A-Fa-f_]+|0[bB][01_]+)[lL]?\b") => BaseN;
            Re(r"[0-9][0-9_]*\.\.[0-9][0-9_]*") => Float;
            Re(r"(?:[0-9][0-9_]*\.[0-9_]*|\.[0-9][0-9_]*)(?:[eE][+-]?[0-9_]+)?[fF]?") => Float;
            Re(r"[0-9][0-9_]*(?:[eE][+-]?[0-9_]+[fF]?|[fF])\b") => Float;
            Re(r"[0-9][0-9_]*[lLuU]?\b") => DecVal;
            Re(r"[0-9][0-9_]*") => Error;
        }
        "Import", Normal {
            Word("as") => Keyword, Push("Import Alias");
            Ident => Import;
            AnyOf(".*") => Operator;
            Char(';') => Operator, Pop(1);
            Str("//") => Comment, Push("Line Comment");
            end Pop(1);
        }
        "Import Alias", Normal { Spaces => Normal; Ident => DataType, Pop(2); leave Pop(2); }
        "Annotation", Normal {
            Char(':') => Operator, PopPush(1, "Annotation Target");
            leave Pop(1);
        }
        "Annotation Target", Normal { Ident => Attribute, Pop(1); leave Pop(1); }
        "String", String {
            use interpolation;
            Re(ESCAPE) => SpecialChar;
            Re(r"\\.") => Error;
            Char('"') => String, Pop(1);
            end Pop(1);
        }
        "Raw String", String { use interpolation; Str("\"\"\"") => String, Pop(1); }
        "Interpolation", Normal { Char('}') => SpecialString, Pop(1); include "Expression"; }
        "Variable", Normal {
            Spaces => Normal;
            Re(r"\((?=[ \t])") => Operator, PopPush(1, "Destructuring");
            Char('(') => Normal;
            Re(r"[A-Za-z_]\w*(?=:$)") => Normal, Pop(1);
            Ident => Variable, Pop(1);
            leave Pop(1);
        }
        "Destructuring", Normal {
            Ident => Variable;
            Char(',') => Operator;
            Char(')') => Operator, Pop(1);
            end Pop(1);
        }
        "Function", Normal {
            Spaces => Normal;
            Char('<') => Operator, Push("Type Arguments");
            Re(r"[A-Za-z_]\w*(?=[ \t]*\(\)$)") => Normal;
            Ident => Function;
            Char('.') => Operator;
            Char('(') => Operator, PopPush(1, "Parameters");
            leave Pop(1);
        }
        "Class Name", Normal {
            Spaces => Normal;
            Ident => Normal, PopPush(1, "Class Header");
            leave Pop(1);
        }
        "Class Header", Normal {
            Spaces => Normal;
            Char('<') => Operator, Push("Type Arguments");
            Char('(') => Operator, PopPush(1, "Parameters");
            Char(':') => Operator, PopPush(1, "Parent Types");
            leave Pop(1);
        }
        "Parameters", Normal {
            Char(')') => Operator, PopPush(1, "Class Header");
            Char(':') => Operator, Push("Parameter Type");
            Char('=') => Operator, Push("Default Argument");
            Char(',') => Operator;
            Re(r"(?:val|var)\b") => Keyword, Push("Variable");
            words "keywords" Keyword;
            Ident => Variable;
            Char('?') => Operator;
        }
        "Parameter Type", Normal { Spaces => Normal; Ident => DataType, Pop(1); leave Pop(1); }
        "Default Argument", Normal {
            AnyOf(",)") => Operator, Pop(1), lookahead;
            Char('(') => Operator, Push("Parentheses");
            include "Expression";
        }
        "Parentheses", Normal {
            Char(')') => Operator, Pop(1);
            Char('(') => Operator, Push("Parentheses");
            include "Expression";
        }
        "Parent Types", Normal {
            Spaces => Normal;
            Ident => DataType;
            Char('<') => Operator, Push("Type Arguments");
            Char('(') => Operator, Push("Parentheses");
            AnyOf(",?") => Operator;
            leave Pop(1);
        }
        "Type Arguments", Normal {
            Char('>') => Operator, Pop(1);
            Char('<') => Operator, Push("Type Arguments");
            Char(':') => Operator;
            Ident => DataType;
            end Pop(1);
        }
    };
    let lang = line_comment_context(lang, "Line Comment");
    nested_comment(lang, "Block Comment", "/*", "*/").build()
}

fn interpolation(c: Ctx) -> Ctx {
    c.rule(M::Str("${"), SpecialString, Push("Interpolation"))
        .rule(M::Re(r"\$[A-Za-z_]\w*"), SpecialString, Stay)
}

const ESCAPE: &str = r#"\\(?:u[0-9A-Fa-f]{4}|[btnr'"\\$])"#;
const KEYWORDS: &str = "
    abstract annotation as by class companion const constructor crossinline data dynamic enum
    external false final fun get import in infix inline inner interface internal is lateinit
    noinline null object open operator out override package private protected public reified return
    sealed set super tailrec this throw true typealias typeof val var vararg where
";

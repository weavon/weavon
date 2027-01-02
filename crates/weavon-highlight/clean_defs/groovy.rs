//! Clean-room Groovy syntax.

use super::{Ctx, Lang, M, Switch::*, common::*, scala};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::GROOVY)
        .list("keywords", KEYWORDS)
        .list("control flow", CONTROL_FLOW)
        .list("builtins", BUILTINS)
        .list("types", "boolean byte char def double float int long short void");
        "Normal", Normal {
            use comments;
            use word_list_rules(&[("keywords", Keyword), ("control flow", ControlFlow), ("builtins", BuiltIn), ("types", DataType)]);
            Str("$/") => String, Push("Dollar Slashy");
            Str("\"\"\"") => String, Push("Triple Double Quote");
            Str("'''") => String, Push("Triple Single Quote");
            Char('"') => String, Push("Double Quote");
            Char('\'') => String, Push("Single Quote");
            Re(r"@[A-Za-z_]\w*") => Normal;
            Re(r"[0-9][0-9_]*\.\.[0-9][0-9_]*") => Float;
            Re(r"(?:[0-9][0-9_]*\.[0-9_]*|\.[0-9][0-9_]*)(?:[eE][+-]?[0-9_]+)?[gGdDfF]?") => Float;
            Re(r"(?:0[xX][0-9A-Fa-f_]+|0[bB][01_]+|0[0-7_]+)[lLiIgG]?\b") => BaseN;
            Re(r"[0-9][0-9_]*(?:[eE][+-]?[0-9_]+[gGdDfF]?|[gGdDfF])") => Float;
            Re(r"[0-9][0-9_]*[lLiI]?") => DecVal;
            Re(r"[A-Za-z_]\w*(?=\s*\()") => Function;
            Ident => Normal;
            Char('.') => Operator, Push("Member");
            AnyOf("!%&(*+,-/:;<=>?[^{|~") => Operator, Push("Operand");
            AnyOf(")]}") => Operator;
        }
        "Member", Normal { Re(r"[A-Za-z_]\w*(?=\s*[({])") => Function, Pop(1); leave Pop(1); }
        "Operand", Normal {
            Spaces => Normal;
            use comments;
            Char('/') => String, PopPush(1, "Slashy");
            leave Pop(1);
        }
        "Documentation", Normal { use scala::documentation; }
        "Doc Argument", Normal { use scala::doc_argument; }
        "Doc Param Text", Normal { use scala::doc_param_text; }
        "Double Quote", String {
            include "Escapes";
            include "Interpolation Rules";
            Char('"') => String, Pop(1);
            end Pop(1);
        }
        "Single Quote", String { include "Escapes"; Char('\'') => String, Pop(1); end Pop(1); }
        "Triple Double Quote", String {
            include "Escapes";
            include "Interpolation Rules";
            Str("\"\"\"") => String, Pop(1);
        }
        "Triple Single Quote", String { include "Escapes"; Str("'''") => String, Pop(1); }
        "Slashy", String {
            Str("\\/") => String;
            include "Escapes";
            include "Interpolation Rules";
            Char('/') => String, Pop(1);
        }
        "Dollar Slashy", String {
            Str("/$") => String, Pop(1);
            Str("$$") => SpecialChar;
            Str("$/") => SpecialChar;
            include "Interpolation Rules";
        }
        "Escapes", Normal {
            Re(r#"\\(?:u[0-9A-Fa-f]{4}|[0-7]{1,3}|[btnfrs"'\\$])"#) => SpecialChar;
            Re(r"\\.") => Error;
        }
        "Interpolation Rules", Normal {
            Str("${") => SpecialString, Push("Interpolation");
            Re(r"\$[A-Za-z_]\w*") => SpecialString;
        }
        "Interpolation", Normal { Char('}') => SpecialString, Pop(1); include "Normal"; }
    };
    slash_comment_contexts(lang).build()
}

fn comments(c: Ctx) -> Ctx {
    rules! { c;
        Str("/**/") => Comment;
        Str("/**") => Comment, Push("Documentation");
        use slash_comments;
    }
}

const BUILTINS: &str = "
    BigDecimal BigInteger Boolean Character Double Exception File Float Integer List Long Map Object
    Runnable String
";
const CONTROL_FLOW: &str = "
    break case catch continue do else finally for goto if return switch throw try while
";
const KEYWORDS: &str = "
    abstract as assert class default enum extends false implements import in instanceof interface
    native new null package super this throws trait true var
";

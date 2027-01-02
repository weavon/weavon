//! Clean-room Prolog syntax.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::{self, *};

const COMPARISON: &str = r"(?:=:=|=\\=|>=|=<|[<>])(?![!#$&*+\-./:<=>?@\\^~])";

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::PROLOG)
        .list("alerts", "xor")
        .list("keywords", "
            asserta assertz call catch dynamic fail false initialization once repeat retract throw
            true
        ")
        .list("types", "atom atomic compound float ground integer nonvar number var")
        .list("functions", "arg atom_chars atom_codes compare copy_term functor nl read write")
        .list("arithmetic words", "div mod rem");
        "Normal", Normal { AnyOf("])}") => Error; include "Code"; }
        "Code", Normal {
            include "Literals";
            Char('(') => Normal, Push("Parentheses");
            Char('[') => Normal, Push("List");
            Char('{') => Keyword, Push("Braces");
            Word("is") => DataType, Push("Arithmetic");
            Re(COMPARISON) => DataType, Push("Arithmetic");
            words "arithmetic words" Function;
            Re(r"\|\|") => Function;
            include "Punctuation";
        }
        "Parentheses", Normal { Char(')') => Normal, Pop(1); include "Code"; }
        "List", Normal {
            Char(']') => Normal, Pop(1);
            Char(',') => Normal;
            Char('|') => Function;
            include "Code";
        }
        "Braces", Normal { Char('}') => Keyword, Pop(1); include "Code"; }
        "Arithmetic", Normal {
            Re(r"(?:-->|->|:-|\\[+=](?!=)|=(?!=|\.\.|:=|\\=)|[),.;!\]}])") => Normal, Pop(1), lookahead;
            AnyOf("[{") => Error, Pop(1);
            Char('(') => Normal, Push("Arithmetic Parentheses");
            Re(COMPARISON) => Error, Pop(1);
            include "Arithmetic Rules";
        }
        "Arithmetic Parentheses", Normal {
            Char(')') => Normal, Pop(1);
            Char('(') => Normal, Push("Arithmetic Parentheses");
            Char(',') => Error;
            include "Arithmetic Rules";
        }
        "Arithmetic Rules", Normal {
            include "Literals";
            words "arithmetic words" DecVal;
            Str("//") => DecVal;
            Re(r"\*\*|/") => Float;
            AnyOf("+-*^") => DataType;
            include "Punctuation";
        }
        "Literals", Normal {
            use common::line_comment("%", "Comment");
            Str("/*") => Comment, Push("Block Comment");
            Char('"') => Other, Push("Double Quote");
            Char('\'') => String, Push("Single Quote");
            Char('`') => String, Push("Backtick");
            Re(r"\b0(?:x[0-9A-Fa-f]+|o[0-7]+|b[01]+|'(?:\\.|.))") => BaseN;
            Re(r"\b[0-9]+\.[0-9]+") => Float;
            Int => DecVal;
            Re(r"[A-Z_][A-Za-z_0-9]*") => DataType;
            words "keywords" Keyword, "types" DataType, "functions" Function, "alerts" Alert;
        }
        "Punctuation", Normal {
            Ident => Normal;
            Re(r"<<|>>") => Alert;
            Re(r"(?:\\==|==|=\.\.|@=<|@>=|@<|@>|\?-|[/]{1,2}|\*\*|[+*^:@-])(?![#$&*+\-./:<=>?@\\^~])") => Function;
            Re(r"(?:-->|->|:-|\\[+=]|!=|[.=])(?![#$&*+\-./:<=>?@\\^~])|[!,;]") => Keyword;
            Re(r"[#$&*+\-./:<=>?@\\^~]+") => Normal;
        }
        "Block Comment", Comment { Str("*/") => Comment, Pop(1); include "##Comments"; }
        "Double Quote", Error {
            use quoted_rules(Other);
            Str("\"\"") => Char;
            Char('"') => Other, Pop(1);
        }
        "Single Quote", Error {
            use quoted_rules(String);
            Str("''") => Char;
            Char('\'') => String, Pop(1);
        }
        "Backtick", Error {
            use quoted_rules(String);
            Str("``") => Char;
            Char('`') => String, Pop(1);
        }
    };
    common::line_comment_context(lang, "Comment").build()
}

fn quoted_rules(c: super::Ctx, punctuation: TokenType) -> super::Ctx {
    c.rule(M::Re(r"\\(?:x[0-9A-Fa-f]+|[0-7]+)\\"), BaseN, Stay)
        .rule(M::Re(r#"\\[abfnrtv\\'"]?"#), Char, Stay)
        .rule(M::Re(r"[~@!+\-0-9]+"), punctuation, Stay)
}

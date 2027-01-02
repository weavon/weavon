//! Clean-room R, from the R language definition and black-box runs of the
//! oracle. `R documentation` includes the context `level0`. A `)` or `}`
//! without its opening bracket is an error.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::R)
        .weak_delims(".")
        .list("constants", "FALSE Inf NA NA_character_ NA_integer_ NA_real_ NULL NaN TRUE")
        .list("control flow", "break else for function if in next repeat while");
        "level0", Normal { use code; }
        // Inside the parentheses of a call, `name =` names an argument.
        "parenthesis", Normal {
            Char(')') => Normal, Pop(1);
            Re(r"(?:[A-Za-z]|\.(?![0-9]))[\w.]*\s*=(?!=)") => Attribute;
            include "level0";
        }
        "braces", Normal { Char('}') => Normal, Pop(1); include "level0"; }
        "suffix", Normal { AnyOf("Li") => DataType, Pop(1); otherwise Pop(1); }
        "comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "string", String { Re(ESCAPE) => SpecialChar; Char('"') => String, Pop(1); }
        "string2", String { Re(ESCAPE) => SpecialChar; Char('\'') => String, Pop(1); }
        "backquoted", Attribute { Char('`') => String, Pop(1); }
    }
    .build()
}

fn code(c: Ctx) -> Ctx {
    rules! { c;
        Char('#') => Comment, Push("comment");
        Char('"') => String, Push("string");
        Char('\'') => String, Push("string2");
        Char('`') => String, Push("backquoted");
        Char('(') => Normal, Push("parenthesis");
        Char('{') => Normal, Push("braces");
        AnyOf(")}") => Error;
        words "control flow" ControlFlow, "constants" Constant;
        Re(r"(?:[A-Za-z]|\.(?![0-9]))[\w.]*(?=\s*\()") => Function;
        Re(r"(?:[A-Za-z]|\.(?![0-9]))[\w.]*") => Normal;
        Float => Float;
        Int => DecVal, Push("suffix");
        Re(r"<<-|->>|<-|->|=(?!=)") => Other;
        Re(r"%[^%\n]*%|\|>|:::?|&&?|\|\|?|[=!<>]=|[-+*/^~!$@<>]") => SpecialChar;
    }
}

const ESCAPE: &str = concat!(
    r#"\\(?:x[0-9a-fA-F]{1,2}|[0-7]{1,3}|u\{?[0-9a-fA-F]{1,4}\}?"#,
    r#"|U\{?[0-9a-fA-F]{1,8}\}?|[abfnrtv'"`\\])"#
);

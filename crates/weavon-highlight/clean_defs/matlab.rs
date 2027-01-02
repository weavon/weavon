//! Clean-room Matlab syntax.

use super::{Ctx, Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::MATLAB)
        .list("keywords", KEYWORDS);
        "Normal", Normal { use code; }
        "After Value", Normal { Char('\'') => Operator; otherwise Pop(1); }
    };
    let lang = common::line_comment_context(lang, "Comment");
    let lang = common::quoted(
        lang,
        "Single Quote",
        '\'',
        SpecialString,
        Some(("''", SpecialString)),
    );
    common::quoted(lang, "Double Quote", '"', String, Some((r#""""#, String))).build()
}

fn code(c: Ctx) -> Ctx {
    rules! { c;
        use common::line_comment("%", "Comment");
        Re(r"!.*") => BaseN;
        words "keywords" Keyword;
        Str("...") => Operator;
        Re(r"(?:[0-9]+(?:\.[0-9]+)?|\.[0-9]+)(?:[Ee][+-]?[0-9]+)?[ij]?") => Float, Push("After Value");
        Ident => Variable, Push("After Value");
        AnyOf(")]}") => Normal, Push("After Value");
        Str(".'") => Operator;
        Char('\'') => SpecialString, Push("Single Quote");
        Char('"') => String, Push("Double Quote");
        AnyOf("&|<>=~+*/\\^:;,@-") => Operator;
        Re(r"\.[*/\\^]") => Operator;
    }
}

const KEYWORDS: &str = "
    break case catch classdef continue else elseif end events for function global if methods
    otherwise parfor persistent properties return spmd switch try while
";

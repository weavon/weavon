//! Clean-room BibTeX syntax.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::BIBTEX)
        .weak_delims("@")
        .list("entries", ENTRIES);
        "Normal", Comment {
            Word("@comment") => Comment, Stay, insensitive;
            Word("@string") => Function, Push("Preamble"), insensitive;
            Word("@preamble") => Function, Push("Preamble"), insensitive;
            KwI("entries") => Variable, Push("Entry Start");
        }
        "Entry Start", Normal {
            AnyOf("{(") => Normal, PopPush(1, "Key");
            Spaces => Normal;
            otherwise Pop(1);
        }
        "Key", Normal {
            Re(r"[^\s,{}()]+") => Other;
            Char(',') => Normal, PopPush(1, "Entry");
            AnyOf("})") => Normal, Pop(1);
        }
        "Entry", Normal {
            AnyOf("})") => Normal, Pop(1);
            Re(r"[A-Za-z_]\w*(?:-[A-Za-z_][\w-]*)?") => DataType;
            Char('=') => Normal, Push("Value");
            Char('%') => Comment, Push("Comment");
            Ident => Normal;
        }
        "Value", Normal {
            Char(',') => Normal, Pop(1);
            AnyOf("})") => Normal, Pop(1), lookahead;
            Char('{') => Normal, Push("Braces");
            Char('"') => Normal, Push("Quoted Value");
            Ident => String;
            include "TeX";
        }
        "Braces", Normal { use braces; include "TeX"; }
        "Quoted Value", String { include "TeX"; Char('"') => Normal, Pop(1); }
        "Preamble", Normal {
            AnyOf("{(") => Normal, PopPush(1, "Preamble Body");
            Spaces => Normal;
            otherwise Pop(1);
        }
        "Preamble Body", Normal { use braces; include "TeX"; }
        "TeX", Normal { Re(r"\\(?:[A-Za-z]+|[^\s])") => Char; }
        "Comment", Comment { end Pop(1); }
    }
    .build()
}

fn braces(c: Ctx) -> Ctx {
    c.rule(M::Char('{'), Normal, Push("Braces"))
        .rule(M::AnyOf("})"), Normal, Pop(1))
}

const ENTRIES: &str = "
    @article @book @booklet @conference @electronic @inbook @incollection @inproceedings @manual
    @mastersthesis @misc @online @patent @phdthesis @proceedings @software @techreport @thesis
    @unpublished
";

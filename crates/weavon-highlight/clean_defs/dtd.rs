//! Clean-room DTD syntax.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::DTD)
        .weak_delims("#")
        .list("keywords", KEYWORDS);
        "Normal", Normal { include "Declarations"; }
        "Declarations", Normal {
            Str("<!--") => Comment, Push("Comment##HTML");
            Str("<?xml") => Keyword, Push("XML Declaration");
            Word("<!ELEMENT") => DataType, Push("Declaration");
            Word("<!ATTLIST") => DataType, Push("Declaration");
            Word("<!ENTITY") => DataType, Push("Declaration");
            Word("<!NOTATION") => DataType, Push("Declaration");
            Str("<![INCLUDE[") => ControlFlow, Push("Included");
            Str("<![IGNORE[") => ControlFlow, Push("Ignored");
            include "References";
        }
        "XML Declaration", Normal { Str("?>") => Keyword, Pop(1); }
        "Included", Normal { Str("]]>") => ControlFlow, Pop(1); include "Declarations"; }
        "Ignored", Normal {
            Str("]]>") => ControlFlow, Pop(1);
            Str("<![") => Normal, Push("Ignored");
        }
        "Declaration", Normal {
            Char('>') => DataType, Pop(1);
            words "keywords" Keyword;
            Re(r"%[ \t]+") => DecVal;
            include "References";
            AnyOf("(),|") => DecVal;
            AnyOf("+?*") => Float;
            Char('"') => String, Push("Double Quoted");
            Char('\'') => String, Push("Single Quoted");
            Re(r"[A-Za-z_:][\w.:-]*") => Function;
        }
        "Double Quoted", String { use quoted('"'); }
        "Single Quoted", String { use quoted('\''); }
        "References", Normal {
            Re(r"%[A-Za-z_:][\w.:-]*;") => DecVal;
            include "Entity References##HTML";
        }
    }
    .build()
}

fn quoted(c: Ctx, quote: char) -> Ctx {
    c.rule(M::Char(quote), String, Pop(1)).include("References")
}

const KEYWORDS: &str = "
    #FIXED #IMPLIED #PCDATA #REQUIRED ANY CDATA EMPTY ENTITIES ENTITY ID IDREF IDREFS NDATA NMTOKEN
    NMTOKENS NOTATION PUBLIC SYSTEM
";

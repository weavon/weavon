//! Clean-room Protobuf syntax.

use super::{Lang, M, Switch::*, common::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::PROTOBUF)
        .list("keywords", KEYWORDS)
        .list("types", TYPES)
        .list("float constants", "inf nan");
        "Normal", Normal {
            use slash_comments;
            use word_list_rules(&[("keywords", Keyword), ("types", DataType), ("float constants", Float)]);
            Char('"') => String, Push("Double Quote");
            Char('\'') => String, Push("Single Quote");
            Re(r"0[xX][0-9A-Fa-f]+|0[0-7]+\b") => BaseN;
            Re(r"[0-9]+\.[0-9]*(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"[0-9]+") => DecVal;
            Ident => Normal;
            Char('=') => Operator;
        }
        "Escapes", String { Re(super::c::ESCAPE) => Char; Char('\\') => Error; }
        "Double Quote", String { include "Escapes"; Char('"') => String, Pop(1); end Pop(1); }
        "Single Quote", String { include "Escapes"; Char('\'') => String, Pop(1); end Pop(1); }
    };
    slash_comment_contexts(lang).build()
}

const TYPES: &str = "
    bool bytes double fixed32 fixed64 float int32 int64 sfixed32 sfixed64 sint32 sint64 string
    uint32 uint64
";
const KEYWORDS: &str = "
    default enum extend extensions false import message oneof option optional package packed
    repeated required reserved returns rpc service true
";

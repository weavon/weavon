//! Clean-room JSON, from RFC 8259 and black-box runs of the oracle. Text
//! that is not JSON is an error, one word or one character at a time.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::JSON)
        .list("constants", "false null true");
        "Normal", Error {
            Spaces => Normal;
            Char('{') => Function, Push("Object");
            Char('[') => Other, Push("Array");
            include "Literal";
        }
        "Object", Error {
            Spaces => Normal;
            Char('"') => DataType, Push("Key");
            Char(':') => Function, Push("Value");
            Char('}') => Function, Pop(1);
        }
        "Value", Error {
            Spaces => Normal;
            Char(',') => Function, Pop(1);
            Char('}') => Function, Pop(2);
            Char('{') => Function, Push("Object");
            Char('[') => Other, Push("Array");
            include "Literal";
        }
        "Array", Error {
            Spaces => Normal;
            Char(',') => Other;
            Char(']') => Other, Pop(1);
            Char('{') => Function, Push("Object");
            Char('[') => Other, Push("Array");
            include "Literal";
        }
        "Literal", Error {
            Char('"') => String, Push("String");
            words "constants" Keyword;
            Re(r"-?(?:0|[1-9][0-9]*)\.[0-9]+(?:[eE][-+]?[0-9]+)?") => Float;
            Re(r"-?0\w+") => Error;
            Re(r"-?(?:0|[1-9][0-9]*)(?:[eE][-+]?[0-9]+)?") => DecVal;
        }
        "String", String { use escapes; Char('"') => String, Pop(1); }
        "Key", DataType { use escapes; Char('"') => DataType, Pop(1); }
    }
    .build()
}

/// The escapes of a string or a key: `\u` takes four word characters.
fn escapes(c: Ctx) -> Ctx {
    c.rule(M::Re(r#"\\(?:["\\/bfnrt]|u\w{4})"#), Char, Stay)
        .rule(M::Re(r"\\(?:u\w{0,3}|.)?"), Error, Stay)
}

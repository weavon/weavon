//! Clean-room XML, from the XML 1.0 specification and black-box runs of
//! the oracle.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

/// A name of an element, an attribute or an entity.
macro_rules! name {
    () => {
        r"[A-Za-z_:][\w.:-]*"
    };
}

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::XML);
        "Start", Normal {
            Str("<!--") => Comment, Push("Comment");
            Str("<![CDATA[") => BaseN, Push("CDATA");
            Str("<!DOCTYPE") => DataType, Push("Doctype");
            Re(r"<\?xml(?=[\s?])") => Function, Push("XML Declaration");
            Re(r"<\?[\w:.-]*") => Function, Push("Processing Instruction");
            Re(concat!("</(?=", name!(), ")")) => Normal, Push("End Tag");
            Re(concat!("<(?=", name!(), ")")) => Normal, Push("Start Tag");
            Char('<') => Error;
            Str("]]>") => Error;
            use entities;
        }
        "Comment", Comment {
            Spaces => Comment;
            Str("-->") => Comment, Pop(1);
            include "##Comments";
        }
        "CDATA", Normal { Str("]]>") => BaseN, Pop(1); }
        "Start Tag", Keyword { Re(name!()) => Keyword, PopPush(1, "Tag Name End"); }
        "Tag Name End", Normal { Re(r#"[^\s/>"'][^\s/>"'=]*"#) => Error; leave PopPush(1, "Tag"); }
        "Tag", Error { use attributes; Re("/?>") => Normal, Pop(1); }
        "Attribute Name", Normal {
            Spaces => Normal;
            Char('=') => Other, PopPush(1, "Attribute Value");
            Char('>') => Error, Pop(2);
            Re(r"\S") => Error;
        }
        "End Tag", Keyword { Re(name!()) => Keyword, PopPush(1, "End Tag Rest"); }
        "End Tag Rest", Error { Spaces => Normal; Char('>') => Normal, Pop(1); }
        "XML Declaration", Error { use attributes; Str("?>") => Function, Pop(1); }
        "Processing Instruction", Normal { Str("?>") => Function, Pop(1); }
        "Attribute Value", Normal {
            Spaces => Normal;
            Char('"') => String, PopPush(1, "Double Quoted");
            Char('\'') => String, PopPush(1, "Single Quoted");
            Re(r"\S+") => Error, Pop(2);
        }
        "Double Quoted", String { Char('"') => String, Pop(1); use entities; }
        "Single Quoted", String { Char('\'') => String, Pop(1); use entities; }
        "Doctype", Normal {
            Spaces => Normal;
            Re(name!()) => DataType, PopPush(1, "Doctype Rest");
            Char('>') => DataType, Pop(1);
        }
        "Doctype Rest", Normal {
            Char('[') => DataType, Push("Internal Subset");
            Char('>') => DataType, Pop(1);
        }
        "Internal Subset", Normal {
            Str("<!--") => Comment, Push("Comment");
            Re("<![A-Z]+") => DataType, Push("Declaration Start");
            Re(concat!("%", name!(), ";")) => DecVal;
            Char(']') => DataType, Pop(1);
        }
        "Declaration Start", Normal {
            Spaces => Normal;
            Char('%') => DataType;
            Re(name!()) => DataType, PopPush(1, "Declaration");
            Char('>') => DataType, Pop(1);
        }
        "Declaration", Normal {
            Char('"') => String, Push("Double Quoted Literal");
            Char('\'') => String, Push("Single Quoted Literal");
            Char('>') => DataType, Pop(1);
        }
        "Double Quoted Literal", String { Char('"') => String, Pop(1); use literal; }
        "Single Quoted Literal", String { Char('\'') => String, Pop(1); use literal; }
    }
    .build()
}

/// The attributes of a tag: `name=` is one token.
fn attributes(c: Ctx) -> Ctx {
    rules! { c;
        Spaces => Normal;
        Re(concat!(name!(), "=")) => Other, Push("Attribute Value");
        Re(name!()) => Other, Push("Attribute Name");
        Char('=') => Other, Push("Attribute Value");
        Char('"') => String, Push("Double Quoted");
        Char('\'') => String, Push("Single Quoted");
    }
}

fn literal(c: Ctx) -> Ctx {
    rules! { c;
        Re(concat!("%", name!(), ";")) => DecVal;
        Char('<') => Error;
        use entities;
    }
}

/// Character and entity references; any other `&` is an error.
fn entities(c: Ctx) -> Ctx {
    c.rule(
        M::Re(concat!("&(?:#[0-9]+|#x[0-9A-Fa-f]+|", name!(), ");")),
        DecVal,
        Stay,
    )
    .rule(M::Char('&'), Error, Stay)
}

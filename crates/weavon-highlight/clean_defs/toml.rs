//! Clean-room TOML, from the TOML 1.0 specification and black-box runs of
//! the oracle. A key and a bare word that is not a value are data types.

use super::{Ctx, Lang, M, Switch, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::TOML);
        "Normal", Error {
            Spaces => Normal;
            Char('#') => Comment, Push("Comment");
            Re(r"\[\[?") => Keyword, Push("Table"), first_non_space;
            Re(r"[\w.-]+") => DataType;
            Char('"') => DataType, Push("Quoted Key");
            Re("'[^']*'") => DataType;
            Char('=') => Operator, Push("Value");
        }
        // The value after `=`: one value, then the key context again.
        "Value", Error {
            Spaces => Normal;
            use values(|target| PopPush(1, target), Pop(1));
            leave Pop(1);
        }
        "Array", Error {
            Spaces => Normal;
            Char('#') => Comment, Push("Comment");
            use values(Push, Stay);
            Char(',') => Operator;
            Char(']') => Operator, Pop(1);
            Re(r"[^\s\]]+") => Error;
        }
        "Inline Table", Operator {
            Re(r"[\w.-]+") => DataType;
            Char('"') => DataType, Push("Quoted Key");
            Re("'[^']*'") => DataType;
            Char('=') => Operator, Push("Value");
            Char('}') => Operator, Pop(1);
        }
        "Quoted Key", DataType {
            Re(r"\\.") => DataType;
            Char('"') => DataType, Pop(1);
            end Pop(1);
        }
        "Table", Keyword {
            Spaces => Normal;
            Char('"') => Keyword, Push("Table Quote");
            Char('\'') => Keyword, Push("Table Literal");
            Re(r"\]\]?") => Keyword, Pop(1);
            end Pop(1);
        }
        "Table Quote", DataType { Char('"') => DataType, Pop(1); end Pop(2); }
        "Table Literal", DataType { Char('\'') => DataType, Pop(1); end Pop(2); }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "String", String { use escapes; Char('"') => String, Pop(1); end Pop(1); }
        "Multiline String", String {
            use escapes;
            LineContinue('\\') => SpecialChar;
            Str("\"\"\"") => String, Pop(1);
        }
        "Literal", VerbatimString { Char('\'') => String, Pop(1); end Pop(1); }
        "Multiline Literal", VerbatimString { Str("'''") => String, Pop(1); }
    }
    .build()
}

/// The value rules. `open` is the switch into a string, an array or an
/// inline table; `then` is the switch after a scalar.
fn values(c: Ctx, open: impl Fn(&'static str) -> Switch, then: Switch) -> Ctx {
    rules! { c;
        Str("\"\"\"") => String, open("Multiline String");
        Char('"') => String, open("String");
        Str("'''") => String, open("Multiline Literal");
        Char('\'') => String, open("Literal");
        Char('[') => Operator, open("Array");
        Char('{') => Operator, open("Inline Table");
        Re(r"(?:true|false)\b") => Constant, then;
        Re(DATE_TIME) => BaseN, then;
        Re(r"[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?") => BaseN, then;
        Re(r"[-+]?(?:inf|nan)\b") => Float, then;
        Re(FLOAT) => Float, then;
        Re("0x[0-9A-Fa-f_]+|0o[0-7_]+|0b[01_]+") => DecVal, then;
        Re(r"[-+]?(?:0|[1-9][0-9_]*)") => DecVal, then;
    }
}

fn escapes(c: Ctx) -> Ctx {
    c.rule(
        M::Re(r#"\\(?:[btnfr"\\]|u[0-9A-Fa-f]{4}|U[0-9A-Fa-f]{8})"#),
        SpecialChar,
        Stay,
    )
    .rule(M::Re(r"\\."), Error, Stay)
}

const DATE_TIME: &str = concat!(
    r"[0-9]{4}-[0-9]{2}-[0-9]{2}",
    r"(?:[T ][0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?(?:Z|[-+][0-9]{2}:[0-9]{2})?)?"
);

/// A float has a fraction, an exponent or both.
const FLOAT: &str = concat!(
    r"[-+]?[0-9][0-9_]*(?:\.[0-9][0-9_]*(?:[eE][-+]?[0-9][0-9_]*)?",
    r"|[eE][-+]?[0-9][0-9_]*)"
);

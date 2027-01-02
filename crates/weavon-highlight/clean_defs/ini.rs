//! Clean-room INI files, from black-box runs of the oracle. A value gets
//! a type only when the whole value is one keyword or one number.

use super::{Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::INI)
        .list("keywords", "default false no null off on true yes");
        "ini", DataType {
            Re("[;#].*") => Comment, Stay, first_non_space;
            Re(r"\[[^\]]*\]") => Keyword, Stay, first_non_space;
            Char('=') => Other, Push("Value");
            Re(r"[\w \t]+") => DataType;
        }
        "Value", String {
            Re(TYPED) => String, PopPush(1, "Typed"), lookahead;
            otherwise PopPush(1, "Plain");
            end Pop(1);
        }
        "Typed", String {
            words_i "keywords" Keyword;
            Char('-') => DecVal;
            Re(r"[0-9]+\.[0-9]*(?:[eE][-+]?[0-9]+)?") => Float;
            Re("[0-9]+") => DecVal;
            end Pop(1);
        }
        "Plain", String { end Pop(1); }
    }
    .build()
}

/// A value that is one keyword or one number, with white space around it.
const TYPED: &str = concat!(
    r"[ \t]*(?:-?[0-9]+(?:\.[0-9]*)?(?:[eE][-+]?[0-9]+)?",
    r"|(?i:true|false|yes|no|on|off|null|default))[ \t]*$"
);

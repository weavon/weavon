//! Clean-room Diff syntax.

use super::{Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::DIFF);
        "Normal", Normal {
            Re(r"^diff(?:\s.*|$)") => Keyword, Push("Unified Diff");
            Re(r"^Only in [^:]+:.*") => Keyword;
            Re(r"^\*{3} [0-9,]+ \*{4}.*") => DataType;
            Re(r"^\*{3,}$") => DataType;
            Re(r"^\*{3} .*") => Keyword, Push("Context Diff");
            include "Headers";
            Re(r"^--- .*") => Keyword;
            include "Changes";
        }
        "Unified Diff", Normal {
            Re(r"^index .*") => Normal;
            Re(r"^--- .*") => DataType, Pop(1);
            otherwise Pop(1);
        }
        "Headers", Normal {
            Re(r"^(?:\+\+\+|@@).*") => DataType;
            Re(r"^\d+(?:,\d+)?[acd]\d+(?:,\d+)?$") => DataType;
        }
        "Context Diff", Normal {
            Re(r"^--- .*") => Keyword, Pop(1);
            include "Headers";
            include "Changes";
            otherwise Pop(1);
        }
        "Changes", Normal { Re(r"^[+>].*") => Variable; Re(r"^[-!<].*") => String; }
    }
    .build()
}

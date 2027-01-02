//! Clean-room reStructuredText, from the Docutils documentation and
//! black-box runs of the oracle. A reference in backticks matches lazily
//! from the first backtick of the line to the first `` `_ ``.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::REST);
        "Normal", Normal {
            Re(r"\.\. (?:code-block|code|sourcecode)::.*$") => DataType, Push("Literal Block"), first_non_space;
            Re(r"\.\. [\w:.-]+:: ?") => DataType, Stay, first_non_space;
            Re(r"\.\. _[^:]*:.*$") => DataType, Stay, first_non_space;
            Re(r"\.\. \[[^\]]+\] ?") => DataType, Stay, first_non_space;
            Re(r"\.\. \|[^|]+\| [\w:.-]+:: ?") => DataType, Stay, first_non_space;
            Re(r"\.\.(?: .*)?$") => Comment, Push("Comment Block"), first_non_space;
            Re(r":[^:\s][^:]*:(?=\s|$)") => Function, Stay, first_non_space;
            Re("::$") => DataType, Push("Literal Block");
            use inline;
        }
        // The indented lines after `::`: a line without indentation ends
        // the block.
        "Literal Block", DataType {
            Re(r"^\s+.*$") => DataType;
            Re(r"^\S") => Normal, Pop(1), lookahead;
        }
        "Comment Block", Comment {
            Re(r"^\s+") => DataType, Push("Comment Line");
            Re(r"^\S") => Normal, Pop(1), lookahead;
        }
        "Comment Line", Comment { end Pop(1); }
    }
        .build()
}

/// The inline markup.
fn inline(c: Ctx) -> Ctx {
    rules! { c;
        Re("``.*?``") => DataType;
        Re("_`[^`]*`") => Function;
        Re("`.*?`__?") => Other;
        Re("`[^`]*`") => DecVal;
        Re(r":[A-Za-z][\w:.+-]*:") => Keyword;
        Re(r"\|[^|\s]+\|(?!_)") => Function;
        Re(r"\[(?:[0-9]+|[A-Za-z][\w.-]*)\]_") => Other;
        Re(r"https?://[^\s,<>]*[^\s,.<>]") => Other;
        Re(r"[A-Za-z0-9][\w.-]*?__?(?!\w)") => Other;
        Re(r"\w+") => Normal;
    }
}

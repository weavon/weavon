//! Clean-room Literate Haskell, from the Haskell 2010 report (section 10.4)
//! and black-box runs of the oracle. Text lines stay plain. Code is a bird
//! track line (`>` at column 0) or a line between `\begin{code}` and
//! `\end{code}`, and uses the Haskell contexts.

use super::{Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::LITERATE_HASKELL);
        "text", Normal {
            Char('>') => Other, Push("bird"), column(0);
            Re(r"^\\begin\{(?:code|spec)\}") => Normal, Push("latex code");
        }
        "bird", Normal {
            Str("{-#") => Other, Push("Pragma##Haskell");
            Char2('{', '-') => Comment, Push("bird comment");
            include "code##Haskell";
            end Pop(1);
        }
        // A comment of bird track code does not nest. It goes on over text
        // lines, which stay plain.
        "bird comment", Comment {
            Char('>') => Other, Stay, column(0);
            Re("^.*") => Normal;
            Char2('-', '}') => Comment, Pop(1);
        }
        "latex code", Normal {
            Re(r"^\\end\{(?:code|spec)\}") => Normal, Pop(1);
            include "code##Haskell";
        }
    }
    .build()
}

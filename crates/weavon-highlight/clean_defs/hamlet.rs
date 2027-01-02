//! Clean-room Hamlet syntax.

use super::{Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::HAMLET);
        "Normal", Normal {
            Str("<!--") => Normal, Push("HTML Comment");
            Char('$') => Keyword, Push("Directive"), first_non_space;
            Re(r"<[A-Za-z][\w:-]*") => Keyword, Push("Tag");
            Str("_{") => Keyword, Push("Message");
            Re(r"[#^]\{|@\??\{") => Keyword, Push("Interpolation");
        }
        "HTML Comment", Normal { Str("-->") => Normal, Pop(1); }
        "Directive", Error { Spaces => Normal; end Pop(1); }
        "Tag", Error {
            Char('>') => Keyword, Pop(1);
            Spaces => Keyword;
            Re(r"\.[A-Za-z_][\w-]*") => String;
            Re(r#""[^"]*"|'[^']*'"#) => String;
            Re(r":[^:\s>]+:") => Error;
            Re(r"[^\s>]+") => Error;
            end Pop(1);
        }
        "Message", Normal { Char('}') => Keyword, Pop(1); Re(r"[A-Z][\w']*") => DataType; }
        "Interpolation", Normal { Char('}') => Keyword, Pop(1); }
    }
    .build()
}

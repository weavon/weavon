//! Clean-room Javadoc syntax.

use super::{Ctx, Lang, M, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::JAVADOC)
        .weak_delims("@")
        .list("tags", "@author @deprecated @return @serial @serialData @since @version");
        "Normal", Normal { Str("/**") => Comment, Push("Documentation"); }
        "Documentation", Normal {
            Str("*/") => Comment, Pop(1);
            Re(r"[ \t]+(?=@[A-Za-z])") => Comment;
            Spaces => Normal;
            Char('*') => Comment, Push("After Star");
            Re(r"@(?:param|throws|exception|serialField)\b") => Annotation, Push("Argument");
            Word("@see") => Annotation, Push("See");
            words "tags" Annotation;
            Re(r"\{@(?:code|literal|summary|systemProperty)\b") => Annotation, Push("Literal");
            Str("{@inheritDoc}") => Annotation;
            Re(r"\{@(?:link|linkplain|value)\b") => Annotation, Push("Reference");
            Str("{@") => Comment;
            AnyOf("@{}") => Comment;
            Re(r"[0-9][^\s}<]*") => Comment;
            include "##Comments";
            include "FindHTML##HTML";
            AnyOf(".:=!#/?[](),;+-") => Comment;
            Ident => Normal;
        }
        "After Star", Normal { Spaces => Normal, Pop(1); leave Pop(1); }
        "Argument", Comment {
            Spaces => Comment;
            Re(r"<[A-Za-z_]\w*>|[A-Za-z_$][\w.$]*") => Annotation, PopPush(1, "After Argument");
            leave Pop(1);
        }
        "After Argument", Comment { Spaces => Comment, Pop(1); leave Pop(1); }
        "Literal", Annotation { Char('}') => Annotation, Pop(1); end Pop(1); }
        "Reference", Normal { Char('}') => Annotation, Pop(1); use reference; end Pop(1); }
        "See", Normal {
            Char('"') => Annotation, Push("Quoted Reference");
            use reference;
            Str("*/") => Comment, Pop(2);
            include "FindHTML##HTML";
            end Pop(1);
        }
        "Quoted Reference", Normal { Char('"') => Annotation, Pop(1); end Pop(2); }
    }
    .build()
}

fn reference(c: Ctx) -> Ctx {
    c.rule(M::AnyOf(".#(),"), Annotation, Stay)
}

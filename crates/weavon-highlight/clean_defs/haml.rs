//! Clean-room Haml syntax.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::HAML);
        "Normal", Normal {
            Re(r"!!!.*") => DataType, Stay, first_non_space;
            Re(r"(?:-#|/).*") => Comment, Stay, first_non_space;
            Re(r"^([ \t]*):css\b[ \t]*$") => Other, Push("CSS Filter");
            Re(r"^([ \t]*):ruby\b[ \t]*$") => Other, Push("Ruby Filter");
            Re(r"^([ \t]*):[a-z]+[ \t]*$") => Other, Push("Plain Filter");
            Re(r"%[A-Za-z][\w:-]*[!&]?=") => Keyword, Push("Ruby Line"), first_non_space;
            Re(r"%[A-Za-z][\w:-]*") => Keyword, Push("Tag"), first_non_space;
            Re(r"[!&]?=|-") => Keyword, Push("Ruby Line"), first_non_space;
            Re(r"\.[A-Za-z_][\w-]*") => DecVal, Push("Tag"), first_non_space;
            Re(r"#[A-Za-z_][\w.-]*") => Float, Push("Tag"), first_non_space;
            Str("#{") => SpecialChar, Push("Interpolation");
        }
        "Tag", Normal {
            Re(r"#[A-Za-z_][\w.-]*") => Float;
            Re(r"\.[A-Za-z_][\w-]*") => DecVal;
            AnyOf("/><") => Keyword;
            Char('{') => Preprocessor, Push("Ruby Attributes");
            Char('(') => Preprocessor, Push("HTML Attributes");
            otherwise PopPush(1, "Text");
            end Pop(1);
        }
        "Text", Normal { Str("#{") => SpecialChar, Push("Interpolation"); end Pop(1); }
        "HTML Attributes", Normal {
            Char(')') => Preprocessor, Pop(1);
            Char('=') => Operator;
            Char('"') => String, Push("HTML String");
            Char('\'') => String, Push("Single HTML String");
        }
        "HTML String", String {
            Char('"') => String, Pop(1);
            Str("#{") => SpecialChar, Push("Interpolation");
        }
        "Single HTML String", String { Char('\'') => String, Pop(1); }
        "Ruby Attributes", Normal { Char('}') => Preprocessor, Pop(1); include "Ruby Rules"; }
        "Ruby Line", Normal { include "Ruby Rules"; end Pop(1); }
        "Ruby Rules", Normal {
            Str("#{") => SpecialChar, Push("Interpolation");
            Re(r"\.[A-Za-z_]\w*[?!]?") => Attribute;
            include "Expr##Ruby";
        }
        "Interpolation", Normal { Char('}') => SpecialChar, Pop(1); include "Expr##Ruby"; }
        "CSS Filter", Normal { use filter; include "##CSS"; }
        "Ruby Filter", Normal { use filter; include "##Ruby"; }
        "Plain Filter", Normal { use filter; }
    }
    .build()
}

fn filter(c: Ctx) -> Ctx {
    c.dynamic().rule_with(
        M::Re(r"^(?!%1[ \t])[ \t]*\S"),
        Normal,
        Pop(1),
        opts().dynamic().lookahead(),
    )
}

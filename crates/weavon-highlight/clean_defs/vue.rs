//! Clean-room Vue syntax.
//!
//! A `lang` attribute selects the syntax of a block as the oracle does.
//! `lang="ts"` in any place of a `script` tag selects TypeScript. In a
//! `style` tag, only a first attribute `lang="scss"` or `lang="sass"`
//! selects a syntax.

use super::{Ctx, Lang, M, Switch, Switch::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

const SCRIPT_END: &str = r"</(?=script\b)";
const STYLE_END: &str = r"</(?=style\b)";

pub(crate) fn syntax() -> Syntax {
    contexts! { Lang::new(super::VUE);
        "Normal", Normal {
            Re(r"<(?=script\b)") => DataType, Push("Script Tag");
            Re(r"<(?=style\b)") => DataType, Push("Style Tag");
            Re(r"<(?=(?!(?i:textarea|title)\b)[A-Za-z_:])") => DataType, Push("Tag");
            include "FindHTML##HTML";
        }
        "Tag", Keyword { Re(r"[A-Za-z_:][\w.:-]*") => Keyword, PopPush(1, "Attributes"); }
        // `@`, which is an error in HTML, starts the name of an event.
        "Attributes", Other {
            Re("/?>") => DataType, Pop(1);
            Char('=') => Operator, Push("Attribute Value##HTML");
            Re(r#"["<&;]|/(?!>)"#) => Error;
        }
        "Script Tag", Keyword { Str("script") => Keyword, PopPush(1, "Script Attributes"); }
        "Style Tag", Keyword {
            Re(r#"style(?=\s+lang=(?:"scss"|'scss'))"#) => Keyword, PopPush(1, "SCSS Attributes");
            Re(r#"style(?=\s+lang=(?:"sass"|'sass'))"#) => Keyword, PopPush(1, "SASS Attributes");
            Str("style") => Keyword, PopPush(1, "Style Attributes");
        }
        "Script Attributes", Other {
            Re(r#"\s+lang=(?="ts"|'ts')"#) => Other, PopPush(1, "TypeScript Attributes");
            Re(r"\s+lang=") => Other, Push("Attribute Value");
            use attributes(PopPush(1, "Script"));
        }
        "TypeScript Attributes", Other { use lang_attributes(r#""ts"|'ts'"#, "TypeScript"); }
        "Style Attributes", Other { use attributes(PopPush(1, "Style")); }
        "SCSS Attributes", Other { use lang_attributes(r#""scss"|'scss'"#, "SCSS"); }
        "SASS Attributes", Other { use lang_attributes(r#""sass"|'sass'"#, "SASS"); }
        "Attribute Value", Normal {
            Spaces => Normal;
            Re(r#""[^"]*"|'[^']*'|[^\s>]+"#) => String, Pop(1);
            otherwise Pop(1);
        }
        "Script", Normal { use block(SCRIPT_END, "Normal##JavaScript"); }
        "TypeScript", Normal { use block(SCRIPT_END, "Normal##TypeScript"); }
        "Style", Normal { use block(STYLE_END, "##CSS"); }
        "SCSS", Normal { use block(STYLE_END, "##SCSS"); }
        "SASS", Normal { use block(STYLE_END, "##SASS"); }
    }
    .build()
}

fn attributes(c: Ctx, close: Switch) -> Ctx {
    rules! { c;
        Str("/>") => DataType, Pop(1);
        Char('>') => DataType, close;
        Char('=') => Operator, Push("Attribute Value");
        Spaces => Other;
    }
}

/// The attributes of a tag whose `lang` attribute has the value `value`.
/// The block after the tag is the context `block`.
fn lang_attributes(c: Ctx, value: &'static str, block: &'static str) -> Ctx {
    rules! { c;
        Re(r"\s+lang=") => Other;
        Re(value) => String;
        use attributes(PopPush(1, block));
    }
}

fn block(c: Ctx, end: &'static str, syntax: &'static str) -> Ctx {
    c.rule(M::Re(end), DataType, PopPush(1, "End Tag##HTML"))
        .include(syntax)
}

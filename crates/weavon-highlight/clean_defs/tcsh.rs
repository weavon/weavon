//! Clean-room Tcsh syntax.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

const KEYWORDS: &str = "
    alias alloc bg bindkey break builtins cd chdir complete continue dirs echo echotc eval exec exit
    fg glob hashstat history hup jobs kill limit log logout nice nohup notify onintr popd printenv
    pushd rehash repeat sched set setenv settc setty shift source stop suspend time umask unalias
    uncomplete unhash unlimit unset unsetenv wait where which
";
fn expansion(c: super::Ctx) -> super::Ctx {
    c.rule(
        M::Re(r"\$\{[^{}]+\}|\$(?:[A-Za-z_][A-Za-z_0-9]*|[0-9]+)(?:\[[^\[\]]+\])?|\$[$?!<*#]"),
        Other,
        Stay,
    )
}

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::TCSH)
        .list("keywords", KEYWORDS)
        .list("control", "else end endif foreach if switch while");
        "Normal", Normal {
            use common::hash_comment;
            Word("if") => ControlFlow, Push("If");
            Word("setenv") => Keyword, Push("Environment");
            include "Shell";
        }
        "Shell", Normal {
            use expansion;
            words "control" ControlFlow, "keywords" Keyword;
            AnyOf("()") => Keyword;
            Re(r"&&|\|\||[<>|;&]") => Other;
            Char('"') => String, Push("Double Quote");
            Char('\'') => String, Push("Single Quote");
        }
        "If", Normal {
            use common::hash_comment;
            Word("then") => ControlFlow, Pop(1);
            Re(r"==|!=|<=|>=|[-!<>]") => Other;
            include "Shell";
            end Pop(1);
        }
        "Environment", Normal {
            use common::hash_comment;
            Spaces => Other;
            include "Shell";
            end Pop(1);
        }
        "Double Quote", String {
            use expansion;
            Re(r#"\\["\\$`]"#) => DataType;
            Char('"') => String, Pop(1);
            end Pop(1);
        }
    };
    let lang = common::hash_comment_context(lang);
    common::quoted(lang, "Single Quote", '\'', String, None).build()
}

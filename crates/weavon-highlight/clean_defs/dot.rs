//! Clean-room dot syntax.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

const ATTRIBUTES: &str = "
    URL arrowhead arrowtail bgcolor color dir fillcolor fontcolor fontname fontsize height label
    margin nodesep rank rankdir ranksep shape size style weight width
";

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::DOT)
        .list("keywords", "digraph edge node subgraph")
        .list("attributes", ATTRIBUTES);
        "Normal", Normal { include "Graph Rules"; }
        "Graph", Comment { Char('}') => Other, Pop(1); include "Graph Rules"; }
        "Graph Rules", Normal {
            use common::slash_comments;
            Char('{') => Other, Push("Graph");
            Str("->") => Other;
            AnyOf("[]=;}") => Other;
            Char('"') => String, Push("String");
            Re(r"-?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)") => DecVal;
            words "keywords" Keyword, "attributes" Attribute;
            Ident => Variable;
        }
    };
    common::quoted_multiline(
        common::slash_comment_contexts(lang),
        "String",
        '"',
        String,
        Some((r"\\.", SpecialChar)),
    )
    .build()
}

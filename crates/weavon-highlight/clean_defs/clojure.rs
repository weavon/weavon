//! Clean-room Clojure syntax.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::CLOJURE)
        .weak_delims("!+-<=>*/?")
        .list("definitions", "
            def defmacro defmethod defmulti defn defn- defprotocol defrecord deftype
        ")
        .list("keywords", "
            * + - -> ->> / < <= = == > >= and apply as-> assoc atom case catch comp cond conj cons
            dec deref dissoc do doseq e filter finally first fn for hash-map identity if import
            in-ns inc let list loop map map? mapv mod name next not not= ns or partial pos? pr-str
            print println recur reduce rem require reset! rest sort str swap! throw try update use
            vector when when-let
        ")
        .list("constants", "false nil true");
        "Normal", Normal {
            use common::line_comment(";", "Comment");
            Str("#_") => Comment;
            Str("#\"") => SpecialString, Push("Regex");
            Char('"') => String, Push("String");
            Kw("definitions") => BuiltIn, Push("Definition Name");
            words "keywords" Keyword, "constants" Variable;
            Re(r"%[0-9]*|#'[^\s()\[\]{};,]+") => Variable;
            Re(r"::?[A-Za-z0-9./#-]+") => Attribute;
            Re(r"~@[^\s()\[\]{};,]*|['`~@][^\s()\[\]{};,]+") => Attribute;
            Re(r"[A-Za-z][A-Za-z_0-9-]*#") => Attribute;
            Re(r"\\(?:backspace|formfeed|newline|space|tab|u[0-9A-Fa-f]{1,4}|o[0-7]{1,3}|.)") => Char;
            Re(r"[-+](?=[0-9]{1,2}[rR][0-9A-Za-z])") => Normal;
            Re(r"(?:3[7-9]|[4-9][0-9])[rR][0-9A-Za-z]+") => Error;
            Re(r"0[xX][0-9A-Fa-f]+|(?:[0-9]|[12][0-9]|3[0-6])[rR][0-9A-Za-z]+") => BaseN;
            Re(r"(?:[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?M?|[0-9]+/[0-9]+") => Float;
            Re(r"[0-9]+N?") => DecVal;
            Re(r"[-+][0-9]+\.") => Normal;
            Re(r"[A-Za-z_+*/!?<=>\-$][A-Za-z_0-9+*/!?<=>\-$@]*") => Normal;
        }
        "Definition Name", Normal {
            Re(r"[ \t,]*[A-Za-z_+*/!?<=>\-$][A-Za-z_0-9+*/!?<=>.\-$]*[ \t,]*") => Function, Pop(1);
            Re(r"[ \t,]+") => Function;
            otherwise Pop(1);
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    let lang = common::quoted_multiline(
        lang,
        "Regex",
        '"',
        SpecialString,
        Some((r#"\\[\\"]"#, SpecialChar)),
    );
    common::quoted_multiline(
        lang,
        "String",
        '"',
        String,
        Some((r#"\\(?:[\\'"0abtnfr]|x[0-9A-Fa-f]{1,2})"#, SpecialChar)),
    )
    .build()
}

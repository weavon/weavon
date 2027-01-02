//! Clean-room Scala syntax.

use super::{Ctx, Lang, M, Switch::*, common::*};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::SCALA)
        .list("keywords", KEYWORDS)
        .list("control flow", CONTROL_FLOW)
        .list("builtins", "AnyRef Char Int None Seq Some Unit")
        .list("types", TYPES);
        "Normal", Normal {
            Str("/**/") => Comment;
            Str("/**") => Comment, Push("Documentation");
            use slash_comments;
            use word_list_rules(&[("keywords", Keyword), ("control flow", ControlFlow), ("builtins", BuiltIn), ("types", Extension)]);
            Str("s\"\"\"") => SpecialString, Push("Triple Interpolated String");
            Str("f\"\"\"") => SpecialString, Push("Triple Format String");
            Str("raw\"\"\"") => VerbatimString, Push("Triple Raw String");
            Str("s\"") => SpecialString, Push("Interpolated String");
            Str("f\"") => SpecialString, Push("Format String");
            Str("raw\"") => VerbatimString, Push("Raw String");
            Str("\"\"\"") => String, Push("Triple String");
            Char('"') => String, Push("String");
            Re(r#"'(?:[^'\\]|\\(?:u[0-9A-Fa-f]{4}|[0-7]{1,3}|[btnfr'"\\]))'"#) => Char;
            Char('\'') => Error;
            Re(r"[0-9]+\.\.[0-9]+") => Float;
            Re(r"(?:[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?[fFdD]?") => Float;
            Re(r"0[xX][0-9A-Fa-f]+[lL]?") => BaseN;
            Re(r"[0-9]+[lL]?") => DecVal;
            Re(r"[A-Za-z_]\w*(?=\s*\()") => Function;
            Ident => Normal;
            AnyOf("!#%&()*+,-./:;<=>?[\\]^{|}~") => Operator;
        }
        "Documentation", Normal { use documentation; }
        "Doc Argument", Normal { use doc_argument; }
        "Doc Param Text", Normal { use doc_param_text; }
        "Interpolation", Normal { Char('}') => SpecialString, Pop(1); include "Normal"; }
    };
    let mut lang = contexts! { lang;
        "String", String { use escapes; Char('"') => String, Pop(1); end Pop(1); }
        "Triple String", String { use escapes; Str("\"\"\"") => String, Pop(1); }
    };
    for (name, triple_name, token, rules) in [
        (
            "Interpolated String",
            "Triple Interpolated String",
            SpecialString,
            interpolated as fn(Ctx) -> Ctx,
        ),
        (
            "Format String",
            "Triple Format String",
            SpecialString,
            formatted,
        ),
        (
            "Raw String",
            "Triple Raw String",
            VerbatimString,
            interpolation,
        ),
    ] {
        lang = contexts! { lang;
            name, String { use rules; Char('"') => token, Pop(1); end Pop(1); }
            triple_name, String { use rules; Str("\"\"\"") => token, Pop(1); }
        };
    }
    slash_comment_contexts(lang).build()
}

pub(super) fn documentation(c: Ctx) -> Ctx {
    rules! { c;
        Str("*/") => Comment, Pop(1);
        Char('*') => Comment, Stay, first_non_space;
        Re(r"[ \t]+(?=@(?:param|throws|exception|author|deprecated|return|see|since|version)\b)") => Comment;
        Re(r"@(?:param|throws|exception)\b") => Annotation, Push("Doc Argument");
        Re(r"@(?:author|deprecated|return|see|since|version)\b") => Annotation;
        Char('@') => Comment;
        Spaces => Normal;
        include "##Comments";
    }
}

pub(super) fn doc_argument(c: Ctx) -> Ctx {
    rules! { c;
        Spaces => Comment;
        Ident => Annotation, PopPush(1, "Doc Param Text");
        leave Pop(1);
    }
}

pub(super) fn doc_param_text(c: Ctx) -> Ctx {
    rules! { c;
        Str("*/") => Comment, Pop(2);
        Spaces => Comment, Pop(1);
        leave Pop(1);
    }
}

fn interpolation(c: Ctx) -> Ctx {
    c.rule(M::Str("${"), SpecialString, Push("Interpolation"))
        .rule(M::Re(r"\$[A-Za-z_]\w*"), SpecialString, Stay)
}

fn interpolated(c: Ctx) -> Ctx {
    interpolation(escapes(c))
}

fn formatted(c: Ctx) -> Ctx {
    interpolated(c.rule(
        M::Re(r"\$[A-Za-z_]\w*%[-+ 0#]*[0-9]*(?:\.[0-9]+)?[A-Za-z]"),
        SpecialString,
        Stay,
    ))
}

fn escapes(c: Ctx) -> Ctx {
    c.rule(
        M::Re(r#"\\(?:u[0-9A-Fa-f]{4}|[0-7]{1,3}|[btnfr"'\\])"#),
        Char,
        Stay,
    )
    .rule(M::Re(r"\\."), Error, Stay)
}

const CONTROL_FLOW: &str = "case catch do else finally for if match return throw try while yield";
const TYPES: &str = "
    Any Array Boolean Byte Double Exception Float IllegalArgumentException List Long Map Option
    Serializable Shape Short String Vector
";
const KEYWORDS: &str = "
    abstract class def extends false final forSome implicit import lazy new null object override
    package private protected sealed super this trait true type val var with
";

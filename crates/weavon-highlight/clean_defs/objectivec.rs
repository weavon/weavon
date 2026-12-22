//! Clean-room Objective-C syntax.

use super::{Ctx, Lang, Language, M, Switch::*, c, common::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

#[cold]
pub(crate) fn syntax() -> Syntax {
    family(super::OBJECTIVEC, KEYWORDS, TYPES, DIRECTIVES, true)
}

#[cold]
pub(super) fn family(
    language: Language,
    keywords: &[&str],
    types: &[&str],
    directives: &[&str],
    headers_in_macros: bool,
) -> Syntax {
    let lang = Lang::new(language)
        .list("keywords", keywords)
        .list("control flow", c::CONTROL_FLOW)
        .list("types", types)
        .list("objc directives", directives)
        .context("Normal", Normal, |c| {
            let first = opts().first_non_space();
            let c = slash_comments(
                c.rule_with(M::Re(DEFINE), Preprocessor, Push("Define"), first)
                    .rule_with(M::Char('#'), Preprocessor, Push("Directive"), first),
            );
            word_list_rules(
                c,
                &[
                    ("objc directives", Keyword),
                    ("control flow", Keyword),
                    ("keywords", Keyword),
                    ("types", DataType),
                ],
            )
            .rule(M::Str("@\""), String, Push("String"))
            .rule(M::Char('"'), String, Push("String"))
            .rule(M::Re(CHAR_LITERAL), Char, Stay)
            .rule(M::Re(r"[A-Za-z_]\w*(?=\.[0-9])"), Normal, Push("Point"))
            .rule(
                M::Re(r"(?:[0-9]+\.[0-9]*|\.[0-9]+)(?=\.[0-9])"),
                Float,
                Push("Point"),
            )
            .rule(
                M::Re(r"(?:[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?[fF]?"),
                Float,
                Stay,
            )
            .rule(M::Re(r"0[xX][0-9A-Fa-f]+|0[0-7]+\b"), BaseN, Stay)
            .rule(
                M::Re(r"[0-9]+(?:[uU][lL]{0,2}|[lL]{1,2}[uU]?)?"),
                DecVal,
                Stay,
            )
            .rule(M::Re(r"@\w+"), Normal, Stay)
            .rule(M::Ident, Normal, Stay)
            .rule(M::AnyOf(c::OPERATORS), Operator, Stay)
        })
        // A point after a word or a number does not start a number.
        .context("Point", Operator, |c| {
            c.rule(M::Char('.'), Operator, Pop(1))
        })
        .context("Directive", Preprocessor, |c| directive_body(c, true))
        .context("Define", Preprocessor, |c| {
            directive_body(c, headers_in_macros)
        })
        .context("String", String, |c| {
            c.rule(M::LineContinue('\\'), SpecialChar, Stay)
                .rule(M::Re(ESCAPE), SpecialChar, Stay)
                .rule(M::Char('"'), String, Pop(1))
                .line_end(Pop(1))
        });
    slash_comment_contexts(lang).build()
}

#[cold]
fn directive_body(c: Ctx, literals: bool) -> Ctx {
    let c = if literals {
        slash_comments(c.rule(M::Re(r#"<[^<>]*>|"[^"]*""#), Import, Stay))
    } else {
        c
    };
    c.rule(M::LineContinue('\\'), Preprocessor, Stay)
        .line_end(Pop(1))
}

const DEFINE: &str = r"#\s*define";

pub(super) const ESCAPE: &str = r#"\\(?:[abefnrtv"'?\\]|x[0-9A-Fa-f]+)"#;
pub(super) const CHAR_LITERAL: &str =
    r#"'(?:[^'\\]|\\(?:[abefnrtv"'?\\]|x[0-9A-Fa-f]+|[0-7]{1,3}))'"#;

const TYPES: &[&str] = &[
    "auto", "char", "const", "double", "float", "int", "long", "register", "short", "signed",
    "static", "unsigned", "void", "volatile",
];
const KEYWORDS: &[&str] = &[
    "enum", "extern", "self", "sizeof", "struct", "super", "typedef", "union",
];
const DIRECTIVES: &[&str] = &[
    "@class",
    "@defs",
    "@encode",
    "@end",
    "@implementation",
    "@interface",
    "@private",
    "@protected",
    "@protocol",
    "@public",
    "@selector",
];

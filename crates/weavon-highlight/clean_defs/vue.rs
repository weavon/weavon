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

#[cold]
pub(crate) fn syntax() -> Syntax {
    Lang::new(super::VUE)
        .context("Normal", Normal, |c| {
            c.rule(M::Re(r"<(?=script\b)"), DataType, Push("Script Tag"))
                .rule(M::Re(r"<(?=style\b)"), DataType, Push("Style Tag"))
                .rule(
                    M::Re(r"<(?=(?!(?i:textarea|title)\b)[A-Za-z_:])"),
                    DataType,
                    Push("Tag"),
                )
                .include("FindHTML##HTML")
        })
        .context("Tag", Keyword, |c| {
            c.rule(
                M::Re(r"[A-Za-z_:][\w.:-]*"),
                Keyword,
                PopPush(1, "Attributes"),
            )
        })
        // `@`, which is an error in HTML, starts the name of an event.
        .context("Attributes", Other, |c| {
            c.rule(M::Re("/?>"), DataType, Pop(1))
                .rule(M::Char('='), Operator, Push("Attribute Value##HTML"))
                .rule(M::Re(r#"["<&;]|/(?!>)"#), Error, Stay)
        })
        .context("Script Tag", Keyword, |c| {
            c.rule(M::Str("script"), Keyword, PopPush(1, "Script Attributes"))
        })
        .context("Style Tag", Keyword, |c| {
            c.rule(
                M::Re(r#"style(?=\s+lang=(?:"scss"|'scss'))"#),
                Keyword,
                PopPush(1, "SCSS Attributes"),
            )
            .rule(
                M::Re(r#"style(?=\s+lang=(?:"sass"|'sass'))"#),
                Keyword,
                PopPush(1, "SASS Attributes"),
            )
            .rule(M::Str("style"), Keyword, PopPush(1, "Style Attributes"))
        })
        .context("Script Attributes", Other, |c| {
            attributes(
                c.rule(
                    M::Re(r#"\s+lang=(?="ts"|'ts')"#),
                    Other,
                    PopPush(1, "TypeScript Attributes"),
                )
                .rule(M::Re(r"\s+lang="), Other, Push("Attribute Value")),
                PopPush(1, "Script"),
            )
        })
        .context("TypeScript Attributes", Other, |c| {
            lang_attributes(c, r#""ts"|'ts'"#, "TypeScript")
        })
        .context("Style Attributes", Other, |c| {
            attributes(c, PopPush(1, "Style"))
        })
        .context("SCSS Attributes", Other, |c| {
            lang_attributes(c, r#""scss"|'scss'"#, "SCSS")
        })
        .context("SASS Attributes", Other, |c| {
            lang_attributes(c, r#""sass"|'sass'"#, "SASS")
        })
        .context("Attribute Value", Normal, |c| {
            c.rule(M::Spaces, Normal, Stay)
                .rule(M::Re(r#""[^"]*"|'[^']*'|[^\s>]+"#), String, Pop(1))
                .fallthrough(Pop(1))
        })
        .context("Script", Normal, |c| {
            block(c, SCRIPT_END, "Normal##JavaScript")
        })
        .context("TypeScript", Normal, |c| {
            block(c, SCRIPT_END, "Normal##TypeScript")
        })
        .context("Style", Normal, |c| block(c, STYLE_END, "##CSS"))
        .context("SCSS", Normal, |c| block(c, STYLE_END, "##SCSS"))
        .context("SASS", Normal, |c| block(c, STYLE_END, "##SASS"))
        .build()
}

#[cold]
fn attributes(c: Ctx, close: Switch) -> Ctx {
    c.rule(M::Str("/>"), DataType, Pop(1))
        .rule(M::Char('>'), DataType, close)
        .rule(M::Char('='), Operator, Push("Attribute Value"))
        .rule(M::Spaces, Other, Stay)
}

/// The attributes of a tag whose `lang` attribute has the value `value`.
/// The block after the tag is the context `block`.
#[cold]
fn lang_attributes(c: Ctx, value: &'static str, block: &'static str) -> Ctx {
    let c = c
        .rule(M::Re(r"\s+lang="), Other, Stay)
        .rule(M::Re(value), String, Stay);
    attributes(c, PopPush(1, block))
}

#[cold]
fn block(c: Ctx, end: &'static str, syntax: &'static str) -> Ctx {
    c.rule(M::Re(end), DataType, PopPush(1, "End Tag##HTML"))
        .include(syntax)
}

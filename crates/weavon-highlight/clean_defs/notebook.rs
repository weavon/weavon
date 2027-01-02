//! Clean-room R Markdown and Quarto syntaxes.
//!
//! A fence rule captures the opening delimiter run as `%1`. Both fence
//! rules match at the first character of the line that is not a space, and
//! the spaces at the end of a fence line are tokens of the next context.

use super::{Ctx, Lang, Language, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::{self, *};

pub(crate) fn rmarkdown() -> Syntax {
    notebook(super::RMARKDOWN, false)
}

pub(crate) fn quarto() -> Syntax {
    notebook(super::QUARTO, true)
}

fn notebook(language: Language, quarto: bool) -> Syntax {
    let lang = contexts! { Lang::new(language);
        "Start", Normal {
            Re(r"^---[ \t]*$") => Normal, Push("Front Matter");
            otherwise Push("Markdown");
            empty Push("Markdown");
        }
        "Front Matter", Attribute {
            Re(r"^(?:---|\.\.\.)[ \t]*$") => Normal, PopPush(1, "Markdown");
            include "Collection Rules##YAML";
            otherwise Push("Lvl0Text##YAML");
        }
        "Markdown", Normal {
            use |c| {
                let c = c.rule(M::Re(r"[ \t]+(?=```|~~~)"), Normal, Stay);
                let c = if quarto {
                    let c = fence(
                        c,
                        r"(```)\{python(?:[ \t,][^}]*)?\}",
                        RegionMarker,
                        "Python Chunk",
                    );
                    let c = fence(c, r"(`{3,})[ \t]*python[ \t]*$", Information, "Python Code");
                    fence(c, r"(`{3,})[ \t]*r[ \t]*$", Information, "R Code")
                        .rule(
                            M::Re(r"`\{python\}(?=[ \t])"),
                            RegionMarker,
                            Push("Inline Python"),
                        )
                        .rule(M::Re(r"`\{r\}(?=[ \t])"), RegionMarker, Push("Inline R"))
                } else {
                    c
                };
                // Only R Markdown permits more backticks after the three that
                // `%1` captures.
                let r_chunk = if quarto {
                    r"(```)\{r(?:[ \t,][^}]*)?\}"
                } else {
                    r"(`{3})`*\{r(?:[ \t,][^}]*)?\}"
                };
                let c = fence(c, r_chunk, RegionMarker, "R Chunk");
                let c = fence(
                    c,
                    r"(`{3,})[ \t]*(?:bash|sh|shell)[ \t]*$",
                    Information,
                    "Bash Chunk",
                );
                fence(c, r"(`{3,}|~{3,}).*", Information, "Plain Chunk")
                    .rule(M::Re(r"`r(?=[ \t])"), RegionMarker, Push("Inline R"))
                    .include("Normal Text##Markdown")
            };
        }
        "Inline R", Normal { use inline("##R Script"); }
        "R Chunk", Normal { use chunk_end; if quarto => { use options; }; include "##R Script"; }
        "Bash Chunk", Normal { use block_end; include "##Bash"; otherwise Push("Command##Bash"); }
        "Plain Chunk", Information { use block_end; }
    };

    let lang = if quarto {
        contexts! { lang;
            "Inline Python", Normal { use inline("##Python"); }
            "R Code", Normal { use block_end; use options; include "##R Script"; }
            "Python Code", Normal { use block_end; use options; include "##Python"; }
            "Python Chunk", Normal { use chunk_end; use options; include "##Python"; }
        }
    } else {
        lang
    };
    lang.build()
}

fn options(c: Ctx) -> Ctx {
    c.rule_with(M::Re(r"#\|.*"), Comment, Stay, opts().first_non_space())
}

fn inline(c: Ctx, syntax: &'static str) -> Ctx {
    rules! { c;
        Char('`') => RegionMarker, Pop(1);
        include syntax;
        end Pop(1);
    }
}

fn fence(c: Ctx, pattern: &'static str, attr: TokenType, chunk: &'static str) -> Ctx {
    c.rule_with(M::Re(pattern), attr, Push(chunk), opts().first_non_space())
}

/// The end of a `{r}` or `{python}` chunk: the opening run and more
/// backticks.
fn chunk_end(c: Ctx) -> Ctx {
    fence_end(c, r"%1`*(?=[ \t]*$)", RegionMarker)
}

/// The end of a fenced code block: the opening run and more backticks or
/// tildes.
fn block_end(c: Ctx) -> Ctx {
    fence_end(c, r"%1[`~]*(?=[ \t]*$)", Information)
}

fn fence_end(c: Ctx, pattern: &'static str, attr: TokenType) -> Ctx {
    c.dynamic().rule_with(
        M::Re(pattern),
        attr,
        Pop(1),
        opts().dynamic().first_non_space(),
    )
}

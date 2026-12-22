//! Clean-room Markdown, from the CommonMark specification and black-box
//! runs of the oracle. `Org Mode` includes the context `Normal Text`. The
//! first lines of a document can be metadata; a block quote lasts to the
//! next empty line.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

#[cold]
pub(crate) fn syntax() -> Syntax {
    let lang = Lang::new(super::MARKDOWN)
        // Metadata lines at the start of the document, or front matter.
        .context("Start", Normal, |c| {
            c.rule(M::Re("^---$"), Comment, Push("Front Matter"))
                .rule(M::Re(METADATA_KEY), Annotation, Push("Metadata Value"))
                .rule_with(
                    M::Re(CODE_LINE),
                    Normal,
                    Push("Document"),
                    opts().lookahead(),
                )
                .fallthrough(Push("Normal Text"))
                .line_empty(Push("Document"))
        })
        // The text of a document that starts with an empty or a code line.
        .context("Document", Normal, |c| {
            c.rule(M::Re(CODE_LINE), Information, Stay)
                .fallthrough(PopPush(1, "Normal Text"))
        })
        .context("Metadata Value", Comment, |c| c.line_end(Pop(1)))
        .context("Front Matter", Comment, |c| {
            c.rule(
                M::Re(r"^(?:---|\.\.\.)$"),
                Comment,
                PopPush(1, "Normal Text"),
            )
            .rule(M::Re(METADATA_KEY), Annotation, Push("Metadata Value"))
        })
        .context("Normal Text", Normal, |c| {
            let c = c.rule(M::Re(RULE), Normal, Stay).rule_with(
                M::Re(LIST_MARKER),
                Normal,
                Push("List"),
                opts().lookahead(),
            );
            block_quote(table_row(blocks(c)))
                .include("Inline")
                .line_empty(Push("After Empty Line"))
        })
        .context("After Empty Line", Normal, |c| {
            c.rule(M::Re(CODE_LINE), Information, Stay)
                .fallthrough(Pop(1))
        })
        // The items of a list, to a heading or to a line that starts in the
        // first column after an empty line.
        .context("List", Normal, |c| {
            let c = c
                .rule(M::Re(RULE), Normal, Pop(1))
                .rule(M::Re(r"^=+\s*$"), Normal, Stay)
                .rule(M::Re(BULLET), SpecialString, Push("List Item"))
                .rule(M::Re(LIST_MARKER), SpecialString, Stay)
                .rule_with(M::Re("^#"), Normal, Pop(1), opts().lookahead());
            block_quote(blocks(c))
                .include("Inline")
                .line_empty(Push("List After Empty Line"))
        })
        .context("List After Empty Line", Normal, |c| {
            c.rule_with(M::Re(LIST_MARKER), Normal, Pop(1), opts().lookahead())
                .rule_with(M::Re(r"^\S"), Normal, Pop(2), opts().lookahead())
                .fallthrough(Pop(1))
        })
        .context("List Item", Normal, |c| {
            c.rule(M::Re(r"\[(?: \](?=\s+\S)|x\](?=\s))"), Variable, Pop(1))
                .rule_with(
                    M::Char('|'),
                    Normal,
                    PopPush(1, "Table Row"),
                    opts().lookahead(),
                )
                .fallthrough(Pop(1))
                .line_end(Pop(1))
        })
        .context("Table Row", Normal, |c| {
            cells(c).include("Inline").line_end(Pop(1))
        })
        // A list item ends a block quote.
        .context("Block Quote", Attribute, |c| {
            let c = c.rule_with(M::Re(LIST_MARKER), Normal, Pop(1), opts().lookahead());
            text(cells(blocks(c)), Attribute)
                .include("Inline")
                .line_empty(PopPush(1, "After Empty Line"))
        })
        .context("Inline", Normal, |c| {
            text(c, Normal)
                .rule(M::Re("``.*?``|`[^`]+`(?!`)"), Information, Stay)
                .rule(
                    M::Re(r"<(?:(?:https?|ftps?|mailto):[^>\s]*|[^>\s@]+@[^>\s]+)>"),
                    Other,
                    Stay,
                )
                .rule(M::Re(IMAGE), Alert, Stay)
                .rule(M::Re(r"\[\^[^\]]+\]"), Other, Stay)
                .rule(M::Str("[]"), Normal, Stay)
                .rule(M::Re(r"\[\s+\]"), Comment, Stay)
                .rule(M::Re(r"\[(?=[^\]]*\])"), Comment, Push("Link Text"))
                .rule(M::Str("<!--"), Comment, Push("HTML Comment"))
                .rule(
                    M::Re(r"<(?=[A-Za-z][\w.:-]*(?:\s|/?>|$))"),
                    DataType,
                    Push("Tag##HTML"),
                )
                .rule(M::Re("</(?=[A-Za-z])"), DataType, Push("End Tag##HTML"))
                .rule(
                    M::Re(r"&(?:#[0-9]+|#[xX][0-9A-Fa-f]+|[A-Za-z]\w*);"),
                    DecVal,
                    Stay,
                )
                .rule(M::Re(r"\\[\\`*_{}\[\]()#+\-.!|<>~]"), SpecialChar, Stay)
        })
        .context("Link Text", Other, |c| {
            c.rule(M::Re(IMAGE), Alert, Stay)
                .rule(M::Re(r"\\.|\[[^\]]*\]"), Other, Stay)
                .rule(M::Re(r"\](?:\([^)]*\)|\[[^\]]*\])?"), Comment, Pop(1))
        })
        .context("HTML Comment", Comment, |c| {
            c.rule(M::Str("-->"), Comment, Pop(1))
        })
        .context("Fence", Information, |c| {
            c.dynamic().rule_with(
                M::Re(r"^\s*%1[`~]*\s*$"),
                Information,
                Pop(1),
                opts().dynamic(),
            )
        });
    FENCES
        .iter()
        .fold(lang, |lang, (_, context, syntax)| {
            lang.context(context, Normal, |c| {
                let c = fence_end(c);
                let c = if *syntax == "##Bash" {
                    c.rule_with(
                        M::Re(super::bash::KEEPS_FENCE),
                        Normal,
                        PopPush(1, "Start##Bash"),
                        opts().lookahead(),
                    )
                } else {
                    c
                };
                let c = c.include(syntax);
                match fallthrough(syntax) {
                    Some(target) => c.fallthrough(Push(target)),
                    None if *syntax == "Normal Text" => c.line_empty(Push("After Empty Line")),
                    None => c,
                }
            })
        })
        .build()
}

/// The block rules at the start of a line.
#[cold]
fn blocks(c: Ctx) -> Ctx {
    let c = c.rule(M::Re(r"^\s+(?=```|~~~)"), Normal, Stay);
    let c = FENCES.iter().fold(c, |c, (language, context, _)| {
        let start = format!(r"(`{{3,}}|~{{3,}})\s*(?i:{language})\s*$");
        c.rule_pattern_with(start, Information, Push(context), opts().first_non_space())
    });
    c.rule_with(
        M::Re("(`{3,}|~{3,}).*$"),
        Information,
        Push("Fence"),
        opts().first_non_space(),
    )
    .rule(M::Re(r"^#{1,6}\s.*$"), Function, Stay)
    .rule(M::Re(r"^==+\s*$"), Function, Stay)
    .rule(M::Re(r"^\s+(?=\[[^\]]+\]:\s)"), Normal, Stay)
    .rule_with(
        M::Re(concat!(
            r"\[[^\]]+\]:\s+",
            r#"(?:(?:https?://|#)\S*\s*(?:"[^"]*"\s*)?)?"#
        )),
        Other,
        Stay,
        opts().first_non_space(),
    )
}

#[cold]
fn block_quote(c: Ctx) -> Ctx {
    c.rule(M::Re(r"^\s*>"), Attribute, Push("Block Quote"))
}

#[cold]
fn table_row(c: Ctx) -> Ctx {
    c.rule_with(
        M::Char('|'),
        Normal,
        Push("Table Row"),
        opts().first_non_space().lookahead(),
    )
}

/// The words and the emphasis, which hides the markup in it.
#[cold]
fn text(c: Ctx, attr: crate::token::TokenType) -> Ctx {
    c.rule(M::Re(r"[A-Za-z0-9]\w*"), attr, Stay)
        .rule(M::Re(EMPHASIS), attr, Stay)
}

/// The `|` before a cell, with the dashes of a delimiter row.
#[cold]
fn cells(c: Ctx) -> Ctx {
    c.rule(M::Re(r"\|(?:\s*:?-{3,}:?)?"), Preprocessor, Stay)
}

/// The end of a fence, which has the character and at least the length of
/// its start.
#[cold]
fn fence_end(c: Ctx) -> Ctx {
    c.dynamic()
        .rule_with(
            M::Re(r"^\s+(?=%1[`~]*\s*$)"),
            Normal,
            Stay,
            opts().dynamic(),
        )
        .rule_with(
            M::Re(r"%1[`~]*(?=\s*$)"),
            Information,
            Pop(1),
            opts().dynamic().first_non_space(),
        )
}

/// A thematic break.
const RULE: &str = r"^\s*(?:-[ \t]*-[ \t]*-[- \t]*|\*[ \t]*\*[ \t]*\*[* \t]*)$";

const EMPHASIS: &str = concat!(
    r"\*\*(?=\S)(?:\\.|[^*\\]|\*(?!\*))*\*\*|\*(?=[^\s*])(?:\\.|[^*\\]|\*\*)*\*",
    r"|__(?=\S)(?:\\.|[^_\\]|_(?!_))*__(?!\w)|_(?=[^\s_])(?:\\.|[^_\\]|__)*_(?!\w)",
    r"|~~(?=\S)(?:\\.|[^~\\])*~~"
);

const CODE_LINE: &str = r"^(?: {4,}|\t).*$";

const BULLET: &str = r"^\s*[-*+][ \t]+";

const LIST_MARKER: &str = r"^\s*(?:[-*+]|[0-9]+\.)[ \t]+";

/// The context that an includer of a start context falls through to, as
/// `Org Mode` does: the start rules of these syntaxes do not match all text.
pub(super) fn fallthrough(include: &str) -> Option<&'static str> {
    match include {
        "##Bash" => Some("Command##Bash"),
        "##Zsh" => Some("Command##Zsh"),
        "##YAML" => Some("Lvl0Text##YAML"),
        "base##Raku" => Some("term##Raku"),
        _ => None,
    }
}

const METADATA_KEY: &str = r"^[A-Za-z0-9][\w -]*:(?=\s|$)";

const IMAGE: &str = r"!\[[^\]]*\](?:\([^)]*\)|\[[^\]]*\])";

/// The languages of fenced code blocks: the names, the context of the
/// content, and the embedded syntax.
const FENCES: [(&str, &str, &str); 37] = [
    ("markdown|md", "Fence Markdown", "Normal Text"),
    ("sh|bash|shell|nix", "Fence Bash", "##Bash"),
    ("zsh", "Fence Zsh", "##Zsh"),
    ("c|h", "Fence C", "##C"),
    (r"c\+\+|cc|cpp|cxx|hpp|ino", "Fence C++", "##C++"),
    ("cs|csharp", "Fence C#", "##C#"),
    ("cmake", "Fence CMake", "##CMake"),
    ("css", "Fence CSS", "##CSS"),
    ("desktop", "Fence desktop", "##desktop"),
    ("email", "Fence Email", "##Email"),
    ("go|golang", "Fence Go", "##Go"),
    ("hamlet", "Fence Hamlet", "##Hamlet"),
    ("haskell|hs", "Fence Haskell", "##Haskell"),
    ("html|htm|xhtml", "Fence HTML", "##HTML"),
    ("ini", "Fence INI Files", "##INI Files"),
    ("java", "Fence Java", "##Java"),
    ("javascript|js", "Fence JavaScript", "Normal##JavaScript"),
    (
        "jsx|tsx",
        "Fence JavaScript React (JSX)",
        "Normal##JavaScript React (JSX)",
    ),
    ("json|json5", "Fence JSON", "##JSON"),
    (
        "mustache|handlebars|hbs",
        "Fence Mustache/Handlebars (HTML)",
        "##Mustache/Handlebars (HTML)",
    ),
    ("matlab", "Fence Matlab", "##Matlab"),
    ("nim", "Fence Nim", "##Nim"),
    ("perl|pl", "Fence Perl", "##Perl"),
    ("php[345]?", "Fence PHP/PHP", "phpsource##PHP/PHP"),
    ("python[23]?|py", "Fence Python", "##Python"),
    ("qml", "Fence QML", "Normal##QML"),
    ("r", "Fence R Script", "##R Script"),
    ("raku|perl6", "Fence Raku", "base##Raku"),
    ("rest|rst", "Fence reStructuredText", "##reStructuredText"),
    ("erb", "Fence Ruby/Rails/RHTML", "##Ruby/Rails/RHTML"),
    ("ruby|rb", "Fence Ruby", "##Ruby"),
    ("rust|rs", "Fence Rust", "##Rust"),
    ("sql|mysql", "Fence SQL (MySQL)", "##SQL (MySQL)"),
    ("toml", "Fence TOML", "##TOML"),
    ("typescript|ts", "Fence TypeScript", "Normal##TypeScript"),
    ("xml|jsp|rss|svg|wsdl|xsd", "Fence XML", "##XML"),
    ("yaml|yml", "Fence YAML", "##YAML"),
];

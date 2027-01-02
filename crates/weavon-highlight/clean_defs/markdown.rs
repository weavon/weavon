//! Clean-room Markdown, from the CommonMark specification and black-box
//! runs of the oracle. `Org Mode` includes the context `Normal Text`. The
//! first lines of a document can be metadata; a block quote lasts to the
//! next empty line.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::MARKDOWN);
        // Metadata lines at the start of the document, or front matter.
        "Start", Normal {
            Re("^---$") => Comment, Push("Front Matter");
            Re(METADATA_KEY) => Annotation, Push("Metadata Value");
            Re(CODE_LINE) => Normal, Push("Document"), lookahead;
            otherwise Push("Normal Text");
            empty Push("Document");
        }
        "Document", Normal { Re(CODE_LINE) => Information; otherwise PopPush(1, "Normal Text"); }
        "Metadata Value", Comment { end Pop(1); }
        "Front Matter", Comment {
            Re(r"^(?:---|\.\.\.)$") => Comment, PopPush(1, "Normal Text");
            Re(METADATA_KEY) => Annotation, Push("Metadata Value");
        }
        "Normal Text", Normal {
            Re(THEMATIC_BREAK) => Normal;
            Re(LIST_MARKER) => Normal, Push("List"), lookahead;
            use blocks;
            use table_row;
            use block_quote;
            include "Inline";
            empty Push("After Empty Line");
        }
        "After Empty Line", Normal { Re(CODE_LINE) => Information; otherwise Pop(1); }
        "List", Normal {
            Re(THEMATIC_BREAK) => Normal, Pop(1);
            Re(r"^=+\s*$") => Normal;
            Re(BULLET) => SpecialString, Push("List Item");
            Re(LIST_MARKER) => SpecialString;
            Re("^#") => Normal, Pop(1), lookahead;
            use blocks;
            use block_quote;
            include "Inline";
            empty Push("List After Empty Line");
        }
        "List After Empty Line", Normal {
            Re(LIST_MARKER) => Normal, Pop(1), lookahead;
            Re(r"^\S") => Normal, Pop(2), lookahead;
            otherwise Pop(1);
        }
        "List Item", Normal {
            Re(r"\[(?: \](?=\s+\S)|x\](?=\s))") => Variable, Pop(1);
            Char('|') => Normal, PopPush(1, "Table Row"), lookahead;
            leave Pop(1);
        }
        "Table Row", Normal { use cells; include "Inline"; end Pop(1); }
        // A list item ends a block quote.
        "Block Quote", Attribute {
            Re(LIST_MARKER) => Normal, Pop(1), lookahead;
            use blocks;
            use cells;
            use text(Attribute);
            include "Inline";
            empty PopPush(1, "After Empty Line");
        }
        "Inline", Normal {
            use text(Normal);
            Re("``.*?``|`[^`]+`(?!`)") => Information;
            Re(r"<(?:(?:https?|ftps?|mailto):[^>\s]*|[^>\s@]+@[^>\s]+)>") => Other;
            Re(IMAGE) => Alert;
            Re(r"\[\^[^\]]+\]") => Other;
            Str("[]") => Normal;
            Re(r"\[\s+\]") => Comment;
            Re(r"\[(?=[^\]]*\])") => Comment, Push("Link Text");
            Str("<!--") => Comment, Push("HTML Comment");
            Re(r"<(?=[A-Za-z][\w.:-]*(?:\s|/?>|$))") => DataType, Push("Tag##HTML");
            Re("</(?=[A-Za-z])") => DataType, Push("End Tag##HTML");
            Re(r"&(?:#[0-9]+|#[xX][0-9A-Fa-f]+|[A-Za-z]\w*);") => DecVal;
            Re(r"\\[\\`*_{}\[\]()#+\-.!|<>~]") => SpecialChar;
        }
        "Link Text", Other {
            Re(IMAGE) => Alert;
            Re(r"\\.|\[[^\]]*\]") => Other;
            Re(r"\](?:\([^)]*\)|\[[^\]]*\])?") => Comment, Pop(1);
        }
        "HTML Comment", Comment { Str("-->") => Comment, Pop(1); }
        "Fence", Information { dynamic; Re(r"^\s*%1[`~]*\s*$") => Information, Pop(1), dynamic; }
    };
    FENCES
        .iter()
        .fold(lang, |lang, (_, context, syntax)| {
            contexts! { lang;
                context, Normal {
                    use |c| {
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
                    };
                }
            }
        })
        .build()
}

/// The block rules at the start of a line.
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

fn block_quote(c: Ctx) -> Ctx {
    c.rule(M::Re(r"^\s*>"), Attribute, Push("Block Quote"))
}

fn table_row(c: Ctx) -> Ctx {
    c.rule_with(
        M::Char('|'),
        Normal,
        Push("Table Row"),
        opts().first_non_space().lookahead(),
    )
}

fn text(c: Ctx, attr: crate::token::TokenType) -> Ctx {
    c.rule(M::Re(r"[A-Za-z0-9]\w*"), attr, Stay)
        .rule(M::Re(EMPHASIS), attr, Stay)
}

fn cells(c: Ctx) -> Ctx {
    c.rule(M::Re(r"\|(?:\s*:?-{3,}:?)?"), Preprocessor, Stay)
}

fn fence_end(c: Ctx) -> Ctx {
    rules! { c;
        dynamic;
        Re(r"^\s+(?=%1[`~]*\s*$)") => Normal, Stay, dynamic;
        Re(r"%1[`~]*(?=\s*$)") => Information, Pop(1), dynamic.first_non_space;
    }
}

const THEMATIC_BREAK: &str = r"^\s*(?:-[ \t]*-[ \t]*-[- \t]*|\*[ \t]*\*[ \t]*\*[* \t]*)$";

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

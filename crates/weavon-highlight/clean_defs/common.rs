//! Shared clean-room syntax builder helpers for common comment, string, and
//! keyword-list patterns.

use super::{Ctx, Lang, M, Switch::*};
use crate::token::TokenType::{self, *};

/// Adds `//` and `/*` comment entry rules pointing to `"Line Comment"` and
/// `"Block Comment"`. Pair with [`slash_comment_contexts`].
pub(crate) fn slash_comments(c: Ctx) -> Ctx {
    c.rule(M::Str("//"), Comment, Push("Line Comment")).rule(
        M::Str("/*"),
        Comment,
        Push("Block Comment"),
    )
}

/// Adds `"Line Comment"` and `"Block Comment"` contexts with `##Comments`
/// alert highlighting.
pub(crate) fn slash_comment_contexts(lang: Lang) -> Lang {
    contexts! { line_comment_context(lang, "Line Comment");
        "Block Comment", Comment {
            Spaces => Comment;
            Str("*/") => Comment, Pop(1);
            include "##Comments";
        }
    }
}

/// Adds a `#` line comment rule pointing to `"Hash Comment"`. Pair with
/// [`hash_comment_context`].
pub(crate) fn hash_comment(c: Ctx) -> Ctx {
    c.rule(M::Char('#'), Comment, Push("Hash Comment"))
}

/// Adds the `"Hash Comment"` line-comment context with `##Comments`.
pub(crate) fn hash_comment_context(lang: Lang) -> Lang {
    line_comment_context(lang, "Hash Comment")
}

/// Adds a rule matching `marker` and pushing the line-comment context `target`.
pub(crate) fn line_comment(c: Ctx, marker: &'static str, target: &'static str) -> Ctx {
    c.rule(M::Str(marker), Comment, Push(target))
}

/// Adds a line-comment context named `name` with `##Comments` alert words.
pub(crate) fn line_comment_context(lang: Lang, name: &str) -> Lang {
    contexts! { lang;
        name, Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
    }
}

/// Adds a nestable block-comment context `name` delimited by `open` and `close`.
pub(crate) fn nested_comment(
    lang: Lang,
    name: &'static str,
    open: &'static str,
    close: &'static str,
) -> Lang {
    contexts! { lang;
        name, Comment {
            Spaces => Comment;
            Str(open) => Comment, Push(name);
            Str(close) => Comment, Pop(1);
            include "##Comments";
        }
    }
}

/// Adds a single-line quoted string context with an optional escape regex.
pub(crate) fn quoted(
    lang: Lang,
    name: &str,
    quote: char,
    attr: TokenType,
    escape: Option<(&'static str, TokenType)>,
) -> Lang {
    contexts! { lang;
        name, attr {
            use |c| {
                let c = match escape {
                    Some((pattern, esc_attr)) => c.rule(M::Re(pattern), esc_attr, Stay),
                    None => c,
                };
                c.rule(M::Char(quote), attr, Pop(1)).line_end(Pop(1))
            };
        }
    }
}

/// Adds a multi-line quoted string context with an optional escape regex.
pub(crate) fn quoted_multiline(
    lang: Lang,
    name: &str,
    quote: char,
    attr: TokenType,
    escape: Option<(&'static str, TokenType)>,
) -> Lang {
    contexts! { lang;
        name, attr {
            use |c| {
                let c = match escape {
                    Some((pattern, esc_attr)) => c.rule(M::Re(pattern), esc_attr, Stay),
                    None => c,
                };
                c.rule(M::Char(quote), attr, Pop(1))
            };
        }
    }
}

/// Adds case-sensitive `M::Kw` rules for each `(list_name, token_type)` pair
/// in order.
pub(crate) fn word_list_rules(mut c: Ctx, lists: &[(&'static str, TokenType)]) -> Ctx {
    for &(list, attr) in lists {
        c = c.rule(M::Kw(list), attr, Stay);
    }
    c
}

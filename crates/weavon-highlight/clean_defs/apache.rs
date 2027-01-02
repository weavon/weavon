//! Clean-room Apache Configuration syntax.

use super::{Lang, M, Switch::*, common, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

const DIRECTIVES: &str = "
    AllowOverride AuthType ExpiresActive LogLevel Options RewriteEngine SSLEngine Timeout
    UseCanonicalName
";
const OPTIONS: &str = "
    All AuthConfig Digest ETag ExecCGI FileInfo FollowSymLinks Full Includes IncludesNOEXEC Indexes
    Limit MultiViews None OS Off On Options Prod ProductOnly Script SymLinksIfOwnerMatch
";

pub(crate) fn syntax() -> Syntax {
    let start = opts().first_non_space();
    let lang = contexts! { Lang::new(super::APACHE)
        .list("directives", DIRECTIVES)
        .list("options", OPTIONS);
        "Normal", Normal {
            Char('#') => Comment, Push("Hash Comment"), with start;
            Re(r"</[\w-]+>") => Function, Push("After Tag"), with start;
            Re(r"<[\w-]+") => Function, Push("Tag"), with start;
            KwI("directives") => Extension, Push("Options"), with start;
            Re(r"[A-Za-z][\w-]*(?=\s)") => Normal, Push("Arguments"), with start;
        }
        "Tag", Attribute { Char('>') => Function, PopPush(1, "After Tag"); end Pop(1); }
        "After Tag", Error { Spaces => Normal; end Pop(1); }
        "Arguments", String { Re(r"#.*") => Error; end Pop(1); }
        "Options", Char {
            words_i "options" Keyword;
            Re(r"[+-](?=[a-z])") => Keyword, Push("Signed Option"), insensitive;
            Re(r"[0-9]+(?:\.[0-9]+)?") => Float;
            Re(r"#.*") => Error;
            end Pop(1);
        }
        "Signed Option", Char { KwI("options") => Keyword, Pop(1); otherwise Pop(1); }
    };
    common::hash_comment_context(lang).build()
}

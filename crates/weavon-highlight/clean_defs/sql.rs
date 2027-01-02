//! Clean-room SQL, from the SQL standard, the MySQL and PostgreSQL
//! reference manuals and black-box runs of the oracle. One builder makes
//! `SQL`, `SQL (MySQL)` and `SQL (PostgreSQL)`. The start context of each
//! is `Normal`: `COBOL`, `SAS` and `Org Mode` include it. Keywords compare
//! without case. The word lists hold the words of the public references
//! that the oracle highlights with each attribute.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

mod keywords;
mod postgresql;

use keywords::{
    MYSQL_CONTROL_FLOW, MYSQL_FUNCTIONS, MYSQL_KEYWORDS, MYSQL_TYPES, SQL_CONTROL_FLOW,
    SQL_FUNCTIONS, SQL_KEYWORDS, SQL_TYPES,
};
use postgresql::{
    POSTGRESQL_CONTROL_FLOW, POSTGRESQL_FUNCTIONS, POSTGRESQL_KEYWORDS, POSTGRESQL_TYPES,
};
#[derive(Clone, Copy, PartialEq)]
enum Dialect {
    Standard,
    MySql,
    PostgreSql,
}

/// The extensions of the SQL languages.
pub(super) const EXTENSIONS: &[&str] = &["*.sql", "*.ddl", "*.DDL"];

pub(crate) fn sql() -> Syntax {
    family(super::SQL, Dialect::Standard)
}

pub(crate) fn mysql() -> Syntax {
    family(super::MYSQL, Dialect::MySql)
}

pub(crate) fn postgresql() -> Syntax {
    family(super::POSTGRESQL, Dialect::PostgreSql)
}

fn family(language: super::Language, dialect: Dialect) -> Syntax {
    let (keywords, control_flow, functions, types) = match dialect {
        Dialect::Standard => (SQL_KEYWORDS, SQL_CONTROL_FLOW, SQL_FUNCTIONS, SQL_TYPES),
        Dialect::MySql => (
            MYSQL_KEYWORDS,
            MYSQL_CONTROL_FLOW,
            MYSQL_FUNCTIONS,
            MYSQL_TYPES,
        ),
        Dialect::PostgreSql => (
            POSTGRESQL_KEYWORDS,
            POSTGRESQL_CONTROL_FLOW,
            POSTGRESQL_FUNCTIONS,
            POSTGRESQL_TYPES,
        ),
    };
    let lang = contexts! { Lang::new(language)
        .list("keywords", keywords)
        .list("control flow", control_flow)
        .list("functions", functions)
        .list("types", types);
        "Normal", Normal { use normal(dialect); }
        "Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "Block Comment", Comment {
            if dialect == Dialect::PostgreSql => { Str("/*") => Comment, Push("Block Comment"); };
            Spaces => Comment;
            Str("*/") => Comment, Pop(1);
            include "##Comments";
        }
        // A line that starts with `@` runs a script in SQL*Plus.
        "Script", Other { end Pop(1); }
        "Call", Normal {
            KwI("functions") => Function, Pop(1);
            Re(r"[A-Za-z_][\w$]*") => Normal, Pop(1);
            otherwise Pop(1);
        }
    };
    let lang = match dialect {
        Dialect::Standard => contexts! { lang;
            "String", String {
                Re(r#"\\[nrtbafv0\\"]"#) => Char;
                Str("''") => Char;
                Char('\'') => String, Pop(1);
            }
            "Identifier", Other {
                Char('"') => Other, Pop(1);
                Re(r#"\\[nrtbafv0\\"]"#) => Char;
                end Pop(1);
            }
        },
        Dialect::MySql => contexts! { lang;
            "String", String {
                Re(r#"\\[nrtbafv0\\"']"#) => Char;
                Str("''") => String;
                Char('\'') => String, Pop(1);
            }
            "Double String", String {
                Re(r#"\\[nrtbafv0\\"']"#) => Char;
                Str("\"\"") => String;
                Char('"') => String, Pop(1);
            }
            "Backtick String", String { Char('`') => String, Pop(1); }
        },
        Dialect::PostgreSql => contexts! { lang;
            "String", VerbatimString { Str("''") => Char; Char('\'') => String, Pop(1); }
            "Escape String", String {
                Re(r"\\.") => Char;
                Str("''") => Char;
                Char('\'') => String, Pop(1);
            }
            "Identifier", Other { Str("\"\"") => Char; Char('"') => Other, Pop(1); }
            // The body of a function: code between two equal tags.
            "Dollar Body Start", Normal {
                Spaces => Normal;
                Re(r"\$([A-Za-z_]\w*|)\$") => Function, PopPush(1, "Dollar Body");
                otherwise Pop(1);
            }
            "Dollar Body", Normal {
                dynamic;
                Re(r"\$%1\$") => Function, Pop(1), dynamic;
                include "Normal";
            }
            // `$tag$ ... $tag$`: the end tag is the start tag.
            "Dollar String", VerbatimString { dynamic; Re(r"\$%1\$") => Operator, Pop(1), dynamic; }
        },
    };
    lang.build()
}

fn normal(c: Ctx, dialect: Dialect) -> Ctx {
    let c = c
        .rule(M::Re("^@.*"), Other, Stay)
        .rule(M::Str("--"), Comment, Push("Comment"))
        .rule(M::Str("/*"), Comment, Push("Block Comment"));
    let c = match dialect {
        Dialect::Standard => c
            .rule(M::Char('\''), String, Push("String"))
            .rule(M::Char('"'), Other, Push("Identifier"))
            .rule(M::Re("0[xX][0-9A-Fa-f]+"), BaseN, Stay),
        Dialect::MySql => c
            .rule(M::Char('#'), Comment, Push("Comment"))
            .rule(M::Char('\''), String, Push("String"))
            .rule(M::Char('"'), String, Push("Double String"))
            .rule(M::Char('`'), String, Push("Backtick String"))
            .rule(M::Re("0[xX][0-9A-Fa-f]+"), BaseN, Stay),
        Dialect::PostgreSql => c
            .rule(M::Re("[Ee]'"), String, Push("Escape String"))
            .rule(M::Char('\''), VerbatimString, Push("String"))
            .rule(M::Char('"'), Other, Push("Identifier"))
            .rule_with(
                M::Re(r"CREATE\s+(?:OR\s+REPLACE\s+)?FUNCTION\b"),
                Keyword,
                Stay,
                opts().insensitive(),
            )
            .rule_with(
                M::Re(r"DO\s+\$([A-Za-z_]\w*|)\$"),
                Keyword,
                Push("Dollar Body"),
                opts().insensitive(),
            )
            .rule_with(
                M::Re(r"AS\b(?=\s+\$(?:[A-Za-z_]\w*)?\$)"),
                Keyword,
                Push("Dollar Body Start"),
                opts().insensitive(),
            )
            .rule(M::Re(r"\$([^$\n]*)\$"), Operator, Push("Dollar String"))
            .rule(M::Re(r"\$[0-9]+"), Normal, Stay),
    };
    let c = c
        .rule(
            M::Re(r"[0-9]*\.[0-9]+(?:[eE][-+]?[0-9]+)?|[0-9]+\.[0-9]*(?:[eE][-+]?[0-9]+)?"),
            Float,
            Stay,
        )
        .rule(M::Re("[0-9]+"), DecVal, Stay)
        .rule(M::KwI("keywords"), Keyword, Stay)
        .rule(M::KwI("control flow"), ControlFlow, Stay)
        .rule(M::KwI("types"), DataType, Stay);
    let c = if dialect == Dialect::PostgreSql {
        c.rule_with(
            M::Re(r"[A-Za-z_][\w$]*\s*\("),
            Normal,
            Push("Call"),
            opts().lookahead(),
        )
    } else {
        c.rule(M::KwI("functions"), Function, Stay)
    };
    let c = c.rule(M::Re(r"[A-Za-z_][\w$]*"), Normal, Stay);
    match dialect {
        Dialect::Standard => {
            c.rule(M::Re(r":\w+"), Char, Stay)
                .rule(M::Re(r"\|\||[-+*/<>=!]+"), Operator, Stay)
        }
        Dialect::MySql => {
            c.rule(M::AnyOf(".&:"), Char, Stay)
                .rule(M::Re(r"\|\||[-+*/<>=!]+"), Operator, Stay)
        }
        Dialect::PostgreSql => {
            c.rule(M::AnyOf("&:"), Char, Stay)
                .rule(M::Re(r"[-+*/<>=!%^|~#@]+"), Operator, Stay)
        }
    }
}

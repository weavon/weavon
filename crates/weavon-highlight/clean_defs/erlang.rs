//! Clean-room Erlang syntax.

use super::{Lang, M, Switch::*, common, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::ERLANG)
        .weak_delims("@'")
        .list("keywords", "after begin case catch cond end fun if let of receive")
        .list("operators", "and band bnot bor bsl bsr bxor div not or rem xor")
        .list("functions", "
            abs apply atom_to_list binary_to_list element exit float hd integer_to_list is_atom
            is_binary is_boolean is_function is_integer is_list is_number is_pid is_tuple length
            list_to_atom node round self setelement spawn spawn_link throw tl trunc
        ");
        "Normal", Normal {
            use |c| {
                let mut c = common::line_comment(c, "%", "Comment");
                for directive in [
                    "-define", "-else", "-endif", "-export", "-ifdef", "-ifndef", "-include",
                    "-module", "-undef",
                ] {
                    c = c.rule_with(M::Str(directive), Keyword, Stay, opts().column(0));
                }
                common::word_list_rules(c, &[("keywords", Keyword), ("operators", Operator)])
                    .rule(M::Char('"'), String, Push("String"))
                    .rule(M::Char('\''), Char, Push("Atom"))
                    .rule(M::Re(r"\b[0-9]+#[0-9A-Za-z]+"), BaseN, Stay)
                    .rule(M::Re(r"\b[0-9]+\.[0-9]+(?:[eE][+-]?[0-9]+)?"), Float, Stay)
                    .rule(M::Re(r"\b[0-9]+"), DecVal, Stay)
                    .rule(M::Re(r"\$."), DecVal, Stay)
                    .rule(
                        M::Re(r"\b[a-z][A-Za-z_0-9@']*:"),
                        Function,
                        Push("Function Name"),
                    )
                    .rule(M::Re(r"\b[a-z][A-Za-z_0-9@']*\("), Function, Stay)
                    .rule(M::Kw("functions"), Function, Stay)
                    .rule(M::Re(r"\b[a-z][A-Za-z_0-9@']*"), Char, Stay)
                    .rule(M::Re(r"\b[A-Z_][A-Za-z_0-9@']*"), Variable, Stay)
                    .rule(M::Str("=:="), Operator, Stay)
                    .rule(M::AnyOf("()[]{}.,;:#?|"), Function, Stay)
                    .rule(M::Re(r"[+*/<>=!-]+"), Operator, Stay)
            };
        }
        "Function Name", Normal {
            Re(r"[a-z][A-Za-z_0-9@']*:") => Function;
            Re(r"[a-z][A-Za-z_0-9@']*\(?") => Function, Pop(1);
            leave Pop(1);
        }
    };
    let lang = common::line_comment_context(lang, "Comment");
    let lang = common::quoted_multiline(lang, "String", '"', String, Some((r"\\.", String)));
    common::quoted_multiline(lang, "Atom", '\'', Char, None).build()
}

//! Clean-room AWK syntax.

use super::{Lang, M, Switch::*, common};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

const CONTROL: &str = "
    BEGIN BEGINFILE END ENDFILE break case continue default do else exit for if return switch while
";
const BUILTINS: &str = "
    ARGC ARGV CONVFMT ENVIRON FIELDWIDTHS FILENAME FNR FPAT FS IGNORECASE NF NR OFMT OFS ORS
    PROCINFO RLENGTH RS RSTART RT SUBSEP
";
const FUNCTIONS: &str = "
    atan2 close cos exp fflush gensub gsub index int length log match mktime patsplit rand sin split
    sprintf sqrt srand strftime strtonum sub substr system tolower toupper typeof
";

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::AWK)
        .list("control", CONTROL)
        .list("keywords", "delete function getline in next nextfile print printf")
        .list("builtins", BUILTINS)
        .list("functions", FUNCTIONS);
        "Normal", Normal {
            use common::hash_comment;
            Str("/^") => Other, Push("Regex"), first_non_space;
            Char('/') => Other, Push("Regex"), first_non_space;
            include "Expressions";
        }
        "Expressions", Normal {
            use common::word_list_rules(&[("control", ControlFlow), ("keywords", Keyword), ("builtins", BuiltIn), ("functions", Function)]);
            Char('"') => String, Push("String");
            Re(r"\$(?:[0-9]+|[A-Za-z_][A-Za-z_0-9]*)") => DataType;
            Re(r"(?<!\w)(?:[0-9]+\.[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?") => Float;
            Re(r"(?<!\w)[0-9]+") => DecVal;
            Re(r"(?:==|!=|<=|>=|\+\+|--|&&|\|\||[-+*/%^]=)") => Operator;
            Re(r"!~|[=~(,]") => Operator, Push("Operand");
            AnyOf("{};)?<>!:+-*/%^|") => Operator;
        }
        "Operand", Normal {
            Spaces => Normal;
            Str("/^") => Other, PopPush(1, "Regex");
            Char('/') => Other, PopPush(1, "Regex");
            leave Pop(1);
        }
        "Regex", SpecialString {
            Char('/') => Other, Pop(1);
            Char('[') => Other, Push("Regex Class");
            Char('\\') => Other, Push("Regex Escape");
            AnyOf("$^.*+?(){}|") => Other;
            end Pop(1);
        }
        "Regex Class", SpecialString {
            Char(']') => Other, Pop(1);
            AnyOf("^-") => Other;
            Char('\\') => Other, Push("Regex Escape");
            end Pop(2);
        }
        "Regex Escape", SpecialChar { Re(r".") => SpecialChar, Pop(1); end Pop(2); }
    };
    common::quoted(
        common::hash_comment_context(lang),
        "String",
        '"',
        String,
        Some((r"\\.", SpecialChar)),
    )
    .build()
}

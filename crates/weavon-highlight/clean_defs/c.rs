//! Clean-room C, from the C23 standard and black-box runs of the oracle.
//! `cpp.rs` builds C++ from the same rules.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

macro_rules! int_suffix {
    () => {
        "(?:[uU](?:ll|LL|[lL])?|(?:ll|LL|[lL])[uU]?)"
    };
}

pub(crate) fn syntax() -> Syntax {
    let lang = contexts! { Lang::new(super::C)
        .additional_delims("\"'")
        .list("control flow", CONTROL_FLOW)
        .list("keywords", KEYWORDS)
        .list("types", TYPES);
        "Normal", Normal {
            use directives;
            use code;
            use words;
            Re(r"[A-Za-z_]\w*") => Normal;
            Str("[[") => Operator, Push("Attribute");
            AnyOf(OPERATORS) => Operator;
        }
        "Include", Preprocessor { Re(HEADER) => Import; use directive_comments; }
        "Define", Preprocessor {
            LineContinue('\\') => Operator;
            use code;
            use words;
            Re(r"[uULR]\w*") => Normal;
            Re(r"[A-Za-z_]\w*") => Preprocessor;
            AnyOf(OPERATORS) => Operator;
            Char('#') => Operator;
            end Pop(1);
        }
        "Int Suffix", Error { Re(concat!(int_suffix!(), r"\b")) => BuiltIn; use suffix_end; }
        "Float Suffix", Error { AnyOf("fFlL") => BuiltIn; use suffix_end; }
    };
    contexts! { shared_contexts(lang);
        "Attribute", Attribute {
            Char('"') => String, Push("String");
            use attribute;
            AnyOf(ATTRIBUTE_OPERATORS) => Operator;
        }
        "Line Comment", Comment { Spaces => Comment; include "##Comments"; end Pop(1); }
        "String", String { use string; }
        "Disabled", Comment {
            Re(r"#\s*(?:else|elifn?(?:def)?)\b") => Preprocessor, Pop(1), first_non_space;
            use disabled;
            use disabled_strings;
        }
        "Disabled Block", Comment { use disabled_block; use disabled_strings; }
    }
    .build()
}

fn words(c: Ctx) -> Ctx {
    c.rule(M::Kw("control flow"), ControlFlow, Stay)
        .rule(M::Kw("keywords"), Keyword, Stay)
        .rule(M::Kw("types"), DataType, Stay)
}

fn disabled_strings(c: Ctx) -> Ctx {
    c.rule(M::Char('"'), String, Push("String"))
}

fn directives(c: Ctx) -> Ctx {
    rules! { c;
        Re(r"#\s*if\s+0\s*$") => Preprocessor, Push("Disabled"), first_non_space;
        Re(r"#\s*(?i:include)(?:_next)?\b\s*") => Preprocessor, Push("Include"), first_non_space;
        Re(DEFINE) => Preprocessor, Push("Define"), first_non_space;
        Re(concat!(r"#\s*(?:(?i:if|ifdef|ifndef|elif|elifdef|elifndef|else|endif)", r"|define|undef|line|error|warning|pragma|embed)\b|#\s*[0-9]")) => Preprocessor, Push("Preprocessor"), first_non_space;
        Re(r"#(?=\s*$)") => Error, Stay, first_non_space;
        Re(r"#\s*") => Preprocessor, Push("Unknown Directive"), first_non_space;
    }
}

pub(super) fn code(c: Ctx) -> Ctx {
    rules! { c;
        Str("//") => Comment, Push("Line Comment");
        Str("/*") => Comment, Push("Block Comment");
        Re(r#"(?:u8|[uUL])?""#) => String, Push("String");
        Re(r"(?:u8|[uUL])?'[^'\\]'") => Char;
        Re(r"(?:u8|[uUL])?'") => Char, Push("Char");
        Re(FLOAT) => Float, Push("Float Suffix");
        Re(BASE_N) => BaseN, Push("Int Suffix");
        Re(DECIMAL) => DecVal, Push("Int Suffix");
    }
}

pub(super) fn attribute(c: Ctx) -> Ctx {
    rules! { c;
        Str("]]") => Operator, Pop(1);
        Re(BASE_N) => BaseN, Push("Int Suffix");
        Re(DECIMAL) => DecVal, Push("Int Suffix");
    }
}

pub(super) fn string(c: Ctx) -> Ctx {
    rules! { c;
        LineContinue('\\') => Operator;
        Re(ESCAPE) => SpecialChar;
        Re(r"\\(?:[uUx][0-9A-Fa-f]*|.)") => Error;
        Re(FORMAT) => SpecialChar;
        Char('"') => String, Pop(1);
        end Pop(1);
    }
}

pub(super) fn suffix_end(c: Ctx) -> Ctx {
    c.rule(M::Re(r"[\w.']+"), Error, Pop(1))
        .fallthrough(Pop(1))
        .line_end(Pop(1))
}

pub(super) fn disabled(c: Ctx) -> Ctx {
    nested_disabled(c.rule_with(
        M::Re(r"#\s*endif\b"),
        Preprocessor,
        Pop(1),
        opts().first_non_space().lookahead(),
    ))
}

pub(super) fn disabled_block(c: Ctx) -> Ctx {
    nested_disabled(c.rule_with(
        M::Re(r"#\s*endif\b"),
        Comment,
        Pop(1),
        opts().first_non_space(),
    ))
}

fn nested_disabled(c: Ctx) -> Ctx {
    rules! { c;
        Re(r"#\s*if(?:n?def)?\b") => Comment, Push("Disabled Block"), first_non_space;
        Spaces => Comment;
        Str("/*") => Comment, Push("Block Comment");
        include "##Comments";
    }
}

pub(super) fn directive_comments(c: Ctx) -> Ctx {
    rules! { c;
        LineContinue('\\') => Operator;
        Str("/*") => Comment, Push("Block Comment");
        Str("//") => Comment, Push("Line Comment");
        end Pop(1);
    }
}

pub(super) fn shared_contexts(lang: Lang) -> Lang {
    contexts! { lang;
        "Preprocessor", Preprocessor { use directive_comments; }
        "Unknown Directive", Error { end Pop(1); }
        "Block Comment", Comment {
            Spaces => Comment;
            Str("*/") => Comment, Pop(1);
            include "##Comments";
        }
        "Char", Char {
            Re(r#"\\(?:[abefnrtv"'?\\]|0[0-7]*|x[0-9A-Fa-f]+)"#) => SpecialChar, PopPush(1, "Char End");
            Char('\'') => Error, Pop(1);
            Re(".") => Char, PopPush(1, "Char End");
            end Pop(1);
        }
        "Char End", Error { Char('\'') => Char, Pop(1); end Pop(1); }
    }
}

pub(super) const HEADER: &str = r#"<[^>]*>|"[^"]*""#;

pub(super) const DEFINE: &str = r"#\s*define\b(?:\s+[A-Za-z_]\w*)?";

const FLOAT: &str = concat!(
    r"0[xX](?:[0-9A-Fa-f](?:'?[0-9A-Fa-f])*(?:\.[0-9A-Fa-f]*(?:[pP][-+]?[0-9]+)?|[pP][-+]?[0-9]+)",
    r"|\.[0-9A-Fa-f]+(?:[pP][-+]?[0-9]+)?)",
    r"|(?:[0-9](?:'?[0-9])*)?\.[0-9]+(?:[eE][-+]?[0-9]+)?",
    r"|[0-9](?:'?[0-9])*(?:\.(?:[eE][-+]?[0-9]+)?|[eE][-+]?[0-9]+)"
);

const BASE_N: &str = "0[xX][0-9A-Fa-f](?:'?[0-9A-Fa-f])*|0[bB][01](?:'?[01])*|0[0-7](?:'?[0-7])*";

const DECIMAL: &str = "0|[1-9](?:'?[0-9])*";

pub(super) const OPERATORS: &str = "!%&()*+,-./:;<=>?[]^{|}~";

const ATTRIBUTE_OPERATORS: &str = "!%&()*+,-./:;<=>?[]^|~";

pub(super) const ESCAPE: &str =
    r#"\\(?:[abefnrtv"'?\\]|0[0-7]*|x[0-9A-Fa-f]+|u[0-9A-Fa-f]{4}|U[0-9A-Fa-f]{8})"#;

/// A `printf` conversion.
pub(super) const FORMAT: &str =
    r"%(?:%|[-+ #0]*(?:[0-9]+|\*)?(?:\.(?:[0-9]+|\*))?(?:hh|ll|[hljztL])?[diouxXeEfFgGaAcspn%])";

pub(super) const CONTROL_FLOW: &str =
    "break case continue default do else for goto if return switch while";

const KEYWORDS: &str = "
    _Alignas _Alignof _Atomic _Noreturn _Static_assert _Thread_local alignas alignof auto constexpr
    enum extern false inline nullptr sizeof static_assert struct true typedef typeof typeof_unqual
    union
";

const TYPES: &str = "
    FILE _BitInt _Bool _Complex _Decimal128 _Decimal32 _Decimal64 _Generic _Imaginary bool char
    char16_t char32_t complex const double float fpos_t imaginary int int16_t int32_t int64_t int8_t
    int_fast8_t int_least8_t intmax_t intptr_t long max_align_t ptrdiff_t register restrict short
    sig_atomic_t signed size_t ssize_t static thread_local time_t uint16_t uint32_t uint64_t uint8_t
    uintmax_t uintptr_t unsigned va_list void volatile wchar_t
";

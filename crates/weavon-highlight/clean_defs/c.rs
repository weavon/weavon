//! Clean-room C, from the C23 standard and black-box runs of the oracle.
//! `cpp.rs` builds C++ from the same rules.

use super::{Ctx, Lang, M, Switch::*, opts};
use crate::syntax::Syntax;
use crate::token::TokenType::*;

/// The suffixes of an integer.
macro_rules! int_suffix {
    () => {
        "(?:[uU](?:ll|LL|[lL])?|(?:ll|LL|[lL])[uU]?)"
    };
}

#[cold]
pub(crate) fn syntax() -> Syntax {
    let lang = Lang::new(super::C)
        .additional_delims("\"'")
        .list("control flow", CONTROL_FLOW)
        .list("keywords", KEYWORDS)
        .list("types", TYPES)
        .context("Normal", Normal, |c| {
            words(code(directives(c)))
                .rule(M::Re(r"[A-Za-z_]\w*"), Normal, Stay)
                .rule(M::Str("[["), Operator, Push("Attribute"))
                .rule(M::AnyOf(OPERATORS), Operator, Stay)
        })
        .context("Include", Preprocessor, |c| {
            directive_comments(c.rule(M::Re(HEADER), Import, Stay))
        })
        .context("Define", Preprocessor, |c| {
            words(code(c.rule(M::LineContinue('\\'), Operator, Stay)))
                .rule(M::Re(r"[uULR]\w*"), Normal, Stay)
                .rule(M::Re(r"[A-Za-z_]\w*"), Preprocessor, Stay)
                .rule(M::AnyOf(OPERATORS), Operator, Stay)
                .rule(M::Char('#'), Operator, Stay)
                .line_end(Pop(1))
        })
        .context("Int Suffix", Error, |c| {
            suffix_end(c.rule(M::Re(concat!(int_suffix!(), r"\b")), BuiltIn, Stay))
        })
        .context("Float Suffix", Error, |c| {
            suffix_end(c.rule(M::AnyOf("fFlL"), BuiltIn, Stay))
        });
    shared_contexts(lang)
        .context("Attribute", Attribute, |c| {
            attribute(c.rule(M::Char('"'), String, Push("String"))).rule(
                M::AnyOf(ATTRIBUTE_OPERATORS),
                Operator,
                Stay,
            )
        })
        .context("Line Comment", Comment, |c| {
            c.rule(M::Spaces, Comment, Stay)
                .include("##Comments")
                .line_end(Pop(1))
        })
        .context("String", String, string)
        .context("Disabled", Comment, |c| {
            disabled_strings(disabled(c.rule_with(
                M::Re(r"#\s*(?:else|elifn?(?:def)?)\b"),
                Preprocessor,
                Pop(1),
                opts().first_non_space(),
            )))
        })
        .context("Disabled Block", Comment, |c| {
            disabled_strings(disabled_block(c))
        })
        .build()
}

#[cold]
fn words(c: Ctx) -> Ctx {
    c.rule(M::Kw("control flow"), ControlFlow, Stay)
        .rule(M::Kw("keywords"), Keyword, Stay)
        .rule(M::Kw("types"), DataType, Stay)
}

#[cold]
fn disabled_strings(c: Ctx) -> Ctx {
    c.rule(M::Char('"'), String, Push("String"))
}

/// The preprocessor lines of C.
#[cold]
fn directives(c: Ctx) -> Ctx {
    c.rule_with(
        M::Re(r"#\s*if\s+0\s*$"),
        Preprocessor,
        Push("Disabled"),
        opts().first_non_space(),
    )
    .rule_with(
        M::Re(r"#\s*(?i:include)(?:_next)?\b\s*"),
        Preprocessor,
        Push("Include"),
        opts().first_non_space(),
    )
    .rule_with(
        M::Re(DEFINE),
        Preprocessor,
        Push("Define"),
        opts().first_non_space(),
    )
    .rule_with(
        M::Re(concat!(
            r"#\s*(?:(?i:if|ifdef|ifndef|elif|elifdef|elifndef|else|endif)",
            r"|define|undef|line|error|warning|pragma|embed)\b|#\s*[0-9]"
        )),
        Preprocessor,
        Push("Preprocessor"),
        opts().first_non_space(),
    )
    .rule_with(M::Re(r"#(?=\s*$)"), Error, Stay, opts().first_non_space())
    .rule_with(
        M::Re(r"#\s*"),
        Preprocessor,
        Push("Unknown Directive"),
        opts().first_non_space(),
    )
}

/// The comments and literals that C and C++ share.
#[cold]
pub(super) fn code(c: Ctx) -> Ctx {
    c.rule(M::Str("//"), Comment, Push("Line Comment"))
        .rule(M::Str("/*"), Comment, Push("Block Comment"))
        .rule(M::Re(r#"(?:u8|[uUL])?""#), String, Push("String"))
        .rule(M::Re(r"(?:u8|[uUL])?'[^'\\]'"), Char, Stay)
        .rule(M::Re(r"(?:u8|[uUL])?'"), Char, Push("Char"))
        .rule(M::Re(FLOAT), Float, Push("Float Suffix"))
        .rule(M::Re(BASE_N), BaseN, Push("Int Suffix"))
        .rule(M::Re(DECIMAL), DecVal, Push("Int Suffix"))
}

/// The end and the numbers of an attribute list.
#[cold]
pub(super) fn attribute(c: Ctx) -> Ctx {
    c.rule(M::Str("]]"), Operator, Pop(1))
        .rule(M::Re(BASE_N), BaseN, Push("Int Suffix"))
        .rule(M::Re(DECIMAL), DecVal, Push("Int Suffix"))
}

/// The rules of a string.
#[cold]
pub(super) fn string(c: Ctx) -> Ctx {
    c.rule(M::LineContinue('\\'), Operator, Stay)
        .rule(M::Re(ESCAPE), SpecialChar, Stay)
        .rule(M::Re(r"\\(?:[uUx][0-9A-Fa-f]*|.)"), Error, Stay)
        .rule(M::Re(FORMAT), SpecialChar, Stay)
        .rule(M::Char('"'), String, Pop(1))
        .line_end(Pop(1))
}

/// The end of a number: a word, a digit separator or a point that is not
/// part of it is an error.
#[cold]
pub(super) fn suffix_end(c: Ctx) -> Ctx {
    c.rule(M::Re(r"[\w.']+"), Error, Pop(1))
        .fallthrough(Pop(1))
        .line_end(Pop(1))
}

/// The code between `#if 0` and its `#else` or `#endif`.
#[cold]
pub(super) fn disabled(c: Ctx) -> Ctx {
    nested_disabled(c.rule_with(
        M::Re(r"#\s*endif\b"),
        Preprocessor,
        Pop(1),
        opts().first_non_space().lookahead(),
    ))
}

/// A conditional block in disabled code.
#[cold]
pub(super) fn disabled_block(c: Ctx) -> Ctx {
    nested_disabled(c.rule_with(
        M::Re(r"#\s*endif\b"),
        Comment,
        Pop(1),
        opts().first_non_space(),
    ))
}

#[cold]
fn nested_disabled(c: Ctx) -> Ctx {
    c.rule_with(
        M::Re(r"#\s*if(?:n?def)?\b"),
        Comment,
        Push("Disabled Block"),
        opts().first_non_space(),
    )
    .rule(M::Spaces, Comment, Stay)
    .rule(M::Str("/*"), Comment, Push("Block Comment"))
    .include("##Comments")
}

/// A line continuation and the comments of a preprocessor line.
#[cold]
pub(super) fn directive_comments(c: Ctx) -> Ctx {
    c.rule(M::LineContinue('\\'), Operator, Stay)
        .rule(M::Str("/*"), Comment, Push("Block Comment"))
        .rule(M::Str("//"), Comment, Push("Line Comment"))
        .line_end(Pop(1))
}

/// The contexts that C and C++ share.
#[cold]
pub(super) fn shared_contexts(lang: Lang) -> Lang {
    lang.context("Preprocessor", Preprocessor, directive_comments)
        .context("Unknown Directive", Error, |c| c.line_end(Pop(1)))
        .context("Block Comment", Comment, |c| {
            c.rule(M::Spaces, Comment, Stay)
                .rule(M::Str("*/"), Comment, Pop(1))
                .include("##Comments")
        })
        .context("Char", Char, |c| {
            c.rule(
                M::Re(r#"\\(?:[abefnrtv"'?\\]|0[0-7]*|x[0-9A-Fa-f]+)"#),
                SpecialChar,
                PopPush(1, "Char End"),
            )
            .rule(M::Char('\''), Error, Pop(1))
            .rule(M::Re("."), Char, PopPush(1, "Char End"))
            .line_end(Pop(1))
        })
        .context("Char End", Error, |c| {
            c.rule(M::Char('\''), Char, Pop(1)).line_end(Pop(1))
        })
}

/// A header name between brackets or quotes.
pub(super) const HEADER: &str = r#"<[^>]*>|"[^"]*""#;

/// The start of a macro definition, with the name of the macro.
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

pub(super) const CONTROL_FLOW: &[&str] = &[
    "break", "case", "continue", "default", "do", "else", "for", "goto", "if", "return", "switch",
    "while",
];

const KEYWORDS: &[&str] = &[
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
    "alignas",
    "alignof",
    "auto",
    "constexpr",
    "enum",
    "extern",
    "false",
    "inline",
    "nullptr",
    "sizeof",
    "static_assert",
    "struct",
    "true",
    "typedef",
    "typeof",
    "typeof_unqual",
    "union",
];

const TYPES: &[&str] = &[
    "FILE",
    "_BitInt",
    "_Bool",
    "_Complex",
    "_Decimal128",
    "_Decimal32",
    "_Decimal64",
    "_Generic",
    "_Imaginary",
    "bool",
    "char",
    "char16_t",
    "char32_t",
    "complex",
    "const",
    "double",
    "float",
    "fpos_t",
    "imaginary",
    "int",
    "int16_t",
    "int32_t",
    "int64_t",
    "int8_t",
    "int_fast8_t",
    "int_least8_t",
    "intmax_t",
    "intptr_t",
    "long",
    "max_align_t",
    "ptrdiff_t",
    "register",
    "restrict",
    "short",
    "sig_atomic_t",
    "signed",
    "size_t",
    "ssize_t",
    "static",
    "thread_local",
    "time_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "uint8_t",
    "uintmax_t",
    "uintptr_t",
    "unsigned",
    "va_list",
    "void",
    "volatile",
    "wchar_t",
];

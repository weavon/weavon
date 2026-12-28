//! The conditions `[ ... ]` and `[[ ... ]]`.

use super::{SEPARATOR, words};
use crate::clean_defs::{Ctx, Lang, M, Switch::*, opts};
use crate::token::TokenType::*;

pub(super) fn contexts(lang: Lang) -> Lang {
    test_contexts(test_contexts(lang, &SINGLE_TEST), &DOUBLE_TEST)
}

const TEST_UNARY: &str = concat!("-[abcdefghknoprstuvwxzGLNORS]", word_end!());

const TEST_BINARY: &str = concat!(
    "(?:!=|==|=~|=|-nt|-ot|-ef|-eq|-ne|-lt|-le|-gt|-ge)",
    word_end!()
);

const DOUBLE_TEST_BINARY: &str = concat!(
    "(?:!=|==|=|<|>|-nt|-ot|-ef|-eq|-ne|-lt|-le|-gt|-ge)",
    word_end!()
);

pub(super) struct Test {
    double: bool,
    pub(super) start: &'static str,
    /// After `!` or `(`, a `!` is an operand.
    after_not: &'static str,
    unary_operand: &'static str,
    after_operand: &'static str,
    second_operand: &'static str,
    pub(super) end: &'static str,
    word_to_after_operand: &'static str,
    word_to_second_operand: &'static str,
    word_to_end: &'static str,
}

pub(super) const SINGLE_TEST: Test = Test {
    double: false,
    start: "Test",
    after_not: "Test After Not",
    unary_operand: "Test Unary Operand",
    after_operand: "Test After Operand",
    second_operand: "Test Second Operand",
    end: "Test End",
    word_to_after_operand: "Test Word To After Operand",
    word_to_second_operand: "Test Word To Second Operand",
    word_to_end: "Test Word To End",
};

pub(super) const DOUBLE_TEST: Test = Test {
    double: true,
    start: "Double Test",
    after_not: "Double Test After Not",
    unary_operand: "Double Test Unary Operand",
    after_operand: "Double Test After Operand",
    second_operand: "Double Test Second Operand",
    end: "Double Test End",
    word_to_after_operand: "Double Test Word To After Operand",
    word_to_second_operand: "Double Test Word To Second Operand",
    word_to_end: "Double Test Word To End",
};

#[cold]
fn test_contexts(lang: Lang, t: &'static Test) -> Lang {
    // In `[[ ... ]]`, `-f x` is an operand, so `[[ -f x -a y ]]` has no error.
    let after_unary = if t.double {
        t.word_to_after_operand
    } else {
        t.word_to_end
    };
    lang.context(t.start, Normal, move |c| {
        test_shared(c, t)
            .rule(
                M::Re(concat!("!", word_end!())),
                Other,
                PopPush(1, t.after_not),
            )
            .rule(M::Re(TEST_UNARY), Other, PopPush(1, t.unary_operand))
            .fallthrough(PopPush(1, t.word_to_after_operand))
    })
    .context(t.after_not, Normal, move |c| {
        test_shared(c, t)
            .rule(M::Re(TEST_UNARY), Other, PopPush(1, t.unary_operand))
            .fallthrough(PopPush(1, t.word_to_after_operand))
    })
    .context(t.unary_operand, Normal, move |c| {
        test_shared(c, t).fallthrough(PopPush(1, after_unary))
    })
    .context(t.after_operand, Normal, move |c| {
        let c = if t.double {
            c.rule(M::Str("=~"), Other, Push("Test Regex Start")).rule(
                M::Re(DOUBLE_TEST_BINARY),
                Other,
                PopPush(1, t.second_operand),
            )
        } else {
            c.rule(M::Re(TEST_BINARY), Other, PopPush(1, t.second_operand))
        };
        test_shared(c, t).fallthrough(PopPush(1, t.word_to_second_operand))
    })
    .context(t.second_operand, Normal, move |c| {
        test_shared(c, t).fallthrough(PopPush(1, t.word_to_end))
    })
    .context(t.end, Normal, move |c| {
        let c = test_close(c, t);
        let c = if t.double {
            c.rule(M::Re(r"&&|\|\|"), Keyword, PopPush(1, t.start))
                .rule(M::Char(')'), Operator, Stay)
        } else {
            c.rule(
                M::Re(concat!("-[ao]", word_end!())),
                Other,
                PopPush(1, t.start),
            )
        };
        c.rule(M::Re(r"\S+"), Error, Pop(1)).line_end(Pop(1))
    })
    .context(t.word_to_after_operand, Normal, move |c| {
        test_word(c, t.after_operand)
    })
    .context(t.word_to_second_operand, Normal, move |c| {
        test_word(c, t.second_operand)
    })
    .context(t.word_to_end, Normal, move |c| test_word(c, t.end))
}

#[cold]
fn test_shared(c: Ctx, t: &'static Test) -> Ctx {
    let c = test_close(c, t);
    if t.double {
        c.rule(M::Re(r"&&|\|\|"), Keyword, PopPush(1, t.start))
            .rule(M::Char('('), Operator, PopPush(1, t.after_not))
            .rule(M::Char(')'), Operator, Stay)
    } else {
        c.rule(M::AnyOf("()<>"), Error, Stay)
            .rule(M::Re(SEPARATOR), Keyword, Pop(1))
    }
    .line_end(Pop(1))
}

#[cold]
fn test_close(c: Ctx, t: &'static Test) -> Ctx {
    let c = c.rule(M::Spaces, Normal, Stay);
    if t.double {
        c.rule(M::Re(concat!(r"\]\]", word_end!())), Keyword, Pop(1))
    } else {
        c.rule(M::Re(concat!(r"\]", word_end!())), BuiltIn, Pop(1))
    }
}

#[cold]
fn test_word(c: Ctx, next: &'static str) -> Ctx {
    words(
        c.rule_with(
            M::Re(r"[\s;|&<>()]"),
            Normal,
            PopPush(1, next),
            opts().lookahead(),
        )
        .rule(M::Char('`'), Keyword, Push("Backtick")),
    )
    .line_end(Pop(1))
}

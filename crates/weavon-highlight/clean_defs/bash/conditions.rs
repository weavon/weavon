//! The conditions `[ ... ]` and `[[ ... ]]`.

use super::{SEPARATOR, words};
use crate::clean_defs::{Ctx, Lang, M, Switch::*};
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

fn test_contexts(lang: Lang, t: &'static Test) -> Lang {
    // In `[[ ... ]]`, `-f x` is an operand, so `[[ -f x -a y ]]` has no error.
    let after_unary = if t.double {
        t.word_to_after_operand
    } else {
        t.word_to_end
    };
    contexts! { lang;
        t.start, Normal {
            use test_shared(t);
            Re(concat!("!", word_end!())) => Other, PopPush(1, t.after_not);
            Re(TEST_UNARY) => Other, PopPush(1, t.unary_operand);
            otherwise PopPush(1, t.word_to_after_operand);
        }
        t.after_not, Normal {
            use test_shared(t);
            Re(TEST_UNARY) => Other, PopPush(1, t.unary_operand);
            otherwise PopPush(1, t.word_to_after_operand);
        }
        t.unary_operand, Normal { use test_shared(t); otherwise PopPush(1, after_unary); }
        t.after_operand, Normal {
            if t.double => {
                Str("=~") => Other, Push("Test Regex Start");
                Re(DOUBLE_TEST_BINARY) => Other, PopPush(1, t.second_operand);
            } else {
                Re(TEST_BINARY) => Other, PopPush(1, t.second_operand);
            };
            use test_shared(t);
            otherwise PopPush(1, t.word_to_second_operand);
        }
        t.second_operand, Normal { use test_shared(t); otherwise PopPush(1, t.word_to_end); }
        t.end, Normal {
            use test_close(t);
            if t.double => {
                Re(r"&&|\|\|") => Keyword, PopPush(1, t.start);
                Char(')') => Operator;
            } else {
                Re(concat!("-[ao]", word_end!())) => Other, PopPush(1, t.start);
            };
            Re(r"\S+") => Error, Pop(1);
            end Pop(1);
        }
        t.word_to_after_operand, Normal { use test_word(t.after_operand); }
        t.word_to_second_operand, Normal { use test_word(t.second_operand); }
        t.word_to_end, Normal { use test_word(t.end); }
    }
}

fn test_shared(c: Ctx, t: &'static Test) -> Ctx {
    rules! { c;
        use test_close(t);
        if t.double => {
            Re(r"&&|\|\|") => Keyword, PopPush(1, t.start);
            Char('(') => Operator, PopPush(1, t.after_not);
            Char(')') => Operator;
        } else {
            AnyOf("()<>") => Error;
            Re(SEPARATOR) => Keyword, Pop(1);
        };
        end Pop(1);
    }
}

fn test_close(c: Ctx, t: &'static Test) -> Ctx {
    rules! { c;
        Spaces => Normal;
        if t.double => {
            Re(concat!(r"\]\]", word_end!())) => Keyword, Pop(1);
        } else {
            Re(concat!(r"\]", word_end!())) => BuiltIn, Pop(1);
        };
    }
}

fn test_word(c: Ctx, next: &'static str) -> Ctx {
    rules! { c;
        Re(r"[\s;|&<>()]") => Normal, PopPush(1, next), lookahead;
        Char('`') => Keyword, Push("Backtick");
        use words;
        end Pop(1);
    }
}

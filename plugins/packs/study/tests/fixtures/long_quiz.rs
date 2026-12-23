//! Quizzes with a small number of parts that need much fuel.

use super::damage::{Case, LIMIT, SUCCESS};

const MARKS: &str = "*a_b~c^d$e$";

fn with_instructions(style: &str, text: &str) -> Vec<u8> {
    let lines: String = text.lines().map(|line| format!("  {line}\n")).collect();
    format!("choices: 4\nquestions: [{{question: a}}]\ninstructions: {style}\n{lines}").into_bytes()
}

fn lines(line: &str, count: usize) -> String {
    format!("{line}\n").repeat(count)
}

pub(super) fn cases() -> Vec<Case> {
    let marks = |len: usize| with_instructions("|", &MARKS.repeat(len / MARKS.len()));
    let sheet = |questions: usize| {
        format!("choices: 26\nquestions: [{}]", "{}, ".repeat(questions)).into_bytes()
    };
    let words = "a ".repeat(1_000);
    let long_line = "a".repeat(2_000);
    let long_words = format!("{}, a", "a".repeat(2_000));
    let table = |rows: usize| {
        let columns = 50;
        let head = format!("|{}\n|{}\n", "a|".repeat(columns), "-|".repeat(columns));
        with_instructions("|", &(head + &lines("|a|", rows)))
    };
    let links = |count: usize| {
        let address = "a".repeat(4_000);
        with_instructions("|", &format!("[a]: {address}\n\n{}", "[a] ".repeat(count)))
    };
    let short_words = |questions: usize| {
        let question = format!("  - question: a {}\n", "*a* ".repeat(45));
        format!("choices: 4\nquestions:\n{}", question.repeat(questions)).into_bytes()
    };
    vec![
        (
            "60 questions with 45 short words in italics",
            short_words(60),
            SUCCESS,
        ),
        (
            "250 questions with 45 short words in italics",
            short_words(250),
            LIMIT,
        ),
        (
            "140 questions with short words in italics and a name of a character",
            [
                &short_words(140)[..],
                b"  - question: caf&eacute;\n    choices: 2\n",
            ]
            .concat(),
            LIMIT,
        ),
        ("instructions with some marks", marks(1_000), SUCCESS),
        ("instructions with too many marks", marks(33_000), LIMIT),
        (
            "long instructions with too many marks",
            marks(99_000),
            LIMIT,
        ),
        (
            "instructions with too many marks in 20 lines",
            with_instructions("|", &lines(&MARKS.repeat(150), 20)),
            LIMIT,
        ),
        ("an answer sheet with the most choices", sheet(100), SUCCESS),
        (
            "a sheet of 500 questions with the most choices",
            sheet(500),
            LIMIT,
        ),
        (
            "a sheet of 1,000 questions with the most choices",
            sheet(1_000),
            LIMIT,
        ),
        (
            "a sheet of 2,000 questions with the most choices",
            sheet(2_000),
            LIMIT,
        ),
        (
            "instructions in some long lines",
            with_instructions(">", &lines(&long_line, 10)),
            SUCCESS,
        ),
        (
            "instructions in too many long lines",
            with_instructions(">", &lines(&long_line, 75)),
            LIMIT,
        ),
        (
            "instructions with too many commas and long words",
            with_instructions(">", &lines(&long_words, 75)),
            LIMIT,
        ),
        (
            "instructions with too many short words",
            with_instructions(">", &lines(&words, 50)),
            LIMIT,
        ),
        ("a table with some missing cells", table(100), SUCCESS),
        ("a table with too many missing cells", table(1_000), LIMIT),
        ("a long address in some links", links(20), SUCCESS),
        ("a long address in too many links", links(5_000), LIMIT),
    ]
}

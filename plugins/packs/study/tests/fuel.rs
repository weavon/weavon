//! Long and damaged quizzes and note collections in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{
    check_each_fuel, check_each_memory, check_no_host_error, module, repeat_part,
};

use fixtures::{damage, heavy};

const PACK: &str = "weavon-plugin-study";

/// The start of a quiz, the part that the quiz has many times, and its end.
const LONG: [(&str, [&str; 3]); 4] = [
    (
        "letters of a choice",
        ["questions: [{question: a, choices: [b, ", "a", "]}]\n"],
    ),
    (
        "choices",
        ["questions: [{question: a, choices: [", "a,", "a]}]\n"],
    ),
    (
        "names of students",
        [
            "student: [",
            "a,",
            "a]\nquestions: [{question: a, choices: 2}]\n",
        ],
    ),
    (
        "questions",
        ["choices: 2\nquestions:\n", "- {question: a *b*}\n", ""],
    ),
];

#[test]
fn quizzes_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let files = LONG.into_iter().flat_map(|(name, parts)| {
        [40_000, 60_000, 200_000, 600_000]
            .map(|len| (format!("{name}, {len} bytes"), repeat_part(parts, len)))
    });
    check_no_host_error(module(PACK), &files.collect::<Vec<_>>());
}

/// Each choice is an answer. The choices are different only in their last letter.
#[test]
fn quizzes_with_long_choices_end_with_a_status_in_each_limit() {
    let files = [2_000, 24_000].map(|len| {
        let start = "a".repeat(len);
        let choices = ('a'..='z').map(|last| format!("{start}{last}"));
        let choices = choices.collect::<Vec<_>>().join(", ");
        let quiz =
            format!("questions: [{{question: a, choices: [{choices}], answer: [{choices}]}}]\n");
        (format!("choices of {len} bytes"), quiz.into_bytes())
    });
    check_no_host_error(module(PACK), &files);
}

/// Each quiz has one map with the same long name two times.
#[test]
fn quizzes_with_a_name_two_times_end_with_a_status_at_each_fuel() {
    const NAMES: [(&str, &str, &str); 5] = [
        ("letters", "a", ""),
        ("letters of three bytes", "\u{1039}", ""),
        ("words with colons", "bcd:e:", ""),
        ("words with colons in quotes", "bcd: ", "'"),
        ("escaped letters", "\\u1039", "\""),
    ];
    let files = NAMES.into_iter().flat_map(|(name, part, quote)| {
        [2_000, 12_000, 40_000, 120_000].map(|len| {
            let key = format!("{quote}{}{quote}", part.repeat(len / part.len()));
            let quiz = format!("choices: 2\nquestions:\n- question: a\n  {key}: 1\n  {key}: 2\n");
            (format!("{name}, {len} bytes"), quiz.into_bytes())
        })
    });
    check_each_fuel(module(PACK), &files.collect::<Vec<_>>());
}

/// All the questions have the same list, which is too long.
#[test]
fn quizzes_with_long_lists_of_aliases_end_with_a_status_at_each_memory() {
    let files = [100, 500, 1_000].map(|questions| {
        let list = "\"\",".repeat(1_000);
        let others = "- question: a\n  choices: *list\n".repeat(questions);
        let quiz = format!("questions:\n- question: a\n  choices: &list [{list}]\n{others}");
        (format!("{questions} questions"), quiz.into_bytes())
    });
    check_each_memory(module(PACK), &files);
}

#[test]
fn collections_with_a_long_text_end_with_a_status_at_each_memory() {
    check_each_memory(module(PACK), &heavy::long_texts());
}

#[test]
fn damaged_files_end_with_a_status_at_each_fuel() {
    let cases = damage::cases().into_iter();
    let cases = cases.map(|(name, file, _)| (name.to_owned(), file));
    let decimals = repeat_part(["questions: []\nx:\n", " #.5: 0.25\n", ""], 16_000);
    let decimals = [("decimal numbers as keys".to_owned(), decimals)];
    let files: Vec<_> = cases
        .chain(damage::changed_files(2))
        .chain(decimals)
        .collect();
    check_each_fuel(module(PACK), &files);
}

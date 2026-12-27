//! Quizzes with a small number of parts that need much fuel.

use super::damage::{Case, LIMIT, MALFORMED, SUCCESS};

const MARKS: &str = "*a_b~c^d$e$";

fn with_instructions(style: &str, text: &str) -> Vec<u8> {
    let lines: String = text.lines().map(|line| format!("  {line}\n")).collect();
    format!("choices: 4\nquestions: [{{question: a}}]\ninstructions: {style}\n{lines}").into_bytes()
}

fn lines(line: &str, count: usize) -> String {
    format!("{line}\n").repeat(count)
}

const LETTERS: &str =
    "choices: [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p, q, r, s, t, u, v, w, x, y, z]";

fn aliases() -> Vec<Case> {
    let with_text = |len: usize, questions: usize, last: &str| {
        let first = format!("  - question: &text {}\n", "a".repeat(len));
        let others = "  - question: *text\n".repeat(questions);
        format!("choices: 4\nquestions:\n{first}{others}{last}").into_bytes()
    };
    let survey = |questions: usize| {
        let first = "  - question: Did you like it?\n    choices: &scale [Yes, A little, No]\n";
        let others = "  - question: Did you *really* like it?\n    choices: *scale\n";
        format!("questions:\n{first}{}", others.repeat(questions)).into_bytes()
    };
    let lists = |uses: usize| {
        let list = "[[]], ".repeat(40);
        format!("x: [&list [{list}], {}]\n", "*list, ".repeat(uses))
    };
    let long = |quiz: String| format!("{quiz}y: {}\nquestions: []\n", "a".repeat(45_000));
    let tag = |handle: &str| format!("%TAG {handle} tag:{}\n---\n", "a".repeat(2_000));
    let long_tags = |handle: &str| {
        let tags = format!("t: [{}]\n", format!("{handle}x a, ").repeat(40));
        format!("{}{tags}{}", tag(handle), lists(400))
    };
    let after = |start: &str| format!("{start}{}", long_tags("!e!")).into_bytes();
    let survey_after = |start: &str| [start.as_bytes(), &survey(150)].concat();
    let quiz = "choices: 4\nquestions: [{question: a}]\n";
    let many_lines: String = (0..1_000).map(|at| format!("%TAG !{at}! a:\n")).collect();
    vec![
        (
            "a quiz with a short name for the start of a tag",
            format!("%TAG !e! tag:yaml.org,2002:\n---\n{quiz}title: !e!str A test\n").into_bytes(),
            SUCCESS,
        ),
        (
            "long names of tags with no alias",
            format!(
                "%TAG !e! tag:{}\n---\n{quiz}student: [{}]\n",
                "a".repeat(8_000),
                "!e!x a, ".repeat(60)
            )
            .into_bytes(),
            LIMIT,
        ),
        (
            "too many lines that name the start of a tag",
            format!("{many_lines}---\n{quiz}").into_bytes(),
            LIMIT,
        ),
        (
            "150 questions with the choices of an alias",
            survey(150),
            SUCCESS,
        ),
        (
            "150 questions with the choices of an alias and exclamation marks in the title",
            survey_after("title: Survey !x !x !x !x !x !x !x !x !x !x\n"),
            SUCCESS,
        ),
        (
            "150 questions with the choices of an alias and the name of a directive in the title",
            survey_after("title: The %TAG line !x !x !x !x !x !x !x !x !x !x\n"),
            SUCCESS,
        ),
        (
            "150 questions with the choices of an alias and the name of a directive in a comment",
            survey_after("# %TAG !x !x !x !x !x !x !x !x !x !x\n"),
            SUCCESS,
        ),
        (
            "a quiz with an alias of no anchor",
            b"choices: 4\nquestions: [{question: *text}]".to_vec(),
            MALFORMED,
        ),
        (
            "1,000 questions with a text of an alias and a wrong question",
            with_text(99, 1_000, "  - 5\n"),
            LIMIT,
        ),
        (
            "1,100 questions with a short text of an alias and a wrong question",
            with_text(50, 1_100, "  - 5\n"),
            LIMIT,
        ),
        (
            "aliases of too many small values",
            lists(1_200).into_bytes(),
            LIMIT,
        ),
        (
            "aliases of small values in a long quiz",
            long(lists(380)).into_bytes(),
            LIMIT,
        ),
        (
            "aliases of small values in four documents",
            format!("---\n{}", lists(480)).repeat(4).into_bytes(),
            LIMIT,
        ),
        (
            "aliases of small values and long names of tags",
            after(""),
            LIMIT,
        ),
        (
            "long names of tags with the handle of a local tag",
            long_tags("!").into_bytes(),
            LIMIT,
        ),
        (
            "long names of tags with the handle of a core tag",
            long_tags("!!").into_bytes(),
            LIMIT,
        ),
        (
            "long names of tags after a comment and a version",
            after("# a\n%YAML 1.2\n"),
            LIMIT,
        ),
        (
            "long names of tags in a second document",
            after("a: 1\n...\n"),
            LIMIT,
        ),
        (
            "long names of tags after two byte order marks",
            after("\u{FEFF}\u{FEFF}"),
            LIMIT,
        ),
        (
            "long names of tags with the line ends of Windows",
            long_tags("!e!").replace('\n', "\r\n").into_bytes(),
            LIMIT,
        ),
        (
            "long names of tags in a second document with the line ends of an old Mac",
            format!("a: 1\n...\n{}", long_tags("!e!"))
                .replace('\n', "\r")
                .into_bytes(),
            LIMIT,
        ),
    ]
}

fn keys() -> Vec<Case> {
    let quiz = "choices: 4\nquestions: [{question: a}]\n";
    let map = |keys: String| format!("{quiz}x: {{{keys}}}\n").into_bytes();
    let list = |count: usize| (0..count).map(|at| format!("[a{at}], ")).collect();
    let pairs = |count: usize| {
        let pairs: String = (0..count)
            .map(|at| format!("{at}: a, '{at}': a, "))
            .collect();
        map(pairs)
    };
    let number = |digits: usize| {
        let points = "f".repeat(digits);
        format!("choices: 4\nquestions: [{{question: a, points: 0x{points}}}]\n").into_bytes()
    };
    vec![
        ("a key that is a list", map(list(1)), MALFORMED),
        (
            "too many keys that are lists in one line",
            map(list(2_000)),
            LIMIT,
        ),
        ("two keys with the same text", pairs(1), MALFORMED),
        (
            "too many keys with the same text in one line",
            pairs(1_000),
            LIMIT,
        ),
        (
            "too many keys with no value in one line",
            map((0..8_000).map(|at| format!("a{at},")).collect()),
            LIMIT,
        ),
        ("a number in base 16", number(4), MALFORMED),
        (
            "a number in base 16 with too many digits",
            number(20_000),
            LIMIT,
        ),
    ]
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
    let mut cases = vec![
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
                b"  - question: the&alpha; rays\n    choices: 2\n",
            ]
            .concat(),
            LIMIT,
        ),
        ("instructions with some marks", marks(1_000), SUCCESS),
        ("instructions with too many marks", marks(45_000), LIMIT),
        (
            "long instructions with too many marks",
            marks(99_000),
            LIMIT,
        ),
        (
            "instructions with too many marks in 20 lines",
            with_instructions("|", &lines(&MARKS.repeat(200), 20)),
            LIMIT,
        ),
        ("an answer sheet with the most choices", sheet(100), SUCCESS),
        (
            "a question with more answers than a question can have choices",
            format!(
                "questions: [{{choices: 4, answer: [{}]}}]",
                "A, ".repeat(27)
            )
            .into_bytes(),
            LIMIT,
        ),
        (
            "a sheet of 800 questions with the most choices",
            sheet(800),
            LIMIT,
        ),
        (
            "a sheet of 1,000 questions with the most choices",
            sheet(1_000),
            LIMIT,
        ),
        (
            "a sheet of 1,990 questions with a letter for each choice and a wrong question",
            format!("{LETTERS}\nquestions: [{}5]", "{}, ".repeat(1_990)).into_bytes(),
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
    ];
    cases.extend(aliases());
    cases.extend(keys());
    cases
}

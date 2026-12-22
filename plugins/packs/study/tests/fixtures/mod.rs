#![allow(dead_code, reason = "each test crate uses a part of the builders")]
#![allow(
    clippy::cast_possible_truncation,
    reason = "a fixture is smaller than each field of its format"
)]
#![allow(clippy::expect_used, reason = "a failed step stops the test")]

pub(crate) mod damage;

use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

pub(crate) const OLD: &[u8] = include_bytes!("old.apkg");
pub(crate) const NEW: &[u8] = include_bytes!("new.apkg");
pub(crate) const QUIZ: &str = include_str!("quiz.omr");

pub(crate) const OLD_NOTES: usize = 151;
pub(crate) const NEW_NOTES: usize = 404;

pub(crate) const NEW_START: &str = "\
h1: Science
th: Front | Back | Tags
td: What is [b:this]?<br>![a cell](cell&wall.jpg) | A cell\u{A0}wall [cell.mp3](cell.mp3) | biology
td: Mass of Math(InlineMath, \"E = mc^2\") | - energy - [i:mass] |
h2: Chemistry
th: Element | Symbol | Tags
td: Gold | Au | metal d-block
td: Silver | Ag |
td: Isotope 0 | [sup:0]X |
";

pub(crate) const OLD_START: &str = "\
h1: Français
h2: Unité 1
th: Word | Meaning | Tags
td: mot 0 | word 0 | a b
";

pub(crate) const QUIZ_OUTLINE: &str = "\
meta title: Cell biology quiz
td: Name |
td: Class |
td: Date |
para: Fill [b:one] bubble for each question.
h1: Cells
1. para: Which part of a cell makes energy? (1 point)
1. 1. plain: Nucleus
1. 2. plain: Mitochondrion
1. 3. plain: Ribosome
2. para: Solve Math(InlineMath, \"x^2 = 4\"). (2.5 points)
2. 1. plain: -2
2. 2. plain: [i:x] = 2
2. 3. plain: 4.
h1: Statements
3. para: Plants have cell walls. (0.25 points)
3. 1. plain: True
3. 2. plain: False
4. para: Did you study?
4. 1. plain: True
4. 2. plain: False
SHEET> h1: Answer sheet
SHEET> th: Question | A | B | C
SHEET> td: 1 | Ⓐ | Ⓑ | Ⓒ
SHEET> td: 2 | Ⓐ | Ⓑ | Ⓒ
SHEET> td: 3 | Ⓐ | Ⓑ |
SHEET> td: 4 | Ⓐ | Ⓑ |
KEY> h1: Answer key
KEY> th: Question | Answer | Points | Explanation
KEY> td: 1 | B | 1 | Mitochondria make ATP.
KEY> td: 2 | A, B | 2.5 |
KEY> td: 3 | A | 0.25 |
KEY> td: 4 | not scored |  |
KEY> para: Total points 3.75";

pub(crate) fn short(outline: &str) -> String {
    let part = |name: &str| format!("div.{name}#{name}[style=break-before: page]>");
    outline
        .replace(&part("answer-sheet"), "SHEET>")
        .replace(&part("answer-key"), "KEY>")
}

pub(crate) fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = ArchiveWriter::new();
    for (name, bytes) in entries {
        archive.write_deflated(name, bytes).expect("the entry fits");
    }
    archive.finish().expect("the archive ends")
}

pub(crate) fn entry(package: &[u8], name: &str) -> Vec<u8> {
    let mut archive = Archive::open(package, ArchiveLimits::default()).expect("a ZIP archive");
    let entry = archive.read(name).expect("the entry reads");
    entry.expect("the package has the entry")
}

pub(crate) fn zstd(bytes: &[u8]) -> Vec<u8> {
    let mut frame = vec![0x28, 0xB5, 0x2F, 0xFD, 0xA0];
    frame.extend((bytes.len() as u32).to_le_bytes());
    let mut blocks = bytes.chunks(128 << 10).peekable();
    while let Some(block) = blocks.next() {
        let head = (block.len() as u32) << 3 | u32::from(blocks.peek().is_none());
        frame.extend(&head.to_le_bytes()[..3]);
        frame.extend(block);
    }
    frame
}

pub(crate) fn quiz_of(questions: usize) -> String {
    let question = "\n  - question: Which of these words is the name of a planet?\n    choices: [Oak, Mars, Iron, Paris]\n    answer: B";
    format!(
        "title: Long quiz\nquestions:{}\n",
        question.repeat(questions)
    )
}

//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`.

mod fixtures;

use study::package::{self, Card, Content, Deck};
use weavon_plugin_kit::testing::{
    Module, canonical_outline, check_low_fuel, check_no_host_error, check_pack, check_statuses,
    convert, module, returned, run, status, usual_limits,
};
use weavon_plugin_sdk::Failure;
use weavon_wasm_filter::{PluginError, PluginLimits};

use fixtures::{NEW, NEW_NOTES, NEW_START, OLD, OLD_NOTES, QUIZ, QUIZ_OUTLINE, damage, short};

fn study() -> &'static Module {
    module("weavon-plugin-study")
}

fn rows(outline: &str) -> usize {
    outline.lines().filter(|line| line.contains("td: ")).count()
}

#[test]
fn pack_names_one_module_for_each_format() {
    let descriptor = include_bytes!("../plugin.json");
    check_pack("study", descriptor, study(), &["apkg", "omr"]);
    assert_eq!(study().file_name, "study.wasm");
}

#[test]
fn module_gives_the_outline_of_each_format() {
    let new = convert(study(), NEW);
    assert!(new.starts_with(NEW_START), "{new}");
    assert_eq!(rows(&new), NEW_NOTES);
    assert_eq!(rows(&convert(study(), OLD)), OLD_NOTES);
    let quiz = convert(study(), QUIZ.as_bytes());
    assert_eq!(short(&quiz), QUIZ_OUTLINE);
}

#[test]
fn damaged_files_end_with_their_status_in_each_limit() {
    check_statuses(study(), ::study::run, &damage::cases());
}

#[test]
fn changed_files_do_not_stop_the_module() {
    for (name, input) in damage::changed_files(10) {
        match run(study(), &input) {
            (Ok(_) | Err(PluginError::PluginReturned(_)), _) => {}
            (Err(error), _) => panic!("{name}: {error:?}"),
        }
    }
}

#[allow(clippy::expect_used, reason = "a failed step stops the test")]
fn package_of(notes: usize, front: &str, back: &str) -> Vec<u8> {
    let card = |number: usize| Card {
        content: Content::Basic {
            front: format!("{front} {number}"),
            back: back.into(),
        },
        tags: vec!["unit1".into()],
    };
    let deck = Deck {
        name: "Deck".into(),
        cards: (0..notes).map(card).collect(),
    };
    package::write(&[deck], &[], 0).expect("the package writes")
}

const FRONT: &str = "What is the <b>word</b> of this deck with the number";
const BACK: &str = "The answer has a few words, and it is one short sentence.";

#[test]
fn package_of_five_hundred_notes_fits_the_restricted_limits() {
    const NOTES: usize = 500;
    assert_eq!(
        rows(&convert(study(), &package_of(NOTES, FRONT, BACK))),
        NOTES
    );
}

fn check_large(file: &[u8], expected_rows: usize) {
    let (usual, output) = status(study(), file, &usual_limits());
    assert_eq!(usual, 0);
    assert_eq!(rows(&canonical_outline(&output)), expected_rows);
    assert_eq!(returned(study(), file), Failure::Limit.status());
}

#[test]
fn package_of_ten_thousand_notes_fits_only_the_usual_limits() {
    check_large(&package_of(10_000, FRONT, BACK), 10_000);
}

#[test]
fn collection_of_four_megabytes_fits_only_the_usual_limits() {
    let back = "Photosynthesis transforms sunlight, water, and carbon dioxide into \
                chemical energy inside green plants. ";
    let file = package_of(4_000, "Process", &back.repeat(10));
    assert!(fixtures::entry(&file, "collection.anki2").len() > 4 << 20);
    check_large(&file, 4_000);
}

#[test]
fn quiz_of_one_thousand_questions_fits_only_the_usual_limits() {
    let quiz = fixtures::quiz_of(1_000);
    check_large(quiz.as_bytes(), 2 * 1_000 + 2);
}

#[test]
fn files_with_too_many_notes_or_questions_end_with_a_status_in_each_limit() {
    let files = [
        ("notes", package_of(1_320, "A question", BACK)),
        ("notes", package_of(1_330, "A question", BACK)),
        ("questions", fixtures::quiz_of(350).into_bytes()),
        ("questions", fixtures::quiz_of(7_100).into_bytes()),
    ];
    let files = files.map(|(name, file)| (format!("{name}, {} bytes", file.len()), file));
    check_no_host_error(study(), &files);
}

#[test]
fn note_with_one_long_text_ends_with_a_status_in_each_limit() {
    let files = [1_575_000, 3_000_000].map(|len: usize| {
        let file = package_of(1, FRONT, &"a b ".repeat(len / 4));
        (format!("{len} bytes"), file)
    });
    check_no_host_error(study(), &files);
}

#[test]
fn files_end_with_a_status_in_a_host_with_little_fuel() {
    let quiz = fixtures::quiz_of(1_000).into_bytes();
    let blank = [QUIZ.as_bytes(), &b"\n".repeat(3 << 20)].concat();
    let files = [
        ("a new package", NEW.to_vec()),
        ("an old package", OLD.to_vec()),
        ("a quiz", QUIZ.into()),
        ("a long quiz", quiz),
        ("a quiz with empty lines", blank),
    ];
    let files = files.map(|(name, file)| (name.to_owned(), file));
    check_low_fuel(study(), &files);
}

#[test]
fn notes_with_long_image_descriptions_fit_the_default_limits() {
    let images = fixtures::heavy::notes_with_images();
    let (status, _) = status(study(), &images, &PluginLimits::default());
    assert_eq!(status, 0);
}

#[test]
fn quiz_of_one_hundred_and_fifty_questions_fits_the_restricted_limits() {
    const QUESTIONS: usize = 150;
    let outline = convert(study(), fixtures::quiz_of(QUESTIONS).as_bytes());
    assert_eq!(rows(&outline), 2 * QUESTIONS + 2);
}

#[test]
fn quiz_with_brackets_in_a_comment_fits_the_restricted_limits() {
    let comment = " ] #".repeat(2_000);
    let quiz = format!("choices: 2\nquestions:\n- question: a\n#{comment}\n");
    assert!(rows(&convert(study(), quiz.as_bytes())) > 0);
}

/// The questions have spaces before their marks, commas in their choices, or letters of
/// three bytes.
#[test]
fn quizzes_in_other_languages_fit_the_restricted_limits() {
    const QUESTIONS: usize = 40;
    const QUIZZES: [&str; 2] = [
        "- question: Quelle partie de la cellule produit l'énergie ? Une seule est correcte\n  \
         choices:\n  - Le noyau\n  - La mitochondrie, très petite\n  answer: B\n  \
         explanation: Les mitochondries produisent l'ATP, « l'énergie » de la cellule.\n",
        "- question: कोशिका का कौन सा भाग ऊर्जा बनाता है, और कौन सा भाग योजना रखता है?\n  \
         choices:\n  - केंद्रक\n  - माइटोकॉन्ड्रिया, छोटा भाग\n  answer: B\n  \
         explanation: माइटोकॉन्ड्रिया एटीपी बनाता है, यानी ऊर्जा.\n",
    ];
    for question in QUIZZES {
        let quiz = format!("title: Quiz\nquestions:\n{}", question.repeat(QUESTIONS));
        assert!(
            rows(&convert(study(), quiz.as_bytes())) >= QUESTIONS,
            "{question}"
        );
    }
}

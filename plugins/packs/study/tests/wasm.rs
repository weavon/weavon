//! Tests of the release WebAssembly module in the plugin host of Weavon,
//! `weavon_wasm_filter`, with the restricted limits of a sandboxed run.

mod fixtures;

use study::package::{self, Card, Content, Deck};
use weavon_plugin_kit::testing::{Module, canonical_outline, check_pack, convert, module, run};
use weavon_wasm_filter::PluginError;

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
fn damaged_files_end_with_their_status_in_the_restricted_memory() {
    for (name, input, status) in damage::cases() {
        match run(study(), &input) {
            (Ok(_), output) => {
                assert_eq!(status, 0, "{name}");
                canonical_outline(&output);
            }
            (Err(PluginError::PluginReturned(returned)), _) => {
                assert_eq!(returned, status, "{name}");
            }
            (Err(error), _) => panic!("{name}: {error:?}"),
        }
    }
}

#[test]
fn changed_files_do_not_stop_the_module() {
    for (name, input) in damage::changed_files(10) {
        match run(study(), &input) {
            (Ok(_) | Err(PluginError::PluginReturned(_) | PluginError::OutOfFuel), _) => {}
            (Err(error), _) => panic!("{name}: {error:?}"),
        }
    }
}

#[test]
fn package_of_five_hundred_notes_fits_the_restricted_limits() {
    const NOTES: usize = 500;
    let card = |number: usize| Card {
        content: Content::Basic {
            front: format!("What is the <b>word</b> {number} in this deck?"),
            back: "The answer has a few words, and it is one short sentence.".into(),
        },
        tags: vec!["unit1".into()],
    };
    let deck = Deck {
        name: "Deck".into(),
        cards: (0..NOTES).map(card).collect(),
    };
    let file = package::write(&[deck], &[], 0).expect("the package writes");
    assert_eq!(rows(&convert(study(), &file)), NOTES);
}

#[test]
fn quiz_of_one_hundred_and_fifty_questions_fits_the_restricted_limits() {
    const QUESTIONS: usize = 150;
    let outline = convert(study(), fixtures::quiz_of(QUESTIONS).as_bytes());
    assert_eq!(rows(&outline), 2 * QUESTIONS + 2);
}

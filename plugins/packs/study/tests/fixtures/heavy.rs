//! Collections with a small number of notes or settings that need much fuel.

use std::ops::Range;

use weavon_plugin_kit::testing::{RawFile, raw_zip};

use super::damage::{
    CARDS, Case, FIELDS, LARGE_PAGE, LIMIT, MALFORMED, NAMES, NOTES, SUCCESS, Table, Value, card,
    cell, collection, encoded_collection, long_cell, notes, old_collection, old_package, one_card,
    one_note, pages, text,
};

/// The number of the first note in [`deck`]. Each number has four bytes.
const FIRST_NOTE: u32 = 1 << 24;
const USUAL_NOTES: u32 = 2_000;

/// A package with one row that is longer than a page. `file` makes the
/// collection from the row.
fn with_long_row(values: &[Value<'_>], file: impl Fn(Vec<u8>) -> Vec<u8>) -> Vec<u8> {
    let of = |next: u32| {
        let (row, rest) = long_cell(values, next);
        (file(row), rest)
    };
    let pages = of(0).0.len() / LARGE_PAGE;
    let (file, rest) = of(pages as u32 + 1);
    let collection = [file, rest].concat();
    raw_zip(&[RawFile::stored("collection.anki2", &collection)])
}

fn of_settings(models: &str) -> Vec<u8> {
    with_long_row(&[text(models), text("{}")], |row| {
        let settings = ("col", "models, decks", pages([row]));
        collection(&[one_note(), one_card(), settings])
    })
}

/// A collection with `name` in the only row of the table `of`.
fn of_name(of: &str, name: &str) -> Vec<u8> {
    let short = |id: Value<'_>| cell(1, &[id, text("a")]);
    with_long_row(&[(0, &[]), text(name)], |row| {
        let names = |table: &'static str| {
            let row = if table == of {
                row.clone()
            } else {
                short((0, &[]))
            };
            (table, NAMES, pages([row]))
        };
        collection(&[
            one_note(),
            one_card(),
            names("notetypes"),
            ("fields", FIELDS, pages([short((1, &[1]))])),
            names("decks"),
        ])
    })
}

fn of_type_name(name: &str) -> Vec<u8> {
    of_name("notetypes", name)
}

fn of_long_note(tags: &str, fields: &str) -> Vec<u8> {
    let values = [(0, &[][..]), (1, &[1]), text(tags), text(fields)];
    with_long_row(&values, |row| {
        old_collection(("notes", NOTES, pages([row])), one_card())
    })
}

fn of_fields(fields: &[String]) -> Vec<u8> {
    old_package(&old_collection(notes(fields), one_card()))
}

fn with_notes(notes: Vec<Vec<u8>>) -> Vec<u8> {
    old_package(&old_collection(("notes", NOTES, pages(notes)), one_card()))
}

fn note_with_tags(tags: &str) -> Vec<u8> {
    cell(1, &[(0, &[]), (1, &[1]), text(tags), text("a")])
}

/// Notes with a card for each note, and `cards_of_first` more cards for the
/// first note.
fn deck(fields: &[String], cards_of_first: u32) -> Vec<u8> {
    let numbered = (FIRST_NOTE..).zip(fields).map(|(id, fields)| {
        let id = id.to_be_bytes();
        let id: Value<'_> = (4, &id);
        cell(1, &[id, (1, &[1]), text(""), text(fields)])
    });
    let columns = NOTES.replace(" integer primary key", "");
    let notes: Table<'_> = ("notes", &columns, pages(numbered));
    let count = fields.len() as u32 + cards_of_first;
    let cards = (0..count).map(|at| {
        let note = FIRST_NOTE + at.saturating_sub(cards_of_first);
        card(&note.to_be_bytes(), 1)
    });
    old_package(&old_collection(notes, ("cards", CARDS, pages(cards))))
}

fn usual_notes_and(heavy: &[String], cards_of_first: u32) -> Vec<u8> {
    let usual = (0..USUAL_NOTES).map(|at| format!("word {at}\u{1F}a short answer"));
    let fields: Vec<String> = usual.chain(heavy.iter().cloned()).collect();
    deck(&fields, cards_of_first)
}

pub(crate) fn notes_with_images() -> Vec<u8> {
    let image = format!("<img href=y src=x alt={}>", "a".repeat(9_025));
    of_fields(&vec![image; 31])
}

/// A collection in UTF-16 whose only note has `len` bytes.
fn of_wide_note(len: usize) -> Vec<u8> {
    const ENCODING: Range<usize> = 56..60;
    const UTF_16: u32 = 2;
    let wide = |text: &str| text.chars().flat_map(|c| [c, '\0']).collect();
    // These two bytes are one character in UTF-16.
    let note = "\"o".repeat(len / 2);
    let values = [(0, &[][..]), (1, &[1]), text(""), text(&note)];
    with_long_row(&values, |row| {
        let notes = ("notes", NOTES, pages([row]));
        let settings = cell(1, &[text("{\0}\0"), text("{\0}\0")]);
        let settings = ("col", "models, decks", pages([settings]));
        let tables = [notes, one_card(), settings];
        let mut file = encoded_collection(&tables, wide);
        file[ENCODING].copy_from_slice(&UTF_16.to_be_bytes());
        file
    })
}

/// A collection whose only note has `len` bytes that are not UTF-8.
fn of_wrong_note(len: usize) -> Vec<u8> {
    let note = vec![0xFF; len];
    let note = (13 + 2 * len, &note[..]);
    with_long_row(&[(0, &[]), (1, &[1]), text(""), note], |row| {
        old_collection(("notes", NOTES, pages([row])), one_card())
    })
}

/// Collections with one long name, or with one note that has many fields, a long tag, or a
/// long text.
pub(crate) fn long_texts() -> Vec<(String, Vec<u8>)> {
    let of_len = |len: usize| {
        let name = of_type_name(&"a ".repeat(len / 2));
        let fields = of_long_note("", &"a\u{1F}".repeat(len / 2));
        let word = "a".repeat(len);
        let tag = of_long_note(&word, "a");
        let deck = of_name("decks", &word);
        [
            (format!("a name of {len} bytes"), name),
            (format!("fields of {len} bytes"), fields),
            (format!("a tag of {len} bytes"), tag),
            (format!("a deck name of {len} bytes"), deck),
            (
                format!("a text of {len} bytes in UTF-16"),
                of_wide_note(len),
            ),
            (
                format!("{len} bytes that are not UTF-8"),
                of_wrong_note(len),
            ),
        ]
    };
    let word = "a".repeat(2_400_000);
    let formula = format!("\\({{{{c1::a}}}}{word}{{{{c1::b}}}}\\)");
    let formula = ("a formula".to_owned(), of_long_note("", &formula));
    let lengths = [400_000, 1_500_000, 4_000_000];
    let files = lengths.into_iter().flat_map(of_len);
    files.chain([formula]).collect()
}

pub(super) fn cases() -> Vec<Case> {
    const DEPTH: usize = 28;
    let tower = format!("{}1{}", "{\"\":".repeat(DEPTH), "}".repeat(DEPTH));
    let towers = |count: usize| {
        let towers = vec![tower.as_str(); count].join(",");
        format!("{{\"1\":{{\"name\":\"\",\"flds\":[],\"a\":[{towers}]}}}}")
    };
    let quotes = |count: usize| of_fields(&vec!["\"".repeat(20_000); count]);
    let tags = |tags: &str, count: usize| with_notes(vec![note_with_tags(tags); count]);
    let bold = "<b>a</b> ".repeat(2_000);
    let ends = |count: usize| "<b>".repeat(30) + &"</i>".repeat(count);
    vec![
        (
            "settings with deep objects",
            of_settings(&towers(200)),
            SUCCESS,
        ),
        (
            "settings with 1,500 deep objects",
            of_settings(&towers(1_500)),
            LIMIT,
        ),
        (
            "settings with 2,700 deep objects",
            of_settings(&towers(2_700)),
            LIMIT,
        ),
        (
            "settings with 2,700 deep objects and a wrong end",
            of_settings(&(towers(2_700) + "}")),
            LIMIT,
        ),
        (
            "settings with deep objects and a wrong end",
            of_settings(&(towers(200) + "}")),
            MALFORMED,
        ),
        (
            "a note type with many quotation marks in its name",
            of_type_name(&"\"".repeat(100_000)),
            LIMIT,
        ),
        ("a note with many quotation marks", quotes(1), SUCCESS),
        ("5 notes with many quotation marks", quotes(5), LIMIT),
        ("10 notes with many quotation marks", quotes(10), LIMIT),
        (
            "a note with many slashes in its tags",
            tags(&"/".repeat(30_000), 1),
            SUCCESS,
        ),
        (
            "15 notes with many slashes in their tags",
            tags(&"/".repeat(30_000), 15),
            LIMIT,
        ),
        (
            "15 notes with many short tags",
            tags(&"/ ".repeat(15_000), 15),
            LIMIT,
        ),
        (
            "a note with some names of characters",
            of_fields(&["&eacute;".repeat(500)]),
            SUCCESS,
        ),
        (
            "a note with too many names of characters",
            of_fields(&["&eacute;".repeat(6_000)]),
            LIMIT,
        ),
        (
            "a note with too many backslashes",
            of_long_note("", &"\\".repeat(500_000)),
            LIMIT,
        ),
        (
            "a note whose tags are a control character",
            with_notes(["\u{0B}", "a"].map(note_with_tags).to_vec()),
            SUCCESS,
        ),
        (
            "a note whose tags have the mark between two fields",
            with_notes(["a\u{1F}b", "a"].map(note_with_tags).to_vec()),
            SUCCESS,
        ),
        (
            "a note with 30 open elements and end tags",
            of_fields(&[ends(2_000)]),
            SUCCESS,
        ),
        (
            "a note with 30 open elements and too many end tags",
            of_fields(&[ends(8_500)]),
            LIMIT,
        ),
        (
            "2,000 usual notes and a note with many bold words",
            usual_notes_and(&[bold], 0),
            LIMIT,
        ),
        (
            "2,000 usual notes and a note with a long text",
            usual_notes_and(&["a".repeat(60_000), "a".repeat(60_000)], 0),
            LIMIT,
        ),
        (
            "2,000 usual notes and a note with many fields",
            usual_notes_and(&["a\u{1F}".repeat(1_000)], 0),
            LIMIT,
        ),
        (
            "2,000 usual notes and too many cards for one note",
            usual_notes_and(&[], 5_000),
            LIMIT,
        ),
    ]
}

use weavon_plugin_sdk::Failure;

use super::{NEW, OLD, QUIZ, entry, zip, zstd};

const SUCCESS: i32 = 0;
const UNKNOWN: i32 = Failure::UnknownFormat.status();
const MALFORMED: i32 = Failure::Malformed.status();
const LIMIT: i32 = Failure::Limit.status();

const PAGE: usize = 512;
const NOTES_ROOT: usize = 3;

pub(crate) type Case = (&'static str, Vec<u8>, i32);

pub(crate) fn old_package(collection: &[u8]) -> Vec<u8> {
    zip(&[("collection.anki2", collection)])
}

pub(crate) fn new_package(collection: &[u8]) -> Vec<u8> {
    zip(&[("collection.anki21b", collection)])
}

pub(crate) fn complete_files() -> [Vec<u8>; 3] {
    [OLD.to_vec(), NEW.to_vec(), QUIZ.as_bytes().to_vec()]
}

pub(crate) fn cases() -> Vec<Case> {
    [package_cases(), quiz_cases()].concat()
}

fn package_cases() -> Vec<Case> {
    let old = entry(OLD, "collection.anki2");
    let new = entry(NEW, "collection.anki21b");
    let changed = |at: usize, bytes: &[u8]| {
        let mut old = old.clone();
        old[at..at + bytes.len()].copy_from_slice(bytes);
        old_package(&old)
    };
    let root = (NOTES_ROOT - 1) * PAGE;
    // The first cell of the root page starts with the number of its child.
    let first = usize::from(u16::from_be_bytes([old[root + 12], old[root + 13]]));
    let child = root + first;
    let mut other_magic = new.clone();
    other_magic[0] = 0;
    let mut long_block = zstd(&old);
    long_block[9..12].fill(0xFF);
    let mut large = zstd(&old);
    large[5..9].fill(0xFF);
    vec![
        (
            "an archive with no collection",
            zip(&[("word/document.xml", b"")]),
            UNKNOWN,
        ),
        ("a collection with no byte", old_package(b""), MALFORMED),
        (
            "a collection that is text",
            old_package(b"SQLite format 2"),
            MALFORMED,
        ),
        (
            "half of a collection",
            old_package(&old[..old.len() / 2]),
            MALFORMED,
        ),
        ("a page with no size", changed(16, &[0, 0]), MALFORMED),
        ("a page with a wrong size", changed(16, &[2, 1]), MALFORMED),
        (
            "a page with only reserved bytes",
            changed(20, &[255]),
            MALFORMED,
        ),
        (
            "an unknown text encoding",
            changed(56, &[0, 0, 0, 9]),
            MALFORMED,
        ),
        ("a page of an unknown type", changed(root, &[7]), MALFORMED),
        ("too many cells", changed(root + 3, &[255, 255]), MALFORMED),
        (
            "a page that is in itself",
            changed(child, &(NOTES_ROOT as u32).to_be_bytes()),
            MALFORMED,
        ),
        (
            "a page after the end of the file",
            changed(child, &[0x7F, 255, 255, 255]),
            MALFORMED,
        ),
        ("the page 0", changed(child, &[0; 4]), MALFORMED),
        (
            "a new package with no compression",
            new_package(&old),
            MALFORMED,
        ),
        (
            "data with a different start",
            new_package(&other_magic),
            MALFORMED,
        ),
        (
            "compressed data that ends too early",
            new_package(&new[..new.len() / 2]),
            MALFORMED,
        ),
        (
            "a block that is too long",
            new_package(&long_block),
            MALFORMED,
        ),
        ("a collection above the cap", new_package(&large), LIMIT),
        (
            "an old collection in a new package",
            new_package(&zstd(&old)),
            SUCCESS,
        ),
    ]
}

fn quiz_cases() -> Vec<Case> {
    let quiz = |text: String| text.into_bytes();
    let question = |text: &str| quiz(format!("choices: 4\nquestions: [{{{text}}}]"));
    let bubbles = |count: usize| quiz(format!("choices: 3\nquestions: [{}]", "{}, ".repeat(count)));
    vec![
        ("no byte", Vec::new(), UNKNOWN),
        ("a text", b"text".to_vec(), UNKNOWN),
        ("binary data", vec![0xFF, 0xFE, 0, 0xD8], UNKNOWN),
        ("YAML with other keys", b"openapi: 3.0.0".to_vec(), UNKNOWN),
        ("text that is not YAML", b"questions: [".to_vec(), MALFORMED),
        ("no question", b"questions: []".to_vec(), MALFORMED),
        (
            "a question with no choice",
            b"questions: [{}]".to_vec(),
            MALFORMED,
        ),
        (
            "a question with one choice",
            question("choices: [a]"),
            MALFORMED,
        ),
        ("a key that is not correct", question("anser: A"), MALFORMED),
        (
            "an answer that is not a choice",
            question("answer: E"),
            MALFORMED,
        ),
        ("points below zero", question("points: -1"), MALFORMED),
        (
            "points with three decimal places",
            question("points: 0.125"),
            MALFORMED,
        ),
        ("too many points", question("points: 10001"), LIMIT),
        (
            "the largest number of choices",
            question("choices: 26"),
            SUCCESS,
        ),
        ("too many choices", question("choices: 27"), LIMIT),
        ("too many questions", bubbles(2_001), LIMIT),
        (
            "collections in too many collections",
            quiz(format!("questions: {}", "[".repeat(5_000))),
            MALFORMED,
        ),
    ]
}

pub(crate) struct Numbers(u64);

impl Numbers {
    pub(crate) fn new(seed: u64) -> Self {
        Numbers(seed | 1)
    }

    pub(crate) fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }
}

fn change(bytes: &mut [u8], numbers: &mut Numbers) {
    for _ in 0..=numbers.below(4) {
        let at = numbers.below(bytes.len());
        bytes[at] = match numbers.below(4) {
            0 => 0,
            1 => 0xFF,
            2 => bytes[at] ^ 1 << numbers.below(8),
            _ => numbers.below(256) as u8,
        };
    }
}

type Rebuild = fn(&[u8]) -> Vec<u8>;

pub(crate) fn parts() -> Vec<(&'static str, Vec<u8>, Rebuild)> {
    let old = entry(OLD, "collection.anki2");
    let roots = old[..6 * PAGE].to_vec();
    vec![
        ("the collection", old, old_package),
        ("the first pages", roots, |roots| {
            let old = entry(OLD, "collection.anki2");
            old_package(&[roots, &old[roots.len()..]].concat())
        }),
        (
            "the compressed data",
            entry(NEW, "collection.anki21b"),
            new_package,
        ),
        ("the quiz", QUIZ.as_bytes().to_vec(), <[u8]>::to_vec),
    ]
}

pub(crate) fn changed_files(count: usize) -> impl Iterator<Item = (String, Vec<u8>)> {
    let files = complete_files().into_iter();
    let files = files.map(|file| ("a complete file", file, <[u8]>::to_vec as Rebuild));
    let parts = parts().into_iter().chain(files);
    parts.flat_map(move |(name, part, file)| {
        let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
        (0..count).map(move |number| {
            let mut part = part.clone();
            change(&mut part, &mut numbers);
            (format!("{name} {number}"), file(&part))
        })
    })
}

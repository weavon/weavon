use weavon_archive::zip::ArchiveWriter;
use weavon_plugin_sdk::Failure;

use super::{
    NEW, OLD, QUIZ, WEIGHTS_256, ZSTD_BLOCK, ZstdBlock, entry, huffman_frame, raw_blocks, zip,
    zstd, zstd_frame,
};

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
    [
        package_cases(),
        compression_cases(),
        overflow_cases(),
        quiz_cases(),
    ]
    .concat()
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

fn compression_cases() -> Vec<Case> {
    let old = zstd(&entry(OLD, "collection.anki2"));
    // One literal, and one match of 65,539 bytes at the distance 1.
    let long_match = [9, b'x', 1, 0x54, 1, 0, 52, 0, 0, 1];
    let long_match = ZstdBlock::Compressed(long_match.to_vec());
    let one_byte = ZstdBlock::Repeated(b'x', ZSTD_BLOCK);
    vec![
        (
            "compressed data that repeats one byte",
            new_package(&zstd_frame(None, &vec![one_byte; 400])),
            LIMIT,
        ),
        (
            "compressed data that repeats one match",
            new_package(&zstd_frame(None, &vec![long_match; 800])),
            LIMIT,
        ),
        (
            "a content size that is too large for the data",
            new_package(&zstd_frame(Some(200 << 20), &raw_blocks(b"x"))),
            LIMIT,
        ),
        (
            "a Huffman table with a symbol after the last byte value",
            new_package(&[old, huffman_frame(WEIGHTS_256, &[0, 1])].concat()),
            MALFORMED,
        ),
    ]
}

/// A new package that has the old collection with one long note. The note
/// continues on the page `next`, and each page after the old collection is zero.
fn note_with_overflow(next: u32) -> Vec<u8> {
    const LEAF: u8 = 13;
    const CELL: usize = 12;
    const LOCAL: usize = 39;
    const PAGES: usize = 14_000;
    const RAW_LEN: usize = 5 * ZSTD_BLOCK;
    let len = LOCAL + PAGES * (PAGE - 4);
    let digit = |shift: u32| (len >> shift) as u8 & 0x7F;
    let rowid = 1;
    let head = [
        digit(21) | 0x80,
        digit(14) | 0x80,
        digit(7) | 0x80,
        digit(0),
        rowid,
    ];
    let mut raw = entry(OLD, "collection.anki2");
    let root = &mut raw[(NOTES_ROOT - 1) * PAGE..NOTES_ROOT * PAGE];
    root.fill(0);
    root[0] = LEAF;
    root[4] = 1;
    root[9] = CELL as u8;
    root[CELL..CELL + head.len()].copy_from_slice(&head);
    let end = CELL + head.len() + LOCAL;
    root[end..end + 4].copy_from_slice(&next.to_be_bytes());
    raw.resize(RAW_LEN, 0);
    let zeros = len.div_ceil(ZSTD_BLOCK);
    let mut blocks = raw_blocks(&raw);
    blocks.resize(blocks.len() + zeros, ZstdBlock::Repeated(0, ZSTD_BLOCK));
    let size = RAW_LEN + zeros * ZSTD_BLOCK;
    let mut archive = ArchiveWriter::new();
    archive
        .write_stored("collection.anki21b", &zstd_frame(Some(size), &blocks))
        .expect("the entry fits");
    archive.finish().expect("the archive ends")
}

fn overflow_cases() -> Vec<Case> {
    let last = entry(OLD, "collection.anki2").len() / PAGE;
    vec![
        (
            "a long note that continues on the page 0",
            note_with_overflow(0),
            MALFORMED,
        ),
        (
            "a long note that continues after the end of the file",
            note_with_overflow(u32::MAX),
            MALFORMED,
        ),
        (
            "a long note that ends too early",
            note_with_overflow(last as u32 + 1),
            MALFORMED,
        ),
    ]
}

fn quiz_cases() -> Vec<Case> {
    let quiz = |text: String| text.into_bytes();
    let question = |text: &str| quiz(format!("choices: 4\nquestions: [{{{text}}}]"));
    let bubbles = |count: usize| quiz(format!("choices: 3\nquestions: [{}]", "{}, ".repeat(count)));
    let long_choices = |rest: &str| {
        let choices = format!("{}, ", "a".repeat(2_000)).repeat(26);
        quiz(format!("choices: [{choices}]\n{rest}"))
    };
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
            "too many questions in all sections",
            quiz(format!(
                "choices: 26\nsections: [{}]",
                format!("{{questions: [{}]}}, ", "{}, ".repeat(1_000)).repeat(3)
            )),
            LIMIT,
        ),
        (
            "too many questions with the same long choices",
            long_choices(&format!("questions: [{}]", "{}, ".repeat(300))),
            LIMIT,
        ),
        (
            "sections with long choices and no question",
            long_choices(&format!("sections: [{}]", "{questions: []}, ".repeat(500))),
            MALFORMED,
        ),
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

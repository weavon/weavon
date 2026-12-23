use weavon_archive::zip::ArchiveWriter;
use weavon_plugin_kit::testing::{EmptyBlock, RawFile, raw_zip, zip_with_blocks};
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
        schema_cases(),
        row_cases(),
        text_cases(),
        block_cases(),
        quiz_cases(),
    ]
    .concat()
}

fn collection_name_with_other_case(number: usize) -> Vec<u8> {
    let mut letter = 0;
    let bytes = b"collection.anki2".iter().map(|byte| {
        if !byte.is_ascii_alphabetic() {
            return *byte;
        }
        letter += 1;
        byte ^ ((number >> (letter - 1) & 1) as u8) << 5
    });
    bytes.collect()
}

fn empty_pages() -> Vec<u8> {
    const LEAF: u8 = 13;
    const CHILDREN: u32 = 64;
    const FIRST_LEAF: u32 = 133;
    let interior = |children: std::ops::Range<u32>| {
        const INTERIOR: u8 = 5;
        let last = children.end - 1;
        let count = children.len() - 1;
        let mut page = vec![INTERIOR, 0, 0, 0, count as u8, 0, 0, 0];
        page.extend(last.to_be_bytes());
        let cells = page.len() + 2 * count;
        page.extend((0..count).flat_map(|at| ((cells + 5 * at) as u16).to_be_bytes()));
        page.extend(
            (children.start..last).flat_map(|child| [&child.to_be_bytes()[..], &[1]].concat()),
        );
        page.resize(PAGE, 0);
        page
    };
    let object = cell(
        1,
        &[
            text("table"),
            text("notetypes"),
            (0, &[]),
            (1, &[2]),
            text("CREATE TABLE notetypes (id integer primary key, name)"),
        ],
    );
    let start = PAGE - object.len();
    let mut file = entry(OLD, "collection.anki2")[..100].to_vec();
    file.extend([LEAF, 0, 0, 0, 1, 0, 0, 0]);
    file.extend((start as u16).to_be_bytes());
    file.resize(start, 0);
    file.extend(object);
    file.extend(interior(3..5));
    file.extend((3..FIRST_LEAF).flat_map(|page| {
        let first = 5 + (page - 3) * CHILDREN;
        interior(first..first + CHILDREN)
    }));
    let mut leaf = vec![LEAF];
    leaf.resize(PAGE, 0);
    file.extend(leaf.repeat(((FIRST_LEAF - 5) * CHILDREN) as usize));
    file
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
    let with_media = |count: usize| {
        let names: Vec<String> = (0..count).map(|at| at.to_string()).collect();
        let mut files: Vec<(&str, &[u8])> = vec![("collection.anki2", &old)];
        files.extend(names.iter().map(|name| (name.as_str(), &b""[..])));
        zip(&files)
    };
    let long_names = |byte: u8| {
        let names = (0..60).map(|at| [vec![byte; 60_000], vec![b'0' + at]].concat());
        let files = names.map(|name| (name, Vec::new()));
        zip_with_blocks(&files.collect::<Vec<_>>(), EmptyBlock::Stored)
    };
    let stored = |collection: &[u8]| raw_zip(&[RawFile::stored("collection.anki2", collection)]);
    let long_stored = |len: usize| {
        let mut collection = old.clone();
        collection.resize(len, 0);
        stored(&collection)
    };
    let same_names = |count: usize, extra: &[u8]| {
        let files = (0..count).map(|number| {
            let mut file = RawFile::stored(collection_name_with_other_case(number), b"");
            file.extra = extra.to_vec();
            file
        });
        raw_zip(&files.collect::<Vec<_>>())
    };
    let path_with_wrong_checksum = [0x75, 0x70, 5, 0, 1, 0, 0, 0, 0];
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
        (
            "a package with 10,000 media files",
            with_media(10_000),
            SUCCESS,
        ),
        ("an archive with long names", long_names(b'a'), UNKNOWN),
        (
            "an archive with long names of code page 437",
            long_names(0xE1),
            UNKNOWN,
        ),
        (
            "an archive with many forms of one name",
            same_names(16_000, b""),
            LIMIT,
        ),
        (
            "an archive with many names in the fields of its entries",
            same_names(40, &path_with_wrong_checksum.repeat(7_200)),
            LIMIT,
        ),
        ("a collection with no compression", stored(&old), SUCCESS),
        (
            "a long collection with no compression",
            long_stored(8 << 20),
            LIMIT,
        ),
        (
            "a collection with no compression that is longer than the memory",
            long_stored(17 << 20),
            LIMIT,
        ),
        ("pages with no row", stored(&empty_pages()), LIMIT),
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

fn one_long_note(start: &[u8], pages: usize, next: u32) -> (Vec<u8>, usize) {
    const LEAF: u8 = 13;
    const CELL: usize = 12;
    const LOCAL: usize = 39;
    let len = LOCAL + pages * (PAGE - 4);
    let mut cell = varint(len);
    let rowid = 1;
    cell.push(rowid);
    let end = cell.len() + LOCAL;
    cell.extend(start);
    cell.resize(end, 0);
    cell.extend(next.to_be_bytes());
    let mut collection = entry(OLD, "collection.anki2");
    let root = &mut collection[(NOTES_ROOT - 1) * PAGE..NOTES_ROOT * PAGE];
    root.fill(0);
    root[0] = LEAF;
    root[4] = 1;
    root[9] = CELL as u8;
    root[CELL..CELL + cell.len()].copy_from_slice(&cell);
    (collection, len)
}

/// A new package that has the old collection with one long note. The note
/// continues on the page `next`, and each page after the old collection is zero.
fn note_with_overflow(next: u32) -> Vec<u8> {
    const RAW_LEN: usize = 8 * ZSTD_BLOCK;
    let (mut raw, len) = one_long_note(&[], 14_000, next);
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

fn note_with_many_values() -> Vec<u8> {
    const PAGES: usize = 2_000;
    let (_, len) = one_long_note(&[], PAGES, 0);
    let first = entry(OLD, "collection.anki2").len() / PAGE + 1;
    let (mut collection, _) = one_long_note(&varint(len), PAGES, first as u32);
    for page in 1..=PAGES {
        let next = if page == PAGES { 0 } else { first + page };
        collection.extend((next as u32).to_be_bytes());
        collection.resize(collection.len() + PAGE - 4, 0);
    }
    old_package(&collection)
}

fn varint(value: usize) -> Vec<u8> {
    let last = value as u8 & 0x7F;
    let shifts = [21, 14, 7].into_iter().filter(|shift| value >> shift > 0);
    let digits = shifts.map(|shift| (value >> shift) as u8 | 0x80);
    digits.chain([last]).collect()
}

/// The kind of a value in a record, and its bytes.
type Value<'v> = (usize, &'v [u8]);

fn text(value: &str) -> Value<'_> {
    (13 + 2 * value.len(), value.as_bytes())
}

fn cell(row: u8, values: &[Value<'_>]) -> Vec<u8> {
    let kinds: Vec<_> = values.iter().flat_map(|(kind, _)| varint(*kind)).collect();
    let mut record = varint(1 + kinds.len());
    record.extend(kinds);
    record.extend(values.iter().flat_map(|(_, bytes)| *bytes));
    [varint(record.len()), vec![row], record].concat()
}

const LARGE_PAGE: usize = 1 << 16;

fn leaf(head: &[u8], copies: usize, cells: &[Vec<u8>]) -> Vec<u8> {
    const LEAF: u8 = 13;
    let mut starts = Vec::new();
    let mut start = LARGE_PAGE;
    for cell in cells {
        start -= cell.len();
        starts.extend(vec![start as u16; copies]);
    }
    let mut page = head.to_vec();
    page.extend([LEAF, 0, 0]);
    page.extend((starts.len() as u16).to_be_bytes());
    page.extend([0; 3]);
    page.extend(starts.iter().flat_map(|start| start.to_be_bytes()));
    page.resize(start, 0);
    page.extend(cells.iter().rev().flatten());
    page
}

fn file_head() -> Vec<u8> {
    const HEAD: usize = 100;
    let mut head = entry(OLD, "collection.anki2")[..HEAD].to_vec();
    head[16..18].copy_from_slice(&[0, 1]);
    let utf8 = 1;
    head[59] = utf8;
    head
}

fn schema(count: usize, name: &str, statement: &str) -> Vec<u8> {
    let values = [
        text("table"),
        text(name),
        (0, &[][..]),
        (1, &[2]),
        text(statement),
    ];
    old_package(&leaf(&file_head(), count, &[cell(1, &values)]))
}

type Table<'t> = (&'t str, &'t str, Vec<Vec<u8>>);

fn collection(tables: &[Table<'_>]) -> Vec<u8> {
    const INTERIOR: u8 = 5;
    let mut pages: Vec<Vec<u8>> = Vec::new();
    let mut objects = Vec::new();
    for (name, columns, leaves) in tables {
        let first = pages.len() as u32 + 2;
        pages.extend(leaves.iter().cloned());
        let last = first + leaves.len() as u32 - 1;
        let mut root = vec![INTERIOR, 0, 0];
        root.extend((leaves.len() as u16 - 1).to_be_bytes());
        root.extend([0; 3]);
        root.extend(last.to_be_bytes());
        let cells = root.len() + 2 * (leaves.len() - 1);
        root.extend((0..leaves.len() - 1).flat_map(|at| ((cells + 5 * at) as u16).to_be_bytes()));
        root.extend((first..last).flat_map(|child| [&child.to_be_bytes()[..], &[1]].concat()));
        root.resize(LARGE_PAGE, 0);
        pages.push(root);
        let statement = format!("CREATE TABLE {name} ({columns})");
        let root = [pages.len() as u8 + 1];
        let values = [
            text("table"),
            text(name),
            (0, &[][..]),
            (1, &root),
            text(&statement),
        ];
        objects.push(cell(1, &values));
    }
    let mut file = leaf(&file_head(), 1, &objects);
    file.extend(pages.concat());
    file
}

fn long_description(pages: usize) -> Vec<u8> {
    let (note, _) = one_long_note(&[6, 0, 0, 0, 0, 0], pages, 2);
    let root = &note[(NOTES_ROOT - 1) * PAGE..NOTES_ROOT * PAGE];
    let (head, cell) = root.split_at(8);
    const HEAD: usize = 100;
    let mut file = note[..HEAD].to_vec();
    file.extend(head);
    let start = file.len() + 2;
    file.extend((start as u16).to_be_bytes());
    file.extend(&cell[4..]);
    file.resize(PAGE, 0);
    for page in 2..pages as u32 + 2 {
        file.extend((page + 1).to_be_bytes());
        file.resize(file.len() + PAGE - 4, 0);
    }
    old_package(&file)
}

const NOTES: &str = "id integer primary key, mid, tags, flds";
const CARDS: &str = "id integer primary key, nid, did, ord, mod, usn, type, queue, due, ivl, factor, reps, lapses, left, odue, odid, flags, data";
const NAMES: &str = "id integer primary key, name";
const FIELDS: &str = "ntid, name";

fn pages(cells: impl IntoIterator<Item = Vec<u8>>) -> Vec<Vec<u8>> {
    let mut leaves = Vec::new();
    let (mut page, mut size) = (Vec::new(), 8);
    for cell in cells {
        if size + cell.len() + 2 > LARGE_PAGE {
            leaves.push(leaf(&[], 1, &std::mem::take(&mut page)));
            size = 8;
        }
        size += cell.len() + 2;
        page.push(cell);
    }
    leaves.push(leaf(&[], 1, &page));
    leaves
}

fn note(kind: &[u8], fields: &str) -> Vec<u8> {
    cell(1, &[(0, &[]), (kind.len(), kind), text(""), text(fields)])
}

fn notes(fields: &[String]) -> Table<'static> {
    let cells = fields.iter().map(|fields| note(&[1], fields));
    ("notes", NOTES, pages(cells))
}

fn card(note: &[u8], deck: u8) -> Vec<u8> {
    let zero: Value<'_> = (8, &[]);
    let kind = if note.len() == 6 { 5 } else { note.len() };
    let mut values = vec![(0, &[][..]), (kind, note), (1, std::slice::from_ref(&deck))];
    values.extend([
        (1, &[2][..]),
        (4, &[1, 2, 3, 4]),
        (1, &[0]),
        zero,
        zero,
        (2, &[1, 1]),
    ]);
    values.extend([zero; 8]);
    values.push(text(""));
    cell(1, &values)
}

fn one_card() -> Table<'static> {
    ("cards", CARDS, pages([card(&[1], 1)]))
}

fn cards(count: u32, note: impl Fn(u32) -> u32) -> Table<'static> {
    let id = |at| [&[1, 0x80], &note(at).to_be_bytes()[..]].concat();
    ("cards", CARDS, pages((0..count).map(|at| card(&id(at), 1))))
}

fn settings(models: &str, count: usize) -> Table<'static> {
    let row = cell(1, &[text(models), text("{}")]);
    ("col", "models, decks", pages(vec![row; count]))
}

fn one_note() -> Table<'static> {
    notes(&["a".to_owned()])
}

fn old_collection(notes: Table<'_>, cards: Table<'_>) -> Vec<u8> {
    collection(&[notes, cards, settings("{}", 1)])
}

fn names(types: usize, fields: usize, decks: usize) -> Vec<u8> {
    let name = cell(1, &[(0, &[]), text("a")]);
    let field = cell(1, &[(1, &[1]), text("a")]);
    old_package(&collection(&[
        one_note(),
        one_card(),
        ("notetypes", NAMES, pages(vec![name.clone(); types])),
        ("fields", FIELDS, pages(vec![field; fields])),
        ("decks", NAMES, pages(vec![name; decks])),
    ]))
}

fn row_cases() -> Vec<Case> {
    let shared = |pages: usize, count: usize| vec![leaf(&[], count, &[vec![1, 1, 1]]); pages];
    let one = |values: &[Value<'_>]| pages([cell(1, values)]);
    let mixed = |at: u32| at.wrapping_mul(0x9E37_79B1);
    let deck = "::".repeat(29_000);
    let long_name = "a".repeat(60_000);
    let each = |values: &dyn Fn(&[u8]) -> Vec<u8>| pages((1..=100).map(|id| values(&[id])));
    let zeros = |pages: usize| {
        let mut file = old_collection(one_note(), one_card());
        file.resize(file.len() + pages * LARGE_PAGE, 0);
        old_package(&file)
    };
    vec![
        (
            "note types that share their bytes",
            old_package(&collection(&[
                one_note(),
                one_card(),
                ("notetypes", NAMES, shared(11, 32_000)),
                ("fields", FIELDS, shared(1, 1)),
                ("decks", NAMES, shared(1, 1)),
            ])),
            LIMIT,
        ),
        (
            "cards that share their bytes",
            old_package(&old_collection(
                one_note(),
                ("cards", CARDS, shared(4, 27_500)),
            )),
            LIMIT,
        ),
        (
            "notes that share their bytes",
            old_package(&old_collection(
                ("notes", NOTES, vec![leaf(&[], 20_000, &[note(&[1], "")])]),
                one_card(),
            )),
            LIMIT,
        ),
        (
            "three thousand cards",
            old_package(&old_collection(one_note(), cards(3_000, |at| at / 2))),
            SUCCESS,
        ),
        (
            "too many cards",
            old_package(&old_collection(one_note(), cards(12_000, |_| 1))),
            LIMIT,
        ),
        (
            "too many cards in a mixed order",
            old_package(&old_collection(
                one_note(),
                cards(8_000, |at| mixed(at % 400)),
            )),
            LIMIT,
        ),
        ("too many note types", names(30_000, 1, 1), LIMIT),
        ("too many field names", names(1, 30_000, 1), LIMIT),
        ("too many decks", names(1, 1, 20_000), LIMIT),
        (
            "a deck in too many decks",
            old_package(&collection(&[
                one_note(),
                one_card(),
                ("notetypes", NAMES, one(&[(0, &[]), text("a")])),
                ("fields", FIELDS, one(&[(1, &[1]), text("a")])),
                ("decks", NAMES, one(&[(0, &[]), text(&deck)])),
            ])),
            LIMIT,
        ),
        (
            "too many tables with a long name",
            old_package(&collection(&[
                (
                    "notes",
                    "id, mid, tags, flds",
                    each(&|id| cell(1, &[(1, id), (1, &[1]), text(""), text("a")])),
                ),
                ("cards", CARDS, each(&|id| card(id, id[0]))),
                ("notetypes", NAMES, one(&[(0, &[]), text(&long_name)])),
                ("fields", FIELDS, one(&[(1, &[1]), text("a")])),
                (
                    "decks",
                    "id, name",
                    each(&|id| cell(1, &[(1, id), text(&format!("{}", id[0]))])),
                ),
            ])),
            LIMIT,
        ),
        ("too many pages with no data", zeros(80), LIMIT),
    ]
}

fn text_cases() -> Vec<Case> {
    let of = |fields: &[String]| old_package(&old_collection(notes(fields), one_card()));
    let of_settings = |models: &str, count: usize| {
        old_package(&collection(&[
            one_note(),
            one_card(),
            settings(models, count),
        ]))
    };
    let mut short = vec!["\u{1F}".repeat(4_000)];
    short.resize(1_000, "a".to_owned());
    let types = (0..2_000).map(|id| format!("\"{id}\":{{\"name\":\"\",\"flds\":[]}}"));
    let types = types.collect::<Vec<_>>().join(",");
    vec![
        (
            "a note with too many empty fields",
            of(&["\u{1F}".repeat(60_000), "\u{1F}".repeat(60_000)]),
            LIMIT,
        ),
        ("too many notes with too few fields", of(&short), LIMIT),
        (
            "notes with only white space",
            of(&vec![" ".repeat(60_000); 12]),
            LIMIT,
        ),
        (
            "notes with only empty elements",
            of(&vec!["<b></b>".repeat(8_000); 2]),
            LIMIT,
        ),
        (
            "a note with many bold words",
            of(&["<b>a</b> ".repeat(600)]),
            SUCCESS,
        ),
        (
            "tags with too many attributes",
            of(&vec![format!("<b{}>", " a".repeat(29_000)); 6]),
            LIMIT,
        ),
        (
            "settings with too many numbers",
            of_settings(
                &format!(
                    "{{\"1\":{{\"name\":\"\",\"flds\":[],\"a\":[{}0]}}}}",
                    "0,".repeat(29_000)
                ),
                4,
            ),
            LIMIT,
        ),
        (
            "settings with too many note types",
            of_settings(&format!("{{{types}}}"), 6),
            LIMIT,
        ),
        (
            "settings with a long text",
            of_settings(
                &format!(
                    "{{\"1\":{{\"name\":\"\",\"flds\":[],\"a\":\"{}\"}}}}",
                    "a".repeat(60_000)
                ),
                20,
            ),
            LIMIT,
        ),
    ]
}

fn block_cases() -> Vec<Case> {
    const RLE_CODES: u8 = 0x54;
    let file = old_collection(one_note(), one_card());
    let after = |block: ZstdBlock, count: usize| {
        let mut blocks = raw_blocks(&file);
        blocks.resize(blocks.len() + count, block);
        new_package(&zstd_frame(None, &blocks))
    };
    let compressed = |bytes: &[u8]| ZstdBlock::Compressed(bytes.to_vec());
    let default_codes = [0, 1, 0, 0, 0, 2];
    let long_codes = [0, 1, 0xA8, 0xF4, 0x3F, 0xF3, 0x1F, 0xF4, 0x3F, 0, 0, 0, 4];
    let no_bits = [0, 255, 0, 0, RLE_CODES, 0, 0, 0, 1];
    let huffman = {
        const LITERALS: usize = 1 << 16;
        const WEIGHTS: [u8; 2] = [128, 0x10];
        let part = [&vec![0; LITERALS / 4 / 8][..], &[1]].concat();
        let size = (part.len() as u16).to_le_bytes();
        let body = [&WEIGHTS[..], &size, &size, &size, &part.repeat(4)].concat();
        let sizes = 2 | 3 << 2 | (LITERALS as u64) << 4 | (body.len() as u64) << 22;
        [&sizes.to_le_bytes()[..5], &body, &[0]].concat()
    };
    let empty_frame = zstd_frame(Some(0), &[ZstdBlock::Raw(Vec::new())]);
    let frames = [zstd(&file), empty_frame.repeat(60_000)].concat();
    let long_skipped = {
        const LEN: usize = 2_000_000;
        let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
        let mut frame = [0x184D_2A50, LEN as u32].map(u32::to_le_bytes).concat();
        frame.extend((0..LEN).map(|_| numbers.below(256) as u8));
        let sequences = compressed(&[0, 255, 1, 0, RLE_CODES, 0, 0, 0, 1]);
        let mut blocks = raw_blocks(&file);
        blocks.resize(blocks.len() + 12, sequences);
        frame.extend(zstd_frame(None, &blocks));
        frame
    };
    let skipped = [0x50, 0x2A, 0x4D, 0x18, 0, 0, 0, 0];
    let skipped = [zstd(&file), skipped.repeat(160_000)].concat();
    vec![
        (
            "blocks with the default codes and one sequence",
            after(compressed(&default_codes), 1_000),
            LIMIT,
        ),
        (
            "blocks with the longest codes and one sequence",
            after(compressed(&long_codes), 500),
            LIMIT,
        ),
        (
            "blocks with sequences of no bits",
            after(compressed(&no_bits), 2),
            LIMIT,
        ),
        (
            "blocks with literals of one bit",
            after(compressed(&huffman), 12),
            LIMIT,
        ),
        (
            "blocks with no data",
            after(ZstdBlock::Raw(Vec::new()), 200_000),
            LIMIT,
        ),
        ("frames with no data", new_package(&frames), LIMIT),
        ("frames that the reader skips", new_package(&skipped), LIMIT),
        (
            "blocks with sequences of no bits after a frame that the reader skips",
            new_package(&long_skipped),
            LIMIT,
        ),
    ]
}

fn schema_cases() -> Vec<Case> {
    let table = |columns: &str| {
        let statement = format!("CREATE TABLE notetypes ({columns})");
        schema(1, "notetypes", &statement)
    };
    vec![
        (
            "a note with too many values",
            note_with_many_values(),
            LIMIT,
        ),
        ("too many tables", schema(1_025, "a", ""), LIMIT),
        (
            "a table description on too many pages",
            long_description(10_000),
            LIMIT,
        ),
        (
            "a table with a long name",
            schema(1, &"a".repeat(60_000), ""),
            LIMIT,
        ),
        (
            "a table with a long statement",
            table(&"(".repeat(60_000)),
            LIMIT,
        ),
        (
            "a table with too many columns",
            table(&["a"; 65].join(",")),
            LIMIT,
        ),
        (
            "a table with the largest number of columns",
            table(&["a"; 64].join(",")),
            MALFORMED,
        ),
    ]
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
            "too many lines with only a comment",
            quiz("#\n".repeat(900_000) + "questions: []"),
            LIMIT,
        ),
        (
            "too many empty lists for a key that is not correct",
            quiz(format!("questions: []\nx: [{}]", "[], ".repeat(100_000))),
            LIMIT,
        ),
        (
            "too many empty items for a key that is not correct",
            quiz(format!("questions: []\nx:\n{}", "- \n".repeat(100_000))),
            LIMIT,
        ),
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

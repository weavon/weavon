use weavon_align::CompareError;
use weavon_align::merge3::{Conflict, ConflictKind, Merge, MergeOptions, merge};
use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc, Row, Target};
use weavon_core::shared::stringify_blocks;

use crate::common::{Rng, bullets, doc, h, p, table, words};

fn merged(base: &Pandoc, ours: &Pandoc, theirs: &Pandoc) -> Merge {
    let merged = merge(base, ours, theirs, &MergeOptions::default(), &mut || true).unwrap();
    assert!(merged.complete);
    for conflict in &merged.conflicts {
        assert!(conflict.address.is_some(), "no marker for {conflict:?}");
    }
    merged
}

fn merged_blocks(base: Vec<Block>, ours: Vec<Block>, theirs: Vec<Block>) -> Merge {
    merged(&doc(base), &doc(ours), &doc(theirs))
}

fn clean(base: Vec<Block>, ours: Vec<Block>, theirs: Vec<Block>) -> Vec<Block> {
    let merged = merged_blocks(base, ours, theirs);
    assert_eq!(merged.conflicts, [], "{:?}", merged.document);
    merged.document.blocks
}

fn only(merged: &Merge) -> &Conflict {
    let [conflict] = merged.conflicts.as_slice() else {
        panic!("{:?}", merged.conflicts);
    };
    conflict
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Paragraphs,
    Items,
    Definitions,
    Rows,
}

const KINDS: [Kind; 4] = [Kind::Paragraphs, Kind::Items, Kind::Definitions, Kind::Rows];

/// The words of a part. `B` has the words `b1` to `b8`. `B1` has a new second
/// word, `B3` has another new second word, and `B2` has a new seventh word.
/// `B12` has both. In a result, `!` is a conflict in a part, and `(X|Y)` is a
/// conflict with `X` in ours and `Y` in theirs.
fn part_words(part: &str) -> Vec<String> {
    let letter = part[..1].to_lowercase();
    let mut words: Vec<String> = (1..=8).map(|n| format!("{letter}{n}")).collect();
    for edit in part[1..].chars() {
        match edit {
            '1' => words[1] = "one".into(),
            '2' => words[6] = "two".into(),
            '3' => words[1] = "three".into(),
            _ => panic!("{part}"),
        }
    }
    words
}

fn build(kind: Kind, parts: &str) -> Pandoc {
    let parts: Vec<Vec<String>> = parts.split_whitespace().map(part_words).collect();
    let text = |words: &Vec<String>| words.join(" ");
    let block = match kind {
        Kind::Paragraphs => return doc(parts.iter().map(|part| p(&text(part))).collect()),
        Kind::Items => Block::BulletList(parts.iter().map(|part| vec![p(&text(part))]).collect()),
        Kind::Definitions => {
            let item = |part: &Vec<String>| {
                let definition = vec![p(&part[3..].join(" "))];
                (words(&part[..3].join(" ")), vec![definition])
            };
            Block::DefinitionList(parts.iter().map(item).collect())
        }
        Kind::Rows => {
            let row = |part: &Vec<String>| {
                let cells: Vec<String> = part.chunks(2).map(|cell| cell.join(" ")).collect();
                cells.join("|")
            };
            let mut rows = vec!["first|second|third|fourth".to_owned()];
            rows.extend(parts.iter().map(row));
            table(&rows.iter().map(String::as_str).collect::<Vec<_>>())
        }
    };
    doc(vec![block])
}

fn has_marker(debug: &str) -> bool {
    debug.contains("\"conflict\"")
}

fn part_name(text: &str, marked: bool) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut name = words[0][..1].to_uppercase();
    if marked {
        name.push('!');
        return name;
    }
    for (word, edit) in [("one", '1'), ("three", '3'), ("two", '2')] {
        if words.contains(&word) {
            name.push(edit);
        }
    }
    assert_eq!(words.len(), 8, "{text}");
    name
}

/// The text of the parts of one side of a marker.
fn side_names(kind: Kind, blocks: &[Block]) -> String {
    let parts: Vec<Vec<Block>> = match blocks {
        [Block::BulletList(items)] => items.clone(),
        [Block::DefinitionList(items)] => items.iter().map(definition_blocks).collect(),
        _ => blocks.iter().map(|block| vec![block.clone()]).collect(),
    };
    names(kind, &parts)
}

fn definition_blocks((term, definitions): &(Vec<Inline>, Vec<Vec<Block>>)) -> Vec<Block> {
    let mut blocks = Vec::new();
    if !term.is_empty() {
        blocks.push(Block::Plain(term.clone()));
    }
    blocks.extend(definitions.iter().flatten().cloned());
    blocks
}

fn names(kind: Kind, parts: &[Vec<Block>]) -> String {
    let name = |part: &Vec<Block>| {
        if let [Block::Div(b)] = part.as_slice()
            && b.0.has_class("conflict")
        {
            let side = |index: usize| match &b.1[index] {
                Block::Div(side) => side_names(kind, &side.1),
                other => panic!("{other:?}"),
            };
            return format!("({}|{})", side(0), side(2));
        }
        let texts: Vec<String> = part
            .iter()
            .map(|block| stringify_blocks(std::slice::from_ref(block)).to_string())
            .collect();
        let text = texts.join(" ");
        part_name(&text, has_marker(&format!("{part:?}")))
    };
    parts.iter().map(name).collect::<Vec<_>>().join(" ")
}

fn row_names(rows: &[Row]) -> String {
    let name = |row: &Row| {
        let texts: Vec<String> = row
            .cells
            .iter()
            .map(|cell| stringify_blocks(&cell.content).to_string())
            .collect();
        let marked = has_marker(&format!("{:?}", row.cells));
        part_name(&texts.join(" "), marked)
    };
    let mut out: Vec<String> = Vec::new();
    let mut rows = rows.iter().peekable();
    while let Some(row) = rows.next() {
        let Some(number) = row.attr.get("conflict") else {
            out.push(name(row));
            continue;
        };
        let (mut ours, mut theirs) = (Vec::new(), Vec::new());
        let mut next = Some(row);
        while let Some(row) = next {
            if row.attr.has_class("ours") {
                ours.push(name(row));
            } else {
                assert!(row.attr.has_class("theirs"));
                theirs.push(name(row));
            }
            next = rows.next_if(|row| row.attr.get("conflict") == Some(number));
        }
        out.push(format!("({}|{})", ours.join(" "), theirs.join(" ")));
    }
    out.join(" ")
}

fn show(kind: Kind, doc: &Pandoc) -> String {
    match (kind, doc.blocks.as_slice()) {
        (Kind::Paragraphs, blocks) => {
            let parts: Vec<Vec<Block>> = blocks.iter().map(|block| vec![block.clone()]).collect();
            names(kind, &parts)
        }
        (_, [Block::BulletList(items)]) => names(kind, items),
        (_, [Block::DefinitionList(items)]) => {
            let parts: Vec<Vec<Block>> = items.iter().map(definition_blocks).collect();
            names(kind, &parts)
        }
        (_, [Block::Table(table)]) => row_names(&table.bodies[0].body),
        other => panic!("{other:?}"),
    }
}

/// The base, ours, theirs and the merged sequence.
const SEQUENCES: [[&str; 4]; 46] = [
    // One side or no side has a change.
    ["A B C", "A B C", "A B C", "A B C"],
    ["A B C", "N A B C", "A B C", "N A B C"],
    ["A B C", "A N C", "A B C", "A N C"],
    ["A B C", "A B1 C", "A B C", "A B1 C"],
    ["A A A", "A A A A", "A A A", "A A A A"],
    // Insertions.
    ["A B C", "N A B C", "A B C M", "N A B C M"],
    ["A B C", "A N B C", "A B M C", "A N B M C"],
    ["A B C", "A N B C", "A N B C", "A N B C"],
    ["A B C", "A N M B C", "A N B C", "A N M B C"],
    ["A B C", "A N B C", "A M B C", "A (N|M) B C"],
    ["A B C", "N A B C", "M A B C", "(N|M) A B C"],
    ["A B C", "A B C N", "A B C M", "A B C (N|M)"],
    ["A B C", "A N K B C", "A N M B C", "A N (K|M) B C"],
    ["A B C", "A N K B C", "A M K B C", "A (N|M) K B C"],
    ["A B C", "A N K B C", "A M B C", "A (N K|M) B C"],
    // Deletions.
    ["A B C", "B C", "A B C", "B C"],
    ["A B C", "A B", "B C", "B"],
    ["A B C", "A C", "A C", "A C"],
    ["A B C D", "A D", "A B D", "A D"],
    ["A B C D", "A B N C D", "A B C", "A B N C"],
    ["A B A", "A B", "A B A1", "A B (|A1)"],
    // Edits.
    ["A B C", "A1 B C", "A B C2", "A1 B C2"],
    ["A B C", "A1 B C", "A B2 C", "A1 B2 C"],
    ["A B C", "A B1 C", "A B2 C", "A B12 C"],
    ["A B C", "A B1 C", "A B1 C", "A B1 C"],
    ["A B C", "A B12 C", "A B1 C", "A B12 C"],
    ["A B C", "A B1 C", "A B3 C", "A B! C"],
    ["A B C", "A N B1 C", "A B C2", "A N B1 C2"],
    // An edit or an insertion in a deleted part.
    ["A B C", "A C", "A B1 C", "A (|B1) C"],
    ["A B C", "A N C", "A B1 C", "A (N|B1) C"],
    ["A B C", "A N C", "A M C", "A (N|M) C"],
    ["A B C D", "A D", "A B N C D", "A (|N) D"],
    ["A B C D", "A D", "A B C N D", "A N D"],
    ["A B C D", "A M D", "A B N C D", "A M (|N) D"],
    // Moves.
    ["A B C D", "B C D A", "A B C D", "B C D A"],
    ["A B C D", "B C D A", "A1 B C D", "B C D A1"],
    ["A B C D", "B C D A1", "A2 B C D", "B C D A12"],
    ["A B C D", "B C D A", "B C D A", "B C D A"],
    ["A B C D", "B C D A1", "B C D A3", "B C D A!"],
    ["A B C D", "B C D A", "B A C D", "B (A|A) C D"],
    ["A B C D", "B C D A", "B C D", "B C D (A|)"],
    ["A B C D", "B C D A", "A B C D N", "B C D A N"],
    ["A B C D", "D A B C", "A B C1 D", "D A B C1"],
    ["A B C D", "A C B D", "A B1 C2 D", "A C2 B1 D"],
    [
        "A B C D E F",
        "E F A B C D",
        "A B C D1 E2 F",
        "E2 F A B C D1",
    ],
    ["A B C D", "B C D A", "A B N C D", "B N C D A"],
];

#[test]
fn sequences_merge_in_each_kind_of_container() {
    for kind in KINDS {
        for [base, ours, theirs, expected] in SEQUENCES {
            let [base, ours, theirs] = [base, ours, theirs].map(|parts| build(kind, parts));
            let result = merged(&base, &ours, &theirs);
            let shown = show(kind, &result.document);
            assert_eq!(shown, expected, "{kind:?} {base:?}");
            let conflicts = expected.matches(['|', '!']).count();
            assert_eq!(result.conflicts.len(), conflicts, "{kind:?} {expected}");

            let mirrored = merged(&base, &theirs, &ours);
            assert_eq!(mirrored.conflicts.len(), conflicts, "{kind:?} {expected}");
            for (a, b) in result.conflicts.iter().zip(&mirrored.conflicts) {
                assert_eq!(a.kind, b.kind);
                assert_eq!(a.base, b.base);
                assert_eq!(a.ours, b.theirs);
                assert_eq!(a.theirs, b.ours);
            }
        }
    }
}

#[test]
fn an_empty_document_merges() {
    let empty = || build(Kind::Paragraphs, "");
    let some = |parts| build(Kind::Paragraphs, parts);
    let names = |merged: &Merge| show(Kind::Paragraphs, &merged.document);
    assert_eq!(names(&merged(&empty(), &empty(), &some("N"))), "N");
    assert_eq!(names(&merged(&empty(), &some("N"), &some("N"))), "N");
    assert_eq!(names(&merged(&empty(), &some("N"), &some("M"))), "(N|M)");
    assert_eq!(names(&merged(&some("A B"), &empty(), &some("A B"))), "");
    let result = merged(&some("A B C"), &empty(), &some("A B1 C"));
    assert_eq!(names(&result), "(|B1)");
}

/// The text of one paragraph. `[ours~base~theirs]` is a conflict, and
/// `*word*` is strong text.
fn text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Str(text) => out.push_str(text),
            Inline::Space => out.push(' '),
            Inline::Strong(x) => out.push_str(&format!("*{}*", text(x))),
            Inline::Span(b) if b.0.has_class("conflict") => {
                let sides: Vec<String> = b.1.iter().map(|side| text(content(side))).collect();
                out.push_str(&format!("[{}]", sides.join("~")));
            }
            other => panic!("{other:?}"),
        }
    }
    out
}

fn content(inline: &Inline) -> &[Inline] {
    match inline {
        Inline::Span(b) => &b.1,
        other => panic!("{other:?}"),
    }
}

fn paragraph(text: &str) -> Vec<Block> {
    let mut inlines = words(text);
    for inline in &mut inlines {
        if let Inline::Str(word) = inline
            && let Some(inner) = word.strip_prefix('*').and_then(|w| w.strip_suffix('*'))
        {
            *inline = Inline::Strong(words(&inner.replace('_', " ")));
        }
    }
    vec![Block::Para(inlines)]
}

const TEXTS: [[&str; 4]; 24] = [
    [
        "the buyer pays the price within thirty days",
        "the client pays the price within thirty days",
        "the buyer pays the price within sixty days",
        "the client pays the price within sixty days",
    ],
    [
        "pay within 30 days of the notice",
        "pay within 45 days of the notice",
        "pay within 60 days of the notice",
        "pay within [45~30~60] days of the notice",
    ],
    [
        "pay within 30 days of the notice",
        "pay within 45 days of the notice",
        "pay within 30 weeks of the notice",
        "pay within [45 days~30 days~30 weeks] of the notice",
    ],
    [
        "pay within 30 calendar days of the notice",
        "pay within 45 calendar days of the notice",
        "pay within 30 calendar weeks of the notice",
        "pay within [45 calendar days~30 calendar days~30 calendar weeks] of the notice",
    ],
    [
        "the seller may assign this contract",
        "the seller may not assign this contract",
        "the seller must assign this contract",
        "the seller [may not~may~must] assign this contract",
    ],
    [
        "the seller may assign this contract",
        "the seller may assign this contract",
        "the seller may not assign this contract",
        "the seller may not assign this contract",
    ],
    [
        "one two three four five six",
        "zero one two three four five six",
        "one two three four five six seven",
        "zero one two three four five six seven",
    ],
    [
        "one two three four five six",
        "one two three four five six seven",
        "one two three four five six eight",
        "one two three four five six [seven~~eight]",
    ],
    [
        "one two three four five six",
        "three four five six",
        "one two three four five",
        "three four five",
    ],
    [
        "one two three four five six",
        "one three four five six",
        "one TWO three four five six",
        "one [~two ~TWO ]three four five six",
    ],
    [
        "one two three four five six",
        "one two 3 four five six",
        "one two 3 four five six",
        "one two 3 four five six",
    ],
    [
        "one two three four five six",
        "one two 3 four five 6",
        "one two 3 four five six",
        "one two 3 four five 6",
    ],
    [
        "one two three four five six",
        "one *two* three four five six",
        "one two three four five 6",
        "one *two* three four five 6",
    ],
    [
        "one two three four five six",
        "one *two* three four five six",
        "one 2 three four five six",
        "one [*two*~two~2] three four five six",
    ],
    [
        "one *two_three_four_five_six* seven eight",
        "one *2_three_four_five_six* seven eight",
        "one *two_three_four_five_6* seven eight",
        "one *2 three four five 6* seven eight",
    ],
    [
        "one *two_three_four_five_six* seven eight",
        "one *2_three_four_five_six* seven eight",
        "one *II_three_four_five_six* seven eight",
        "one *[2~two~II] three four five six* seven eight",
    ],
    [
        "one two three four five six seven eight",
        "one two 3 four five six seven eight",
        "one two three four five 6 seven 8",
        "one two 3 four five 6 seven 8",
    ],
    [
        "a b c d e f g h",
        "a x b c d e f g h",
        "a b c d y e f g h",
        "a x b c d y e f g h",
    ],
    [
        "a b c d e f g h",
        "a b g h",
        "a b c d e f g h i",
        "a b g h i",
    ],
    [
        "a b c d e f g h",
        "a b g h",
        "a b c d E f g h",
        "a b [~c d e f ~c d E f ]g h",
    ],
    [
        "甲方应在三十天内付款",
        "乙方应在三十天内付款",
        "甲方应在三十天内交货",
        "乙方应在三十天内交货",
    ],
    [
        "甲方应在三十天内付款",
        "甲方应在四十天内付款",
        "甲方应在三十周内付款",
        "甲方应在[四十天~三十天~三十周]内付款",
    ],
    [
        "the price is 1,000 EUR for each unit",
        "the price is 1,200 EUR for each unit",
        "the price is 1,000 EUR for every unit",
        "the price is 1,200 EUR for every unit",
    ],
    [
        "the price is 1,000 EUR for each unit",
        "the price is 1,200 EUR for each unit",
        "the price is 1,000 USD for each unit",
        "the price is [1,200 EUR~1,000 EUR~1,000 USD] for each unit",
    ],
];

#[test]
fn changes_in_different_words_merge_and_changes_at_one_place_conflict() {
    for [base, ours, theirs, expected] in TEXTS {
        let [base, ours, theirs] = [base, ours, theirs].map(paragraph);
        let result = merged_blocks(base, ours, theirs);
        let [Block::Para(inlines)] = result.document.blocks.as_slice() else {
            panic!("{:?}", result.document);
        };
        assert_eq!(text(inlines), expected);
        assert_eq!(result.conflicts.len(), expected.matches('[').count());
    }
}

/// The rows of a table, with `|` between the cells. A conflict in a cell is
/// `[ours~base~theirs]`.
fn cells(block: &Block) -> Vec<String> {
    let Block::Table(table) = block else {
        panic!("{block:?}");
    };
    let cell = |blocks: &Vec<Block>| match blocks.as_slice() {
        [] => String::new(),
        [Block::Plain(inlines)] => text(inlines),
        other => panic!("{other:?}"),
    };
    let row = |row: &Row| {
        let cells = row.cells.iter().map(|c| cell(&c.content));
        cells.collect::<Vec<_>>().join("|")
    };
    table
        .head
        .rows
        .iter()
        .chain(&table.bodies[0].body)
        .map(row)
        .collect()
}

const PRICES: [&str; 4] = [
    "Item|Unit|Price",
    "Zinc|kg|100",
    "Lead|kg|200",
    "Tin|kg|300",
];

#[test]
fn table_changes_merge_by_column_row_and_cell() {
    type Case<'t> = (&'t str, &'t [&'t str], &'t [&'t str], &'t [&'t str]);
    let cases: [Case<'_>; 12] = [
        (
            "two cells of one row",
            &[
                "Item|Unit|Price",
                "Zinc|lb|100",
                "Lead|kg|200",
                "Tin|kg|300",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|150",
                "Lead|kg|200",
                "Tin|kg|300",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|lb|150",
                "Lead|kg|200",
                "Tin|kg|300",
            ],
        ),
        (
            "one cell",
            &[
                "Item|Unit|Price",
                "Zinc|kg|140",
                "Lead|kg|200",
                "Tin|kg|300",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|150",
                "Lead|kg|200",
                "Tin|kg|300",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|[140~100~150]",
                "Lead|kg|200",
                "Tin|kg|300",
            ],
        ),
        (
            "a new row and a new value",
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Gold|g|900",
                "Lead|kg|200",
                "Tin|kg|300",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|250",
                "Tin|kg|300",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Gold|g|900",
                "Lead|kg|250",
                "Tin|kg|300",
            ],
        ),
        (
            "a new column and a new value",
            &[
                "Item|Unit|Tax|Price",
                "Zinc|kg|7|100",
                "Lead|kg|8|200",
                "Tin|kg|9|300",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|250",
                "Tin|kg|300",
            ],
            &[
                "Item|Unit|Tax|Price",
                "Zinc|kg|7|100",
                "Lead|kg|8|250",
                "Tin|kg|9|300",
            ],
        ),
        (
            "a new column and a new row",
            &[
                "Item|Unit|Price|Tax",
                "Zinc|kg|100|7",
                "Lead|kg|200|8",
                "Tin|kg|300|9",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|200",
                "Tin|kg|300",
                "Gold|g|900",
            ],
            &[
                "Item|Unit|Price|Tax",
                "Zinc|kg|100|7",
                "Lead|kg|200|8",
                "Tin|kg|300|9",
                "Gold|g|900|",
            ],
        ),
        (
            "a new column on each side",
            &[
                "No|Item|Unit|Price",
                "1|Zinc|kg|100",
                "2|Lead|kg|200",
                "3|Tin|kg|300",
            ],
            &[
                "Item|Unit|Price|Tax",
                "Zinc|kg|100|7",
                "Lead|kg|200|8",
                "Tin|kg|300|9",
            ],
            &[
                "No|Item|Unit|Price|Tax",
                "1|Zinc|kg|100|7",
                "2|Lead|kg|200|8",
                "3|Tin|kg|300|9",
            ],
        ),
        (
            "a deleted column and a new value",
            &["Item|Price", "Zinc|100", "Lead|200", "Tin|300"],
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|250",
                "Tin|kg|300",
            ],
            &["Item|Price", "Zinc|100", "Lead|250", "Tin|300"],
        ),
        (
            "a deleted row and a new value",
            &["Item|Unit|Price", "Lead|kg|200", "Tin|kg|300"],
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|200",
                "Tin|kg|333",
            ],
            &["Item|Unit|Price", "Lead|kg|200", "Tin|kg|333"],
        ),
        (
            "a moved column and a new value",
            &[
                "Item|Price|Unit",
                "Zinc|100|kg",
                "Lead|200|kg",
                "Tin|300|kg",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|250",
                "Tin|kg|300",
            ],
            &[
                "Item|Price|Unit",
                "Zinc|100|kg",
                "Lead|250|kg",
                "Tin|300|kg",
            ],
        ),
        (
            "a new head and a new value",
            &[
                "Metal|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|200",
                "Tin|kg|300",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|250",
                "Tin|kg|300",
            ],
            &[
                "Metal|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|250",
                "Tin|kg|300",
            ],
        ),
        (
            "the same new column",
            &[
                "Item|Unit|Price|Tax",
                "Zinc|kg|100|7",
                "Lead|kg|200|8",
                "Tin|kg|300|9",
            ],
            &[
                "Item|Unit|Price|Tax",
                "Zinc|kg|111|7",
                "Lead|kg|200|8",
                "Tin|kg|300|9",
            ],
            &[
                "Item|Unit|Price|Tax",
                "Zinc|kg|111|7",
                "Lead|kg|200|8",
                "Tin|kg|300|9",
            ],
        ),
        (
            "sorted rows and a new value",
            &[
                "Item|Unit|Price",
                "Tin|kg|300",
                "Lead|kg|200",
                "Zinc|kg|100",
            ],
            &[
                "Item|Unit|Price",
                "Zinc|kg|100",
                "Lead|kg|200",
                "Tin|kg|333",
            ],
            &[
                "Item|Unit|Price",
                "Tin|kg|333",
                "Lead|kg|200",
                "Zinc|kg|100",
            ],
        ),
    ];
    for (name, ours, theirs, expected) in cases {
        let tables = [&PRICES[..], ours, theirs].map(|rows| vec![table(rows)]);
        let [base, ours, theirs] = tables;
        let result = merged_blocks(base, ours, theirs);
        assert_eq!(cells(&result.document.blocks[0]), expected, "{name}");
        let conflicts = expected.iter().filter(|row| row.contains('[')).count();
        assert_eq!(result.conflicts.len(), conflicts, "{name}");
    }
}

#[test]
fn a_change_in_a_deleted_column_is_a_conflict_of_the_table() {
    let ours = ["Item|Price", "Zinc|100", "Lead|200", "Tin|300"];
    let theirs = [
        "Item|Unit|Price",
        "Zinc|lb|100",
        "Lead|kg|200",
        "Tin|kg|300",
    ];
    let result = merged_blocks(
        vec![table(&PRICES)],
        vec![table(&ours)],
        vec![table(&theirs)],
    );
    let conflict = only(&result);
    assert_eq!(conflict.kind, ConflictKind::EditEdit);
    assert!(conflict.theirs.contains("lb"));
    let Block::Div(marker) = &result.document.blocks[0] else {
        panic!("{:?}", result.document);
    };
    let Block::Div(kept) = &marker.1[0] else {
        panic!("{:?}", result.document);
    };
    assert_eq!(kept.1, [table(&ours)]);
}

#[test]
fn an_edited_formula_and_an_edited_formula_conflict() {
    let sheet = |total: &str| vec![table(&["Item|Price", "Zinc|10", "Lead|20", total])];
    let base = || sheet("Total|30 ==B2+B3");
    let ours = sheet("Total|30 ==SUM(B2:B3)");
    let merged_table = clean(base(), ours.clone(), base());
    assert_eq!(merged_table, ours);

    let theirs = sheet("Total|30 ==B2+B3+0");
    let result = merged_blocks(base(), ours, theirs);
    let conflict = only(&result);
    assert_eq!(conflict.ours, "30 formula=SUM(B2:B3)");
    assert_eq!(conflict.theirs, "30 formula=B2+B3+0");
    let place = conflict.address.as_ref().unwrap().to_string();
    assert_eq!(place, "b1/r4c2/b1");
}

#[test]
fn a_table_with_merged_cells_merges_when_the_shape_is_equal() {
    let spanned = |a: &str, b: &str| {
        let Block::Table(mut table) = table(&["Name|x|y", "one|two|three"]) else {
            panic!("no table");
        };
        table.head.rows[0].cells.truncate(2);
        table.head.rows[0].cells[1].col_span = 2;
        table.bodies[0].body[0].cells[0].content = vec![Block::Plain(words(a))];
        table.bodies[0].body[0].cells[2].content = vec![Block::Plain(words(b))];
        vec![Block::Table(table)]
    };
    let result = clean(spanned("a", "b"), spanned("a1", "b"), spanned("a", "b1"));
    assert_eq!(result, spanned("a1", "b1"));

    let wider = vec![table(&["Name|x|y|z", "a|two|b|w"])];
    let result = merged_blocks(spanned("a", "b"), wider, spanned("a", "b1"));
    assert_eq!(only(&result).kind, ConflictKind::EditEdit);
}

#[test]
fn the_kind_and_the_attributes_of_a_block_merge_with_its_text() {
    let base = "terms of the payment for goods";
    let ours = vec![h(2, base)];
    let theirs = vec![p("terms of the payment for services")];
    let result = clean(vec![p(base)], ours.clone(), theirs);
    assert_eq!(result, [h(2, "terms of the payment for services")]);

    let result = merged_blocks(vec![p(base)], ours, vec![h(3, base)]);
    assert_eq!(only(&result).kind, ConflictKind::EditEdit);

    let attr = |id: &str, classes: &[&str], pairs: &[(&str, &str)]| {
        let classes = classes.iter().map(|&class| class.into()).collect();
        let pairs = pairs.iter().map(|&(k, v)| (k.into(), v.into())).collect();
        Attr::new(id, classes, pairs)
    };
    let div = |attr: Attr| vec![Block::div(attr, vec![p(base)])];
    let result = clean(
        div(attr("x", &["a", "b"], &[("k", "1")])),
        div(attr("x", &["b", "c"], &[("k", "1"), ("m", "2")])),
        div(attr("y", &["a", "b", "d"], &[("k", "3")])),
    );
    assert_eq!(
        result,
        div(attr("y", &["b", "c", "d"], &[("k", "3"), ("m", "2")]))
    );
}

#[test]
fn large_attribute_lists_preserve_order_duplicates_and_conflicts() {
    let make = |pairs: Vec<(String, String)>| {
        let pairs = pairs
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        vec![Block::div(
            Attr::new("d", vec![], pairs),
            vec![p("body text here")],
        )]
    };
    let n = 128;
    let mut base_pairs = Vec::with_capacity(n + 2);
    let mut ours_pairs = Vec::with_capacity(n + 4);
    let mut theirs_pairs = Vec::with_capacity(n + 4);
    for i in 0..n {
        let key = format!("k{:04}", (i * 37) % n);
        base_pairs.push((key.clone(), format!("b{i}")));
        let ours_val = if i % 4 == 0 {
            format!("o{i}")
        } else {
            format!("b{i}")
        };
        let theirs_val = if i % 4 == 1 {
            format!("t{i}")
        } else {
            format!("b{i}")
        };
        if i % 4 != 2 {
            ours_pairs.push((key.clone(), ours_val));
        }
        if i % 4 != 3 {
            theirs_pairs.push((key, theirs_val));
        }
    }
    base_pairs.push(("dup".into(), "first".into()));
    base_pairs.push(("dup".into(), "second".into()));
    ours_pairs.push(("dup".into(), "first".into()));
    ours_pairs.push(("dup".into(), "ignored".into()));
    ours_pairs.push(("only-ours".into(), "1".into()));
    theirs_pairs.push(("dup".into(), "changed".into()));
    theirs_pairs.push(("dup".into(), "ignored2".into()));
    theirs_pairs.push(("only-theirs".into(), "2".into()));

    let merged = clean(
        make(base_pairs.clone()),
        make(ours_pairs.clone()),
        make(theirs_pairs.clone()),
    );
    let Block::Div(div) = &merged[0] else {
        panic!("expected Div");
    };
    let mut expected = Vec::new();
    for i in 0..n {
        let key = format!("k{:04}", (i * 37) % n);
        match i % 4 {
            0 => expected.push((key, format!("o{i}"))),
            1 => expected.push((key, format!("t{i}"))),
            2 | 3 => {}
            _ => unreachable!(),
        }
    }
    expected.push(("dup".into(), "changed".into()));
    expected.push(("only-ours".into(), "1".into()));
    expected.push(("only-theirs".into(), "2".into()));
    let got: Vec<(String, String)> = div
        .0
        .attributes
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(got, expected);

    let mut conflict_theirs = theirs_pairs;
    conflict_theirs[0].1 = "clash".into();
    let conflict = merged_blocks(make(base_pairs), make(ours_pairs), make(conflict_theirs));
    assert_eq!(only(&conflict).kind, ConflictKind::EditEdit);
}

#[test]
fn a_link_merges_its_text_and_its_target() {
    let link = |text: &str, url: &str| {
        let target = Target::new(url, "");
        vec![Block::Para(vec![Inline::link(
            Attr::default(),
            words(text),
            target,
        )])]
    };
    let result = clean(
        link("the full price list", "a.html"),
        link("the full price table", "a.html"),
        link("the full price list", "b.html"),
    );
    assert_eq!(result, link("the full price table", "b.html"));
    let result = merged_blocks(
        link("the full price list", "a.html"),
        link("the full price list", "c.html"),
        link("the full price list", "b.html"),
    );
    assert_eq!(result.conflicts.len(), 1);
}

#[test]
fn a_note_merges_as_blocks() {
    let note = |text: &str, body: &str| {
        let mut inlines = words(text);
        inlines.push(Inline::Note(vec![p(body)]));
        vec![Block::Para(inlines)]
    };
    let result = clean(
        note("see the first law here", "act of the year two thousand"),
        note("see the second law here", "act of the year two thousand"),
        note("see the first law here", "act of the year three thousand"),
    );
    let expected = note("see the second law here", "act of the year three thousand");
    assert_eq!(result, expected);

    let result = merged_blocks(
        note("see the first law here", "act of the year two thousand"),
        note("see the first law here", "act of the year four thousand"),
        note("see the first law here", "act of the year three thousand"),
    );
    let place = only(&result).address.as_ref().unwrap().to_string();
    assert_eq!(place, "b1/n1/b1");
}

#[test]
fn code_merges_by_line_and_a_conflict_keeps_each_block_whole() {
    let code = |text: &str| vec![Block::code_block(Attr::default(), text.into())];
    let result = clean(
        code("a = 1\nb = 2\nc = 3"),
        code("a = 1\nb = 2\nc = 4"),
        code("import x\na = 1\nb = 2\nc = 3"),
    );
    assert_eq!(result, code("import x\na = 1\nb = 2\nc = 4"));

    let ours = code("a = 1\nb = 9\nc = 3");
    let theirs = code("a = 1\nb = 8\nc = 3");
    let result = merged_blocks(code("a = 1\nb = 2\nc = 3"), ours, theirs);
    assert_eq!(only(&result).ours, "a = 1\nb = 9\nc = 3");
    assert_eq!(only(&result).theirs, "a = 1\nb = 8\nc = 3");
}

#[test]
fn metadata_merges_by_key() {
    let with = |pairs: &[(&str, &str)]| {
        let mut doc = doc(vec![]);
        for (key, value) in pairs {
            let value = MetaValue::MetaInlines(words(value));
            doc.meta.0.insert((*key).into(), value);
        }
        doc
    };
    let base = with(&[
        ("title", "Supply contract"),
        ("date", "May"),
        ("state", "draft"),
    ]);
    let ours = with(&[
        ("title", "Supply contract"),
        ("date", "June"),
        ("state", "draft"),
    ]);
    let theirs = with(&[
        ("title", "Supply contract"),
        ("date", "May"),
        ("party", "ACME"),
    ]);
    let result = merged(&base, &ours, &theirs);
    assert!(result.is_clean());
    let expected = with(&[
        ("title", "Supply contract"),
        ("date", "June"),
        ("party", "ACME"),
    ]);
    assert_eq!(result.document, expected);

    let theirs = with(&[
        ("title", "Supply contract"),
        ("date", "July"),
        ("state", "draft"),
    ]);
    let result = merged(&base, &ours, &theirs);
    let conflict = only(&result);
    assert_eq!(
        (conflict.ours.as_str(), conflict.theirs.as_str()),
        ("June", "July")
    );
    assert_eq!(conflict.address.as_ref().unwrap().to_string(), "meta:date");

    let mut ours = base.clone();
    ours.meta
        .0
        .insert("state".into(), MetaValue::MetaBool(true));
    let mut theirs = base.clone();
    theirs
        .meta
        .0
        .insert("state".into(), MetaValue::MetaBool(false));
    let result = merged(&base, &ours, &theirs);
    let Some(MetaValue::MetaMap(map)) = result.document.meta.0.get("state") else {
        panic!("{:?}", result.document);
    };
    assert_eq!(map["conflict-ours"], MetaValue::MetaBool(true));
    assert_eq!(map["conflict-theirs"], MetaValue::MetaBool(false));

    let deleted = merged(&ours, &without_meta(&ours, "state"), &theirs);
    let conflict = only(&deleted);
    assert_eq!(conflict.kind, ConflictKind::EditDelete);
    assert_eq!(conflict.address.as_ref().unwrap().to_string(), "meta:state");
}

fn without_meta(doc: &Pandoc, name: &str) -> Pandoc {
    let mut doc = doc.clone();
    doc.meta.0.remove(name);
    doc
}

#[test]
fn a_new_conflict_gets_a_number_that_no_marker_of_the_inputs_has() {
    let old = |parts| build(Kind::Paragraphs, parts);
    let first = merged(&old("A B C"), &old("A N B C"), &old("A M B C"));
    let start = first.document;
    let edit = |word: &str| {
        let mut doc = start.clone();
        doc.blocks.push(p(word));
        doc
    };
    let second = merged(&start, &edit("left"), &edit("right"));
    assert_eq!(only(&second).number, 2);
    assert_eq!(only(&second).address.as_ref().unwrap().to_string(), "b5");
}

#[test]
fn the_conflicts_have_a_json_form() {
    let result = merged_blocks(
        paragraph("pay within 30 days of the notice"),
        paragraph("pay within 45 days of the notice"),
        paragraph("pay within 60 days of the notice"),
    );
    assert_eq!(
        result.to_json(None),
        "{\"schema\":\"weavon-merge/1\",\"clean\":false,\"complete\":true,\"conflicts\":[\
         {\"number\":1,\"kind\":\"edit_edit\",\"address\":\"b1\",\"base\":\"30\",\
         \"ours\":\"45\",\"theirs\":\"60\"}]}"
    );
}

#[test]
fn the_caps_and_the_check_stop_a_merge() {
    let base = doc(vec![bullets(&["one", "two"])]);
    let mut options = MergeOptions::default();
    options.limits.max_nodes = 2;
    let result = merge(&base, &base, &base, &options, &mut || true);
    let too_large = CompareError::TooLarge {
        what: "blocks",
        limit: 2,
    };
    assert_eq!(result.unwrap_err(), too_large);
    let options = MergeOptions::default();
    let result = merge(&base, &base, &base, &options, &mut || false);
    assert_eq!(result.unwrap_err(), CompareError::Cancelled);
}

#[test]
fn a_merge_with_few_steps_loses_no_change() {
    let mut options = MergeOptions::default();
    options.limits.max_steps = 40;
    let [base, ours, theirs] = ["A B C D E F", "A B1 C D N E F", "F A B C2 D E"]
        .map(|parts| build(Kind::Paragraphs, parts));
    let result = merge(&base, &ours, &theirs, &options, &mut || true).unwrap();
    assert!(!result.complete);
    let all = stringify_blocks(&result.document.blocks).to_string();
    for word in ["one", "two", "n1"] {
        assert!(all.contains(word), "{word}: {all}");
    }
}

fn edited(rng: &mut Rng, base: &[String], new: &[&str], edits: [char; 2]) -> Vec<String> {
    let mut parts = base.to_vec();
    let mut new = new.iter();
    for _ in 0..1 + rng.below(4) {
        let at = rng.below(parts.len().max(1));
        match rng.below(4) {
            0 if !parts.is_empty() => {
                parts.remove(at);
            }
            1 => {
                if let Some(part) = new.next() {
                    parts.insert(at, (*part).to_owned());
                }
            }
            2 if !parts.is_empty() && parts[at].len() == 1 => {
                let edit = edits[rng.below(2)];
                parts[at].push(edit);
            }
            3 if !parts.is_empty() => {
                let part = parts.remove(at);
                let to = rng.below(parts.len() + 1);
                parts.insert(to, part);
            }
            _ => {}
        }
    }
    parts
}

#[test]
fn a_merge_of_random_edits_keeps_the_work_of_both_sides() {
    let (mut conflicts, mut whole) = (0, 0);
    for seed in 0..1_200 {
        let rng = &mut Rng::new(seed);
        let kind = KINDS[seed as usize % KINDS.len()];
        let base: Vec<String> = "ABCDEFG"[..2 + rng.below(6)]
            .chars()
            .map(String::from)
            .collect();
        let ours = edited(rng, &base, &["N", "O"], ['1', '2']);
        let theirs = edited(rng, &base, &["P", "Q"], ['3', '2']);
        let make = |parts: &[String]| build(kind, &parts.join(" "));
        let [b, o, t] = [&base, &ours, &theirs].map(|parts| make(parts));
        let context = format!("seed {seed} {kind:?} {base:?} {ours:?} {theirs:?}");

        for (left, right, expected) in [(&o, &b, &o), (&b, &o, &o), (&o, &o, &o)] {
            let result = merged(&b, left, right);
            assert!(result.is_clean(), "{context}");
            assert_eq!(&result.document, expected, "{context}");
        }

        let result = merged(&b, &o, &t);
        assert_eq!(result, merged(&b, &o, &t), "{context}");
        if kind != Kind::Paragraphs && matches!(result.document.blocks[0], Block::Div(_)) {
            // A side replaced most items, so the whole list is one conflict.
            whole += 1;
            continue;
        }
        let shown = show(kind, &result.document);
        conflicts += result.conflicts.len();
        for part in ours.iter().chain(&theirs) {
            let letter = &part[..1];
            let count = shown.matches(letter).count();
            let is_new = !base.contains(&letter.to_owned());
            let in_both = [&ours, &theirs]
                .iter()
                .all(|side| side.iter().any(|part| part.starts_with(letter)));
            if is_new || part.len() > 1 {
                assert!(count > 0, "{part} is lost in {shown}, {context}");
            }
            if in_both && result.is_clean() {
                assert_eq!(count, 1, "{part} in {shown}, {context}");
            }
            if part.len() > 1 && result.is_clean() {
                let edit = &part[1..];
                let kept = shown
                    .split(' ')
                    .any(|p| p.starts_with(letter) && p.contains(edit));
                assert!(kept, "{part} is lost in {shown}, {context}");
            }
        }
        for part in &base {
            let gone = |side: &[String]| !side.iter().any(|p| p.starts_with(part.as_str()));
            if (gone(&ours) || gone(&theirs)) && result.is_clean() {
                assert!(
                    !shown.contains(part.as_str()),
                    "{part} is back in {shown}, {context}"
                );
            }
        }
    }
    assert!(conflicts > 100 && whole < 100, "{conflicts} {whole}");
}

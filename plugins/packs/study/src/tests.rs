#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

use weavon_plugin_kit::testing::canonical_outline;
use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::{Failure, run_on_bytes};

use crate::package::{self, Card, Content, Deck, Media};
use crate::quiz::{Choices, Outcome, Points, Quiz, Reading, Thresholds, letter};
use crate::sqlite::Database;
use crate::zstd;
use fixtures::{
    NEW, NEW_NOTES, NEW_START, OLD, OLD_NOTES, OLD_START, QUIZ, QUIZ_OUTLINE, WEIGHTS_255,
    WEIGHTS_256, ZstdBlock, damage, entry, huffman_frame, short, zstd_frame,
};

const TIME: i64 = 1_766_361_600;

fn convert(input: &[u8]) -> String {
    let run = run_on_bytes(crate::run, input);
    assert_eq!(run.status, 0, "the plugin fails");
    canonical_outline(&run.output)
}

fn notes(outline: &str) -> usize {
    outline
        .lines()
        .filter(|line| line.starts_with("td: "))
        .count()
}

fn basic(front: &str, back: &str) -> Card {
    Card {
        content: Content::Basic {
            front: front.into(),
            back: back.into(),
        },
        tags: Vec::new(),
    }
}

fn cloze(text: &str) -> Card {
    Card {
        content: Content::Cloze {
            text: text.into(),
            extra: String::new(),
        },
        tags: Vec::new(),
    }
}

fn package(cards: Vec<Card>) -> Vec<u8> {
    let deck = Deck {
        name: "Deck".into(),
        cards,
    };
    package::write(&[deck], &[], TIME).expect("the package writes")
}

fn field(html: &str) -> String {
    let outline = convert(&package(vec![basic(html, "back")]));
    let row = outline.lines().find_map(|line| line.strip_prefix("td: "));
    let front = row.and_then(|row| row.rsplit_once(" | "));
    front.expect("the front field").0.to_owned()
}

#[test]
fn new_package_gives_the_decks_and_not_the_placeholder() {
    let outline = convert(NEW);
    assert!(outline.starts_with(NEW_START), "{outline}");
    assert_eq!(notes(&outline), NEW_NOTES);
}

#[test]
fn old_package_keeps_long_notes_and_leaves_out_an_empty_field() {
    let outline = convert(OLD);
    assert!(outline.contains(OLD_START), "{outline}");
    assert_eq!(notes(&outline), OLD_NOTES);
    let long = format!("td: mot 6 | word 6 {} | a b\n", "é".repeat(600));
    assert!(outline.contains(&long));
}

#[test]
fn cloze_note_is_in_the_home_deck_of_its_first_card() {
    let outline = convert(OLD);
    let row =
        "td: [span.cloze[cloze=1][hint=city]:[b:Paris]] is in [span.cloze[cloze=2]:[b:France]].";
    assert!(outline.contains(row), "{outline}");
    let headings: Vec<_> = outline
        .lines()
        .filter(|line| line.starts_with('h'))
        .collect();
    assert_eq!(headings, ["h1: Français", "h2: Unité 1"]);
}

#[test]
fn caption_of_a_table_is_the_note_type() {
    let run = run_on_bytes(crate::run, NEW);
    let json = String::from_utf8_lossy(&run.output).into_owned();
    let caption = r#"[null,[{"t":"Plain","c":[{"t":"Str","c":"Chemistry"}]}]]"#;
    assert!(json.contains(caption));
}

#[test]
fn field_keeps_the_marks_of_anki() {
    let cases = [
        ("a [sound:b &amp; c.mp3]", "a [b & c.mp3](b & c.mp3)"),
        ("\\(a &lt; b\\)", "Math(InlineMath, \"a < b\")"),
        ("[$]a<b>c</b>[/$]", "Math(InlineMath, \"a c\")"),
        ("\\[{{c1::x::hint}} = y\\]", "Math(DisplayMath, \"x = y\")"),
        (
            "{{c1::a::b::c}} \\({{c1::a::b::c}}\\)",
            "[span.cloze[cloze=1][hint=b::c]:[b:a]] Math(InlineMath, \"a\")",
        ),
        (
            "{{c1::a:<!-- -->:b::c}}",
            "[span.cloze[cloze=1][hint=c]:[b:a::b]]",
        ),
        ("{{c1,3::a}}", "[span.cloze[cloze=1,3]:[b:a]]"),
        ("[latex]a<br>b[/latex]", "Math(DisplayMath, \"a b\")"),
        ("<ruby>漢字<rp>(</rp><rt>かんじ</rt></ruby>", "漢字(かんじ)"),
        ("a [b] {c} }} {{c}} \\ d", "a [b] {c} }} {{c}} \\ d"),
        ("\\(a [sound:b", "\\(a [sound:b"),
    ];
    for (html, expected) in cases {
        assert_eq!(field(html), expected, "{html}");
    }
}

#[test]
fn field_reads_damaged_html() {
    let cases = [
        ("<b>a <i>b</b> c", "[b:a [i:b]] c"),
        ("a</div></i> b", "a b"),
        ("1 < 2 & 3 &nosuch; 4", "1 < 2 & 3 &nosuch; 4"),
        ("a <b c", "a <b c"),
        ("a <img src='x", "a <img src='x"),
        ("a<!-- b --> c<script>d < e</script> f<!-- g", "a c f"),
        ("<IMG SRC=a.png ALT='b c'/>", "![b c](a.png)"),
        ("<ul><li>a<li>b<ul><li>c</ul></ul>", "- a - para: b - - c"),
        ("{{c1::a <b>b}} c", "[span.cloze[cloze=1]:[b:a [b:b]]] c"),
    ];
    for (html, expected) in cases {
        assert_eq!(field(html), expected, "{html}");
    }
    let deep = format!("{}a{}", "<b>".repeat(2_000), "</b>".repeat(2_000));
    assert!(field(&deep).contains('a'));
}

#[test]
fn package_of_the_writer_reads_back() {
    let deck = |name: &str, cards| Deck {
        name: name.into(),
        cards,
    };
    let mut tagged = basic("1914", "a \"b\" 日本");
    tagged.tags = vec!["first".into(), "two words".into()];
    let decks = [
        deck(
            "Science::Biology",
            vec![tagged, basic("same", "1"), basic("same", "2")],
        ),
        deck(
            "Geography",
            vec![cloze("{{c1::Paris}} is in {{c2::France}}")],
        ),
    ];
    let media = [Media {
        name: "map \"1\".png".into(),
        bytes: vec![1, 2, 3],
    }];
    let file = package::write(&decks, &media, TIME).expect("the package writes");
    assert_eq!(
        convert(&file),
        "h1: Geography\n\
         th: Text\n\
         td: [span.cloze[cloze=1]:[b:Paris]] is in [span.cloze[cloze=2]:[b:France]]\n\
         h1: Science\n\
         h2: Biology\n\
         th: Front | Back | Tags\n\
         td: 1914 | a \"b\" 日本 | first two_words\n\
         td: same | 1 |\n\
         td: same | 2 |"
    );
    assert_eq!(entry(&file, "media"), br#"{"0":"map \"1\".png"}"#);
    assert_eq!(entry(&file, "0"), [1, 2, 3]);
    assert_eq!(package::write(&decks, &media, TIME), Ok(file));
}

#[test]
fn package_can_have_long_fields_and_many_cards() {
    let len = |number: usize| if number % 50 == 1 { 5 * number } else { 1 };
    let card = |number: usize| basic(&format!("card {number}"), &"x".repeat(len(number)));
    let outline = convert(&package((0..2_000).map(card).collect()));
    assert_eq!(notes(&outline), 2_000);
    let longest = format!("td: card 1951 | {}\n", "x".repeat(9_755));
    assert!(outline.contains(&longest));
}

#[test]
fn writer_makes_a_card_for_each_number_of_a_gap() {
    let decks = [Deck {
        name: "Deck".into(),
        cards: vec![cloze("{{c1,3::a}} {{c3::b}}")],
    }];
    let package = package::write(&decks, &[], TIME).expect("the package is valid");
    let collection = entry(&package, "collection.anki2");
    let database = Database::open(&collection, &Work::default()).expect("the database is valid");
    let cards = database.table("cards").expect("the schema is valid");
    let cards = cards.expect("the table is present");
    let order = cards.column("ord").expect("the column is present");
    let mut orders = Vec::new();
    let read = database.rows(&cards, &mut |row| {
        orders.extend(row.int(order));
        Ok(())
    });
    assert_eq!(read, Ok(()));
    assert_eq!(orders, [0, 2]);
}

#[test]
fn writer_refuses_a_cloze_text_with_no_valid_gap() {
    let texts = [
        "no gap",
        "{{c0::a}}",
        "{{c1,0::a}}",
        "{{c500::a}}",
        "{{c1::a}} {{c99999999999::b}}",
        "{{c99999999999::a}}",
    ];
    for text in texts {
        let deck = Deck {
            name: "Deck".into(),
            cards: vec![cloze(text)],
        };
        let result = package::write(&[deck], &[], TIME).map(|_| "a package");
        assert_eq!(result, Err(Failure::Malformed), "{text}");
    }
}

#[test]
fn zstandard_data_can_have_more_than_one_frame() {
    let frame = entry(NEW, "collection.anki21b");
    let decompress = |bytes: &[u8], cap| zstd::decompress(bytes, cap, &Work::default());
    let content = decompress(&frame, 1 << 20).expect("the frame reads");
    assert!(content.starts_with(b"SQLite format 3\0"));
    let skippable = [&[0x5F, 0x2A, 0x4D, 0x18, 3, 0, 0, 0][..], b"abc"].concat();
    let both = [skippable, frame.clone(), fixtures::zstd(b"end")].concat();
    let expected = [&content[..], b"end"].concat();
    assert_eq!(decompress(&both, 1 << 20), Ok(expected));
    assert_eq!(decompress(&frame, 1 << 10), Err(Failure::Limit));
}

#[test]
fn huffman_table_has_a_symbol_for_each_byte_value_and_no_more() {
    let read = |weights, code: &[u8]| {
        let frame = huffman_frame(weights, code);
        zstd::decompress(&frame, 1 << 10, &Work::default())
    };
    assert_eq!(read(WEIGHTS_255, &[0, 1]), Ok(vec![0]));
    assert_eq!(read(WEIGHTS_255, &[0xFF]), Ok(vec![255]));
    assert_eq!(read(WEIGHTS_256, &[0, 1]), Err(Failure::Malformed));
}

#[test]
fn frame_with_more_data_than_its_size_is_malformed() {
    let one_match = [0, 1, 0x54, 0, 0, 0, 1];
    let blocks = [
        ZstdBlock::Raw(vec![b'x'; 9]),
        ZstdBlock::Compressed(one_match.to_vec()),
    ];
    let read = |size| zstd::decompress(&zstd_frame(size, &blocks), 1 << 10, &Work::default());
    assert_eq!(read(None), Ok(vec![b'x'; 12]));
    assert_eq!(read(Some(12)), Ok(vec![b'x'; 12]));
    for size in [1, 9, 11] {
        assert_eq!(read(Some(size)), Err(Failure::Malformed), "{size}");
    }
}

#[test]
fn quiz_gives_the_questions_the_sheet_and_the_key() {
    assert_eq!(short(&convert(QUIZ.as_bytes())), QUIZ_OUTLINE);
}

#[test]
fn quiz_for_students_has_no_key() {
    let quiz = format!("answer_key: false\n{QUIZ}");
    let outline = short(&convert(quiz.as_bytes()));
    assert!(outline.contains("SHEET>"));
    assert!(!outline.contains("KEY>") && !outline.contains("ATP"));
}

#[test]
fn quiz_with_no_text_is_only_an_answer_sheet() {
    let outline = convert(b"student: []\nchoices: 3\nquestions: [{answer: b}, {}]");
    assert_eq!(
        short(&outline),
        "SHEET> h1: Answer sheet\n\
         SHEET> th: Question | A | B | C\n\
         SHEET> td: 1 | Ⓐ | Ⓑ | Ⓒ\n\
         SHEET> td: 2 | Ⓐ | Ⓑ | Ⓒ\n\
         KEY> h1: Answer key\n\
         KEY> th: Question | Answer | Points\n\
         KEY> td: 1 | B | 1\n\
         KEY> td: 2 | not scored |\n\
         KEY> para: Total points 1"
    );
}

#[test]
fn letter_of_an_answer_comes_before_the_text_of_a_choice() {
    let answer = |text: &str| {
        let quiz = format!("questions: [{{choices: [B, A, 3], answer: {text}}}]");
        let quiz = Quiz::from_yaml(&quiz).expect("the quiz reads");
        quiz.questions().find_map(|question| question.answer)
    };
    assert_eq!(answer("A"), Some(Choices::from_iter([0])));
    assert_eq!(answer("3"), Some(Choices::from_iter([2])));
    assert_eq!(answer("[c, A]"), Some(Choices::from_iter([0, 2])));
}

#[test]
fn thresholds_find_the_uncertain_bubbles() {
    let read = |dark: &[f32]| Thresholds::default().read(dark);
    let marks = |indexes: &[usize]| Reading::Marks(indexes.iter().copied().collect());
    assert_eq!(read(&[0.05, 0.9, 0.25]), marks(&[1]));
    assert_eq!(read(&[0.5, 0.9]), marks(&[0, 1]));
    assert_eq!(read(&[]), marks(&[]));
    assert_eq!(read(&[0.05, 0.9, 0.3]), Reading::Uncertain);
    assert_eq!(read(&[f32::NAN]), Reading::Uncertain);
}

#[test]
fn score_counts_the_points_and_names_the_questions_to_review() {
    let quiz = "choices: 4\nquestions: [{answer: A}, {answer: B, points: 0.5}, {answer: [A, C], points: 2}, {answer: D}, {answer: D}, {}, {answer: A}]";
    let quiz = Quiz::from_yaml(quiz).expect("the quiz reads");
    let marks = |indexes: &[usize]| Reading::Marks(indexes.iter().copied().collect());
    let score = quiz.score(&[
        marks(&[0]),
        marks(&[0, 1]),
        marks(&[2, 0]),
        Reading::Uncertain,
        marks(&[0]),
        marks(&[0]),
    ]);
    assert_eq!(
        score.outcomes,
        [
            Outcome::Correct,
            Outcome::MultipleMarks,
            Outcome::Correct,
            Outcome::Uncertain,
            Outcome::Wrong,
            Outcome::NotScored,
            Outcome::Blank,
        ]
    );
    assert_eq!((score.points, score.total), (Points(300), Points(650)));
    assert_eq!(score.to_review().collect::<Vec<_>>(), [2, 4]);
    assert_eq!(score.total.to_string(), "6.5");
}

#[test]
fn letters_end_at_the_last_choice() {
    assert_eq!(
        (letter(0), letter(25), letter(26)),
        (Some('A'), Some('Z'), None)
    );
    assert_eq!(Choices::from_iter([26, 25, 0]).to_string(), "A, Z");
}

#[test]
fn damaged_files_end_with_their_status() {
    for (name, input, status) in damage::cases() {
        let run = run_on_bytes(crate::run, &input);
        assert_eq!(run.status, status, "{name}");
        if run.status == 0 {
            canonical_outline(&run.output);
        }
    }
}

#[test]
fn changed_files_end_with_a_status() {
    for (name, input) in damage::changed_files(100) {
        let run = run_on_bytes(crate::run, &input);
        assert!((0..=6).contains(&run.status), "{name}");
        if run.status == 0 {
            canonical_outline(&run.output);
        }
    }
}

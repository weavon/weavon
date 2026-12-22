use weavon_align::doc_diff::{CellEdit, Change, DiffOptions, DocDiff, diff};
use weavon_align::{CompareError, CompareLimits};
use weavon_ast::{Block, Inline, MetaValue, Pandoc};

use crate::common::{Rng, bullets, doc, h, p, table, words};

fn run(old: &Pandoc, new: &Pandoc) -> DocDiff {
    diff(old, new, &DiffOptions::default(), &mut || true).unwrap()
}

/// `type unit address_a address_b old -> new #move`, with `.` for no value.
fn line(change: &Change) -> String {
    let show = |text: &Option<String>| text.as_deref().unwrap_or(".").replace('\n', "/");
    let place = |address: &Option<weavon_align::Address>| {
        address.as_ref().map_or(".".to_owned(), ToString::to_string)
    };
    let id = change
        .move_id
        .map(|id| format!(" #{id}"))
        .unwrap_or_default();
    format!(
        "{} {} {} {} [{}] [{}]{id}",
        change.change_type.name(),
        change.unit.name(),
        place(&change.address_a),
        place(&change.address_b),
        show(&change.old_text),
        show(&change.new_text),
    )
}

fn check(old: Vec<Block>, new: Vec<Block>, expected: &[&str]) {
    let found = run(&doc(old), &doc(new));
    let lines: Vec<String> = found.changes.iter().map(line).collect();
    assert_eq!(lines, expected);
    assert!(found.complete);
}

const A: &str = "The supplier delivers the goods to the warehouse of the buyer.";
const B: &str = "Each invoice names the order number and the delivery date.";
const C: &str = "This agreement ends when either party gives written notice.";
const D: &str = "Both parties keep the terms of the contract confidential.";

#[test]
fn equal_documents_have_no_change() {
    let blocks = || {
        vec![
            h(1, "Terms"),
            p(A),
            bullets(&[B, C]),
            table(&["a | b", "1 | 2"]),
        ]
    };
    check(blocks(), blocks(), &[]);
}

#[test]
fn a_changed_word_gives_its_range_on_both_sides() {
    check(
        vec![p(A), p("Pay the invoice within 30 days of the delivery.")],
        vec![p(A), p("Pay the invoice within 45 days of the delivery.")],
        &["replace text b2@23-25 b2@23-25 [30] [45]"],
    );
}

#[test]
fn inserted_and_deleted_words_have_an_empty_range_on_the_other_side() {
    check(
        vec![p("The buyer pays the full price on delivery.")],
        vec![p("The buyer always pays the price on delivery.")],
        &[
            "insert text b1@10-10 b1@10-17 [.] [always ]",
            "delete text b1@19-24 b1@26-26 [full ] [.]",
        ],
    );
}

#[test]
fn two_changed_words_with_one_space_between_them_are_one_change() {
    check(
        vec![p("The court of the first district decides each dispute.")],
        vec![p("The court of a second district decides each dispute.")],
        &["replace text b1@13-22 b1@13-21 [the first] [a second]"],
    );
}

#[test]
fn blocks_are_inserted_deleted_and_replaced() {
    check(
        vec![p(A), p(B), p(C)],
        vec![p(A), p(C), p(D)],
        &[
            &format!("delete block b2 . [{B}] [.]"),
            &format!("insert block . b3 [.] [{D}]"),
        ],
    );
    check(
        vec![p(A), p(B), p(C)],
        vec![p(A), p(D), p(C)],
        &[&format!("replace block b2 b2 [{B}] [{D}]")],
    );
}

#[test]
fn an_edited_block_pairs_with_its_own_edit_and_not_with_its_position() {
    let edited = B.replace("order number", "purchase order");
    let found = run(
        &doc(vec![p(A), p(B), p(D)]),
        &doc(vec![p(&edited), p(C), p(D)]),
    );
    let lines: Vec<String> = found.changes.iter().map(line).collect();
    assert_eq!(lines[0], format!("delete block b1 . [{A}] [.]"));
    assert!(lines[1].starts_with("replace text b2@"), "{lines:?}");
    assert_eq!(lines[2], format!("insert block . b2 [.] [{C}]"));
}

#[test]
fn a_moved_block_gives_a_pair_of_records() {
    check(
        vec![p(A), p(B), p(C), p(D)],
        vec![p(B), p(C), p(D), p(A)],
        &[
            &format!("move_from block b1 b4 [{A}] [.] #1"),
            &format!("move_to block b1 b4 [.] [{A}] #1"),
        ],
    );
}

#[test]
fn blocks_that_move_together_share_one_identifier() {
    check(
        vec![h(1, "Fees and costs"), p(A), p(B), p(C), p(D)],
        vec![p(B), p(C), p(D), h(1, "Fees and costs"), p(A)],
        &[
            "move_from heading b1 b4 [Fees and costs] [.] #1",
            &format!("move_from block b2 b5 [{A}] [.] #1"),
            "move_to heading b1 b4 [.] [Fees and costs] #1",
            &format!("move_to block b2 b5 [.] [{A}] #1"),
        ],
    );
}

#[test]
fn an_edit_in_a_moved_block_follows_the_move() {
    let edited = A.replace("warehouse", "factory");
    check(
        vec![p(A), p(B), p(C), p(D)],
        vec![p(B), p(C), p(D), p(&edited)],
        &[
            &format!("move_from block b1 b4 [{A}] [.] #1"),
            &format!("move_to block b1 b4 [.] [{edited}] #1"),
            "replace text b1@39-48 b4@39-46 [warehouse] [factory]",
        ],
    );
}

#[test]
fn a_block_that_moves_into_a_list_is_a_move() {
    check(
        vec![p(A), p(B), bullets(&[C])],
        vec![p(B), Block::BulletList(vec![vec![p(C), p(A)]])],
        &[
            &format!("move_from block b1 b2/i1/b2 [{A}] [.] #1"),
            &format!("move_to block b1 b2/i1/b2 [.] [{A}] #1"),
        ],
    );
}

#[test]
fn a_sentence_that_moves_to_a_different_paragraph_is_a_word_move() {
    let moved = " The buyer checks the goods at once.";
    let found = run(
        &doc(vec![p(&format!("{A}{moved}")), p(C)]),
        &doc(vec![p(A), p(&format!("{C}{moved}"))]),
    );
    let lines: Vec<String> = found.changes.iter().map(line).collect();
    assert_eq!(
        lines,
        [
            "delete text b1@62-63 . [ ] [.]",
            "move_from text b1@63-98 b2@60-95 [The buyer checks the goods at once.] [.] #1",
            "insert text . b2@59-60 [.] [ ]",
            "move_to text b1@63-98 b2@60-95 [.] [The buyer checks the goods at once.] #1",
        ]
    );
}

#[test]
fn a_short_common_phrase_is_not_a_move() {
    let found = run(
        &doc(vec![p(&format!("{A} In this case")), p(C)]),
        &doc(vec![p(A), p(&format!("{C} In this case"))]),
    );
    let names: Vec<&str> = found.changes.iter().map(|c| c.change_type.name()).collect();
    assert_eq!(names, ["delete", "insert"]);
}

#[test]
fn markup_changes_name_the_old_and_the_new_markup() {
    let strong = |text: &str| {
        let mut inlines = words("The buyer pays ");
        inlines.push(Inline::Strong(words(text)));
        Block::Para(inlines)
    };
    let found = run(
        &doc(vec![p("The buyer pays in full"), h(1, "Scope of work")]),
        &doc(vec![strong("in full"), h(2, "Scope of work")]),
    );
    let lines: Vec<String> = found.changes.iter().map(line).collect();
    assert_eq!(
        lines,
        [
            "format text b1@15-22 b1@15-22 [in full] [in full]",
            "format heading b2 b2 [.] [.]"
        ]
    );
    let formats = |change: &Change| (change.format_a.clone(), change.format_b.clone());
    let of = |a: &str, b: &str| (Some(a.to_owned()), Some(b.to_owned()));
    assert_eq!(formats(&found.changes[0]), of("", "strong"));
    assert_eq!(formats(&found.changes[1]), of("heading 1", "heading 2"));
}

#[test]
fn a_new_link_target_is_a_change() {
    let link = |url: &str| {
        let target = weavon_ast::Target {
            url: url.into(),
            title: "".into(),
        };
        Block::Para(vec![Inline::link(
            Default::default(),
            words("the terms"),
            target,
        )])
    };
    let found = run(
        &doc(vec![link("https://example.org/1")]),
        &doc(vec![link("https://example.org/2")]),
    );
    assert_eq!(found.changes.len(), 1);
    assert_eq!(found.changes[0].change_type.name(), "format");
    assert_eq!(
        found.changes[0].format_b.as_deref(),
        Some("link https://example.org/2")
    );
}

#[test]
fn an_edit_in_a_note_has_the_address_of_the_note() {
    let note = |text: &str| {
        let mut inlines = words(A);
        inlines.push(Inline::Note(vec![p(text)]));
        Block::Para(inlines)
    };
    check(
        vec![note("See the annex on prices.")],
        vec![note("See the schedule on prices.")],
        &["replace text b1/n1/b1@8-13 b1/n1/b1@8-16 [annex] [schedule]"],
    );
}

#[test]
fn list_items_are_inserted_edited_and_moved() {
    check(
        vec![bullets(&[A, B, C])],
        vec![bullets(&[A, D, B, C])],
        &[&format!("insert item . b1/i2 [.] [{D}]")],
    );
    check(
        vec![bullets(&[A, B, C])],
        vec![bullets(&[B, C, A])],
        &[
            &format!("move_from item b1/i1 b1/i3 [{A}] [.] #1"),
            &format!("move_to item b1/i1 b1/i3 [.] [{A}] #1"),
        ],
    );
}

#[test]
fn a_changed_cell_has_its_row_and_column() {
    check(
        vec![table(&["Item | Price", "Steel | 100", "Copper | 250"])],
        vec![table(&["Item | Price", "Steel | 120", "Copper | 250"])],
        &["replace cell b1/r2c2 b1/r2c2 [100] [120]"],
    );
}

#[test]
fn rows_and_columns_are_one_change_each() {
    check(
        vec![table(&["Item | Price", "Steel | 100", "Copper | 250"])],
        vec![table(&[
            "Item | Price",
            "Steel | 100",
            "Zinc | 90",
            "Copper | 250",
        ])],
        &["insert row . b1/r3 [.] [Zinc/90]"],
    );
    check(
        vec![table(&["Item | Price", "Steel | 100", "Copper | 250"])],
        vec![table(&[
            "Item | Unit | Price",
            "Steel | kg | 100",
            "Copper | lb | 260",
        ])],
        &[
            "insert column . b1/c2 [.] [Unit/kg/lb]",
            "replace cell b1/r3c2 b1/r3c3 [250] [260]",
        ],
    );
    check(
        vec![table(&[
            "Item | Price",
            "Steel | 100",
            "Copper | 250",
            "Zinc | 90",
        ])],
        vec![table(&[
            "Item | Price",
            "Zinc | 90",
            "Steel | 100",
            "Copper | 250",
        ])],
        &[
            "move_to row b1/r4 b1/r2 [.] [Zinc/90] #1",
            "move_from row b1/r4 b1/r2 [Zinc/90] [.] #1",
        ],
    );
}

#[test]
fn a_formula_edit_differs_from_a_new_result() {
    let cases = [
        ("10 ==A1", "12 ==A1", CellEdit::Value),
        ("10 ==A1", "10 ==A2", CellEdit::Formula),
        ("10 ==A1", "12 ==A2", CellEdit::FormulaAndValue),
        ("10 ==A1", "10", CellEdit::FormulaToValue),
        ("10", "10 ==A1", CellEdit::ValueToFormula),
        ("10", "12", CellEdit::Value),
    ];
    for (old, new, edit) in cases {
        let with = |cell: &str| doc(vec![table(&["Item | Sum", &format!("Steel | {cell}")])]);
        let found = run(&with(old), &with(new));
        assert_eq!(found.changes.len(), 1, "{old} {new}: {:?}", found.changes);
        let cell = found.changes[0].cell.clone().unwrap();
        assert_eq!(cell.edit, edit, "{old} {new}");
    }
}

#[test]
fn metadata_values_pair_by_key() {
    let with = |pairs: &[(&str, &str)]| {
        let mut out = doc(vec![p(A)]);
        for (key, value) in pairs {
            let value = MetaValue::MetaInlines(words(value));
            out.meta.0.insert((*key).into(), value);
        }
        out
    };
    let found = run(
        &with(&[
            ("author", "Ada Byron"),
            ("title", "Supply agreement of May"),
        ]),
        &with(&[("date", "Monday"), ("title", "Supply agreement of June")]),
    );
    let lines: Vec<String> = found.changes.iter().map(line).collect();
    assert_eq!(
        lines,
        [
            "delete meta meta:author . [Ada Byron] [.]",
            "insert meta . meta:date [.] [Monday]",
            "replace text meta:title@20-23 meta:title@20-24 [May] [June]",
        ]
    );
}

#[test]
fn a_change_names_the_clause_above_it() {
    let make = |days: &str| {
        doc(vec![
            h(1, "4. Payment"),
            p("4.1 The buyer pays each invoice of the supplier in euros."),
            p(&format!("The buyer has {days} days to pay an invoice.")),
        ])
    };
    let found = run(&make("30"), &make("60"));
    assert_eq!(found.changes[0].section_a.as_deref(), Some("4.1"));
}

#[test]
fn a_script_with_no_spaces_changes_by_character() {
    check(
        vec![p("合同期限为二零二五年至二零二六年期间")],
        vec![p("合同期限为二零二五年至二零二七年期间")],
        &["replace text b1@14-15 b1@14-15 [六] [七]"],
    );
}

#[test]
fn the_json_has_one_record_for_each_change_and_the_same_bytes_each_time() {
    let old = doc(vec![p("Pay 30 euros now."), p(B)]);
    let new = doc(vec![p("Pay 40 euros now."), p(B)]);
    let json = run(&old, &new).to_json(None);
    assert_eq!(json, run(&old, &new).to_json(None));
    let changes = json.split_once("\"changes\":").unwrap().1;
    assert_eq!(
        changes,
        "[{\"change_type\":\"replace\",\"unit\":\"text\",\"address_a\":\"b1@4-6\",\
         \"address_b\":\"b1@4-6\",\"old_text\":\"30\",\"new_text\":\"40\",\
         \"section_a\":null,\"section_b\":null}]}"
    );
}

#[test]
fn the_digest_finds_an_excerpt_and_ignores_the_layout() {
    let mut rng = Rng::new(5);
    let mut paragraphs = |count: usize| -> Vec<String> {
        (0..count)
            .map(|_| {
                let words: Vec<String> = (0..40).map(|_| format!("w{}", rng.below(400))).collect();
                words.join(" ")
            })
            .collect()
    };
    let (long, other) = (paragraphs(100), paragraphs(100));
    let of = |texts: &[String]| doc(texts.iter().map(|text| p(text)).collect());
    let whole = of(&long);
    let items = long.iter().map(|text| vec![p(&text.to_uppercase())]);
    let shouted = doc(vec![Block::BulletList(items.collect())]);
    let found = run(&whole, &shouted);
    assert_eq!(found.digest_a.resemblance_percent(&found.digest_b), 100);
    let part = run(&whole, &of(&long[20..50]));
    let overlap = part.digest_a.overlap_percent(&part.digest_b);
    assert!((75..=100).contains(&overlap), "{overlap}");
    let resemblance = part.digest_a.resemblance_percent(&part.digest_b);
    assert!((20..=40).contains(&resemblance), "{resemblance}");
    let strange = run(&whole, &of(&other));
    assert!(strange.digest_a.overlap_percent(&strange.digest_b) <= 5);
}

#[test]
fn a_digest_is_the_same_on_each_machine() {
    let found = run(&doc(vec![p("Pay the rent within ten days")]), &doc(vec![]));
    assert_eq!(
        found.digest_a.to_string(),
        "3:5b16806bafeab196b8fcab201f4b42ddc8781bc1e229d7f1"
    );
}

/// The text of each block after the records change the old document.
fn replay(old: &[String], changes: &[Change]) -> Vec<String> {
    use weavon_align::doc_diff::{ChangeType, Unit};
    let mut kept: Vec<Option<String>> = old.iter().cloned().map(Some).collect();
    let mut placed: Vec<(u32, String)> = Vec::new();
    let mut edits: Vec<&Change> = Vec::new();
    for change in changes {
        let a = change.address_a.as_ref().and_then(|a| a.top_block());
        let b = change.address_b.as_ref().and_then(|b| b.top_block());
        match (change.unit, change.change_type) {
            (Unit::Text, _) => edits.push(change),
            (_, ChangeType::Delete | ChangeType::MoveFrom) => kept[a.unwrap() as usize] = None,
            (_, ChangeType::Insert | ChangeType::MoveTo) => {
                placed.push((b.unwrap(), change.new_text.clone().unwrap()));
            }
            (_, ChangeType::Replace) => {
                kept[a.unwrap() as usize] = None;
                placed.push((b.unwrap(), change.new_text.clone().unwrap()));
            }
            (_, ChangeType::Format) => {}
        }
    }
    let moved = |b: u32| placed.iter().any(|(at, _)| *at == b);
    for change in edits.iter().rev() {
        let (a, b) = (change.address_a.as_ref(), change.address_b.as_ref());
        if b.or(a).and_then(|b| b.top_block()).is_some_and(moved) && change.address_a.is_some() {
            continue;
        }
        let Some(a) = a.filter(|_| change.change_type != ChangeType::MoveTo) else {
            continue;
        };
        let span = a.span().unwrap();
        let text = kept[a.top_block().unwrap() as usize].as_mut().unwrap();
        let chars: Vec<char> = text.chars().collect();
        let new = change.new_text.as_deref().unwrap_or("");
        *text = chars[..span.start as usize]
            .iter()
            .copied()
            .chain(new.chars())
            .chain(chars[span.end as usize..].iter().copied())
            .collect();
    }
    let mut out: Vec<String> = kept.into_iter().flatten().collect();
    placed.sort();
    for (at, text) in placed {
        out.insert(at as usize, text);
    }
    out
}

#[test]
fn the_records_change_the_old_document_into_the_new_document() {
    let vocabulary = [
        "supplier", "buyer", "goods", "price", "delivery", "notice", "term", "court", "party",
        "payment", "order", "invoice", "damage", "month", "service", "report", "law", "right",
        "the", "of", "a", "and", "in", "each",
    ];
    let mut text_moves = 0;
    for seed in 0..600 {
        let mut rng = Rng::new(seed);
        let sentence = |rng: &mut Rng| -> String {
            let len = 5 + rng.below(12);
            let words: Vec<&str> = (0..len).map(|_| rng.pick(&vocabulary)).collect();
            words.join(" ")
        };
        let old: Vec<String> = (0..1 + rng.below(8)).map(|_| sentence(&mut rng)).collect();
        let mut new = old.clone();
        for _ in 0..rng.below(5) {
            let at = rng.below(new.len().max(1)).min(new.len().saturating_sub(1));
            match rng.below(4) {
                0 => new.insert(at, sentence(&mut rng)),
                1 if !new.is_empty() => drop(new.remove(at)),
                2 if !new.is_empty() => {
                    let text = new.remove(at);
                    let to = rng.below(new.len() + 1);
                    new.insert(to, text);
                }
                _ if !new.is_empty() => {
                    let mut words: Vec<&str> = new[at].split(' ').collect();
                    let word = rng.below(words.len());
                    words[word] = rng.pick(&vocabulary);
                    let edited = words.join(" ");
                    new[at] = edited;
                }
                _ => {}
            }
        }
        let of = |texts: &[String]| doc(texts.iter().map(|text| p(text)).collect());
        let found = run(&of(&old), &of(&new));
        assert_eq!(found, run(&of(&old), &of(&new)), "seed {seed}");
        assert_eq!(found.changes.is_empty(), old == new, "seed {seed}");
        if found
            .changes
            .iter()
            .any(|c| c.unit.name() == "text" && c.move_id.is_some())
        {
            text_moves += 1;
            continue;
        }
        let lines: Vec<String> = found.changes.iter().map(line).collect();
        assert_eq!(
            replay(&old, &found.changes),
            new,
            "seed {seed}: {old:#?} {lines:#?}"
        );
    }
    assert!(text_moves < 60, "{text_moves} cases had no replay");
}

#[test]
fn the_caps_and_the_check_stop_a_diff() {
    let old = doc(vec![p(A), p(B)]);
    let mut options = DiffOptions::default();
    options.limits.max_nodes = 1;
    let error = diff(&old, &old, &options, &mut || true).unwrap_err();
    assert_eq!(
        error,
        CompareError::TooLarge {
            what: "blocks",
            limit: 1
        }
    );
    let deep = (0..200).fold(p(A), |block, _| Block::BlockQuote(vec![block]));
    let error = diff(&doc(vec![deep]), &old, &DiffOptions::default(), &mut || {
        true
    })
    .unwrap_err();
    assert_eq!(
        error,
        CompareError::TooLarge {
            what: "nested levels",
            limit: CompareLimits::default().max_depth
        }
    );
    let error = diff(&old, &old, &DiffOptions::default(), &mut || false).unwrap_err();
    assert_eq!(error, CompareError::Cancelled);
}

#[test]
fn a_diff_with_no_steps_left_says_that_it_is_not_complete() {
    let mut options = DiffOptions::default();
    options.limits.max_steps = 10;
    let found = diff(
        &doc(vec![p(A), p(B)]),
        &doc(vec![p(C), p(D)]),
        &options,
        &mut || true,
    );
    assert!(!found.unwrap().complete);
}

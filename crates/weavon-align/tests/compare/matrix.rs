use weavon_align::CompareError;
use weavon_align::matrix::{ClauseMatrix, MatrixOptions, clause_matrix};
use weavon_ast::{Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Pandoc};

use crate::common::{Rng, bullets, doc, h, p, words};

fn matrix(documents: &[(&str, &Pandoc)]) -> ClauseMatrix {
    let matrix = clause_matrix(documents, &MatrixOptions::default(), &mut || true).unwrap();
    assert!(matrix.complete);
    matrix
}

/// The title, another title for the same subject, and the text.
const CLAUSES: [(&str, &str, &str); 14] = [
    (
        "Definitions",
        "Defined Terms",
        "Capitalised words have the meaning that this section gives them in each schedule and order form",
    ),
    (
        "Supply of Goods",
        "Goods and Delivery",
        "The Supplier delivers the Goods to the warehouse of the Customer on the dates of each purchase order",
    ),
    (
        "Payment",
        "Fees and Invoices",
        "The Customer pays each valid invoice within thirty days after receipt by bank transfer in euro",
    ),
    (
        "Taxes",
        "Value Added Tax",
        "All prices exclude value added tax and customs duties which the Customer bears where they apply",
    ),
    (
        "Confidential Information",
        "Secrecy",
        "Each party keeps the secret documents of the other party safe and shows them only to staff who need them",
    ),
    (
        "Personal Data",
        "Data Protection",
        "The processor handles personal data only on written instructions and reports a breach within two days",
    ),
    (
        "Intellectual Property",
        "Ownership of Work Product",
        "Patents copyrights and trade marks that existed before the start date stay with their present owner",
    ),
    (
        "Warranties",
        "Quality Promise",
        "The Goods match their specification and stay free of defects in material for twenty four months",
    ),
    (
        "Limitation of Liability",
        "Cap on Damages",
        "The total liability of a party in one contract year is at most the sum of the charges of that year",
    ),
    (
        "Termination for Convenience",
        "Ending without Reason",
        "Either party may end this agreement at any time with ninety days written notice and no penalty",
    ),
    (
        "Termination for Cause",
        "Ending after a Breach",
        "A party may end this agreement at once when the other party becomes insolvent or commits a material breach",
    ),
    (
        "Force Majeure",
        "Events beyond Control",
        "Floods strikes and wars excuse a late performance for as long as the event continues",
    ),
    (
        "Governing Law",
        "Law and Courts",
        "The laws of Ireland apply and the courts of Dublin have sole jurisdiction over every dispute",
    ),
    (
        "Notices",
        "Formal Letters",
        "A notice is valid when a courier hands it to the registered office of the recipient",
    ),
];

/// One contract. `clauses` has the index, the number and the equality with
/// the reference of each clause, in the order of the contract.
struct Contract {
    doc: Pandoc,
    clauses: Vec<(usize, String, bool)>,
}

/// Writes a contract with other numbers, titles, words and forms than the
/// first contract.
fn contract(seed: u64) -> Contract {
    let mut rng = Rng::new(seed + 1);
    let mut chosen: Vec<usize> = (0..CLAUSES.len()).collect();
    if seed > 0 {
        chosen.retain(|_| rng.below(6) > 0);
        for _ in 0..3 {
            let (from, to) = (rng.below(chosen.len()), rng.below(chosen.len()));
            let clause = chosen.remove(from);
            chosen.insert(to, clause);
        }
    }
    let form = seed % 4;
    let mut blocks = vec![h(1, "Master Agreement")];
    let mut items = Vec::new();
    let mut clauses = Vec::new();
    for (index, &clause) in chosen.iter().enumerate() {
        let (title, other_title, text) = CLAUSES[clause];
        let mut same = true;
        let mut text = text.to_owned();
        let title = match rng.below(4) {
            0 if seed > 0 => {
                same = false;
                other_title
            }
            1 if seed > 0 => {
                same = false;
                text = text.replacen(' ', " always ", 3);
                title
            }
            _ => title,
        };
        let number = (index + 1).to_string();
        clauses.push((clause, number.clone(), same));
        let bold = |lead: &str| {
            let mut inlines = words(lead);
            inlines.push(Inline::Strong(words(&format!("{title}."))));
            inlines.push(Inline::Space);
            inlines.extend(words(&text));
            Block::Para(inlines)
        };
        match form {
            0 => blocks.extend([h(2, &format!("{number}. {title}")), p(&text)]),
            1 => blocks.extend([h(2, &format!("Article {number} {title}")), p(&text)]),
            2 => blocks.push(bold(&format!("{number}. "))),
            _ => items.push(vec![bold("")]),
        }
    }
    if !items.is_empty() {
        let attributes = ListAttributes {
            start: 1,
            style: ListNumberStyle::Decimal,
            delim: ListNumberDelim::Period,
        };
        blocks.push(Block::ordered_list(attributes, items));
    }
    Contract {
        doc: doc(blocks),
        clauses,
    }
}

#[test]
fn twenty_contracts_give_one_row_for_each_subject() {
    let contracts: Vec<Contract> = (0..20).map(contract).collect();
    let names: Vec<String> = (0..20).map(|n| format!("contract-{n}.docx")).collect();
    let documents: Vec<(&str, &Pandoc)> = names
        .iter()
        .zip(&contracts)
        .map(|(name, contract)| (name.as_str(), &contract.doc))
        .collect();
    let matrix = matrix(&documents);

    assert_eq!(matrix.documents, names);
    assert_eq!(matrix.rows.len(), CLAUSES.len() + 1);
    assert_eq!(matrix.rows[0].title, "Master Agreement");
    assert_eq!(matrix.rows[0].missing().count(), 0);
    for (clause, row) in matrix.rows[1..].iter().enumerate() {
        assert_eq!(row.title, CLAUSES[clause].0);
        assert_eq!(row.reference, 0);
        for (contract, cell) in contracts.iter().zip(&row.cells) {
            let expected = contract.clauses.iter().find(|(own, ..)| *own == clause);
            let found = cell
                .as_ref()
                .map(|cell| (cell.number.as_deref(), cell.same));
            let expected = expected.map(|(_, number, same)| (Some(number.as_str()), *same));
            assert_eq!(found, expected, "{}", row.title);
        }
    }
    let changed = matrix
        .rows
        .iter()
        .flat_map(|row| row.cells.iter().flatten());
    assert!(changed.filter(|cell| !cell.same).count() > 60);
}

fn section(title: &str, text: &str) -> [Block; 2] {
    [h(1, title), p(text)]
}

fn titles(matrix: &ClauseMatrix) -> Vec<(&str, Vec<bool>)> {
    let row =
        |row: &'_ weavon_align::matrix::ClauseRow| row.cells.iter().map(Option::is_some).collect();
    let rows = matrix.rows.iter();
    rows.map(|r| (r.title.as_str(), row(r))).collect()
}

#[test]
fn two_clauses_with_like_titles_stay_apart() {
    let cause = section("Termination for Cause", CLAUSES[10].2);
    let convenience = section("Termination for Convenience", CLAUSES[9].2);
    let (a, b) = (doc(cause.to_vec()), doc(convenience.to_vec()));
    let matrix = matrix(&[("a", &a), ("b", &b)]);
    let expected = [
        ("Termination for Convenience", vec![false, true]),
        ("Termination for Cause", vec![true, false]),
    ];
    assert_eq!(titles(&matrix), expected);
}

#[test]
fn a_clause_that_the_first_document_does_not_have_follows_its_neighbour() {
    let of = |clauses: &[usize]| {
        let blocks = clauses
            .iter()
            .flat_map(|&n| section(CLAUSES[n].0, CLAUSES[n].2));
        doc(blocks.collect())
    };
    let (a, b, c) = (of(&[0, 2, 4]), of(&[0, 1, 2, 4, 5]), of(&[1, 5]));
    let matrix = matrix(&[("a", &a), ("b", &b), ("c", &c)]);
    let expected = [
        ("Definitions", vec![true, true, false]),
        ("Supply of Goods", vec![false, true, true]),
        ("Payment", vec![true, true, false]),
        ("Confidential Information", vec![true, true, false]),
        ("Personal Data", vec![false, true, true]),
    ];
    assert_eq!(titles(&matrix), expected);
    assert_eq!(matrix.rows[1].reference, 1);
}

#[test]
fn clauses_with_equal_titles_pair_below_the_same_parent() {
    let part = |title: &str, body: &str| vec![h(1, title), h(2, "General"), p(body)];
    let first = "The seller ships the goods by rail";
    let second = "The buyer pays the price by card";
    let a = doc([part("Delivery", first), part("Payment", second)].concat());
    let other = "Another text for each of these parts";
    let b = doc([part("Payment", other), part("Delivery", other)].concat());
    let matrix = matrix(&[("a", &a), ("b", &b)]);
    let places: Vec<String> = matrix
        .rows
        .iter()
        .map(|row| row.cells[1].as_ref().unwrap().address.to_string())
        .collect();
    assert_eq!(places, ["b4", "b5", "b1", "b2"]);
}

#[test]
fn a_cell_has_its_similarity_to_the_reference() {
    let a = doc(section("Payment", CLAUSES[2].2).to_vec());
    let b = doc(section("Payment", &CLAUSES[2].2.replace("thirty", "sixty")).to_vec());
    let c = doc(section("PAYMENT", &CLAUSES[2].2.to_uppercase()).to_vec());
    let matrix = matrix(&[("a", &a), ("b", &b), ("c", &c)]);
    let cells: Vec<_> = matrix.rows[0].cells.iter().flatten().collect();
    assert!(cells[0].same && cells[2].same);
    assert!(!cells[1].same);
    assert!(
        (60..100).contains(&cells[1].similarity),
        "{}",
        cells[1].similarity
    );
}

#[test]
fn the_matrix_has_a_table_and_a_json_form() {
    let a = doc(vec![
        h(1, "1 Payment"),
        p("Pay within thirty days"),
        h(1, "2 Law"),
    ]);
    let b = doc(vec![
        h(1, "Law"),
        h(1, "7 Payment"),
        p("Pay within sixty days"),
    ]);
    let matrix = matrix(&[("a.docx", &a), ("b.docx", &b)]);
    let Block::Table(table) = matrix.to_table() else {
        panic!("no table");
    };
    let text = |row: &weavon_ast::Row| {
        let cells = row.cells.iter();
        let texts = cells.map(|cell| weavon_core::shared::stringify_blocks(&cell.content));
        texts.collect::<Vec<_>>().join("|")
    };
    assert_eq!(table.col_specs.len(), 3);
    assert_eq!(text(&table.head.rows[0]), "Clause|a.docx|b.docx");
    let similarity = matrix.rows[0].cells[1].as_ref().unwrap().similarity;
    let rows: Vec<String> = table.bodies[0].body.iter().map(text).collect();
    assert_eq!(
        rows,
        [
            format!("1 Payment|1|7 ({similarity} %)"),
            "2 Law|2|b1".into()
        ]
    );

    let json = weavon_ast::json::parse_value(&matrix.to_json(None), 16).is_ok();
    assert!(json);
    let expected = "{\"address\":\"b1\",\"number\":null,\"title\":\"Law\",\"status\":\"same\",\
         \"similarity_percent\":100,\"text\":\"\"}";
    assert!(
        matrix.to_json(None).contains(expected),
        "{}",
        matrix.to_json(None)
    );
}

#[test]
fn documents_with_no_clauses_have_no_rows_or_a_preamble() {
    let empty = doc(vec![]);
    assert_eq!(matrix(&[]).rows.len(), 0);
    assert_eq!(matrix(&[("a", &empty)]).rows.len(), 0);
    let plain = doc(vec![p("Only a text."), bullets(&["with", "a list"])]);
    let matrix = matrix(&[("a", &empty), ("b", &plain)]);
    assert_eq!(titles(&matrix), [("Preamble", vec![false, true])]);
}

#[test]
fn the_caps_and_the_check_stop_a_matrix() {
    let one = doc(vec![h(1, "One"), h(1, "Two")]);
    let documents = [("a", &one), ("b", &one)];
    let mut options = MatrixOptions::default();
    options.limits.max_documents = 1;
    let result = clause_matrix(&documents, &options, &mut || true);
    let error = CompareError::TooLarge {
        what: "documents",
        limit: 1,
    };
    assert_eq!(result.unwrap_err(), error);
    let options = MatrixOptions::default();
    let result = clause_matrix(&documents, &options, &mut || false);
    assert_eq!(result.unwrap_err(), CompareError::Cancelled);
}

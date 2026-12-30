//! The addresses and byte spans of the parts of a legal text.

mod common;

use common::{at, document};
use weavon_current_engine::{Document, Doubt};

fn outline(document: &Document) -> Vec<String> {
    document.nodes()[1..]
        .iter()
        .map(|node| {
            let text = document.text_of(node);
            let words: Vec<&str> = text.split_whitespace().take(2).collect();
            format!("{}: {}", node.address(), words.join(" "))
        })
        .collect()
}

#[test]
fn paragraphs_nest_by_their_numbering() {
    let text = "§ 1.1 Scope.\n(a) General. (1) One.\n(i) Roman one.\n(A) Upper.\n(ii) Roman two.\n\
                (2) Two.\n(b) Last.\n";
    let document = document("a.txt", text);
    assert_eq!(
        outline(&document),
        [
            "1.1: § 1.1",
            "1.1(a): (a) General.",
            "1.1(a)(1): (1) One.",
            "1.1(a)(1)(i): (i) Roman",
            "1.1(a)(1)(i)(A): (A) Upper.",
            "1.1(a)(1)(ii): (ii) Roman",
            "1.1(a)(2): (2) Two.",
            "1.1(b): (b) Last.",
        ]
    );
    assert!(document.nodes().iter().all(|node| node.doubt().is_none()));
}

#[test]
fn the_letter_i_after_h_is_a_letter() {
    let letters: String = ('a'..='j').map(|c| format!("({c}) Text.\n")).collect();
    let document = document("a.txt", &format!("§ 1.1 Scope.\n{letters}"));
    let [node] = document.find(&at("§ 1.1(i)"))[..] else {
        panic!("{:?}", outline(&document));
    };
    assert_eq!(node.doubt(), None);
}

#[test]
fn a_label_with_two_readings_is_in_doubt() {
    let letters: String = ('a'..='u').map(|c| format!("({c}) Text.\n")).collect();
    let numerals = "(i) Text.\n(ii) Text.\n(iii) Text.\n(iv) Text.\n";
    let either = "(v) The letter after (u), or the numeral after (iv).\n";
    let text = format!("§ 1.1 Scope.\n{letters}{numerals}{either}");
    let document = document("a.txt", &text);
    let in_doubt: Vec<&str> = document
        .nodes()
        .iter()
        .filter(|node| node.doubt() == Some(Doubt::Level))
        .map(|node| document.text_of(node).split(' ').next().unwrap())
        .collect();
    assert_eq!(in_doubt, ["(u)", "(v)"]);
}

#[test]
fn attachments_have_their_own_sections() {
    let text = "1. Price. See Exhibit A.\n2.1 Term. One year.\nIN WITNESS WHEREOF, signed.\n\
                EXHIBIT A\nServices\n2.1 Support. By phone.\n(a) On each day.\n\
                Schedule 2.1 – Fees\nRisk Management\nText about risk.\n";
    let document = document("a.txt", text);
    assert_eq!(
        outline(&document),
        [
            "1: 1. Price.",
            "2.1: 2.1 Term.",
            "closing: IN WITNESS",
            "exhibit-a: EXHIBIT A",
            "exhibit-a/2.1: 2.1 Support.",
            "exhibit-a/2.1(a): (a) On",
            "schedule-2.1: Schedule 2.1",
            "schedule-2.1/\"Risk Management\": Risk Management",
        ]
    );
    let titles: Vec<_> = document
        .nodes()
        .iter()
        .filter_map(|node| node.title())
        .collect();
    assert_eq!(
        titles,
        [
            "Price",
            "Term",
            "Services",
            "Support",
            "Fees",
            "Risk Management"
        ]
    );
}

#[test]
fn a_repeated_address_gets_a_number() {
    let text = "1. Lists.\n(a) One.\n(b) Two.\nMore:\n(a) Three.\n(b) Four.\n";
    let found: Vec<String> = document("a.txt", text)
        .find(&at("Section 1(a)"))
        .iter()
        .map(|node| node.address().to_string())
        .collect();
    assert_eq!(found, ["1(a)", "1(a)~2"]);
}

#[test]
fn a_reserved_range_covers_each_of_its_labels() {
    let text = "§ 1.1 Scope.\n(a) Text.\n(b)-(d) [Reserved]\n(e) Text.\n";
    let document = document("a.txt", text);
    assert_eq!(
        outline(&document)[2..],
        ["1.1(b): (b)-(d) [Reserved]", "1.1(e): (e) Text."]
    );
    assert_eq!(document.nodes()[3].doubt(), Some(Doubt::ReservedRange));
    assert_eq!(document.nodes()[4].doubt(), None);
}

#[test]
fn text_after_the_last_paragraph_has_no_certain_owner() {
    let text = "§ 1.1 Scope.\n(a) One.\n(1) Deep.\nWords for all.\n(b) Two.\nWords at the end.\n";
    let document = document("a.txt", text);
    let doubt = |address: &str| document.find(&at(address))[0].doubt();
    assert_eq!(doubt("§ 1.1(a)"), None);
    assert_eq!(doubt("§ 1.1(a)(1)"), Some(Doubt::End));
    assert_eq!(doubt("§ 1.1(b)"), Some(Doubt::End));
}

#[test]
fn a_table_row_or_a_contents_line_is_not_a_section() {
    let text = "1. Scope ........ 3\n2. Term\t4\nChapter 9 | Rules | 2020\n1. Scope\nText.\n2. Term\nText.\n";
    let document = document("a.txt", text);
    assert_eq!(outline(&document), ["1: 1. Scope", "2: 2. Term"]);
}

#[test]
fn a_tab_or_a_blank_to_fill_in_does_not_hide_a_section() {
    let text =
        "1.\tScope.\tThe work is in Exhibit A.\n2.1\tName: ..............\n3.\tTerm\nOne year.\n";
    let document = document("a.txt", text);
    assert_eq!(
        outline(&document),
        ["1: 1. Scope.", "2.1: 2.1 Name:", "3: 3. Term"]
    );
}

#[test]
fn a_block_number_is_the_place_in_the_tree() {
    let document = document("a.txt", "1. One.\r\n(a) Two.\r\n\r\n2. Three.\r\n");
    let blocks: Vec<_> = document
        .nodes()
        .iter()
        .map(|node| (node.block(), node.span(), node.own_span()))
        .collect();
    assert_eq!(
        blocks,
        [
            (1, 0..30, 0..0),
            (2, 0..17, 0..7),
            (3, 9..17, 9..17),
            (4, 21..30, 21..30)
        ]
    );
}

#[test]
fn a_node_from_a_different_document_cannot_slice_unicode_text() {
    let first = common::document("first.txt", "x\n");
    let other = common::document("other.txt", "語\n");
    assert_eq!(other.text_of(&first.nodes()[0]), "");
    assert_eq!(other.text_of(&other.nodes()[0]), "語");
}

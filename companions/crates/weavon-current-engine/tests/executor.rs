//! Each operation, its question and its refusals.

mod common;

use common::{
    add, at, chosen, outline, quote, quote_in, redesignate, refusal, remove, replace_attachment,
    revise, revise_part, run, text_of,
};
use weavon_current_engine::{
    Consolidation, Extent, Instruction, Occurrences, Operation, Outcome, Reference, Removal, Scope,
};

const RULE: &str = "\
§ 1.1 Fees for reports.
(a) General. A report has a fee of $20, and a late report has a fee of $20.50.
(1) The fee is due in 15 days.
(2) A second copy is due in 115 days.
(b) [Reserved]
(c) Waiver. The office can waive the fee.
(d) Appeal. The office answers in 15 days.
";

#[track_caller]
fn refuses(text: &str, instruction: Instruction, code: &str, words: &str) {
    let line = refusal(&run(text, vec![instruction]));
    assert!(line.starts_with(code) && line.contains(words), "{line}");
}

#[track_caller]
fn gives(text: &str, instruction: Instruction, expected: &str) {
    assert_eq!(text_of(&run(text, vec![instruction])), expected);
}

#[track_caller]
fn asks(text: &str, instruction: Instruction, candidates: &str) {
    let lines = outline(&run(text, vec![instruction]));
    assert_eq!(lines, [format!("ask {candidates}")]);
}

fn changed(from: &str, to: &str) -> String {
    assert_eq!(RULE.matches(from).count(), 1, "{from}");
    RULE.replace(from, to)
}

#[test]
fn a_revision_replaces_the_paragraph_with_its_children() {
    let new = "(a) General. A report has no fee.";
    let old = RULE
        .split("(b)")
        .next()
        .unwrap()
        .split_once('\n')
        .unwrap()
        .1;
    gives(
        RULE,
        revise("Revise (a):", "paragraph (a)", new),
        &changed(old, &format!("{new}\n")),
    );
}

#[test]
fn a_revision_of_the_introductory_text_keeps_the_children() {
    let new = "(a) General. A report has no fee.";
    let old = RULE.lines().nth(1).unwrap();
    let clause = "Revise paragraph (a) introductory text:";
    let instruction = revise_part(clause, "paragraph (a)", Extent::IntroductoryText, new);
    gives(RULE, instruction, &changed(old, new));
    let childless = revise_part(clause, "paragraph (c)", Extent::IntroductoryText, "(c) No.");
    refuses(
        RULE,
        childless,
        "E_NO_MATCH",
        "no paragraphs after an introduction",
    );
}

#[test]
fn the_new_text_can_print_the_full_path() {
    let instruction = revise(
        "Revise (a)(2):",
        "paragraph (a)(2)",
        "(a)(2) A copy is free.",
    );
    let old = "(2) A second copy is due in 115 days.";
    gives(RULE, instruction, &changed(old, "(2) A copy is free."));
}

#[test]
fn new_text_with_a_different_label_is_refused() {
    let instruction = revise("Revise (c):", "paragraph (c)", "(d) Waiver. None.");
    refuses(
        RULE,
        instruction,
        "E_NO_MATCH",
        "not with the label of `1.1(c)`",
    );
    let two = revise(
        "Revise (c):",
        "paragraph (c)",
        "(c) Waiver. None.\n(e) More.",
    );
    refuses(RULE, two, "E_AMBIGUOUS", "structure");
}

#[test]
fn new_text_must_be_complete_and_in_the_amendment() {
    let stars = revise(
        "Revise (c):",
        "paragraph (c)",
        "(c) Waiver. * * *\n(1) None.",
    );
    refuses(RULE, stars, "E_NO_MATCH", "asterisks");
    let mut instruction = revise("Revise (c):", "paragraph (c)", "(c) Waiver. None.");
    instruction.clause = "Revise paragraph (c).".into();
    let other = common::amendment(
        "a.txt",
        "2026-02-01",
        vec![revise("Revise paragraph (c).", "(c)", "(c) X.")],
    );
    let amendment = weavon_current_engine::Amendment {
        instructions: vec![instruction],
        ..other
    };
    let baseline = common::base("base.txt", RULE);
    let result =
        weavon_current_engine::consolidate(&baseline, &[amendment], common::date("2026-12-31"));
    assert!(refusal(&result).starts_with("E_SOURCE_MISSING"));
}

#[test]
fn a_heading_changes_without_its_paragraphs() {
    let new = "§ 1.1 Charges for reports.";
    let instruction = revise_part("Revise the heading:", "§ 1.1", Extent::Heading, new);
    gives(RULE, instruction, &changed("§ 1.1 Fees for reports.", new));
}

#[test]
fn a_paragraph_goes_after_the_label_before_it() {
    let new = "(3) A third copy is free.";
    let last = "(2) A second copy is due in 115 days.";
    gives(
        RULE,
        add("Add (a)(3):", "paragraph (a)(3)", new),
        &changed(last, &format!("{last}\n{new}")),
    );
    let end = "(d) Appeal. The office answers in 15 days.";
    let new = "(e) Forms. (1) Use form 7.\n(2) Sign it.";
    gives(
        RULE,
        add("Add (e):", "paragraph (e)", new),
        &changed(end, &format!("{end}\n{new}")),
    );
    let first = "(1) Ask in writing.";
    let waiver = "(c) Waiver. The office can waive the fee.";
    gives(
        RULE,
        add("Add (c)(1):", "paragraph (c)(1)", first),
        &changed(waiver, &format!("{waiver}\n{first}")),
    );
}

#[test]
fn a_new_paragraph_takes_the_place_of_a_reserved_one() {
    let new = "(b) Payment. Pay by card.";
    gives(
        RULE,
        add("Add (b):", "paragraph (b)", new),
        &changed("(b) [Reserved]", new),
    );
}

#[test]
fn a_new_paragraph_needs_a_free_place_next_to_a_sibling() {
    let there = add("Add (c):", "paragraph (c)", "(c) Again.");
    refuses(RULE, there, "E_AMBIGUOUS", "already has");
    let gap = add("Add (f):", "paragraph (f)", "(f) Far.");
    refuses(RULE, gap, "E_NO_MATCH", "directly before");
    let orphan = add("Add (g)(1):", "paragraph (g)(1)", "(1) No parent.");
    refuses(RULE, orphan, "E_NO_MATCH", "no part that can hold");
    let range = "§ 1.1 Scope.\n(a) Text.\n(b)-(d) [Reserved]\n";
    let inside = add("Add (c):", "paragraph (c)", "(c) Text.");
    refuses(range, inside, "E_AMBIGUOUS", "reserved range");
}

#[test]
fn a_removal_can_keep_the_label() {
    let old = "(c) Waiver. The office can waive the fee.\n";
    let clause = "Remove paragraph (c).";
    gives(
        RULE,
        remove(clause, "paragraph (c)", Removal::Delete),
        &changed(old, ""),
    );
    gives(
        RULE,
        remove(clause, "paragraph (c)", Removal::Reserve),
        &changed(old, "(c) [Reserved]\n"),
    );
    let nowhere = remove(clause, "paragraph (c)(4)", Removal::Delete);
    refuses(RULE, nowhere, "E_NO_MATCH", "does not have");
}

#[test]
fn a_redesignation_changes_the_label_in_place() {
    let result = run(
        RULE,
        vec![
            redesignate("(d) becomes (e).", "paragraph (d)", "paragraph (e)"),
            redesignate("(c) becomes (d).", "paragraph (c)", "paragraph (d)"),
            add("New (c):", "paragraph (c)", "(c) Refund. None."),
        ],
    );
    let old = "(c) Waiver. The office can waive the fee.\n(d) Appeal.";
    let new = "(c) Refund. None.\n(d) Waiver. The office can waive the fee.\n(e) Appeal.";
    assert_eq!(text_of(&result), changed(old, new));
}

#[test]
fn a_redesignation_can_move_a_paragraph() {
    let result = run(
        RULE,
        vec![redesignate(
            "(d) becomes (b).",
            "paragraph (d)",
            "paragraph (b)",
        )],
    );
    let old = "(b) [Reserved]\n(c) Waiver. The office can waive the fee.\n(d) Appeal. The office answers in 15 days.";
    let new =
        "(b) Appeal. The office answers in 15 days.\n(c) Waiver. The office can waive the fee.";
    assert_eq!(text_of(&result), changed(old, new));
    let result = run(
        RULE,
        vec![redesignate(
            "(c) becomes (a)(3).",
            "paragraph (c)",
            "paragraph (a)(3)",
        )],
    );
    let old = "(b) [Reserved]\n(c) Waiver. The office can waive the fee.";
    let new = "(3) Waiver. The office can waive the fee.\n(b) [Reserved]";
    assert_eq!(text_of(&result), changed(old, new));
}

#[test]
fn a_paragraph_can_become_its_own_first_paragraph() {
    let instruction = redesignate("(c) becomes (c)(1).", "paragraph (c)", "paragraph (c)(1)");
    gives(RULE, instruction, &changed("(c) Waiver.", "(c)(1) Waiver."));
}

#[test]
fn a_redesignation_to_a_label_in_use_is_refused() {
    let instruction = redesignate("(c) becomes (d).", "paragraph (c)", "paragraph (d)");
    refuses(RULE, instruction, "E_AMBIGUOUS", "already has");
    let instruction = redesignate("(a) becomes (c)(1).", "paragraph (a)", "paragraph (c)(1)");
    refuses(RULE, instruction, "E_AMBIGUOUS", "do not fit the level");
}

#[test]
fn a_quote_does_not_match_inside_a_longer_number() {
    let clause = "Replace \"15 days\" with \"30 days\".";
    let within = |place| quote(clause, place, "15 days", "30 days");
    gives(
        RULE,
        within("paragraph (a)"),
        &changed("due in 15 days", "due in 30 days"),
    );
    refuses(RULE, within("§ 1.1"), "E_AMBIGUOUS", "occurs 2 times");
    refuses(
        RULE,
        within("paragraph (c)"),
        "E_NO_MATCH",
        "does not have the text",
    );
    let money = quote(
        "Replace \"$20\" with \"$30\".",
        "paragraph (a)",
        "$20",
        "$30",
    );
    gives(RULE, money, &changed("a fee of $20,", "a fee of $30,"));
}

#[test]
fn a_quote_can_change_at_each_place() {
    let clause = "Replace \"15 days\" with \"30 days\" each place it appears.";
    let instruction = quote_in(clause, at("§ 1.1"), Occurrences::Each, "15 days", "30 days");
    let expected = RULE.replace("in 15 days", "in 30 days");
    gives(RULE, instruction, &expected);
}

#[test]
fn a_removed_quote_leaves_one_space() {
    let clause = "Remove the words \"can waive\" and the word \"late\".";
    let instruction = quote(clause, "paragraph (a)", "late", "");
    gives(RULE, instruction, &changed("a late report", "a report"));
}

#[test]
fn a_hidden_value_does_not_identify_a_text() {
    let text = "1. Price. The price is [***] and the discount is 5%.\n";
    let clause = "In Section 1, \"[***]\" is replaced with \"[****]\".";
    refuses(
        text,
        quote(clause, "Section 1", "[***]", "[****]"),
        "E_AMBIGUOUS",
        "hides a value",
    );
}

#[test]
fn a_quote_that_would_change_the_numbering_is_refused() {
    let clause = "Replace \"(c) Waiver\" with \"(e) Waiver\".";
    refuses(
        RULE,
        quote(clause, "§ 1.1", "(c) Waiver", "(e) Waiver"),
        "E_AMBIGUOUS",
        "structure",
    );
}

#[test]
fn respectively_pairs_the_quotes_in_order() {
    let text = "1. Fees. The fee is $100, and the tax is $7.\n";
    let clause =
        "In Section 1, \"$100\" and \"$7\" are replaced with \"$120\" and \"$8\", respectively.";
    let pair = |find, replace| quote(clause, "Section 1", find, replace);
    let result = run(text, vec![pair("$100", "$120"), pair("$7", "$8")]);
    assert_eq!(
        text_of(&result),
        "1. Fees. The fee is $120, and the tax is $8.\n"
    );
    refuses(text, pair("$100", "$120"), "E_AMBIGUOUS", "respectively");
    let crossed = run(text, vec![pair("$100", "$8"), pair("$7", "$120")]);
    assert!(outline(&crossed)[0].starts_with("E_AMBIGUOUS"));
}

const CONTRACT: &str = "\
1. Fees. The fee is 10 francs.
2. Reports. The Supplier reports each month.
EXHIBIT A-5
Items
1. Reports. Each report is on paper.
Risk Management
The Supplier has an insurance.
EXHIBIT B-1
Fees
EXHIBIT B-1
Copies
";

#[test]
fn an_exhibit_that_occurs_twice_is_a_question() {
    let clause = "Exhibit B-1 is replaced with the attached Exhibit B-1.";
    let instruction = replace_attachment(clause, "Exhibit B-1", "EXHIBIT B-1\nNew fees");
    asks(CONTRACT, instruction.clone(), "exhibit-b-1, exhibit-b-1~2");
    let answered = chosen(instruction.clone(), "exhibit-b-1");
    gives(
        CONTRACT,
        answered,
        &CONTRACT.replace("B-1\nFees", "B-1\nNew fees"),
    );
    let wrong = chosen(instruction, "exhibit-b-2");
    refuses(CONTRACT, wrong, "E_NO_MATCH", "not one of the places");
}

#[test]
fn a_heading_with_no_number_is_a_question() {
    let target = Reference::titled(
        "risk management",
        Scope::Attachment("Exhibit A-5".parse_label()),
    );
    let operation = Operation::ReviseParagraph {
        target,
        extent: Extent::Whole,
        content: "Risk Management\nThe Buyer has an insurance.".into(),
    };
    let text = CONTRACT.replace("1. Reports. Each", "Each");
    let instruction = Instruction::new(
        "risk",
        "The section entitled Risk Management of Exhibit A-5:",
        operation,
    );
    asks(
        &text,
        instruction.clone(),
        "exhibit-a-5/\"Risk Management\"",
    );
    let answered = chosen(instruction, "exhibit-a-5/\"Risk Management\"");
    gives(
        &text,
        answered,
        &text.replace("The Supplier has an", "The Buyer has an"),
    );
}

trait ParseLabel {
    fn parse_label(&self) -> weavon_current_engine::PartLabel;
}

impl ParseLabel for str {
    fn parse_label(&self) -> weavon_current_engine::PartLabel {
        weavon_current_engine::PartLabel::new(self).unwrap()
    }
}

#[test]
fn a_new_exhibit_with_two_possible_places_is_a_question() {
    let text = CONTRACT.replacen("EXHIBIT B-1\nFees\n", "", 1);
    let new = "EXHIBIT AA-1\nSpare parts";
    let instruction = add("Exhibit AA-1 is added.", "Exhibit AA-1", new);
    asks(
        &text,
        instruction.clone(),
        "exhibit-aa-1 after exhibit-a-5, exhibit-aa-1 after exhibit-b-1",
    );
    let answered = chosen(instruction, "exhibit-aa-1 after exhibit-a-5");
    gives(
        &text,
        answered,
        &text.replace("EXHIBIT B-1", &format!("{new}\nEXHIBIT B-1")),
    );
}

#[test]
fn the_first_exhibit_goes_to_the_end() {
    let new = "EXHIBIT A\nItems";
    gives(
        "1. Fees. None.\n",
        add("Exhibit A is added.", "Exhibit A", new),
        "1. Fees. None.\nEXHIBIT A\nItems\n",
    );
}

#[test]
fn an_attachment_operation_needs_an_attachment() {
    let instruction = replace_attachment("Section 1 is replaced.", "Section 1", "EXHIBIT A\nNew");
    refuses(CONTRACT, instruction, "E_NO_MATCH", "not an attachment");
    let instruction = replace_attachment("Exhibit A-5 is replaced.", "Exhibit A-5", "New items");
    refuses(
        CONTRACT,
        instruction,
        "E_NO_MATCH",
        "does not start with a heading",
    );
    let instruction = replace_attachment("Exhibit C is replaced.", "Exhibit C", "EXHIBIT C\nNew");
    refuses(
        CONTRACT,
        instruction,
        "E_NO_MATCH",
        "does not have exhibit-c",
    );
}

#[test]
fn text_with_an_uncertain_end_is_a_question() {
    let text = "§ 1.1 Scope.\n(a) One.\n(b) Two.\nWords at the end.\n";
    let with = "1.1(b), with the uncertain text at its end";
    let without = "1.1(b), without the uncertain text at its end";
    let instruction = revise("Revise (b):", "paragraph (b)", "(b) New.");
    asks(text, instruction.clone(), &format!("{with}, {without}"));
    gives(
        text,
        chosen(instruction.clone(), with),
        "§ 1.1 Scope.\n(a) One.\n(b) New.\n",
    );
    gives(
        text,
        chosen(instruction, without),
        "§ 1.1 Scope.\n(a) One.\n(b) New.\nWords at the end.\n",
    );
    let restated = revise(
        "Revise (b):",
        "paragraph (b)",
        "(b) New.\nWords at the end.",
    );
    gives(
        text,
        restated,
        "§ 1.1 Scope.\n(a) One.\n(b) New.\nWords at the end.\n",
    );
    let removal = remove("Remove (b).", "paragraph (b)", Removal::Delete);
    gives(
        text,
        chosen(removal, without),
        "§ 1.1 Scope.\n(a) One.\nWords at the end.\n",
    );
}

#[test]
fn a_line_that_is_perhaps_the_section_is_refused() {
    let text = "1. the fee is 10 francs.\n2. Term. One year.\nEXHIBIT A\n1. Fee. None.\n";
    let instruction = revise("Revise Section 1:", "Section 1", "1. Fee. Free.");
    refuses(text, instruction, "E_AMBIGUOUS", "perhaps section 1");
    let instruction = revise("Revise Section 1:", "Exhibit A, Section 1", "1. Fee. Free.");
    gives(text, instruction, &text.replace("None", "Free"));
}

#[test]
fn an_uncertain_level_is_refused() {
    let letters: String = ('a'..='u').map(|c| format!("({c}) Text.\n")).collect();
    let text = format!("§ 1.1 Scope.\n{letters}(i) A.\n(ii) B.\n(iii) C.\n(iv) D.\n(v) E.\n");
    let instruction = revise("Revise (v):", "paragraph (v)", "(v) New.");
    refuses(&text, instruction, "E_AMBIGUOUS", "more than one level");
}

#[test]
fn a_clause_after_a_question_waits() {
    let result = run(
        CONTRACT,
        vec![
            quote("\"month\" becomes \"week\".", "Section 1", "month", "week"),
            quote("\"month\" becomes \"week\".", "Section 2", "month", "week"),
        ],
    );
    let lines = outline(&result);
    assert!(
        lines[0].starts_with("E_AMBIGUOUS") || lines[0].starts_with("E_NO_MATCH"),
        "{lines:?}"
    );
    assert!(lines[1].starts_with("E_AMENDMENT_ORDER"), "{lines:?}");
    let Consolidation::Blocked(resolutions) = &result else {
        panic!("{lines:?}");
    };
    assert!(
        matches!(&resolutions[0].outcome, Outcome::Refused(refusal) if !refusal.message.is_empty())
    );
}

#[test]
fn two_paragraphs_in_one_line_stay_as_they_are() {
    let text = "2.1 Costs. The Buyer pays the costs.\n(a) labour, at cost; (b) materials, at \
                cost; and\n(c) travel, under paragraphs (a), (b) and (c).\n";
    let revised = revise("Revise 2.1(a):", "Section 2.1(a)", "(a) labour;");
    asks(
        text,
        revised,
        "2.1(a), with the uncertain text at its end, 2.1(a), without the uncertain text at its end",
    );
    refuses(
        text,
        add("Add 2.1(b):", "Section 2.1(b)", "(b) tools;"),
        "E_AMBIGUOUS",
        "`2.1(b)` is perhaps already in the text",
    );
    refuses(
        text,
        revise("Revise 2.1(b):", "Section 2.1(b)", "(b) tools;"),
        "E_AMBIGUOUS",
        "is perhaps inside a line of `2.1(a)`",
    );
    let clause = "In 2.1(a), replace \"cost\" with \"list price\".";
    refuses(
        text,
        quote(clause, "Section 2.1(a)", "at cost", "list price"),
        "E_",
        "",
    );
    gives(
        text,
        remove("Delete 2.1(c).", "Section 2.1(c)", Removal::Delete),
        "2.1 Costs. The Buyer pays the costs.\n(a) labour, at cost; (b) materials, at cost; and\n",
    );
    let deleted = remove("Delete 2.1(a).", "Section 2.1(a)", Removal::Delete);
    gives(
        text,
        chosen(deleted, "2.1(a), without the uncertain text at its end"),
        "2.1 Costs. The Buyer pays the costs.\n(b) materials, at cost; and\n(c) travel, under \
         paragraphs (a), (b) and (c).\n",
    );
}

#[test]
fn two_sections_in_one_line_stay_as_they_are() {
    let text =
        "3.1 Term. The term is two years. 3.2 Renewal. The term renews.\n3.3 Notice. In writing.\n";
    refuses(
        text,
        add("Add 3.2:", "Section 3.2", "3.2 Renewal. None."),
        "E_AMBIGUOUS",
        "is perhaps section 3.2",
    );
    refuses(
        text,
        remove("Delete 3.2.", "Section 3.2", Removal::Delete),
        "E_AMBIGUOUS",
        "is perhaps section 3.2",
    );
    asks(
        text,
        remove("Delete 3.1.", "Section 3.1", Removal::Delete),
        "3.1, with the uncertain text at its end, 3.1, without the uncertain text at its end",
    );
}

#[test]
fn an_exhibit_can_have_its_name_in_quotation_marks() {
    let text = "1. Services. See Exhibit A.\nEXHIBIT \"A\"\nFees\n1. Rate. The rate is $5.\n";
    let new = "EXHIBIT \"A\"\nFees\n1. Rate. The rate is $6.";
    gives(
        text,
        replace_attachment("Replace Exhibit A:", "Exhibit A", new),
        &text.replace("$5", "$6"),
    );
}

#[test]
fn a_word_that_repeats_is_removed_with_the_space_before_it() {
    let remove = |within, find| {
        let clause = format!("In {within}, remove \"{find}\" each place it appears.");
        quote_in(&clause, at(within), Occurrences::Each, find, "")
    };
    let word = remove("Section 1", "x ");
    gives("1. Term. x x .\n", word.clone(), "1. Term. .\n");
    gives("1. Term. a x .\n", word, "1. Term. a.\n");
    let after_the_last_part = remove("paragraph (a)", "x ");
    let text = "1. Term.\n(a) y\nx \n";
    refuses(text, after_the_last_part, "E_NO_MATCH", "does not have");
    let label = remove("Section 1", "(a) y");
    let text = "1. Term. (a) y x (a) y x\n(b) z\n";
    refuses(text, label, "E_AMBIGUOUS", "structure");
}

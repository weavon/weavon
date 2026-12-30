//! The 20 planted refusals of the kill test, on the same CFR sections.

use weavon_current_engine::{Baseline, Consolidation, RefusalReason, consolidate};

use super::{amendment, base, date, quote, revise};

pub(crate) struct Planted {
    pub(crate) id: String,
    pub(crate) expected: RefusalReason,
    pub(crate) baseline: Baseline,
    pub(crate) result: Consolidation,
}

macro_rules! section {
    ($title:literal, $number:literal) => {
        Section {
            number: $number,
            text: include_str!(concat!("../data/", $title, "-cfr-", $number, ".txt")),
        }
    };
}

struct Section {
    number: &'static str,
    text: &'static str,
}

const DUPLICATE_QUOTES: [(Section, &str); 5] = [
    (section!("19", "159.6"), "Difference under $20"),
    (section!("13", "107.1820"), "Applicability of this"),
    (section!("38", "3.31"), "Increased award defined."),
    (section!("38", "3.210"), "Legitimate child. Where"),
    (section!("7", "718.204"), "Farms will be"),
];

const WRONG_PARAGRAPHS: [Section; 5] = [
    section!("40", "61.04"),
    section!("40", "63.99"),
    section!("19", "24.24"),
    section!("19", "24.36"),
    section!("19", "141.61"),
];

const OUT_OF_ORDER: [Section; 5] = [
    section!("19", "174.13"),
    section!("13", "107.160"),
    section!("13", "107.300"),
    section!("13", "107.305"),
    section!("13", "107.507"),
];

const MISSING_QUOTES: [Section; 5] = [
    section!("7", "718.204"),
    section!("7", "1412.26"),
    section!("7", "1412.41"),
    section!("7", "1412.51"),
    section!("7", "1412.61"),
];

pub(crate) fn all() -> Vec<Planted> {
    let mut cases = Vec::new();
    for (i, (section, phrase)) in DUPLICATE_QUOTES.iter().enumerate() {
        let clause = format!(
            "1. In \u{a7} {}(a), remove the words \"{phrase}\" and add in their place \"updated text\".",
            section.number
        );
        let place = format!("\u{a7} {}(a)", section.number);
        cases.push(planted(
            format!("planted_dup_quote_{:02}", i + 1),
            RefusalReason::AmbiguousMatch,
            baseline(
                section,
                &repeat_in_first_paragraph(section.text, phrase),
                None,
            ),
            quote(&clause, &place, phrase, "updated text"),
        ));
    }
    for (i, section) in WRONG_PARAGRAPHS.iter().enumerate() {
        let clause = format!(
            "1. Amend \u{a7} {} by revising paragraph (z)(99) to read as follows:",
            section.number
        );
        cases.push(planted(
            format!("planted_wrong_para_{:02}", i + 1),
            RefusalReason::NoMatch,
            baseline(section, section.text, None),
            revise(
                &clause,
                "paragraph (z)(99)",
                "(z)(99) Nonexistent paragraph text.",
            ),
        ));
    }
    for (i, section) in OUT_OF_ORDER.iter().enumerate() {
        let clause = format!("1. Revise \u{a7} {} to read as follows:", section.number);
        cases.push(planted(
            format!("planted_out_of_order_{:02}", i + 1),
            RefusalReason::OutOfOrderAmendment,
            baseline(section, section.text, Some("2026-06-01")),
            revise(&clause, "paragraph (a)", "(a) Out of order text."),
        ));
    }
    for (i, section) in MISSING_QUOTES.iter().enumerate() {
        let phrase = "nonexistent phantom phrase zzz999";
        let clause = format!(
            "1. In \u{a7} {}, remove the words \"{phrase}\" and add in their place \"replacement\".",
            section.number
        );
        let place = format!("\u{a7} {}", section.number);
        cases.push(planted(
            format!("planted_missing_quote_{:02}", i + 1),
            RefusalReason::NoMatch,
            baseline(section, section.text, None),
            quote(&clause, &place, phrase, "replacement"),
        ));
    }
    cases
}

fn baseline(section: &Section, text: &str, text_date: Option<&str>) -> Baseline {
    Baseline {
        text_date: text_date.map(date),
        ..base(&format!("cfr-{}.txt", section.number), text)
    }
}

fn planted(
    id: String,
    expected: RefusalReason,
    baseline: Baseline,
    mut instruction: weavon_current_engine::Instruction,
) -> Planted {
    instruction.request_id.clone_from(&id);
    let amendments = [amendment("rule.txt", "2026-02-01", vec![instruction])];
    Planted {
        result: consolidate(&baseline, &amendments, date("2026-12-31")),
        id,
        expected,
        baseline,
    }
}

fn repeat_in_first_paragraph(text: &str, phrase: &str) -> String {
    assert!(text.contains(&format!("(a) {phrase}")));
    let line = |line: &str| match line.starts_with("(a) ") {
        true => format!("{line} Repeated: {phrase}.\n"),
        false => format!("{line}\n"),
    };
    text.lines().map(line).collect()
}

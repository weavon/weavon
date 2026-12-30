//! The order of a chain of amendments. A chain with a fault changes nothing.

mod common;

use common::{amendment, base, date, numbered, quote, refusal, run, text_of};
use weavon_current_engine::{
    Amendment, AmendmentNumber, Baseline, Citation, Consolidation, Effective, Instruction,
    SourceId, consolidate,
};

const TEXT: &str = "1. Fee. The fee is 10 francs.\n2. Term. The term is 1 year.\n";

fn fee(from: &str, to: &str) -> Vec<Instruction> {
    let clause = format!("In Section 1, \"{from} francs\" is replaced with \"{to} francs\".");
    vec![quote(
        &clause,
        "Section 1",
        &format!("{from} francs"),
        &format!("{to} francs"),
    )]
}

fn step(name: &str, day: &str, from: &str, to: &str) -> Amendment {
    amendment(name, day, fee(from, to))
}

fn citing(amendment: Amendment, sources: &[&str]) -> Amendment {
    let cite = |name: &&str| Citation::Source(SourceId::new(name).unwrap());
    Amendment {
        cites: sources.iter().map(cite).collect(),
        ..amendment
    }
}

fn on(baseline: &Baseline, amendments: &[Amendment]) -> Consolidation {
    consolidate(baseline, amendments, date("2026-12-31"))
}

fn apply(amendments: &[Amendment]) -> Consolidation {
    on(&base("base.txt", TEXT), amendments)
}

#[track_caller]
fn refuses(result: &Consolidation, code: &str, words: &str) {
    let line = refusal(result);
    assert!(line.starts_with(code) && line.contains(words), "{line}");
}

#[test]
fn numbered_amendments_run_in_their_order() {
    let result = apply(&[
        numbered(1, step("a1.txt", "2024-01-01", "10", "20")),
        numbered(2, step("a2.txt", "2025-01-01", "20", "30")),
        numbered(3, step("a3.txt", "2026-01-01", "30", "40")),
    ]);
    assert!(text_of(&result).starts_with("1. Fee. The fee is 40 francs.\n"));
}

#[test]
fn a_gap_breaks_the_amendment_order() {
    let chain = [
        numbered(1, step("a1.txt", "2024-01-01", "10", "20")),
        numbered(3, step("a3.txt", "2026-01-01", "20", "30")),
    ];
    refuses(&apply(&chain), "E_AMENDMENT_ORDER", "Amendment No. 2");
    refuses(&apply(&chain[1..]), "E_AMENDMENT_ORDER", "Amendment No. 1");
}

#[test]
fn a_later_number_in_front_is_out_of_order() {
    let chain = [
        numbered(2, step("a2.txt", "2025-01-01", "20", "30")),
        numbered(1, step("a1.txt", "2024-01-01", "10", "20")),
    ];
    refuses(
        &apply(&chain),
        "E_AMENDMENT_ORDER",
        "comes before Amendment No. 1",
    );
}

#[test]
fn a_number_that_the_base_text_has_does_not_run_again() {
    let baseline = Baseline {
        applied_through: AmendmentNumber::new(2),
        ..base("base.txt", TEXT)
    };
    let second = numbered(2, step("a2.txt", "2025-01-01", "10", "20"));
    refuses(
        &on(&baseline, &[second]),
        "E_AMENDMENT_ORDER",
        "through No. 2",
    );
    let third = numbered(3, step("a3.txt", "2025-01-01", "10", "20"));
    assert!(text_of(&on(&baseline, &[third])).contains("20 francs"));
}

#[test]
fn the_same_amendment_does_not_run_twice() {
    let first = step("a1.txt", "2024-01-01", "10", "20");
    refuses(
        &apply(&[first.clone(), first.clone()]),
        "E_AMENDMENT_ORDER",
        "two times",
    );
    let copy = step("copy.txt", "2024-02-01", "10", "20");
    refuses(&apply(&[first, copy]), "E_AMENDMENT_ORDER", "two times");
}

#[test]
fn dates_do_not_go_back() {
    let chain = [
        step("a.txt", "2025-01-01", "10", "20"),
        step("b.txt", "2024-01-01", "20", "30"),
    ];
    refuses(&apply(&chain), "E_AMENDMENT_ORDER", "2024-01-01");
    let baseline = Baseline {
        text_date: Some(date("2026-06-01")),
        ..base("base.txt", TEXT)
    };
    refuses(
        &on(&baseline, &chain[..1]),
        "E_AMENDMENT_ORDER",
        "2026-06-01",
    );
}

#[test]
fn two_changes_of_one_day_need_a_number_or_a_citation() {
    let first = step("a.txt", "2025-01-01", "10", "20");
    let second = step("b.txt", "2025-01-01", "20", "30");
    let chain = [first.clone(), second.clone()];
    refuses(&apply(&chain), "E_AMENDMENT_ORDER", "which one is first");
    let cited = [first.clone(), citing(second.clone(), &["a.txt"])];
    assert!(text_of(&apply(&cited)).contains("30 francs"));
    let counted = [numbered(1, first), numbered(2, second)];
    assert!(text_of(&apply(&counted)).contains("30 francs"));
}

#[test]
fn a_cited_amendment_must_be_there_first() {
    let first = step("a.txt", "2025-01-01", "10", "20");
    let second = step("b.txt", "2025-02-01", "20", "30");
    let missing = [citing(first.clone(), &["other.txt"])];
    refuses(&apply(&missing), "E_AMENDMENT_ORDER", "other.txt");
    let later = [citing(first.clone(), &["b.txt"]), second.clone()];
    refuses(&apply(&later), "E_AMENDMENT_ORDER", "comes after it");
    let itself = [citing(first.clone(), &["a.txt"])];
    refuses(&apply(&itself), "E_AMENDMENT_ORDER", "cites itself");
    let cycle = [
        citing(first.clone(), &["b.txt"]),
        citing(second, &["a.txt"]),
    ];
    refuses(&apply(&cycle), "E_AMENDMENT_ORDER", "cite each other");
    let the_base = [citing(first, &["base.txt"])];
    assert!(text_of(&apply(&the_base)).contains("20 francs"));
}

#[test]
fn a_citation_in_the_text_counts_when_the_caller_did_not_list_it() {
    let mut clause = fee("10", "20");
    clause[0].clause =
        "In Section 1 (as amended by Amendment #1), \"10 francs\" is replaced with \"20 francs\"."
            .into();
    let second = amendment("a2.txt", "2025-01-01", clause);
    refuses(&apply(&[second]), "E_AMENDMENT_ORDER", "Amendment No. 1");
}

#[test]
fn a_change_that_is_not_in_force_does_not_run() {
    let future = step("a.txt", "2027-01-01", "10", "20");
    refuses(&apply(&[future]), "E_AMENDMENT_ORDER", "2027-01-01");
    let delayed = Amendment {
        effective: Effective::DelayedIndefinitely,
        ..step("a.txt", "2025-01-01", "10", "20")
    };
    refuses(
        &apply(&[delayed]),
        "E_AMENDMENT_ORDER",
        "delayed indefinitely",
    );
    let mut clause = fee("10", "20");
    clause[0]
        .clause
        .push_str(" This change is delayed indefinitely.");
    refuses(
        &run(TEXT, clause),
        "E_AMENDMENT_ORDER",
        "delayed indefinitely",
    );
}

#[test]
fn a_clause_can_have_its_own_day() {
    let mut clauses = fee("10", "20");
    clauses.push(quote(
        "In Section 2, \"1 year\" is replaced with \"2 years\".",
        "Section 2",
        "1 year",
        "2 years",
    ));
    clauses[1].effective = Some(Effective::On(date("2027-06-01")));
    refuses(&run(TEXT, clauses), "E_AMENDMENT_ORDER", "2027-06-01");
}

#[test]
fn an_empty_base_text_is_a_missing_source() {
    let result = on(
        &base("empty.txt", " \n"),
        &[step("a.txt", "2025-01-01", "10", "20")],
    );
    refuses(&result, "E_SOURCE_MISSING", "empty.txt");
}

#[test]
fn an_older_requested_date_cannot_use_a_future_baseline() {
    let baseline = Baseline {
        text_date: Some(date("2027-01-01")),
        ..base("base.txt", TEXT)
    };
    refuses(&on(&baseline, &[]), "E_AMENDMENT_ORDER", "2027-01-01");
}

#[test]
fn a_delay_notice_can_wrap_across_lines() {
    let mut instructions = fee("10", "20");
    instructions[0]
        .clause
        .push_str(" This change is delayed\r\nindefinitely.");
    refuses(
        &run(TEXT, instructions),
        "E_AMENDMENT_ORDER",
        "delayed indefinitely",
    );
}

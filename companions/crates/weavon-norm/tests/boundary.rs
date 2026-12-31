use std::time::Instant;
use weavon_base::Fuel;
use weavon_current_engine::{
    Amendment, AmendmentNumber, Baseline, Date, Document, Effective, Extent, Instruction,
    Occurrences, Operation, Reference, SourceId,
};
use weavon_norm::*;

const STEPS: usize = 250_000_000;

fn fuel() -> Fuel {
    Fuel::new(512 << 20, STEPS, 96)
}

fn doc(name: &str, text: &str) -> Document {
    Document::new(SourceId::new(name).unwrap(), text.into())
}

fn room(text: &str) -> Room {
    let mut room = Room::new(
        Baseline {
            document: doc("agreement.txt", text),
            text_date: Some(Date::new("2026-01-01").unwrap()),
            applied_through: None,
        },
        Date::new("2026-11-30").unwrap(),
    );
    for name in ["x", "y", "fee", "cap", "buyer", "tax"] {
        room.variables.insert(name.into(), Type::Real);
    }
    for name in ["audit", "invoiced"] {
        room.variables.insert(name.into(), Type::Bool);
    }
    room
}

fn event(day: &str, fact: &str, value: &str) -> Event {
    Event {
        day: Date::new(day).unwrap(),
        name: format!("{fact} {value}"),
        facts: [(fact.to_string(), value.to_string())].into(),
        guards: Default::default(),
    }
}

fn amend(room: &mut Room, text: &str, instructions: Vec<Instruction>) {
    room.amendments.push(Amendment {
        document: doc("amendment.txt", text),
        number: AmendmentNumber::new(1),
        effective: Effective::On(Date::new("2026-02-01").unwrap()),
        cites: vec![],
        instructions,
    });
}

fn quote(
    clause: &str,
    within: Reference,
    find: &str,
    with: &str,
    count: Occurrences,
) -> Instruction {
    Instruction::new(
        "r1",
        clause,
        Operation::ReplaceQuotedSpan {
            within,
            extent: Extent::Whole,
            find: find.into(),
            replace: with.into(),
            occurrences: count,
        },
    )
}

fn report(room: &Room) -> Box<Report> {
    match analyze(room, &mut fuel()).expect("analysis runs") {
        NormOutcome::Complete(report) => report,
        _ => panic!("consolidation or priority graph blocked the room"),
    }
}

fn clause<'a>(report: &'a Report, id: &str) -> &'a Clause {
    report
        .inventory
        .clauses
        .iter()
        .find(|c| c.id == id)
        .unwrap()
}

fn clashes(report: &Report) -> bool {
    report
        .analysis
        .answers
        .iter()
        .any(|a| matches!(a, Answer::Clash { .. }))
}

fn clean(report: &Report) -> bool {
    report.inventory.coverage.scope() == AnalysisScope::AllClauses
        && report
            .analysis
            .answers
            .iter()
            .all(|a| matches!(a, Answer::Sat { .. }))
}

fn graph(report: &Report) -> String {
    String::from_utf8(report.analysis.graph.as_ref().unwrap().to_vec()).unwrap()
}

#[test]
fn f01_nearer_unsupported_definition_blocks_the_outer_value() {
    let r = report(&room(
        "define {Fee} = 5\n# Region\ndefine {Fee} = the amount in Schedule 2\ncl_a: x <= {Fee}\ncl_b: x >= 60",
    ));
    assert!(!clashes(&r), "{:?}", clause(&r, "cl_a").references);
}

#[test]
fn f02_a_term_is_one_value_not_a_text_splice() {
    let r = report(&room(
        "define {Rate} = 1/2\ncl_a: 2{Rate}x <= 1\ncl_b: x >= 1/2",
    ));
    assert!(!clashes(&r), "{:?}", clause(&r, "cl_a").atoms);
}

#[test]
fn f03_unread_qualifier_must_not_yield_a_certified_clash() {
    assert!(clashes(&report(&room("cl_a: x >= 60\ncl_b: x <= 50"))));
    let r = report(&room(
        "cl_a: x >= 60; unless the lender waives\ncl_b: x <= 50",
    ));
    assert!(matches!(clause(&r, "cl_a").status, Status::Partial(_)));
    assert!(
        !clashes(&r),
        "clash rests on a clause whose exception was not read"
    );
}

#[test]
fn f04_contradiction_at_an_earlier_event_is_reported() {
    let mut room = room("cl_a: if audit then x >= 60\ncl_b: if audit then x <= 50\ncl_c: y >= 0");
    room.contexts
        .insert("t".into(), vec![event("2026-12-01", "audit", "true")]);
    assert!(clashes(&report(&room)));
    room.contexts
        .get_mut("t")
        .unwrap()
        .push(event("2026-12-02", "audit", "false"));
    assert!(
        !clean(&report(&room)),
        "the clash on 2026-12-01 disappeared"
    );
}

#[test]
fn f05_amendment_prose_is_counted() {
    let mut room = room("cl_a: x <= 5");
    amend(
        &mut room,
        "The Buyer shall indemnify the Seller for all losses.",
        vec![],
    );
    let r = report(&room);
    assert!(!clean(&r), "{:?}", r.inventory.coverage);
}

#[test]
fn f06_rule_inside_a_heading_is_counted() {
    let hidden = [
        "# cl_a: x >= 60\ncl_b: x <= 50",
        "# The Buyer shall indemnify the Seller for every loss.\ncl_b: x <= 50",
        "Section 2.1-Buyer-shall-pay-50\ncl_b: x <= 50",
    ]
    .map(|text| clean(&report(&room(text))));
    assert_eq!(hidden, [false; 3]);
}

#[test]
fn f07_one_tab_does_not_abort_the_document() {
    let ok = analyze(
        &room("cl_a: see Annex 4\ncl_b: x <= 50\ncl_c: x >= 60"),
        &mut fuel(),
    );
    assert!(ok.is_ok());
    let tab = analyze(
        &room("cl_a: see Annex\t4\ncl_b: x <= 50\ncl_c: x >= 60"),
        &mut fuel(),
    );
    assert!(tab.is_ok(), "{:?}", tab.err());
}

#[test]
#[ignore = "I-COMP-01 The checker disables the whole target clause even without a conflict"]
fn f08_an_override_without_a_conflict_keeps_its_target() {
    assert!(clashes(&report(&room("cl_b: x <= 50\ncl_c: x >= 60"))));
    let r = report(&room(
        "cl_a: notwithstanding cl_b, y >= 1\ncl_b: x <= 50\ncl_c: x >= 60",
    ));
    assert!(!clean(&r), "y >= 1 removed the unrelated cap x <= 50");
}

#[test]
fn f08_boundary_the_locked_rule_names_the_clause_it_switches_off() {
    let r = report(&room(
        "cl_a: notwithstanding cl_b, y >= 1\ncl_b: x <= 50\ncl_c: x >= 60",
    ));
    assert!(clean(&r));
    let pairs: Vec<_> = r
        .defeats
        .iter()
        .map(|d| (d.clause.as_str(), d.by.as_str()))
        .collect();
    assert_eq!(pairs, [("cl_b", "cl_a")]);
    assert_eq!(r.defeats[0].checkpoint, r.evidence.checkpoints[0]);
}

#[test]
fn f09_prose_does_not_produce_reference_findings() {
    assert!(graph(&report(&room("cl_a: x <= 5 see cl_gone"))).contains("dangling_reference"));
    let g = graph(&report(&room(
        "The parties will see that notice is given.\nThe Buyer is liable notwithstanding any other provision of this agreement.",
    )));
    assert_eq!(g.matches(r#""kind":"dangling_"#).count(), 0);
}

#[test]
fn f10_unread_overriding_clause_must_not_be_ignored() {
    let r = report(&room(
        "cl_a: the lender may waive this duty overrides cl_b\ncl_b: x >= 60\ncl_c: x <= 50",
    ));
    assert!(
        !clashes(&r),
        "cl_a has precedence over cl_b and was dropped"
    );
}

#[test]
fn f11_override_of_a_heading_is_diagnosed() {
    let r = report(&room(
        "# Caps\ncl_cap: x <= 50\n# Floors\ncl_floor: x >= 60 overrides cl_doc0_line1",
    ));
    assert!(
        !clause(&r, "cl_floor").diagnostics.is_empty(),
        "clash={}",
        clashes(&r)
    );
}

#[test]
#[ignore = "I-COMP-01 A disabled clause can still override another clause in the same pass"]
fn f12_a_defeated_override_has_no_effect() {
    let tail = "cl_c: x <= 50\ncl_d: x >= 60";
    assert!(clashes(&report(&room(tail))));
    let r = report(&room(&format!(
        "cl_a: P(Buyer, pay, [1,5]) overrides cl_b\ncl_b: x >= 1 overrides cl_c\n{tail}"
    )));
    assert!(
        clashes(&r),
        "cl_b is defeated by cl_a but still removes cl_c"
    );
}

#[test]
fn f12_boundary_the_locked_rule_applies_overrides_in_one_pass() {
    let r = report(&room(
        "cl_a: P(Buyer, pay, [1,5]) overrides cl_b\ncl_b: x >= 1 overrides cl_c\ncl_c: x <= 50\ncl_d: x >= 60",
    ));
    assert!(clean(&r));
    let pairs: Vec<_> = r
        .defeats
        .iter()
        .map(|d| (d.clause.as_str(), d.by.as_str()))
        .collect();
    assert_eq!(pairs, [("cl_b", "cl_a"), ("cl_c", "cl_b")]);
}

#[test]
fn f13_a_heading_does_not_change_sibling_scope() {
    let rules = "1. [cl_def] define {fee} = 5\n2. [cl_other] x <= {fee}";
    let plain = report(&room(rules));
    let headed = report(&room(&format!("# Fees\n{rules}")));
    let target = |r: &Report| clause(r, "cl_other").references[0].target;
    assert_eq!(target(&plain), Err("out_of_scope"));
    assert_eq!(target(&headed), target(&plain));
}

#[test]
fn f14_section_ref_bytes_index_the_named_artifact() {
    let mut room =
        room("1. [cl_a] buyer >= 60\n2. [cl_b] tax >= 5\n3. [cl_c] buyer + tax <= 100\n");
    let text = "In Section 2, \"tax >= 5\" is replaced with \"tax >= 50\".";
    let within = Reference::parse("Section 2").unwrap();
    amend(
        &mut room,
        text,
        vec![quote(
            text,
            within,
            "tax >= 5",
            "tax >= 50",
            Occurrences::One,
        )],
    );
    let r = report(&room);
    let g = graph(&r);
    let row = &g[g.find(r#""section_ref":"3 @"#).unwrap() + 18..];
    let (from, rest) = row.split_once("..").unwrap();
    let to = rest.split_once('"').unwrap().0;
    let base = &r.inventory.sources[0];
    assert!(g.contains(&format!(
        r#""artifact_id":"{}","clause_id":"cl_c""#,
        base.id
    )));
    let cited = base.text.get(from.parse().unwrap()..to.parse().unwrap());
    assert_eq!(cited, r.inventory.text(&clause(&r, "cl_c").anchor));
}

#[test]
fn f15_replay_rejects_an_altered_report() {
    let room = room("cl_a: x <= 100\ncl_b: x >= 0");
    let mut r = report(&room);
    r.replay(&mut fuel()).unwrap();
    let (from, to) = (
        r#""rhs":{"den":"1","num":"100"}"#,
        r#""rhs":{"den":"1","num":"999"}"#,
    );
    assert!(r.evidence.graph.contains(from));
    r.evidence.graph = r.evidence.graph.replace(from, to);
    let bytes = graph(&r).replace(from, to);
    r.analysis
        .graph
        .as_mut()
        .unwrap()
        .copy_from_slice(bytes.as_bytes());
    let altered_graph = r.replay(&mut fuel()).is_err();
    let mut r = report(&room);
    r.inventory.document = doc("agreement.txt", "cl_a: x <= 999\ncl_b: x >= 0");
    r.inventory.clauses.pop();
    let altered_inventory = r.replay(&mut fuel()).is_err();
    assert_eq!((altered_graph, altered_inventory), (true, true));
}

#[test]
fn f16_clauses_with_no_checked_content_are_not_formalized() {
    let full = [
        "define {Price} = tbd\ndefine {Term} = whatever",
        "cl_a: see cl_b\ncl_b: see cl_a",
    ]
    .map(|text| clean(&report(&room(text))));
    assert_eq!(full, [false; 2]);
}

#[test]
fn f17_equivalent_actor_spellings_are_one_actor() {
    let duty = |a: &str, b: &str| {
        clashes(&report(&room(&format!(
            "cl_a: O({a}, pay, [1, 5])\ncl_b: F({b}, pay, [1, 5])"
        ))))
    };
    assert!(duty("Caf\u{e9}", "Caf\u{e9}"));
    assert!(duty("Caf\u{e9}", "Cafe\u{301}"));
}

#[test]
fn f18_a_definition_is_not_an_undefined_use_of_itself() {
    let r = report(&room("cl_def: define {Buyer} = Acme Corp"));
    assert!(
        !graph(&r).contains(r#""kind":"undefined_term""#),
        "{:?}",
        clause(&r, "cl_def").references
    );
}

#[test]
fn f19_an_untouched_clause_has_no_edits() {
    let mut room = room("1. [cl_a] fee <= 5\n2. [cl_b] cap <= 7\n3. [cl_c] fee <= 5");
    let text = "In the agreement, each \"fee <= 5\" becomes \"fee <= 6\".";
    amend(
        &mut room,
        text,
        vec![quote(
            text,
            Reference::Document,
            "fee <= 5",
            "fee <= 6",
            Occurrences::Each,
        )],
    );
    let r = report(&room);
    assert_eq!(clause(&r, "cl_a").anchor.edits, [0]);
    assert_eq!(clause(&r, "cl_b").anchor.edits, [0usize; 0]);
}

#[test]
fn f20_time_per_step_does_not_grow_with_the_input() {
    let rate = |kib: usize| {
        let mut room = room(&"x ".repeat(kib * 512));
        let text = "In the agreement, each \"x\" becomes \"yy\".";
        amend(
            &mut room,
            text,
            vec![quote(
                text,
                Reference::Document,
                "x",
                "yy",
                Occurrences::Each,
            )],
        );
        let mut f = fuel();
        let start = Instant::now();
        assert!(matches!(
            inspect(&room, &mut f),
            Ok(NormOutcome::Complete(_))
        ));
        start.elapsed().as_nanos() as f64 / (STEPS - f.steps_left()) as f64
    };
    let (small, large) = (rate(32), rate(256));
    assert!(
        large < small * 3.0,
        "{small:.1} ns per step at 32 KiB, {large:.1} at 256 KiB"
    );
}

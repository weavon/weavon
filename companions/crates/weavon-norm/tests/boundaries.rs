#[path = "../examples/support/basic.rs"]
mod support;
use support::*;
use weavon_current_engine::{
    Amendment, AmendmentNumber, Effective, Extent, Instruction, Occurrences, Operation, Reference,
    Removal,
};
use weavon_norm::*;

fn numbers(text: &str) -> Room {
    let mut r = room(
        text,
        &[("x", Type::Real), ("y", Type::Real), ("on", Type::Bool)],
    );
    r.baseline.text_date = None;
    r
}

fn check(text: &str) -> Box<Report> {
    let report = run(&numbers(text), &mut fuel());
    report.replay(&mut fuel()).unwrap();
    report
}

fn clause<'a>(report: &'a Report, id: &str) -> &'a Clause {
    let mut clauses = report.inventory.clauses.iter();
    clauses.find(|c| c.id == id).unwrap()
}

fn clashes(report: &Report) -> usize {
    let answers = report.analysis.answers.iter();
    answers
        .filter(|answer| matches!(answer, Answer::Clash { .. }))
        .count()
}

fn graph(report: &Report) -> &str {
    std::str::from_utf8(report.analysis.graph.as_deref().unwrap()).unwrap()
}

fn change(text: &str, instructions: Vec<Instruction>) -> Amendment {
    Amendment {
        document: document("change.txt", text),
        number: AmendmentNumber::new(1),
        effective: Effective::On(date("2026-11-01")),
        cites: vec![],
        instructions,
    }
}

fn swap(
    clause: &str,
    within: &str,
    find: &str,
    with: &str,
    occurrences: Occurrences,
) -> Instruction {
    let within = match within {
        "" => Reference::Document,
        place => Reference::parse(place).unwrap(),
    };
    Instruction::new(
        clause,
        clause,
        Operation::ReplaceQuotedSpan {
            within,
            extent: Extent::Whole,
            find: find.into(),
            replace: with.into(),
            occurrences,
        },
    )
}

#[test]
fn a_nearer_definition_blocks_the_outer_value_in_each_form() {
    for nearer in [
        "define {Fee} = the amount in Schedule 2",
        "define {Fee}",
        "Define  {fee} = 7 plus tax",
        "In this Region, define {FEE} as the listed amount.",
        "cl_def: define {Fee} = 6 and define {Rate} = 7",
        "x >= 0; define {Fee} = 6",
        "{Fee} means the amount in Schedule 2.",
        "In this Region {fee} shall mean 6.",
    ] {
        let report = check(&format!(
            "define {{Fee}} = 5\n# Region\n{nearer}\ncl_a: x <= {{Fee}}\ncl_b: x >= 60"
        ));
        let a = clause(&report, "cl_a");
        assert!(a.references[0].target.is_err(), "{nearer}");
        assert!(matches!(a.status, Status::Outside(_)), "{nearer}");
        assert_eq!(clashes(&report), 0, "{nearer}");
        assert!(!graph(&report).contains(r#""kind":"undefined_term""#));
        assert!(graph(&report).contains(r#""canonical_term":"#));
    }
    let mut r = numbers("define {Fee} = 5\ncl_b: x >= 60");
    r.exhibits.push(document(
        "exhibit.txt",
        "define {Fee} = to be agreed\ncl_a: x <= {Fee}",
    ));
    assert_eq!(clashes(&run(&r, &mut fuel())), 0);
}

#[test]
fn a_term_is_a_whole_operand() {
    let terms = "define {A} = x\ndefine {B} = y\ndefine {Half} = 1/2\ndefine {Cap} = 50\n";
    for rule in [
        "{A}{B} <= 5",
        "x <= {Cap}0",
        "x <= 1{Cap}",
        "x <= {Cap}/2",
        "x <= -{Cap}",
        "x <= {Cap}{Cap}",
        "2{Half}x <= 1",
        "{Half}x <= 1",
        "x{Half} <= 1",
        "2{A} <= 5",
        "{A}2 <= 5",
        "{A}_y <= 5",
        "{{Cap}} >= x",
        "O({A} Corp, pay, [1, 5])",
        "O(Buyer, pay{B}, [1, 5])",
        "O(Buyer, pay, [1, {Cap}0])",
    ] {
        let report = check(&format!("{terms}cl_a: {rule}"));
        let a = clause(&report, "cl_a");
        assert!(a.atoms.is_empty(), "{rule} {:?}", a.atoms);
        assert!(!a.diagnostics.is_empty(), "{rule}");
    }
    for (rule, same) in [
        ("{Half} {A} <= {Cap}", "1/2 x <= 50"),
        ("{Half}*{A} + 2 {B} <= {Cap}", "1/2*x + 2 y <= 50"),
        ("-{A} >= {B}", "-x >= y"),
        ("O(Buyer, pay, [{Cap}, 60])", "O(Buyer, pay, [50, 60])"),
    ] {
        let report = check(&format!("{terms}cl_a: {rule}\ncl_b: {same}"));
        let (a, b) = (clause(&report, "cl_a"), clause(&report, "cl_b"));
        assert_eq!(a.status, Status::Formalized, "{rule}");
        assert_eq!(a.atoms, b.atoms, "{rule}");
    }
}

#[test]
fn a_clash_that_needs_unread_text_is_conditional_and_quotes_it() {
    for (text, core, unread) in [
        (
            "cl_a: x >= 60; unless the lender waives\ncl_b: x <= 50",
            ["cl_a", "cl_b"],
            ("cl_a", "unless the lender waives"),
        ),
        (
            "define {Fee} = 60\ncl_a: x >= {Fee}; unless {Fee} is waived\ncl_b: x <= 50",
            ["cl_a", "cl_b"],
            ("cl_a", "unless {Fee} is waived"),
        ),
        (
            "cl_w: the lender may waive this duty overrides cl_a\ncl_a: x >= 60\ncl_b: x <= 50",
            ["cl_a", "cl_b"],
            (
                "cl_w",
                "cl_w: the lender may waive this duty overrides cl_a",
            ),
        ),
        (
            "cl_w: Before closing, cl_a and cl_z do not apply.\ncl_a: x >= 60\ncl_b: x <= 50",
            ["cl_a", "cl_b"],
            ("cl_w", "cl_w: Before closing, cl_a and cl_z do not apply."),
        ),
        (
            "cl_w: Nothing under cl_doc0_line2 applies.\n# Floors\ncl_a: x >= 60\n# Caps\ncl_b: x <= 50",
            ["cl_a", "cl_b"],
            ("cl_w", "cl_w: Nothing under cl_doc0_line2 applies."),
        ),
    ] {
        let report = check(text);
        assert_eq!(clashes(&report), 0, "{text}");
        let [
            Conditional::Clash {
                checkpoint,
                clauses,
                unread: quoted,
            },
        ] = &report.conditional[..]
        else {
            panic!("{text} {:?}", report.conditional)
        };
        assert_eq!(checkpoint.id, "default");
        assert_eq!(*clauses, core);
        assert_eq!(*quoted, [(unread.0.to_owned(), unread.1.to_owned())]);
        assert!(!graph(&report).contains("norm_clash"));
    }
    let sure = check("cl_a: x >= 60; unless waived\ncl_b: x >= 60\ncl_c: x <= 50");
    assert_eq!(clashes(&sure), 1);
}

#[test]
fn unread_text_that_names_a_place_by_number_makes_its_rules_uncertain() {
    let rules = "2. [cl_b] x >= 60\n3. [cl_c] x <= 50";
    let sections = "Section 4\ncl_b: x >= 60\nSection 5\ncl_c: x <= 50";
    let articles = "Article IV\ncl_b: x >= 60\nArticle V\ncl_c: x <= 50";
    let titles = "# 4.2 Floors\ncl_b: x >= 60\n# 4.3 Caps\ncl_c: x <= 50";
    let parts = "1. Limits.\n(a) Floors.\ncl_b: x >= 60\n(b) Caps.\ncl_c: x <= 50";
    let case = |rules: &str, line: &str| {
        let report = check(&format!("{rules}\n{line}"));
        (clashes(&report), report.conditional.len())
    };
    for (rules, line) in [
        (rules, "9. Section 2 does not apply to small orders."),
        (rules, "9. This is subject to Sections 7, 8 and 3."),
        (rules, "9. Nothing in \u{a7}2 applies."),
        (rules, "9. The lender may waive \u{a7}\u{a7} 7 or 2(a)(1)."),
        (rules, "9. Sections 1 through 5 are suspended."),
        (rules, "9. Sections 1\u{2013}2 are suspended."),
        (rules, "9. Sections 1-2 are suspended."),
        (rules, "9. The waiver (see section 2's proviso) applies."),
        (rules, "9. y <= 1; subject to SECTION 3."),
        (sections, "The board may waive Section 4."),
        (articles, "Article V yields to the bylaws."),
        (articles, "Articles III to VI are suspended."),
        (titles, "Section 4 yields to the bylaws."),
        (titles, "Section 4.3 yields to the bylaws."),
        (parts, "2. Paragraph (a) is optional."),
        (parts, "2. Paragraphs (a) through (c) are optional."),
        (parts, "2. Section 1(b) is optional."),
        (parts, "2. Subparagraphs (1)(i) to (iii) are optional."),
    ] {
        assert_eq!(case(rules, line), (0, 1), "{rules} {line}");
    }
    for (rules, line) in [
        (rules, "9. Section 7 does not apply to small orders."),
        (rules, "9. Section 20 and Section 2.1 do not apply."),
        (rules, "9. The buyer has 2 or 3 days."),
        (rules, "9. Section 8 gives the buyer 2 days."),
        (titles, "Section 4.1 yields to the bylaws."),
        (parts, "2. Paragraph (c) is optional."),
    ] {
        assert_eq!(case(rules, line), (1, 0), "{rules} {line}");
    }
    let clause = "In Section 3, \"55\" becomes \"50\".";
    let edit = swap(clause, "Section 3", "55", "50", Occurrences::One);
    let mut r = numbers("2. [cl_b] x >= 60\n3. [cl_c] x <= 55");
    let text = format!("{clause}\nSection 2 applies only to large orders.");
    r.amendments = vec![change(&text, vec![edit])];
    let report = run(&r, &mut fuel());
    assert_eq!((clashes(&report), report.conditional.len()), (0, 1));
}

#[test]
fn unread_text_reaches_the_clauses_that_depend_on_it() {
    let report = check(
        "cl_w: this may be waived overrides cl_a\ncl_a: y >= 1 overrides cl_b\ncl_b: x >= 60\ncl_c: x <= 50",
    );
    for id in ["cl_a", "cl_b"] {
        let expected = [Diagnostic::Uncertain("cl_w".into())];
        assert_eq!(clause(&report, id).diagnostics, expected);
    }
    assert!(clause(&report, "cl_c").diagnostics.is_empty());
    let report = check(
        "cl_f: define {Floor} = 60\ncl_w: The value in cl_f may change.\ncl_a: x >= {Floor}\ncl_b: x <= 50",
    );
    assert_eq!(clashes(&report), 0);
    assert_eq!(report.conditional.len(), 1);
}

#[test]
fn each_event_is_a_checkpoint_of_its_trace() {
    let mut r = numbers(
        "cl_a: if on then O(Buyer, pay, [2026-12-01, 2026-12-30])\ncl_b: F(Buyer, pay, [2026-12-01, 2026-12-30])",
    );
    let on = |value, guards: &[&str]| event("step", &[("on", value)], guards);
    let trace = |r: &mut Room, events: &[Event]| {
        r.contexts.insert("trace".into(), events.to_vec());
        run(r, &mut fuel())
    };
    let report = trace(
        &mut r,
        &[on("false", &[]), on("true", &[]), on("false", &[])],
    );
    let places = report.evidence.checkpoints.iter();
    let places: Vec<_> = places.map(|c| (c.id.as_str(), c.event)).collect();
    assert_eq!(places, [("trace", 2), ("trace:1", 1)]);
    assert!(matches!(
        *report.analysis.answers,
        [Answer::Sat { .. }, Answer::Clash { .. }]
    ));
    report.replay(&mut fuel()).unwrap();
    let late = trace(&mut r, &[on("true", &[]), on("false", &["on"])]);
    assert!(matches!(
        *late.analysis.answers,
        [Answer::Unreachable { .. }, Answer::Clash { .. }]
    ));
    let never = trace(
        &mut r,
        &[on("false", &["on"]), on("true", &[]), on("false", &[])],
    );
    assert!(matches!(
        *never.analysis.answers,
        [Answer::Unreachable { .. }]
    ));
    r.contexts.insert("trace:1".into(), vec![on("false", &[])]);
    let taken = trace(
        &mut r,
        &[on("false", &[]), on("true", &[]), on("false", &[])],
    );
    let ids = taken.evidence.checkpoints.iter().map(|c| c.id.as_str());
    assert!(ids.eq(["event:0", "trace", "trace:1"]));
}

#[test]
fn an_event_that_changes_a_value_is_checked_again() {
    let mut r = numbers("cl_a: x <= 50\ncl_b: x >= y");
    let set = |value| event("price", &[("y", value)], &[]);
    r.contexts
        .insert("t".into(), vec![set("60"), set("60"), set("40")]);
    let report = run(&r, &mut fuel());
    let events: Vec<_> = report
        .evidence
        .checkpoints
        .iter()
        .map(|c| c.event)
        .collect();
    assert_eq!(events, [2, 0]);
    let answers = &*report.analysis.answers;
    assert!(matches!(answers[0], Answer::Sat { .. }));
    assert!(!matches!(answers[1], Answer::Sat { .. }));
}

#[test]
fn an_amendment_line_is_structural_only_when_its_instruction_covers_it() {
    let cap = "In Section 1, \"x <= 5\" is replaced with \"x <= 6\"";
    let one = || {
        vec![swap(
            &format!("{cap}."),
            "Section 1",
            "x <= 5",
            "x <= 6",
            Occurrences::One,
        )]
    };
    let whole = |text: String| {
        vec![swap(
            &text,
            "Section 1",
            "x <= 5",
            "x <= 6",
            Occurrences::One,
        )]
    };
    let extra = "The Buyer shall indemnify the Seller.";
    for (text, instructions, counted) in [
        (format!("{cap}."), one(), 0),
        (format!("# First Amendment\n  {cap}.\n\n"), one(), 0),
        (cap.replace("is replaced", "is\n replaced") + ".", one(), 0),
        (format!("{cap}.\n{extra}"), one(), 1),
        (format!("{cap}. {extra}"), one(), 1),
        (
            format!("{cap}. {extra}"),
            whole(format!("{cap}. {extra}")),
            1,
        ),
        (
            format!("{cap}, and the Buyer pays 9."),
            whole(format!("{cap}, and the Buyer pays 9.")),
            1,
        ),
        (
            format!("{cap}, and Section 2 is deleted."),
            whole(format!("{cap}, and Section 2 is deleted.")),
            1,
        ),
        (extra.into(), vec![], 1),
        ("cl_a: y <= 9".into(), vec![], 1),
    ] {
        let mut r = numbers("1. [cl_a] x <= 5\n2. [cl_b] y <= 5");
        r.amendments.push(change(&text, instructions));
        let report = run(&r, &mut fuel());
        report.replay(&mut fuel()).unwrap();
        let coverage = report.inventory.coverage;
        assert_eq!(coverage.out_of_fragment, counted, "{text}");
        assert_eq!(coverage.total, counted + 2, "{text}");
        let unread = report.inventory.clauses.iter();
        let unread = unread.filter(|c| c.diagnostics.contains(&Diagnostic::Uninstructed));
        assert_eq!(unread.count(), counted, "{text}");
    }
}

#[test]
fn an_unread_amendment_line_makes_what_it_names_uncertain() {
    for line in [
        "cl_a does not apply before closing.",
        "define {Floor} = 10 for each later period",
    ] {
        let mut r = numbers("define {Floor} = 60\ncl_a: x >= {Floor}\ncl_b: x <= 50");
        assert_eq!(clashes(&run(&r, &mut fuel())), 1);
        r.amendments.push(change(line, vec![]));
        let report = run(&r, &mut fuel());
        assert_eq!(
            (clashes(&report), report.conditional.len()),
            (0, 1),
            "{line}"
        );
    }
}

#[test]
fn headings_are_titles_or_counted() {
    for title in [
        "# Payment Terms",
        "# payment limits",
        "## 1.2 Fees and Costs",
        "# Article IV. Payment of Fees",
        "# Appendix A\u{2014}Rules for Use",
        "# PART 39\u{2014}AIRWORTHINESS DIRECTIVES",
        "# \u{a7} 474.2 Definitions.",
        "# (b) Effective Date",
        "# A",
        "Article XIV",
        "Section 2.1",
        "Exhibit D-1",
        "\u{a7} 107.12a",
    ] {
        let report = check(title);
        assert_eq!(report.inventory.coverage.total, 0, "{title}");
    }
    for rule in [
        "# cl_a: x >= 60",
        "# [cl_a] x >= 60",
        "# x >= 60",
        "# define {Fee} = 9",
        "# The Buyer shall indemnify the Seller for every loss.",
        "# Buyer Shall Pay",
        "# Buyer pays the seller",
        "# Buyer Indemnifies Seller For Every Loss",
        "# Net 30 Days",
        "# Purchase Price.",
        "# \u{a7} 2 The buyer pays.",
        "# (b) Buyer must pay",
        "# \u{4e70}\u{65b9}\u{5e94}\u{4ed8}\u{6b3e}",
        "# Section 2.1-Buyer-shall-pay-50",
        "Section 2.1-Buyer-shall-pay-50",
        "Exhibit see-below",
    ] {
        let report = check(rule);
        assert_eq!(report.inventory.coverage.total, 1, "{rule}");
    }
    assert_eq!(clashes(&check("# cl_a: x >= 60\ncl_b: x <= 50")), 1);
    let scoped = check("# define {Fee} = 9\ncl_a: x <= {Fee}\n# Other\ncl_b: x <= {Fee}");
    assert_eq!(clause(&scoped, "cl_a").references[0].target, Ok(0));
    assert!(clause(&scoped, "cl_b").references[0].target.is_err());
}

#[test]
fn control_characters_stay_inside_their_clause() {
    for link in [
        "see Annex\t4",
        "see cl_\tb",
        "x <= 9 see cl_b\u{85}",
        "x <= 9 see cl_b\u{85}c",
        "x <= 9 overrides \u{1b}cl_b",
        "x <= 9 notwithstanding any\trule",
        "notwithstanding cl_\u{b}b, x <= 9",
        "notwithstanding any\u{2028}rule, x <= 9",
        "O(Buy\ter, pay, [1, 5])",
        "define {Fe\te} = 5",
        "x <= {Fe\te}",
    ] {
        let report = check(&format!("cl_a: {link}\ncl_b: x <= 50\ncl_c: x >= 60"));
        assert_eq!(clashes(&report) + report.conditional.len(), 1, "{link:?}");
    }
    let tab = check("cl_a: see Annex\t4");
    assert_eq!(
        clause(&tab, "cl_a").diagnostics,
        [Diagnostic::UnreadLink("Annex\t4".into())]
    );
}

#[test]
fn a_link_needs_the_form_of_a_clause_id() {
    for prose in [
        "The parties will see that notice is given.",
        "The Buyer is liable notwithstanding any other provision of this agreement.",
        "Notwithstanding the above, see Annex 4.",
        "This section overrides local rules.",
        "see \u{a7} 107.1170",
    ] {
        let report = check(prose);
        assert!(!graph(&report).contains("dangling_"), "{prose}");
        assert!(
            report.inventory.clauses[0].diagnostics.is_empty(),
            "{prose}"
        );
    }
    let report =
        check("cl_a: x <= 5 see cl_gone\ncl_b: x <= 5 overrides cl_gone\ncl_c: see cl_a, cl_b");
    assert!(graph(&report).contains("dangling_reference"));
    assert!(graph(&report).contains("dangling_override"));
    let expected = [Diagnostic::UnreadLink("cl_a, cl_b".into())];
    assert_eq!(clause(&report, "cl_c").diagnostics, expected);
}

#[test]
fn an_override_of_a_heading_is_reported_on_the_wire() {
    let report =
        check("# Caps\ncl_cap: x <= 50\n# Floors\ncl_floor: x >= 60 overrides cl_doc0_line1");
    let floor = clause(&report, "cl_floor");
    let expected = [Diagnostic::HeadingOverride("cl_doc0_line1".into())];
    assert_eq!(floor.diagnostics, expected);
    assert!(floor.atoms.is_empty());
    assert!(graph(&report).contains(r#""kind":"dangling_override""#));
    assert_eq!(clashes(&report), 0);
}

#[test]
fn numbered_sections_scope_their_terms_under_any_heading() {
    let rules = "1. [cl_def] define {fee} = 5\n2. [cl_other] x <= {fee}";
    for lead in ["", "# Fees\n", "# Fees\n## Amounts\n", "Article I\n"] {
        let report = check(&format!("{lead}{rules}"));
        let target = clause(&report, "cl_other").references[0].target;
        assert_eq!(target, Err("out_of_scope"), "{lead:?}");
    }
    let shared = check("# Fees\ndefine {fee} = 5\n1. [cl_a] x <= {fee}\n2. [cl_b] y <= {fee}");
    for id in ["cl_a", "cl_b"] {
        assert_eq!(clause(&shared, id).references[0].target, Ok(1));
    }
}

#[test]
fn replay_rejects_each_altered_part_of_a_report() {
    type Alter = (&'static str, fn(&mut Report));
    let alterations: [Alter; 13] = [
        ("graph id", |r| r.evidence.graph_id.push('0')),
        ("policy", |r| r.evidence.policy.push(' ')),
        ("generation", |r| r.evidence.generation += 1),
        ("checkpoint", |r| r.evidence.checkpoints[0].event += 1),
        ("status", |r| {
            r.inventory.clauses[0].status = Status::Structural
        }),
        ("diagnostic", |r| r.inventory.clauses[3].diagnostics.clear()),
        ("bytes", |r| r.inventory.clauses[0].anchor.bytes.start += 1),
        ("coverage", |r| r.inventory.coverage.formalized += 1),
        ("digest", |r| {
            r.inventory.consolidated_digest = r.inventory.clauses[0].anchor.digest
        }),
        ("document", |r| {
            r.inventory.document = document("agreement.txt", "cl_a: x <= 9")
        }),
        ("defeat", |r| r.defeats.clear()),
        ("condition", |r| r.conditional.clear()),
        ("instance", |r| r.instance = check("cl_a: x <= 9").instance),
    ];
    for (name, alter) in alterations {
        let mut report = check(
            "cl_a: x >= 60 overrides cl_z\ncl_b: x <= 50; unless waived\ncl_z: x <= 1\ncl_w: y >= 1 overrides cl_gone",
        );
        assert_eq!((report.defeats.len(), report.conditional.len()), (1, 1));
        alter(&mut report);
        assert_eq!(report.replay(&mut fuel()), Err(Error::Provenance), "{name}");
    }
}

#[test]
fn only_clauses_with_content_are_formalized() {
    for text in [
        "define {Price} = tbd",
        "cl_a: see cl_b\ncl_b: x >= 1",
        "cl_a:",
        ";",
        "notwithstanding cl_doc0_line2,\nx >= 1",
        "cl_a: overrides cl_b\ncl_b: x >= 1",
    ] {
        let status = check(text).inventory.clauses[0].status;
        assert!(matches!(status, Status::Outside(_)), "{text} {status:?}");
    }
    for text in [
        "define {P} = x",
        "define {P} = 1/2",
        "define {P} = 2026-01-01",
        "define {P} = true",
    ] {
        assert_eq!(check(text).inventory.coverage.formalized, 1, "{text}");
    }
}

#[test]
fn an_actor_has_one_name_in_each_unicode_spelling() {
    for (a, b, same) in [
        ("Caf\u{e9}", "Cafe\u{301}", true),
        ("A\u{323}\u{307}", "A\u{307}\u{323}", true),
        ("\u{1112}\u{1161}\u{11ab}", "\u{d55c}", true),
        ("Buyer", "buyer", false),
    ] {
        let report = check(&format!("O({a}, pay, [1, 5])\nF({b}, pay, [1, 5])"));
        assert_eq!(clashes(&report), usize::from(same), "{a} {b}");
    }
}

#[test]
fn empty_parts_day_numbers_and_shared_names_are_explicit() {
    for text in ["x <= 50;", "x <= 50 ; ;", "O(Buyer, pay, [1, 30]);"] {
        assert_eq!(check(text).inventory.coverage.formalized, 1, "{text}");
    }
    let mixed =
        check("cl_a: O(Buyer, pay, [1, 30])\ncl_b: F(Buyer, pay, [2020-01-01, 2020-01-30])");
    assert_eq!(clause(&mixed, "cl_a").diagnostics, [Diagnostic::DayNumber]);
    assert!(clause(&mixed, "cl_a").atoms.is_empty());
    let ends = check("cl_a: O(Buyer, pay, [2026-01-01, 30])");
    assert!(matches!(clause(&ends, "cl_a").status, Status::Outside(_)));
    let mut r = room("cl_a: phase = open", &[("open", Type::Bool)]);
    let values = ["open".to_owned(), "closed".to_owned()].into();
    let phase = Type::Enum {
        domain: None,
        values,
    };
    r.variables.insert("phase".into(), phase);
    let shared = run(&r, &mut fuel());
    let expected = [Diagnostic::AmbiguousName("open".into())];
    assert_eq!(clause(&shared, "cl_a").diagnostics, expected);
}

#[test]
fn a_generated_id_steps_aside_for_an_explicit_one() {
    let report = check("cl_doc0_line2: x <= 1\nx <= 2\ncl_doc0_line2_1: x <= 3");
    let ids: Vec<_> = report
        .inventory
        .clauses
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(ids, ["cl_doc0_line2", "cl_doc0_line2_2", "cl_doc0_line2_1"]);
    let twice = numbers("cl_a: x <= 1\ncl_a: x <= 2");
    let expected = Error::DuplicateClause("cl_a".into());
    assert_eq!(analyze(&twice, &mut fuel()).err(), Some(expected));
}

fn edits(report: &Report) -> Vec<(&str, Vec<usize>, &str)> {
    let base = &report.inventory.sources[0].text;
    let clauses = report.inventory.clauses.iter();
    clauses
        .filter(|c| c.anchor.source == 0)
        .map(|c| {
            let origin = &base[c.anchor.origin.clone()];
            (c.id.as_str(), c.anchor.edits.clone(), origin)
        })
        .collect()
}

#[test]
fn each_line_keeps_its_own_origin_and_edits() {
    let base =
        "[cl_a] x <= 5\n[cl_b] y <= 7\n[cl_c] x <= 5; x <= 5\n\n[cl_d] y <= 55\n[cl_e] x <= 5";
    let clause = "Each \"x <= 5\" becomes \"x <= 6\nand y >= 1\".";
    let split = swap(
        clause,
        "",
        "x <= 5",
        "x <= 6\nand y >= 1",
        Occurrences::Each,
    );
    let mut r = numbers(base);
    r.amendments.push(change(clause, vec![split]));
    let report = run(&r, &mut fuel());
    let found: Vec<_> = edits(&report).into_iter().map(|(_, e, o)| (e, o)).collect();
    let line = |text| (vec![0], text);
    assert_eq!(
        found,
        [
            line("[cl_a] x <= 5"),
            line("[cl_a] x <= 5"),
            (vec![], "[cl_b] y <= 7"),
            line("[cl_c] x <= 5; x <= 5"),
            line("[cl_c] x <= 5; x <= 5"),
            line("[cl_c] x <= 5; x <= 5"),
            (vec![], "[cl_d] y <= 55"),
            line("[cl_e] x <= 5"),
            line("[cl_e] x <= 5"),
        ]
    );
    report.replay(&mut fuel()).unwrap();
}

#[test]
fn a_shortened_or_added_line_is_marked() {
    let trim = "In Section 1, \"5 late\" is replaced with \"5\".";
    let add = "Section 3 is added.\n3. [cl_c] y >= 1";
    let base = "1. [cl_a] x <= 5 late\n2. [cl_b] y <= 5";
    let mut r = numbers(base);
    r.amendments.push(change(
        &format!("{trim}\n{add}"),
        vec![
            swap(trim, "Section 1", "5 late", "5", Occurrences::One),
            Instruction::new(
                "add",
                add.lines().next().unwrap(),
                Operation::AddParagraph {
                    target: Reference::parse("Section 3").unwrap(),
                    content: "3. [cl_c] y >= 1".into(),
                },
            ),
        ],
    ));
    let report = run(&r, &mut fuel());
    let expected = [
        ("cl_a", vec![0], "1. [cl_a] x <= 5 late"),
        ("cl_b", vec![], "2. [cl_b] y <= 5"),
        ("cl_c", vec![1], ""),
    ];
    assert_eq!(edits(&report), expected);
    assert_eq!(report.inventory.coverage.total, 3);
    let place = &report.inventory.clauses[2].anchor.origin;
    assert_eq!(*place, base.len()..base.len());
    assert!(graph(&report).contains("@38..38 as amended"));
}

#[test]
fn an_edit_that_needs_the_earlier_paragraph_levels_still_runs() {
    let base = "1. Term. Start.\n(h) w0 fee.\n(x) w1 fee.\n(a) w2 fee.\n(2) w3 fee.\n2. End. Stop.";
    let remove = "Section 1(h) is deleted.";
    let quote = "In Section 1(x), \"w1 fee\" becomes \"cost\".";
    let close = "In Section 2, \"Stop\" becomes \"Close\".";
    let mut r = numbers(base);
    r.amendments.push(change(
        &format!("{remove}\n{quote}\n{close}"),
        vec![
            Instruction::new(
                "remove",
                remove,
                Operation::RemoveParagraph {
                    target: Reference::parse("Section 1(h)").unwrap(),
                    removal: Removal::Delete,
                },
            ),
            swap(quote, "Section 1(x)", "w1 fee", "cost", Occurrences::One),
            swap(close, "Section 2", "Stop", "Close", Occurrences::One),
        ],
    ));
    let report = run(&r, &mut fuel());
    let marks: Vec<_> = edits(&report).into_iter().map(|(_, e, _)| e).collect();
    let expected: [&[usize]; 5] = [&[], &[1], &[], &[], &[2]];
    assert_eq!(marks, expected);
}

#[test]
fn random_replacements_mark_exactly_the_lines_they_change() {
    let mut seed = 0x9e37_79b9_u32;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    let mut applied = 0;
    for _ in 0..600 {
        let words = ["fee", "cap", "fee cap", "coffee", "5 fee", "x"];
        let lines: Vec<_> = (0..2 + next(6))
            .map(|i| {
                let gap = ["", "\n", " \r\n"][next(3)];
                let words: Vec<_> = (0..1 + next(4)).map(|_| words[next(6)]).collect();
                format!("[cl_{i}] {}{gap}", words.join(" "))
            })
            .collect();
        let with = ["fee fee", "", "due\nfee", "a\n\nb\nc", "cap"][next(5)];
        let clause = format!("Each \"fee\" becomes \"{with}\".");
        let mut r = numbers(&lines.join("\n"));
        let each = swap(&clause, "", "fee", with, Occurrences::Each);
        r.amendments.push(change(&clause, vec![each]));
        let inventory = match inspect(&r, &mut fuel()).unwrap() {
            NormOutcome::Complete(inventory) => inventory,
            _ => continue,
        };
        applied += 1;
        for c in inventory.clauses.iter().filter(|c| c.anchor.source == 0) {
            let origin = &inventory.sources[0].text[c.anchor.origin.clone()];
            let whole = origin.split_whitespace().any(|word| word == "fee");
            assert_eq!(
                !c.anchor.edits.is_empty(),
                whole,
                "{lines:?} {with:?} {c:?}"
            );
            assert!(lines.iter().any(|line| line.trim() == origin));
        }
    }
    assert!(applied > 300, "{applied}");
}

#[test]
fn a_series_of_replacements_fits_the_budget() {
    let text: Vec<_> = (0..200)
        .map(|i| format!("cl_{i}: Party{} pays Party{}", i % 40, (i + 3) % 40))
        .collect();
    let steps: Vec<_> = (0..40)
        .map(|i| {
            let (find, with) = (format!("Party{i}"), format!("Affiliate{i}"));
            let clause = format!("Each \"{find}\" becomes \"{with}\".");
            swap(&clause, "", &find, &with, Occurrences::Each)
        })
        .collect();
    let source: Vec<_> = steps.iter().map(|step| step.clause.as_str()).collect();
    let mut r = numbers(&text.join("\n"));
    r.amendments.push(change(&source.join("\n"), steps.clone()));
    let NormOutcome::Complete(inventory) = inspect(&r, &mut fuel()).unwrap() else {
        panic!("blocked")
    };
    assert_eq!(inventory.clauses[199].anchor.edits, [2, 39]);
}

mod basic;
pub use basic::*;
use weavon_current_engine::*;
use weavon_norm::*;

pub fn amend(section: u32, find: &str, replace: &str) -> Amendment {
    let target = format!("Section {section}");
    let clause = format!("In {target}, \"{find}\" is replaced with \"{replace}\".");
    let op = Operation::ReplaceQuotedSpan {
        within: Reference::parse(&target).unwrap(),
        extent: Extent::Whole,
        find: find.into(),
        replace: replace.into(),
        occurrences: Occurrences::One,
    };
    Amendment {
        document: document("change.txt", &clause),
        number: AmendmentNumber::new(1),
        effective: Effective::On(date("2026-11-01")),
        cites: vec![],
        instructions: vec![Instruction::new("replace", &clause, op)],
    }
}
pub fn n5a() -> Room {
    let mut r = room(
        "1. [cl_buyer] buyer >= 60\n2. [cl_tax] if tax_audit and Q4 then tax >= 5\n3. [cl_cap] buyer + tax <= 100\n",
        &[
            ("buyer", Type::Real),
            ("tax", Type::Real),
            ("tax_audit", Type::Bool),
            ("Q4", Type::Bool),
        ],
    );
    r.amendments.push(amend(2, "tax >= 5", "tax >= 50"));
    r.contexts.insert(
        "audit".into(),
        vec![
            event("open", &[("tax_audit", "false"), ("Q4", "false")], &[]),
            event(
                "tax_audit",
                &[("tax_audit", "true"), ("Q4", "false")],
                &["tax_audit"],
            ),
            event("Q4", &[("tax_audit", "true"), ("Q4", "true")], &["Q4"]),
        ],
    );
    r
}
pub fn e10() -> Room {
    let mut r = room(
        "1. [cl_notice] O(Buyer, notice, [2026-12-01, 2026-12-30])\n2. [cl_ban] F(Buyer, notice, [2026-12-01, 2026-12-31])\n",
        &[("start", Type::Bool)],
    );
    r.contexts.insert(
        "notice".into(),
        vec![event("start", &[("start", "true")], &["start"])],
    );
    r
}
pub fn suite() -> Vec<(&'static str, Room)> {
    let mut extended = e10();
    extended
        .amendments
        .push(amend(1, "2026-12-30", "2027-01-01"));
    let mut dead = e10();
    dead.contexts.get_mut("notice").unwrap()[0]
        .facts
        .insert("start".into(), "false".into());
    let mut dated = room(
        "1. [cl_deadline] notice_day >= 2026-12-01; notice_day <= 2026-12-30\n2. [cl_reopen] notice_day >= 2027-01-01",
        &[("notice_day", Type::TimeDay), ("start", Type::Bool)],
    );
    dated.contexts = e10().contexts;
    let mut scoped = room(
        "define {Café Straße} = x\n# General\ncl_main: {CAFÉ STRASSE} > 0\n## Special\ndefine {café straße} = y\ncl_local: {Cafe\u{301} STRASSE} >= 1/2\ncl_gap: {unknown} <= 7\ncl_dangle: see cl_gone\ncl_rule: x > 1 overrides cl_missing",
        &[("x", Type::Int), ("y", Type::Real)],
    );
    scoped.exhibits.push(document(
        "attachment.txt",
        "define {CAFÉ STRASSE} = y\ncl_attach: {Café Straße} < 7",
    ));
    vec![
        ("n5a", n5a()),
        ("e10", e10()),
        ("e10_extended", extended),
        ("e10_dead", dead),
        ("e10_date", dated),
        (
            "integer",
            room("cl_a: 2x <= 1\ncl_b: -2x <= -1", &[("x", Type::Int)]),
        ),
        (
            "partial",
            room(
                "# Limits\ncl_cap: cost <= 100\ncl_effort: cost > 3; use reasonable efforts\ncl_terms: Sales require mutual agreement.",
                &[("cost", Type::Real)],
            ),
        ),
        ("empty", room("# Contents\n## Appendix", &[])),
        ("scoped", scoped),
        (
            "permission",
            room(
                "cl_permit: P(Buyer, notice, [1, 8])\ncl_ban: F(Buyer, notice, [8, 10])",
                &[],
            ),
        ),
        (
            "override",
            room(
                "cl_permit: P(Buyer, notice, [1, 8]) overrides cl_ban\ncl_ban: F(Buyer, notice, [8, 10])",
                &[],
            ),
        ),
    ]
}

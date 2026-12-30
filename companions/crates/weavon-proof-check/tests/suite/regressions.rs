//! Regressions that an independent review of this crate reported.

use crate::fixtures::{self, Host, fuel, hex, json::Json, norm as n, v};
use weavon_base::{BudgetError, Fuel, hash::Sha256};
use weavon_proof_check::{
    cost::{LayoutPin, verify_layout},
    wire::{CheckerResult, replay_certificate},
    *,
};

fn cert(name: &str) -> Json {
    let x = fixtures::all()
        .into_iter()
        .find(|x| x.name == name)
        .unwrap();
    Json::parse(&x.certificate)
}
fn standalone(x: &Json) -> CheckerResult {
    replay_certificate(x.write().as_bytes(), &mut fuel()).unwrap()
}

#[test]
fn missing_root() {
    let mut x = cert("faithful_redaction");
    x["inputs"][0]["role"] = "issuer_public_key".into();
    assert_eq!(standalone(&x), CheckerResult::Rejected);
}
#[test]
fn same_label_binds_both_roles() {
    let mut x = cert("pdf_profile_conformance");
    x["inputs"][0]["role"] = "result".into();
    x["evidence"]["bound_digests"].list().remove(0);
    assert_eq!(standalone(&x), CheckerResult::Rejected);
}
#[test]
fn wide_ratio_cancels() {
    let f = &mut fuel();
    let mut a = BigRational::integer(2, f).unwrap();
    for _ in 0..16 {
        a = a.mul(&a, f).unwrap();
    }
    let b = a.add(&BigRational::integer(1, f).unwrap(), f).unwrap();
    let x = a.div(&b, f).unwrap();
    assert_eq!(
        x.div(&x, f).and_then(|q| q.to_wire(f)),
        Ok(Fraction::integer(1))
    );
}
#[test]
fn zero_observations_cost_steps() {
    assert_eq!(
        paired_sign_95(&[0; 120], &mut Fuel::new(0, 0, 0)),
        Err(Error::Budget(BudgetError::StepsExhausted))
    );
}
#[test]
fn peer_scope() {
    let (mut c, _) = n::escrow();
    let mut peer = c.graph["documents"][0].clone();
    peer["artifact_id"] = "peer.txt".into();
    peer["source_id"] = "peer.txt".into();
    c.graph["documents"].list().push(peer);
    c.graph["clauses"][1]["artifact_id"] = "peer.txt".into();
    c.graph["defined_terms"] = Json::parse(
        r#"[{"term_id":"term_a","canonical_term":"Rate","scope_kind":"document_wide","scope_node_id":"doc","definition_clause_id":"cl_1_buyer"}]"#,
    );
    c.graph["term_references"] = Json::parse(
        r#"[{"ref_id":"tref_a","clause_id":"cl_2_tax","surface_text":"Rate","resolved_term_id":"term_a"}]"#,
    );
    c.pin();
    let decode = |c: &n::Case| c.decode(&mut Host::default(), &mut fuel()).map(|_| ());
    assert_eq!(decode(&c), Err(Error::Inventory));
    c.graph["clauses"][1]["scope_path"] = Json::parse(r#"["doc"]"#);
    assert_eq!(decode(&c), Err(Error::Inventory));
}
#[test]
fn two_active_sets_one_target() {
    let (mut c, _) = n::escrow();
    let mut other = c.policy["contexts"][0]["edges"][0].clone();
    other["active"] = Json::parse(r#"["cl_1_buyer"]"#);
    c.policy["contexts"][0]["edges"].list().push(other);
    let got = c.decode(&mut Host::default(), &mut fuel()).map(|_| ());
    assert_eq!(got, Err(Error::Transition));
}
#[test]
fn universal_ban() {
    let mut c = n::Case::new(
        &[("cl_a", "prohibition"), ("cl_b", "obligation")],
        r#"[{"name":"enabled","var_type":"Bool"},{"name":"ship","var_type":"Bool"}]"#,
        &[
            n::norm("a", "cl_a", "prohibited", &[]),
            n::norm(
                "b",
                "cl_b",
                "obligatory",
                &[r#"{"lhs":"enabled","rhs_literal":"true","negated":false}"#],
            ),
        ],
        "[]",
    );
    c.policy["contexts"][0]["windows"] = Json::parse(
        r#"[{"row":"b","first_day":"2026-03-01","last_day":"2026-03-01","choices":["ship"]}]"#,
    );
    let case = c.decode(&mut Host::default(), &mut fuel()).unwrap();
    assert_eq!(case.var_name(Var(1)).unwrap(), "ship");
    let check = |x| {
        check_model(
            &case,
            ContextId(0),
            &Path { edges: v([0]) },
            &[ClauseId(0), ClauseId(1)],
            &n::model(&[Value::Bool(false), Value::Bool(x)]),
            &mut fuel(),
        )
    };
    assert_eq!(check(false), Ok(()));
    assert_eq!(check(true), Err(Error::Model));
}
fn layout(at: usize, edit: impl FnOnce(&mut Json)) -> R<()> {
    let (name, pin, policy) = if at == 0 {
        (
            "layout_optimum",
            LayoutPin::Optimum,
            "book.two_table_exact_v1",
        )
    } else {
        (
            "layout_too_full",
            LayoutPin::Infeasibility,
            "fit.joint_wording_rtl_v1",
        )
    };
    let x = cert(name);
    let raw = x.write();
    let mut h = Host::default();
    h.add(b"# Manuscript\n");
    h.add(b"frame");
    h.add(format!("\"{policy}\"").as_bytes());
    let count = x["coverage"]["total"].text().parse::<usize>().unwrap();
    h.add(
        Json::List(
            (1..=count)
                .map(|n| Json::Text(format!("page_{n}")))
                .collect(),
        )
        .write()
        .as_bytes(),
    );
    let mut t = x["evidence"].clone();
    t.map().retain(|k, _| {
        ![
            "kind",
            "mode",
            "table_digest_sha256",
            "minimum_required_bound",
        ]
        .contains(&k.as_str())
            && !k.starts_with("chosen_")
    });
    let src = &x["revision"]["source_tree_digest_sha256"];
    let operation = if at == 0 { "join" } else { "height_bound" };
    h.answer(&fixtures::question(&x, operation), &t.write());
    let mut l = Json::parse(
        include_str!("../data/layout.jsonl")
            .lines()
            .nth(at)
            .unwrap(),
    );
    for k in ["generation", "revision_id"] {
        l[k] = x["revision"][k].clone();
    }
    l["source_digest_sha256"] = src.clone();
    l["frame_digest_sha256"] = x["output"]["digest_sha256"].clone();
    l["policy_id"] = policy.into();
    let digest = Json::Text(hex(raw.as_bytes()));
    if at == 0 {
        l["optimum_certificate_digest_sha256"] = digest;
    } else {
        l["fit_contract"]["fit_outcome"]["infeasibility_certificate_digest_sha256"] = digest;
    }
    let mut verify = |l: &Json| {
        verify_layout(
            l.write().as_bytes(),
            raw.as_bytes(),
            pin,
            &mut h,
            &mut fuel(),
        )
    };
    assert_eq!(verify(&l), Ok(()));
    edit(&mut l);
    verify(&l)
}
#[test]
fn pending_optimum() {
    let got = layout(0, |l| l["freshness"] = "pending".into());
    assert!(got.is_err(), "{got:?}");
}
#[test]
fn contradictory_layout_pins() {
    let got = layout(2, |l| {
        l["optimum_certificate_digest_sha256"] =
            l["fit_contract"]["fit_outcome"]["infeasibility_certificate_digest_sha256"].clone()
    });
    assert!(got.is_err(), "{got:?}");
}
/// Each pin of a layout needs an exact frame of a chooser that optimizes.
#[test]
fn a_layout_pins_only_what_its_profile_can_prove() {
    let digest = "ab".repeat(32);
    for at in [0, 2] {
        assert_eq!(layout(at, |l| l["profile"] = "flow_verify".into()), Ok(()));
        for (key, value) in [
            ("chooser_kind", "replay"),
            ("profile", "word_replay"),
            ("freshness", "pending"),
        ] {
            let got = layout(at, |l| l[key] = value.into());
            assert_eq!(got, Err(Error::Mismatch), "{at} {key}");
        }
        let got = layout(at, |l| {
            l["profile"] = "word_replay".into();
            l["chooser_kind"] = "replay".into();
        });
        assert_eq!(got, Err(Error::Mismatch), "{at}");
    }
    let outcome =
        |change: &dyn Fn(&mut Json)| layout(2, |l| change(&mut l["fit_contract"]["fit_outcome"]));
    let got = outcome(&|x| x["required_reduction_sp"] = 0.into());
    assert!(got.is_err(), "{got:?}");
    // RFC 13 lets the realized frame have its own optimum with a different digest.
    let other = |l: &mut Json| l["optimum_certificate_digest_sha256"] = digest.as_str().into();
    assert_eq!(layout(2, other), Ok(()));
}
#[test]
fn output_specific_ledger() {
    let mut x = cert("merge_conserves_edits");
    let mut h = Host::default();
    for b in [
        b"source".as_slice(),
        b"result",
        br#""replay.ledger_v1""#,
        br#"["edit_1","edit_2","edit_3"]"#,
    ] {
        h.add(b);
    }
    h.answer(
        &fixtures::question(&x, "ledger"),
        &x["evidence"]["entries"].write(),
    );
    let run = |x: &Json, h: &mut Host| coverage::credit(x.write().as_bytes(), h, &mut fuel());
    assert_eq!(run(&x, &mut h), Ok(CheckerResult::Verified));
    let (digest, size) = h.add(b"");
    x["output"]["digest_sha256"] = Json::Text(digest);
    x["output"]["byte_size"] = (size as i64).into();
    let got = run(&x, &mut h);
    assert!(got.is_err(), "{got:?}");
}
#[test]
fn optical_credit_needs_outlines() {
    let (s, mut h) = fixtures::glyph_certificate(&fixtures::glyph_evidence().write(), (2, 3));
    assert_eq!(fixtures::glyph_files()[0].1, "%PDF-1.7 glyphs");
    let got = coverage::credit(s.as_bytes(), &mut h, &mut fuel());
    assert!(got.is_err(), "{got:?}");
}
#[test]
fn impossible_share() {
    let c = glyph::coverage(Sha256::digest(b"[]"), (1, 0));
    assert_eq!(coverage::share(&c, &mut fuel()), Err(Error::Inventory));
}
#[test]
fn restore_depth() {
    let doc = include_str!("../data/disarm.jsonl")
        .lines()
        .next()
        .unwrap()
        .as_bytes();
    let run = |steps| {
        let mut f = Fuel::new(1 << 24, steps, 64);
        let r = disarm::certificates(doc, &mut f);
        (r.map(|v| v.len()), f.depth(), steps - f.steps_left())
    };
    let (r, _, steps) = run(1_000_000);
    assert_eq!(r, Ok(2));
    for s in (0..steps).step_by(100) {
        let (out, depth, _) = run(s);
        assert_eq!(out, Err(Error::Budget(BudgetError::StepsExhausted)));
        assert_eq!(depth, 0, "steps={s}");
    }
}

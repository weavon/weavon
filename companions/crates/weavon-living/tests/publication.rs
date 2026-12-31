#[path = "../examples/shared/mod.rs"]
mod shared;
use shared::*;
use std::collections::{BTreeMap, BTreeSet};
use weavon_living::*;
use weavon_office_io::zip::Index;
use weavon_opc_kernel::opc::Package;

#[test]
fn all_outcomes_reopen_native_artifacts() -> Result<()> {
    for (i, case) in CASES.into_iter().enumerate() {
        let r = run(case, i, None, &mut budget())?;
        assert_eq!(
            r.commit.outcome.resolution_code(),
            (case == Case::Unsupported).then_some("E_FORMULA_UNEVALUATED")
        );
    }
    Ok(())
}

#[test]
fn no_implicit_review_for_reworded_claim() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Reviewed, 3, None, f)?;
    let mut plan = p.plan(f)?;
    assert_eq!(
        plan.evaluation().alerts,
        BTreeSet::from([
            ("claim".into(), Alert::TextReview),
            ("claim".into(), Alert::DirectionFlip)
        ])
    );
    let d = plan.decision("claim", Alert::TextReview, "editor", f)?;
    assert!(
        plan.approve("claim", Alert::DirectionFlip, d.clone(), f)
            .is_err()
    );
    plan.approve("claim", Alert::TextReview, d.clone(), f)?;
    let mut store = MemoryStore::new(p.base.clone());
    assert_eq!(
        publish(&plan, &mut store, &mut p.io, f),
        Err(Error::MissingEvidence)
    );
    assert_eq!(store.visible(), &p.base);
    let mut other = project(Case::Reviewed, 4, None, f)?;
    let mut other_plan = other.plan(f)?;
    assert_eq!(
        other_plan.approve("claim", Alert::TextReview, d, f),
        Err(Error::MissingEvidence)
    );
    assert_ne!(plan.review_bytes(), other_plan.review_bytes());
    Ok(())
}
#[test]
fn unchanged_wording_cannot_waive_a_mismatch() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Unreviewed, 0, None, f)?;
    let mut plan = p.plan(f)?;
    assert!(
        plan.evaluation()
            .alerts
            .contains(&("claim".into(), Alert::ProseMismatch))
    );
    assert!(
        plan.decision("claim", Alert::ProseMismatch, "reviewer", f)
            .is_err()
    );
    p.approve(&mut plan, f)?;
    let mut store = MemoryStore::new(p.base.clone());
    assert_eq!(
        publish(&plan, &mut store, &mut p.io, f)?.commit.outcome,
        Outcome::Refused(Refusal::ReviewRequired)
    );
    assert_eq!(store.visible(), &p.base);
    Ok(())
}
#[test]
fn significant_does_not_require_a_significance_claim() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Filing, 0, None, f)?;
    let plan = p.plan(f)?;
    assert!(plan.evaluation().alerts.is_empty());
    assert!(matches!(
        plan.evaluation().after["test"].value,
        Value::Test(SignTest {
            significant: true,
            num: 1,
            den: 32,
            ..
        })
    ));
    let mut store = MemoryStore::new(p.base.clone());
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(record.commit.outcome, Outcome::Published);
    assert!(
        !record
            .commit
            .staged
            .iter()
            .any(|s| s.source_id.ends_with(".xhtml"))
    );
    assert_eq!(
        p.base.bytes("facts.xhtml")?,
        store.visible().bytes("facts.xhtml")?
    );
    p.changes.insert("delta1".into(), Value::Number(40));
    assert!(matches!(p.plan(f), Err(Error::ReadOnly)));
    Ok(())
}
#[test]
fn lost_significance_and_blocked_closure() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::LostSignificance, 0, None, f)?;
    let plan = p.plan(f)?;
    assert_eq!(
        plan.evaluation().alerts,
        BTreeSet::from([
            ("test".into(), Alert::SignificanceFlip),
            ("claim".into(), Alert::SignificanceMismatch)
        ])
    );
    let mut p = project(Case::Unsupported, 1, None, f)?;
    let plan = p.plan(f)?;
    assert_eq!(
        plan.evaluation().alerts,
        BTreeSet::from([
            ("product".into(), Alert::UnsupportedFormula),
            ("date".into(), Alert::UnsupportedFormula),
            ("table".into(), Alert::UpstreamBlocked)
        ])
    );
    for id in ["date", "product", "table"] {
        assert_eq!(plan.evaluation().before[id].value, Value::Unavailable);
        assert_eq!(plan.evaluation().after[id].value, Value::Unavailable);
    }
    Ok(())
}
#[test]
fn dropping_claim_or_its_definition_is_detected() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 2, None, f)?;
    let plan = p.plan(f)?;
    p.edges.retain(|e| e.target != "claim");
    assert!(matches!(p.plan(f), Err(Error::Invalid)));
    p.io.sites.remove("claim");
    let mut store = MemoryStore::new(p.base.clone());
    assert_eq!(
        publish(&plan, &mut store, &mut p.io, f),
        Err(Error::Readback)
    );
    assert_eq!(store.visible(), &p.base);
    Ok(())
}
#[test]
fn readback_rejects_wrong_pdf_and_keeps_every_base_byte() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 0, None, f)?;
    let plan = p.plan(f)?;
    p.io.host.corrupt_pdf = true;
    let mut store = MemoryStore::new(p.base.clone());
    assert_eq!(
        publish(&plan, &mut store, &mut p.io, f),
        Err(Error::Readback)
    );
    assert_eq!(store.visible(), &p.base);
    Ok(())
}
#[test]
fn derivation_without_a_numeric_node_still_stages() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 2, None, f)?;
    p.io.sites.remove("printed");
    p.edges.retain(|e| e.target != "printed");
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let c = publish(&plan, &mut store, &mut p.io, f)?.commit;
    assert!(c.staged.iter().any(|s| s.source_id == "paper.pdf"));
    assert_eq!(
        weavon_unplot::parse_pdf(store.visible().bytes("paper.pdf")?)
            .map_err(|_| Error::Invalid)?
            .text[0]
            .text,
        "137"
    );
    Ok(())
}
#[test]
fn old_reader_competing_writers_and_retry() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 4, None, f)?;
    let winner = p.plan(f)?;
    p.changes.insert("sales".into(), Value::Number(220));
    let rival = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let reader = store.pin(p.base.project_id(), &["optional.tex"], f)?;
    let first = publish(&winner, &mut store, &mut p.io, f)?;
    assert_eq!(first.commit.outcome, Outcome::Published);
    assert_eq!(reader, p.base);
    let visible = store.visible().clone();
    let stale = publish(&rival, &mut store, &mut p.io, f)?;
    assert_eq!(stale.commit.outcome, Outcome::Refused(Refusal::StaleRead));
    assert!(stale.commit.staged.is_empty());
    assert_eq!(publish(&winner, &mut store, &mut p.io, f)?, first);
    assert_eq!(store.visible(), &visible);
    assert_eq!(reader.generation(), 7);
    for id in ["data.xlsx", "deck.pptx", "report.docx"] {
        let original = Index::open(reader.bytes(id)?, f)?;
        let output = Index::open(visible.bytes(id)?, f)?;
        let marker = "custom/data.bin";
        assert!(original.local_record(marker).is_some());
        assert_eq!(original.local_record(marker), output.local_record(marker));
    }
    let deck = Package::open(
        visible.bytes("deck.pptx")?,
        &mut weavon_office_io::session(f),
    )?;
    let embedded = deck
        .part("ppt/embeddings/values.xlsx")
        .ok_or(Error::Invalid)?
        .read(&mut weavon_office_io::session(f))?;
    let book = Package::open(&*embedded, &mut weavon_office_io::session(f))?;
    let sheet = book
        .part("xl/worksheets/sheet1.xml")
        .ok_or(Error::Invalid)?
        .read(&mut weavon_office_io::session(f))?;
    assert!(sheet.xml_text(f)?.contains("<v>139</v>"));
    Ok(())
}
#[test]
fn every_staging_boundary_and_post_swap_recovery() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 3, None, f)?;
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    for (i, file) in p.base.present().iter().enumerate() {
        store.inject_fault(Fault::Stage(file.clone()));
        let r = publish(&plan, &mut store, &mut p.io, f)?;
        assert_eq!(
            r.commit.outcome,
            Outcome::StageFailure {
                failed_file: file.clone()
            }
        );
        assert_eq!(r.commit.staged.len(), i);
        assert_eq!(store.visible(), &p.base);
    }
    store.inject_fault(Fault::AfterSwap);
    assert_eq!(
        publish(&plan, &mut store, &mut p.io, f),
        Err(Error::Indeterminate)
    );
    let recovered = publish(&plan, &mut store, &mut p.io, f)?;
    assert_eq!(recovered.commit.outcome, Outcome::Published);
    assert_eq!(store.visible().generation(), 8);
    assert_eq!(
        store.recover(p.base.project_id(), recovered.binding, f)?,
        Some(recovered.commit)
    );
    Ok(())
}
#[test]
fn exhausted_noop_and_stale_precedence() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Exhausted, 2, None, f)?;
    p.changes.clear();
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    assert_eq!(
        publish(&plan, &mut store, &mut p.io, f)?.commit.outcome,
        Outcome::Unchanged
    );
    assert_eq!(store.visible().generation(), u64::MAX);
    let mut p = project(Case::Unsupported, 2, None, f)?;
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base_with_optional(f)?);
    let c = publish(&plan, &mut store, &mut p.io, f)?.commit;
    assert_eq!(c.outcome, Outcome::Refused(Refusal::StaleRead));
    assert_ne!(c.rechecked_tree, plan.reads().digest());
    Ok(())
}
#[test]
fn manifest_alias_and_budget_guard() -> Result<()> {
    let f = &mut budget();
    let files = BTreeMap::from([("Test.tex".into(), File::new(vec![42], "test", None, f)?)]);
    assert_eq!(
        Snapshot::new("p", "r", 0, files, vec!["test.tex".into()], f),
        Err(Error::Alias)
    );
    let mut p = project(Case::Clean, 0, None, f)?;
    let plan = p.plan(f)?;
    let mut store = MemoryStore::new(p.base.clone());
    assert!(matches!(
        publish(&plan, &mut store, &mut p.io, &mut Fuel::new(1, 5, 1)),
        Err(Error::Budget(_))
    ));
    assert_eq!(store.visible(), &p.base);
    Ok(())
}
#[test]
fn replay_binds_every_byte_receipt_and_generation() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 1, None, f)?;
    let mut store = MemoryStore::new(p.base.clone());
    let plan = p.plan(f)?;
    let r = publish(&plan, &mut store, &mut p.io, f)?;
    let current = store.visible().clone();
    verify(&r, &plan, &current, &mut p.io, f)?;
    let mut altered = r.clone();
    altered.wire.push(b' ');
    assert_eq!(
        verify(&altered, &plan, &current, &mut p.io, f),
        Err(Error::Readback)
    );
    altered = r.clone();
    altered.commit.staged[0].receipt = r.commit.staged[1].receipt;
    assert_eq!(
        verify(&altered, &plan, &current, &mut p.io, f),
        Err(Error::Readback)
    );
    assert_eq!(
        verify(&r, &plan, &p.base, &mut p.io, f),
        Err(Error::Readback)
    );
    assert_eq!(store.visible(), &current);
    Ok(())
}
#[test]
fn derived_pdf_without_node_needs_independent_readback() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 2, None, f)?;
    p.io.sites.remove("printed");
    p.edges.retain(|e| e.target != "printed");
    let plan = p.plan(f)?;
    p.io.host.corrupt_pdf = true;
    let mut store = MemoryStore::new(p.base.clone());
    assert_eq!(
        publish(&plan, &mut store, &mut p.io, f),
        Err(Error::Readback)
    );
    assert_eq!(store.visible(), &p.base);
    Ok(())
}
#[test]
fn positive_revisions_and_analysis_are_part_of_the_pin() -> Result<()> {
    let f = &mut budget();
    let mut p = project(Case::Clean, 1, None, f)?;
    let plan = p.plan(f)?;
    for kind in ["digest", "analysis", "pointer"] {
        let mut files = BTreeMap::new();
        for id in p.base.present() {
            let r = p.base.revision(id)?;
            let mut bytes = p.base.bytes(id)?.to_vec();
            let mut fp = r.fingerprint;
            if id == "paper.tex" {
                if kind == "digest" {
                    bytes.push(b' ')
                }
                if kind == "analysis" {
                    fp = Some(Sha256::digest(b"new"));
                }
            }
            files.insert(id.clone(), File::new(bytes, r.segmentation_version, fp, f)?);
        }
        let rev = if kind == "pointer" {
            "r8"
        } else {
            p.base.revision_id()
        };
        let live = Snapshot::new(
            p.base.project_id(),
            rev,
            p.base.generation(),
            files,
            p.base.absent().to_vec(),
            f,
        )?;
        let mut store = MemoryStore::new(live.clone());
        let record = publish(&plan, &mut store, &mut p.io, f)?;
        assert_eq!(record.commit.outcome, Outcome::Refused(Refusal::StaleRead));
        assert_eq!(store.visible(), &live);
        verify(&record, &plan, &live, &mut p.io, f)?;
    }
    Ok(())
}

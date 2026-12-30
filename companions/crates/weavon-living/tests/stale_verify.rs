include!("support/bridge.rs");
#[path = "../examples/shared/mod.rs"]
pub mod shared;
use living::{Store as _, publish, verify};
use shared::{Case, project};

#[test]
fn a_correct_stale_record_verifies() -> Result<(), Box<dyn std::error::Error>> {
    let f = &mut living::budget();
    let root = std::env::temp_dir().join(format!("stale-verify-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    let mut p = project(Case::Clean, 0, None, f)?;
    let plan = p.plan(f)?;
    let make =
        |dir: &std::path::Path, s: &living::Snapshot| -> Result<_, Box<dyn std::error::Error>> {
            std::fs::create_dir(dir)?;
            let f = &mut living::budget();
            let disk = Failing::new(FsDisk::new(dir)?, "");
            Ok(Managed::create(
                disk,
                s.project_id(),
                s.revision_id(),
                s.generation(),
                &bytes_of(s)?,
                f,
            )?)
        };
    let analysis: Analysis = Box::new(|now, f| {
        let mut p = project(Case::Clean, 0, None, f)?;
        p.base = now.clone();
        Ok(p.plan(f)?.reads().canonical().to_owned())
    });
    let mut store = Bridge::new(make(&root.join("a"), &p.base)?, analysis);
    store.pin(p.base.project_id(), &["optional.tex"], f)?;
    let rival = p.base_with_optional(f)?;
    store.store = make(&root.join("b"), &rival)?;
    let record = publish(&plan, &mut store, &mut p.io, f)?;
    let mut memory = living::MemoryStore::new(rival.clone());
    let from_memory = publish(&plan, &mut memory, &mut p.io, f)?;
    let checked = verify(&record, &plan, &rival, &mut p.io, f);
    println!(
        "locked store {:?} {}",
        record.commit.outcome, record.commit.rechecked_tree
    );
    println!(
        "MemoryStore  {:?} {}",
        from_memory.commit.outcome, from_memory.commit.rechecked_tree
    );
    println!("verify(locked store record) = {checked:?}");
    std::fs::remove_dir_all(&root)?;
    assert_eq!(record.commit, from_memory.commit);
    assert_eq!(checked, Ok(()));
    Ok(())
}

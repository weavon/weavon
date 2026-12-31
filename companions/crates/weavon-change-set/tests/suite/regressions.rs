use crate::common::*;
#[cfg(unix)]
use std::{fs, os::unix::fs::MetadataExt};
use weavon_base::Fuel;
use weavon_change_set::*;

const NEXT: &str = "generations/00000000000000000008";

fn setup(w: &World) -> Edit {
    Edit::new(&pin(&mut w.create_at(7)), "edit")
}

#[test]
fn recovered_head_survives_power_loss() {
    let w = World::model();
    let e = setup(&w);
    let fail = w.probe(|at, op| {
        if at == When::Before && op == "link heads/8" {
            Act::Fail
        } else {
            Act::Go
        }
    });
    let c = e
        .commit(&mut Managed::open(fail, &mut fuel()).unwrap())
        .unwrap();
    assert_eq!(c.outcome, Outcome::SwapFailure);
    let other = w.clone();
    let retry = Edit::new(e.base.snapshot(), "edit");
    let mut once = true;
    let disk = w.probe(move |at, op| {
        if once && at == When::Before && op == "read heads/8" {
            once = false;
            let mut linked = false;
            let writer = other.probe(move |at, op| {
                linked |= at == When::After && op == "link heads/8";
                if linked && op == "flush heads" {
                    Act::Fail
                } else {
                    Act::Go
                }
            });
            let mut s = Managed::open(writer, &mut fuel()).unwrap();
            assert_eq!(retry.commit(&mut s), Err(Error::Indeterminate));
        }
        Act::Go
    });
    let mut s = Managed::open(disk, &mut fuel()).unwrap();
    let result = s.recover(PROJECT, e.binding(), &mut fuel());
    if let World::Model(disk) = &w {
        disk.lock().unwrap().power_loss(|| false);
    }
    if let Ok(Some(c)) = result {
        assert_eq!(w.pin().generation(), c.visible_generation);
    }
}

#[cfg(unix)]
#[test]
fn conflicting_index_cannot_lose_a_winner() {
    let w = World::fs();
    let e = setup(&w);
    let World::Fs(root) = &w else { unreachable!() };
    let key = root.0.join(format!("attempts/{}", e.binding()));
    fs::hard_link(root.0.join("heads/first"), key).unwrap();
    if let Ok(c) = e.commit(&mut w.open())
        && c.outcome == Outcome::Published
    {
        let got = w.open().recover(PROJECT, e.binding(), &mut fuel()).unwrap();
        assert_eq!(
            got.map(|x| x.visible_generation),
            Some(c.visible_generation)
        );
    }
}

#[cfg(unix)]
#[test]
fn missing_candidate_file_precludes_recovery() {
    let w = World::fs();
    let e = setup(&w);
    let mut linked = false;
    let d = w.probe(move |at, op| {
        linked |= at == When::After && op == "link heads/8";
        if linked && op == "flush heads" {
            Act::Fail
        } else {
            Act::Go
        }
    });
    let mut s = Managed::open(d, &mut fuel()).unwrap();
    assert_eq!(e.commit(&mut s), Err(Error::Indeterminate));
    let World::Fs(root) = &w else { unreachable!() };
    let dir = root.0.join(NEXT).join(&w.list(NEXT)[0]);
    fs::remove_file(dir.join("files/paper.tex")).unwrap();
    assert_eq!(
        w.open().pin(PROJECT, &[], &mut fuel()),
        Err(Error::Unmanaged)
    );
    let got = w.open().recover(PROJECT, e.binding(), &mut fuel());
    assert!(
        !matches!(got, Ok(Some(_))),
        "recovered {:?}",
        got.unwrap().unwrap().outcome
    );
}

#[cfg(unix)]
#[test]
fn detached_head_invalidates_pin() {
    let w = World::fs();
    let e = setup(&w);
    let World::Fs(root) = &w else { unreachable!() };
    let path = root.0.join("heads/first");
    let before = fs::metadata(&path).unwrap();
    let temp = root.0.join("copy");
    fs::copy(&path, &temp).unwrap();
    fs::rename(temp, &path).unwrap();
    assert_ne!(fs::metadata(path).unwrap().ino(), before.ino());
    let result = e.commit(&mut w.open()).map(|c| c.outcome);
    assert!(!matches!(result, Ok(Outcome::Published)), "{result:?}");
}

#[test]
fn rejected_candidates_leave_staging() {
    struct Reject;
    impl Readback for Reject {
        fn validate(&mut self, _: &Snapshot, _: &[Stage], _: &mut Fuel) -> R<()> {
            Err(Error::Reanalyze)
        }
    }
    let w = World::mem();
    let e = setup(&w);
    let mut store = w.open();
    let writes = e.writes();
    for n in 1..=1024 {
        assert_eq!(
            store.commit(e.attempt(&writes), &mut Reject, &mut fuel()),
            Err(Error::Reanalyze)
        );
        assert_eq!(w.list(NEXT).len(), 0, "after rejection {n}");
    }
}

#[test]
fn count_limit_precedes_allocation() {
    let w = World::mem();
    let mut s = w.create_at(7);
    let names: Vec<_> = (0..4097).map(|i| format!("absent{i}")).collect();
    let ids: Vec<_> = names.iter().map(String::as_str).collect();
    let mut f = Fuel::new(1 << 22, 1 << 24, 32);
    let before = f.bytes_left();
    assert_eq!(s.pin(PROJECT, &ids, &mut f).map(drop), Err(Error::Invalid));
    assert_eq!(
        before - f.bytes_left(),
        0,
        "bytes reserved for impossible count"
    );
}

#[cfg(unix)]
#[test]
fn a_hole_cannot_be_republished() {
    let w = World::fs();
    let fork = setup(&w);
    for tag in ["a", "b"] {
        let e = Edit::new(&w.pin(), tag);
        assert_eq!(e.commit(&mut w.open()), Ok(e.expected()));
    }
    let World::Fs(root) = &w else { unreachable!() };
    fs::remove_file(root.0.join("heads/00000000000000000008")).unwrap();
    if let Ok(mut s) = Managed::open(w.plain(), &mut fuel()) {
        let result = fork
            .commit(&mut s)
            .map(|c| (c.outcome, c.visible_generation));
        assert!(!matches!(result, Ok((Outcome::Published, _))), "{result:?}");
    }
}

#[test]
fn a_rollback_stays_quarantined() {
    let w = World::model();
    let e = setup(&w);
    let fail = w.probe(|at, op| {
        if at == When::Before && op == "link heads/8" {
            Act::Fail
        } else {
            Act::Go
        }
    });
    let c = e
        .commit(&mut Managed::open(fail, &mut fuel()).unwrap())
        .unwrap();
    assert_eq!(c.outcome, Outcome::SwapFailure);
    assert_eq!(w.list("quarantine").len(), 1);
    if let World::Model(disk) = &w {
        disk.lock().unwrap().power_loss(|| false);
    }
    assert_eq!(
        w.open().recover(PROJECT, e.binding(), &mut fuel()),
        Ok(None)
    );
    assert_eq!((w.list(NEXT).len(), w.list("quarantine").len()), (0, 1));
}

#[cfg(unix)]
#[test]
fn recheck_does_not_keep_a_removed_derivation() {
    let w = World::fs();
    let e = setup(&w);
    let mut s = w.open();
    let mut keep = files("base");
    keep.retain(|(id, _)| *id != "paper.pdf");
    s.admit(e.base.snapshot(), "r8", &sources(&keep), &mut fuel())
        .unwrap();
    let now = pin(&mut s);
    let raw = read_set(&now);
    let corrected = raw.replace(
        r#"[{"derived_id":"paper.pdf","source_id":"paper.tex"}]"#,
        "[]",
    );
    let actual = now
        .bind(corrected.as_bytes(), &mut fuel())
        .unwrap()
        .digest();
    let old_pair = sha(format!(r#"["r8",8,{raw}]"#).as_bytes());
    assert_ne!(actual, old_pair);
    if let Ok(c) = e.commit(&mut s) {
        assert_eq!(c.outcome, Outcome::Refused(Refusal::StaleRead));
        assert_ne!(
            c.rechecked_tree, old_pair,
            "removed PDF still in derivations"
        );
    }
}

#[test]
fn cached_gap() {
    let mut all = Vec::new();
    for action in ["admit", "commit"] {
        let mut results = Vec::new();
        for make in WORLDS {
            let w = make();
            w.create_at(7);
            for tag in ["a", "b"] {
                let e = Edit::new(&w.pin(), tag);
                assert_eq!(e.commit(&mut w.open()), Ok(e.expected()));
            }
            let mut s = w.open();
            let latest = pin(&mut s);
            assert_eq!(latest.generation(), 9);
            w.disk()
                .rename("heads/00000000000000000008", "lost", &mut fuel())
                .unwrap();
            assert_eq!(
                Managed::open(w.plain(), &mut fuel()).err(),
                Some(Error::Unmanaged)
            );
            assert_eq!(create(w.plain(), 7).err(), Some(Error::Unmanaged));
            let result = if action == "admit" {
                s.admit(&latest, "host", &sources(&files("host")), &mut fuel())
            } else {
                Edit::new(&latest, "c")
                    .commit(&mut s)
                    .map(|c| assert_eq!(c.outcome, Outcome::Published))
            };
            results.push(result);
        }
        all.extend(results);
    }
    assert_eq!(all, vec![Err(Error::Unmanaged); 2 * WORLDS.len()]);
}

#[test]
fn past_loser() {
    let mut counts = Vec::new();
    for make in WORLDS {
        let w = make();
        let base = pin(&mut w.create_at(7));
        let loser = Edit::new(&base, "loser");
        let winner = Edit::new(&base, "winner");
        let d = w.probe(|when, op| {
            if when == When::Before && (op == "link heads/8" || op.starts_with("rename ")) {
                Act::Fail
            } else {
                Act::Go
            }
        });
        let mut s = Managed::open(d, &mut fuel()).unwrap();
        assert_eq!(loser.commit(&mut s).unwrap().outcome, Outcome::SwapFailure);
        let d = w.probe(|when, op| {
            if when == When::Before && op.starts_with("rename ") {
                Act::Fail
            } else {
                Act::Go
            }
        });
        let mut s = Managed::open(d, &mut fuel()).unwrap();
        assert_eq!(winner.commit(&mut s), Ok(winner.expected()));
        let now = pin(&mut s);
        s.admit(&now, "r9", &sources(&files("host")), &mut fuel())
            .unwrap();
        assert_eq!(w.pin().generation(), 9);
        let mut s = w.open();
        assert_eq!(s.recover(PROJECT, loser.binding(), &mut fuel()), Ok(None));
        assert_eq!(
            s.recover(PROJECT, winner.binding(), &mut fuel()),
            Ok(Some(winner.expected()))
        );
        counts.push((w.list(NEXT).len(), w.list("quarantine").len()));
    }
    assert_eq!(counts, vec![(1, 1); WORLDS.len()]);
}

#[test]
fn backlog() {
    let w = World::mem();
    let base = pin(&mut w.create_at(7));
    let d = w.probe(|when, op| {
        if when == When::Before && (op == "link heads/8" || op.starts_with("rename ")) {
            Act::Fail
        } else {
            Act::Go
        }
    });
    let mut s = Managed::open(d, &mut fuel()).unwrap();
    for i in 0..700 {
        let e = Edit::new(&base, &format!("candidate{i}"));
        assert_eq!(e.commit(&mut s).unwrap().outcome, Outcome::SwapFailure);
    }
    assert_eq!(w.list(NEXT).len(), 700);
    w.open()
        .admit(&base, "host", &sources(&files("host")), &mut fuel())
        .unwrap();
    let e = Edit::new(&base, "candidate0");
    assert_eq!(
        w.open().recover(PROJECT, e.binding(), &mut fuel()),
        Ok(None)
    );
    assert_eq!((w.list(NEXT).len(), w.list("quarantine").len()), (1, 700));
}

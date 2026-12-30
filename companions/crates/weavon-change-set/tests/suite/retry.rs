use crate::common::*;
use std::sync::{Arc, Mutex};
use weavon_change_set::*;

#[test]
fn a_winning_binding_returns_its_commit_after_later_generations() {
    for make in WORLDS {
        let world = make();
        let base = pin(&mut world.create_at(7));
        let (winner, loser) = (Edit::new(&base, "winner"), Edit::new(&base, "loser"));
        assert_eq!(winner.commit(&mut world.open()), Ok(winner.expected()));

        let second = Edit::new(&world.pin(), "second");
        assert_eq!(second.commit(&mut world.open()), Ok(second.expected()));
        let now = world.pin();
        let host = files("host");
        world
            .open()
            .admit(&now, "host.10", &sources(&host), &mut fuel())
            .unwrap();
        let last = world.pin();
        assert_eq!(last.generation(), 10);

        let writes = Arc::new(Mutex::new(0));
        let count = writes.clone();
        let probe = world.probe(move |when, label| {
            let write = ["create", "link", "make_dir"]
                .iter()
                .any(|x| label.starts_with(x));
            *count.lock().unwrap() += i32::from(write && when == When::Before);
            Act::Go
        });
        let mut store = Managed::open(probe, &mut fuel()).unwrap();
        for edit in [&winner, &second] {
            assert_eq!(edit.commit(&mut store), Ok(edit.expected()));
            let found = store.recover(PROJECT, edit.binding(), &mut fuel());
            assert_eq!(found, Ok(Some(edit.expected())));
        }
        let refused = loser.commit(&mut store).unwrap();
        assert_eq!(refused.outcome, Outcome::Refused(Refusal::StaleRead));
        assert_eq!(
            store.recover(PROJECT, loser.binding(), &mut fuel()),
            Ok(None)
        );
        assert_eq!(
            store.recover("project.other", winner.binding(), &mut fuel()),
            Err(Error::Unmanaged)
        );
        assert_eq!(*writes.lock().unwrap(), 0, "a retry wrote to the disk");
        assert_eq!(world.pin(), last);
        assert_eq!(base.generation(), 7);
        assert_eq!(
            base.bytes("data.xlsx").unwrap(),
            content("data.xlsx", "base")
        );
    }
}

/// The first row that matches decides, as in the outcome table of RFC 11.
#[test]
fn blockers_follow_the_order_of_the_contract() {
    let mut combinations = 0;
    for make in WORLDS {
        for stale in [true, false] {
            for gate in [Gate::Ready, Gate::ReviewRequired, Gate::UnevaluatedFormula] {
                for empty in [true, false] {
                    for generation in [7, u64::MAX - 1, u64::MAX] {
                        let world = make();
                        let base = pin(&mut world.create_at(generation));
                        let edit = Edit::new(&base, "edit");
                        if stale {
                            let same = files("base");
                            let same = sources(&same);
                            if generation == u64::MAX {
                                replace_head(&world, generation, &same);
                            } else {
                                world.open().admit(&base, "r2", &same, &mut fuel()).unwrap();
                            }
                        }
                        let now = world.pin();
                        let writes = if empty { vec![] } else { edit.writes() };
                        let attempt = Attempt {
                            gate,
                            ..edit.attempt(&writes)
                        };
                        let commit = world
                            .open()
                            .commit(attempt, &mut no_check(), &mut fuel())
                            .unwrap();
                        let expected = if stale {
                            Outcome::Refused(Refusal::StaleRead)
                        } else if gate == Gate::UnevaluatedFormula {
                            Outcome::Refused(Refusal::UnevaluatedFormula)
                        } else if gate == Gate::ReviewRequired {
                            Outcome::Refused(Refusal::ReviewRequired)
                        } else if empty {
                            Outcome::Unchanged
                        } else if generation == u64::MAX {
                            Outcome::Refused(Refusal::GenerationExhausted)
                        } else {
                            Outcome::Published
                        };
                        assert_eq!(commit.outcome, expected);
                        assert_eq!(commit.rechecked_tree == edit.base.digest(), !stale);
                        if expected == Outcome::Published {
                            assert_eq!(commit, edit.expected());
                            edit.assert_visible(&world.pin());
                        } else {
                            assert!(commit.staged.is_empty());
                            assert_kept(&commit, &base);
                            assert_eq!(world.pin(), now);
                            assert!(world.list("quarantine").is_empty());
                            assert!(world.list("attempts").is_empty());
                        }
                        combinations += 1;
                    }
                }
            }
        }
    }
    assert_eq!(combinations, 36 * WORLDS.len());
}

#[test]
fn creation_and_admission_are_idempotent() {
    for make in WORLDS {
        let world = make();
        let base = pin(&mut world.create_at(7));
        assert_eq!(pin(&mut world.create_at(7)), base);
        assert_eq!(create(world.plain(), 8).err(), Some(Error::Invalid));
        let other = Managed::create(
            world.plain(),
            "p2",
            "growth",
            7,
            &sources(&files("base")),
            &mut fuel(),
        );
        assert_eq!(other.err(), Some(Error::Invalid));

        let (one, two) = (files("one"), files("two"));
        let admit = |files: &[(&str, Vec<u8>)], revision| {
            world
                .open()
                .admit(&base, revision, &sources(files), &mut fuel())
        };
        assert_eq!(admit(&one, "r8"), Ok(()));
        assert_eq!(admit(&one, "r8"), Ok(()));
        assert_eq!(admit(&two, "r8"), Err(Error::Reanalyze));
        assert_eq!(admit(&one, "r9"), Err(Error::Reanalyze));
        let now = world.pin();
        assert_eq!((now.generation(), now.revision_id()), (8, "r8"));
        assert_eq!(now.bytes("paper.tex").unwrap(), content("paper.tex", "one"));
        assert_eq!(
            world.list("generations"),
            ["00000000000000000007", "00000000000000000008"]
        );
    }
    let world = World::mem();
    let last = pin(&mut world.create_at(u64::MAX));
    let result = world
        .open()
        .admit(&last, "r", &sources(&files("one")), &mut fuel());
    assert_eq!(result, Err(Error::Invalid));
}

#[test]
fn a_base_from_another_store_is_refused() {
    let (here, there) = (World::mem(), World::mem());
    here.create_at(7);
    let files = files("base");
    let disk = there.plain();
    let mut foreign = Managed::create(
        disk,
        "project.other",
        "growth",
        7,
        &sources(&files),
        &mut fuel(),
    )
    .unwrap();
    let base = foreign.pin("project.other", &[], &mut fuel()).unwrap();
    let bound = bind(&base);
    let attempt = Attempt {
        base: &bound,
        writes: &[],
        gate: Gate::Ready,
        plan_digest: sha(b"plan"),
    };
    let mut store = here.open();
    assert_eq!(
        store.commit(attempt, &mut no_check(), &mut fuel()),
        Err(Error::Unmanaged)
    );
    assert_eq!(
        store.admit(&base, "r", &sources(&files), &mut fuel()),
        Err(Error::Unmanaged)
    );
}

#[test]
fn a_new_handle_finds_the_last_of_many_generations() {
    let world = World::mem();
    let mut store = world.create_at(u64::MAX - 1000);
    for n in 0..1000 {
        let base = pin(&mut store);
        let files = [("a.tex", format!("{n}").into_bytes())];
        store
            .admit(&base, "host", &sources(&files), &mut fuel())
            .unwrap();
        assert_eq!(pin(&mut store).generation(), u64::MAX - 999 + n);
    }
    let reads = Arc::new(Mutex::new(0));
    let count = reads.clone();
    let probe = world.probe(move |when, label| {
        *count.lock().unwrap() +=
            i32::from(when == When::Before && label.starts_with("read heads"));
        Act::Go
    });
    let last = pin(&mut Managed::open(probe, &mut fuel()).unwrap());
    assert_eq!(last.generation(), u64::MAX);
    assert_eq!(last.bytes("a.tex").unwrap(), b"999");
    assert!(*reads.lock().unwrap() <= 24, "{}", reads.lock().unwrap());
}

#[test]
fn an_empty_or_foreign_directory_is_not_a_project() {
    for make in WORLDS {
        let opened = Managed::open(make().plain(), &mut fuel()).err();
        assert!(matches!(opened, Some(Error::Unmanaged | Error::Io)));
    }
}

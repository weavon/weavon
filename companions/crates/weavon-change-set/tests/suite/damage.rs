//! Lost, changed and interrupted entries of a managed directory.
use crate::common::*;
use std::sync::{Arc, Mutex};
use weavon_base::{BudgetError, Fuel};
use weavon_change_set::*;

const EIGHT: &str = "generations/00000000000000000008";

fn fail_before(world: &World, label: &'static str) -> Managed<Probe> {
    let probe = world.probe(move |when, op| {
        if when == When::Before && op == label {
            Act::Fail
        } else {
            Act::Go
        }
    });
    Managed::open(probe, &mut fuel()).unwrap()
}

/// A process that stops after the first operation with this label.
fn stop_after(world: &World, label: &'static str) -> Managed<Probe> {
    let mut stopped = false;
    let probe = world.probe(move |when, op| {
        if stopped {
            return Act::Fail;
        }
        stopped = when == When::After && op == label;
        Act::Go
    });
    Managed::open(probe, &mut fuel()).unwrap()
}

fn first_edit(world: &World) -> Edit {
    Edit::new(&pin(&mut world.create_at(7)), "edit")
}

/// Publish one more generation on top of the current one.
fn publish(world: &World, tag: &str) -> Edit {
    let edit = Edit::new(&world.pin(), tag);
    assert_eq!(edit.commit(&mut world.open()), Ok(edit.expected()));
    edit
}

fn recover(store: &mut Managed<Probe>, edit: &Edit) -> R<Option<Commit>> {
    store.recover(PROJECT, edit.binding(), &mut fuel())
}

/// Take an entry out of its place, as an operation behind the store does.
fn lose(world: &World, path: &str) {
    let to = format!("lost-{}", world.list("").len());
    world.disk().rename(path, &to, &mut fuel()).unwrap();
}

#[test]
fn an_unflushed_head_gives_no_answer() {
    for make in WORLDS {
        let world = make();
        let edit = first_edit(&world);
        let mut writer = fail_before(&world, "link heads/8");
        assert_eq!(
            edit.commit(&mut writer).unwrap().outcome,
            Outcome::SwapFailure
        );
        assert_eq!(recover(&mut world.open(), &edit), Ok(None));

        let mut linked = false;
        let probe = world.probe(move |when, op| {
            linked |= when == When::After && op == "link heads/8";
            if linked && op == "flush heads" {
                Act::Fail
            } else {
                Act::Go
            }
        });
        let mut writer = Managed::open(probe, &mut fuel()).unwrap();
        assert_eq!(edit.commit(&mut writer), Err(Error::Indeterminate));
        let mut reader = fail_before(&world, "flush heads");
        assert_eq!(recover(&mut reader, &edit), Err(Error::Indeterminate));
        assert_eq!(recover(&mut world.open(), &edit), Ok(Some(edit.expected())));
        assert_eq!(edit.commit(&mut world.open()), Ok(edit.expected()));
    }
}

#[test]
fn a_foreign_recovery_record_is_refused() {
    for make in WORLDS {
        let world = make();
        let edit = first_edit(&world);
        let key = format!("attempts/{}", edit.binding());
        let foreign = |world: &World| {
            let linked = world.disk().link("heads/first", &key, &mut fuel());
            assert_eq!(linked, Ok(true));
        };
        foreign(&world);
        assert_eq!(edit.commit(&mut world.open()), Err(Error::Unmanaged));
        assert_eq!(world.pin(), *edit.base.snapshot());
        assert!(world.list(EIGHT).is_empty());

        lose(&world, &key);
        assert_eq!(edit.commit(&mut world.open()), Ok(edit.expected()));
        lose(&world, &key);
        foreign(&world);
        assert_eq!(recover(&mut world.open(), &edit), Err(Error::Unmanaged));
        assert_eq!(edit.commit(&mut world.open()), Err(Error::Unmanaged));
    }
}

/// The generation that a binding published has to be complete. A healthy later
/// generation does not answer for it.
#[test]
fn recovery_reads_every_file_of_the_original_generation() {
    for make in WORLDS {
        for what in ["missing", "changed", "added", "no manifest", "no record"] {
            let world = make();
            first_edit(&world);
            let edit = publish(&world, "edit");
            publish(&world, "later");
            let dir = format!("{EIGHT}/{}", world.list(EIGHT)[0]);
            let paper = format!("{dir}/files/paper.tex");
            let mut disk = world.disk();
            match what {
                "missing" => lose(&world, &paper),
                "changed" => {
                    lose(&world, &paper);
                    assert_eq!(disk.create(&paper, b"other", &mut fuel()), Ok(true));
                }
                "added" => {
                    let path = format!("{dir}/files/optional.tex");
                    assert_eq!(disk.create(&path, b"other", &mut fuel()), Ok(true));
                }
                "no manifest" => lose(&world, &format!("{dir}/manifest.json")),
                _ => lose(&world, &format!("{dir}/pointer.json")),
            }
            let mut store = world.open();
            assert_eq!(recover(&mut store, &edit), Err(Error::Unmanaged), "{what}");
            assert_eq!(edit.commit(&mut store), Err(Error::Unmanaged), "{what}");
            assert_eq!(pin(&mut store).generation(), 9);
        }
    }
}

/// Copies with equal bytes are not the published files.
#[cfg(unix)]
#[test]
fn a_copied_head_is_another_file() {
    let copy = |from: &std::path::Path| {
        let temp = from.with_extension("copy");
        std::fs::copy(from, &temp).unwrap();
        std::fs::rename(&temp, from).unwrap();
    };
    let world = World::fs();
    let edit = first_edit(&world);
    let World::Fs(root) = &world else {
        unreachable!()
    };
    let head = root.0.join("heads/first");
    copy(&head);
    let mut store = world.open();
    let pinned = store.pin(PROJECT, &[], &mut fuel()).map(drop);
    assert_eq!(pinned, Err(Error::Unmanaged));
    assert_eq!(recover(&mut store, &edit), Err(Error::Unmanaged));
    assert_eq!(edit.commit(&mut store), Err(Error::Unmanaged));

    // Both names lead to one new file. The old pin still names the old file.
    let seven = "generations/00000000000000000007";
    let record = root.0.join(seven).join(&world.list(seven)[0]);
    std::fs::remove_file(&head).unwrap();
    copy(&record.join("pointer.json"));
    std::fs::hard_link(record.join("pointer.json"), &head).unwrap();
    assert_eq!(edit.commit(&mut store), Err(Error::Unmanaged));
    let again = Edit::new(&pin(&mut store), "edit");
    assert_eq!(again.base.digest(), edit.base.digest());
    assert_eq!(again.commit(&mut store), Ok(edit.expected()));
}

/// Each lost head before the last one stops every call that depends on the
/// history, on a new handle and on handles that were open before the loss.
#[test]
fn a_lost_head_stops_the_project() {
    for make in WORLDS {
        for lost in [8, 9, 10] {
            for loss in 1..=11 - lost {
                let world = make();
                let edit = first_edit(&world);
                let base = edit.base.snapshot().clone();
                let mut early = world.open();
                let mut edits: Vec<_> = (0..4).map(|n| publish(&world, &n.to_string())).collect();
                let mut late = world.open();
                for n in lost..lost + loss {
                    lose(&world, &format!("heads/{n:020}"));
                }
                let context = format!("{loss} from {lost}");
                let opened = Managed::open(world.plain(), &mut fuel()).err();
                assert_eq!(opened, Some(Error::Unmanaged), "{context}");
                let fork = edit.commit(&mut early);
                assert_eq!(fork.err(), Some(Error::Unmanaged), "{context}");
                let gone = edits.remove(lost as usize - 8);
                for store in [&mut early, &mut late] {
                    assert_eq!(recover(store, &gone), Err(Error::Unmanaged), "{context}");
                }
                if lost == 8 {
                    let host = files("host");
                    for store in [&mut early, &mut late] {
                        let result = store.admit(&base, "host", &sources(&host), &mut fuel());
                        assert_eq!(result, Err(Error::Unmanaged), "{context}");
                    }
                }
                assert_eq!(world.list("heads").len() as u64, 5 - loss, "{context}");
            }
        }
    }
}

/// The check comes right before the new head, so a loss during the work of the
/// writer counts too. When the head is back, the same call publishes.
#[test]
fn a_head_lost_during_the_work_stops_the_writer() {
    for make in WORLDS {
        for lost in ["heads/first", "heads/00000000000000000008"] {
            for admits in [false, true] {
                let world = make();
                first_edit(&world);
                publish(&world, "8");
                publish(&world, "9");
                let base = world.pin();
                let edit = Edit::new(&base, "10");
                let heads = world.list("heads");
                let (other, mut armed) = (world.clone(), true);
                let probe = world.probe(move |when, op| {
                    if armed && when == When::Before && op.starts_with("make_dir generations/10/") {
                        armed = false;
                        other.disk().rename(lost, "lost", &mut fuel()).unwrap();
                    }
                    Act::Go
                });
                let mut store = Managed::open(probe, &mut fuel()).unwrap();
                let mut write = || {
                    if admits {
                        store.admit(&base, "host", &sources(&files("host")), &mut fuel())
                    } else {
                        edit.commit(&mut store)
                            .map(|commit| assert_eq!(commit, edit.expected()))
                    }
                };
                assert_eq!(write(), Err(Error::Unmanaged), "{lost} {admits}");
                assert_eq!(world.list("heads").len(), heads.len() - 1);
                world.disk().rename("lost", lost, &mut fuel()).unwrap();
                assert_eq!(world.list("heads"), heads);
                assert_eq!(write(), Ok(()), "{lost} {admits}");
                assert_eq!(world.pin().generation(), 10);
            }
        }
    }
}

/// The first head also belongs to the history. A second creation must not put a
/// new one under the later heads.
#[test]
fn a_lost_first_head_cannot_be_created_again() {
    for make in WORLDS {
        for generation in [6, 7, 9] {
            let world = make();
            first_edit(&world);
            publish(&world, "edit");
            lose(&world, "heads/first");
            let created = create(world.plain(), generation).map(drop);
            assert_eq!(created, Err(Error::Unmanaged), "{generation}");
            assert_eq!(world.list("heads"), ["00000000000000000008"]);
        }
    }
}

/// Another writer can add entries while a listing runs.
#[test]
fn a_listing_can_miss_a_new_head() {
    struct Misses(Probe, &'static [&'static str]);
    impl Disk for Misses {
        fn read(&mut self, path: &str, f: &mut Fuel) -> R<Option<Found>> {
            self.0.read(path, f)
        }
        fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> R<V<String>> {
            let mut out = V::new();
            for name in self.0.list(path, limit, f)?.into_vec() {
                if !self.1.contains(&&*name) {
                    out.push(name, f)?;
                }
            }
            Ok(out)
        }
        fn create(&mut self, path: &str, bytes: &[u8], f: &mut Fuel) -> R<bool> {
            self.0.create(path, bytes, f)
        }
        fn make_dir(&mut self, path: &str, f: &mut Fuel) -> R<bool> {
            self.0.make_dir(path, f)
        }
        fn flush(&mut self, path: &str) -> R<()> {
            self.0.flush(path)
        }
        fn link(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<bool> {
            self.0.link(from, to, f)
        }
        fn rename(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<()> {
            self.0.rename(from, to, f)
        }
        fn lock(&mut self) -> R<()> {
            self.0.lock()
        }
        fn unlock(&mut self) {
            self.0.unlock();
        }
    }
    let world = World::mem();
    first_edit(&world);
    for tag in ["8", "9", "10", "11"] {
        publish(&world, tag);
    }
    for missed in [
        &["00000000000000000008", "00000000000000000009"][..],
        &["00000000000000000010"],
        &["00000000000000000011"],
    ] {
        let mut store = Managed::open(Misses(world.plain(), missed), &mut fuel()).unwrap();
        assert_eq!(pin(&mut store).generation(), 11);
    }
}

/// A creation that never published leaves a directory for a later generation.
/// That is not a lost head.
#[test]
fn the_rest_of_another_creation_is_not_a_gap() {
    for make in WORLDS {
        let world = make();
        let probe = world.probe(|when, op| {
            if when == When::Before && op == "link heads/first" {
                Act::Fail
            } else {
                Act::Go
            }
        });
        assert_eq!(create(probe, 9).err(), Some(Error::Io));
        assert_eq!(world.list("generations"), ["00000000000000000009"]);
        let edit = first_edit(&world);
        assert_eq!(edit.commit(&mut world.open()), Ok(edit.expected()));
        for tag in ["9", "10"] {
            publish(&world, tag);
        }
        assert_eq!(world.pin().generation(), 10);
    }
}

/// Answers the question about another generation in a fixed way.
struct Host<'a>(R<String>, &'a mut dyn FnMut());
impl Readback for Host<'_> {
    fn validate(&mut self, _: &Snapshot, _: &[Stage], _: &mut Fuel) -> R<()> {
        self.1();
        Ok(())
    }
    fn reanalyze(&mut self, _: &Snapshot, _: &mut Fuel) -> R<String> {
        self.0.clone()
    }
}

/// The store does not know what an analysis finds in other files.
#[test]
fn a_stale_tree_needs_the_analysis_of_the_new_files() {
    let budget = Error::Budget(BudgetError::StepsExhausted);
    for make in WORLDS {
        for late in [false, true] {
            for (answer, error) in [
                (None, None),
                (Some(Err(Error::Reanalyze)), Some(Error::Reanalyze)),
                (Some(Err(Error::Io)), Some(Error::Reanalyze)),
                (Some(Err(budget)), Some(budget)),
                (Some(Ok("{}".into())), Some(Error::Reanalyze)),
            ] {
                let world = make();
                let edit = first_edit(&world);
                let old = read_set(edit.base.snapshot());
                let mut kept = files("base");
                kept.retain(|(id, _)| *id != "paper.pdf");
                let mut change = || {
                    let sources = sources(&kept);
                    let base = edit.base.snapshot();
                    world
                        .open()
                        .admit(base, "r8", &sources, &mut fuel())
                        .unwrap();
                };
                let mut nothing = || {};
                let run: &mut dyn FnMut() = if late {
                    &mut change
                } else {
                    change();
                    &mut nothing
                };
                let writes = edit.writes();
                let mut store = world.open();
                let answer = match answer {
                    Some(answer) => answer,
                    None => Ok(analysis(&{
                        let probe = make();
                        let mut other = probe.create_at(7);
                        let base = pin(&mut other);
                        let sources = sources(&kept);
                        other.admit(&base, "r8", &sources, &mut fuel()).unwrap();
                        pin(&mut other)
                    })),
                };
                let tree = answer
                    .as_ref()
                    .map(|reads| sha(format!(r#"["r8",8,{reads}]"#).as_bytes()));
                let mut host = Host(answer.clone(), run);
                let result = store.commit(edit.attempt(&writes), &mut host, &mut fuel());
                match error {
                    Some(error) => assert_eq!(result, Err(error)),
                    None => {
                        let commit = result.unwrap();
                        assert_eq!(commit.outcome, Outcome::Refused(Refusal::StaleRead));
                        assert_eq!(Ok(commit.rechecked_tree), tree);
                        assert_kept(&commit, edit.base.snapshot());
                    }
                }
                // The analysis of the base has the wrong files.
                let mut nothing = || {};
                let mut wrong = Host(Ok(old), &mut nothing);
                let result = store.commit(edit.attempt(&writes), &mut wrong, &mut fuel());
                assert_eq!(result, Err(Error::Reanalyze));
                assert_eq!(world.pin().generation(), 8);
                assert_eq!(world.list(EIGHT).len(), 1);
                assert_eq!(world.list("quarantine").len(), usize::from(late));
                assert_eq!(recover(&mut store, &edit), Ok(None));
            }
        }
    }
}

/// A candidate for a generation without a head can belong to a live writer. A
/// head proves that every other candidate lost.
#[test]
fn a_dead_candidate_leaves_when_its_generation_has_a_head() {
    let interrupted = "create generations/8/candidate.0/files/data.xlsx";
    for make in WORLDS {
        let counts = |world: &World| (world.list(EIGHT).len(), world.list("quarantine").len());
        let orphan = || {
            let world = make();
            let edit = first_edit(&world);
            edit.commit(&mut stop_after(&world, interrupted))
                .unwrap_err();
            assert_eq!(recover(&mut world.open(), &edit), Ok(None));
            assert_eq!(counts(&world), (1, 0), "a live writer can own it");
            (world, edit)
        };
        let (world, edit) = orphan();
        assert_eq!(edit.commit(&mut world.open()), Ok(edit.expected()));
        assert_eq!(counts(&world), (1, 1));

        let (world, edit) = orphan();
        let host = files("host");
        let base = edit.base.snapshot();
        world
            .open()
            .admit(base, "host", &sources(&host), &mut fuel())
            .unwrap();
        assert_eq!(counts(&world), (1, 1));

        // The winner stops before its own cleanup. Each next call can do it.
        let after: [fn(&World, &Edit); 3] = [
            |world, edit| {
                let found = recover(&mut world.open(), edit);
                assert_eq!(found, Ok(Some(edit.expected())));
            },
            |world, _| drop(publish(world, "next")),
            |world, _| {
                let host = files("host");
                let base = world.pin();
                world
                    .open()
                    .admit(&base, "host", &sources(&host), &mut fuel())
                    .unwrap();
            },
        ];
        for next in after {
            let (world, edit) = orphan();
            let mut writer = stop_after(&world, "flush heads");
            assert!(edit.commit(&mut writer).is_err());
            let mut writer = stop_after(&world, "link heads/8");
            assert_eq!(edit.commit(&mut writer), Err(Error::Indeterminate));
            assert_eq!(counts(&world), (2, 0));
            next(&world, &edit);
            assert_eq!(counts(&world), (1, 1));
        }
    }
}

/// Leave `count` dead candidates in generation 8, and publish that generation.
fn backlog(world: &World, count: usize) -> Edit {
    let edit = first_edit(world);
    let probe = world.probe(|when, op| {
        let fails = op == "link heads/8" || op.starts_with("rename");
        if when == When::Before && fails {
            Act::Fail
        } else {
            Act::Go
        }
    });
    let mut store = Managed::open(probe, &mut fuel()).unwrap();
    for _ in 0..count {
        let commit = edit.commit(&mut store).unwrap();
        assert_eq!(commit.outcome, Outcome::SwapFailure);
    }
    let probe = world.probe(|when, op| {
        if when == When::Before && op.starts_with("rename") {
            Act::Fail
        } else {
            Act::Go
        }
    });
    let mut store = Managed::open(probe, &mut fuel()).unwrap();
    assert_eq!(edit.commit(&mut store), Ok(edit.expected()));
    assert_eq!(world.list(EIGHT).len(), count + 1);
    edit
}

/// One recovery with any binding cleans each generation that has a head. The
/// next generation has none, so its candidate can still win.
#[test]
fn recovery_cleans_every_published_generation() {
    for make in WORLDS {
        let world = make();
        let old = backlog(&world, 150);
        for tag in ["9", "10"] {
            publish(&world, tag);
        }
        let last = Edit::new(&world.pin(), "11");
        let mut writer = stop_after(&world, "make_dir generations/11/candidate.0");
        last.commit(&mut writer).unwrap_err();
        let eleven = "generations/00000000000000000011";
        // The next commit moved one batch. More than one batch is left.
        assert!(world.list(EIGHT).len() > 65);

        assert_eq!(recover(&mut world.open(), &last), Ok(None));
        assert_eq!(world.list(EIGHT).len(), 1);
        assert_eq!(world.list("quarantine").len(), 150);
        assert_eq!(world.list(eleven).len(), 1);
        assert_eq!(recover(&mut world.open(), &old), Ok(Some(old.expected())));
        assert_eq!(last.commit(&mut world.open()), Ok(last.expected()));
    }
}

/// The caller pays for one batch of dead candidates, however many there are.
#[test]
fn a_backlog_does_not_use_up_the_budget_of_a_commit() {
    let cost = |count| {
        let world = World::mem();
        backlog(&world, count);
        let next = Edit::new(&world.pin(), "next");
        let mut f = fuel();
        let before = f.bytes_left();
        let commit = world.open().commit(
            next.attempt(&next.writes()),
            &mut Independent(&next),
            &mut f,
        );
        assert_eq!(commit, Ok(next.expected()));
        before - f.bytes_left()
    };
    // The other 300 names would need more than this if the call listed them.
    assert!(cost(400) < cost(100) + 300 * size_of::<String>());
}

/// The store tries again after a failed move and keeps the first result.
#[test]
fn a_failed_quarantine_does_not_change_the_result() {
    for make in WORLDS {
        let world = make();
        let edit = first_edit(&world);
        let probe = world.probe(|when, op| {
            let fails = op == "link heads/8" || op.starts_with("rename");
            if when == When::Before && fails {
                Act::Fail
            } else {
                Act::Go
            }
        });
        let counts = || (world.list(EIGHT).len(), world.list("quarantine").len());
        let mut store = Managed::open(probe, &mut fuel()).unwrap();
        for dead in 1..=2 {
            let commit = edit.commit(&mut store).unwrap();
            assert_eq!(commit.outcome, Outcome::SwapFailure);
            assert_eq!(counts(), (dead, 0));
        }

        // One failed move does not keep the other candidate in place.
        let mut moves = 0;
        let probe = world.probe(move |when, op| {
            let is_move = when == When::Before && op.starts_with("rename");
            moves += u32::from(is_move);
            if is_move && moves == 1 {
                Act::Fail
            } else {
                Act::Go
            }
        });
        let mut store = Managed::open(probe, &mut fuel()).unwrap();
        assert_eq!(edit.commit(&mut store), Ok(edit.expected()));
        assert_eq!(counts(), (2, 1));
        assert_eq!(recover(&mut world.open(), &edit), Ok(Some(edit.expected())));
        assert_eq!(counts(), (1, 2));
    }
}

#[test]
fn a_quarantined_candidate_needs_few_questions() {
    struct Reject;
    impl Readback for Reject {
        fn validate(&mut self, _: &Snapshot, _: &[Stage], _: &mut Fuel) -> R<()> {
            Err(Error::Reanalyze)
        }
    }
    let world = World::mem();
    let edit = first_edit(&world);
    let writes = edit.writes();
    let questions = Arc::new(Mutex::new(0));
    let count = questions.clone();
    let probe = world.probe(move |when, op| {
        *count.lock().unwrap() +=
            u32::from(when == When::Before && op.starts_with("read quarantine"));
        Act::Go
    });
    let mut store = Managed::open(probe, &mut fuel()).unwrap();
    for n in 1..=2000_usize {
        let result = store.commit(edit.attempt(&writes), &mut Reject, &mut fuel());
        assert_eq!(result, Err(Error::Reanalyze));
        let asked = std::mem::take(&mut *questions.lock().unwrap());
        assert!(asked <= 2 * n.ilog2() + 2, "{asked} questions for {n}");
        assert_eq!(world.list("quarantine").len(), n);
    }
}

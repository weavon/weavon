use crate::common::*;
use std::{
    collections::BTreeSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use weavon_change_set::*;

/// A disk whose process dies when its pointer is durable. The losing candidate
/// then keeps its place, and only the exclusive link can refuse it.
fn dies_after_winning(world: &World) -> Managed<Probe> {
    let mut won = false;
    let probe = world.probe(move |when, label| {
        if won && label != "flush heads" {
            return Act::Fail;
        }
        won |= when == When::After && label == "link heads/8";
        Act::Go
    });
    Managed::open(probe, &mut fuel()).unwrap()
}

/// Run a whole rival commit before one operation of the first commit.
///
/// Memory worlds have no writer lock. File worlds have a lease of 20 ms, which
/// the rival waits out when the first writer holds the lock.
fn preempt(make: fn() -> World, rival_tag: &'static str) {
    preempt_at_each_operation(make, rival_tag, |world, edit| {
        edit.commit(&mut world.open())
    });
    preempt_at_each_operation(make, rival_tag, |world, edit| {
        edit.commit(&mut dies_after_winning(world))
    });
}

fn preempt_at_each_operation(
    make: fn() -> World,
    rival_tag: &'static str,
    commit: fn(&World, &Edit) -> R<Commit>,
) {
    for at in 0.. {
        let world = make();
        let base = pin(&mut world.create_at(7));
        let first = Edit::new(&base, "first");
        let rival = Arc::new(Edit::new(&base, rival_tag));
        let result = Arc::new(Mutex::new(None));
        let (out, other, inner) = (result.clone(), rival.clone(), world.clone());
        let mut count = 0;
        let probe = world.probe(move |when, _| {
            if when == When::Before {
                if count == at + OPEN {
                    *out.lock().unwrap() = Some(commit(&inner, &other).unwrap());
                }
                count += 1;
            }
            Act::Go
        });
        let mine = first
            .commit(&mut Managed::open(probe, &mut fuel()).unwrap())
            .unwrap();
        let Some(theirs) = result.lock().unwrap().take() else {
            assert!(at > 60, "the first commit has only {at} operations");
            return;
        };
        let now = world.pin();
        assert_eq!(now.generation(), 8, "operation {at}");
        assert_eq!(world.list("heads"), ["00000000000000000008", "first"]);
        if rival_tag == "first" {
            assert_eq!((&mine, &theirs), (&first.expected(), &first.expected()));
            first.assert_visible(&now);
        } else {
            let (winner, commit, loser, refused) = if mine.outcome == Outcome::Published {
                (&first, &mine, &*rival, &theirs)
            } else {
                (&*rival, &theirs, &first, &mine)
            };
            assert_eq!(commit, &winner.expected(), "operation {at}");
            winner.assert_visible(&now);
            assert_eq!(refused.outcome, Outcome::Refused(Refusal::StaleRead));
            assert!(refused.staged.is_empty());
            assert_kept(refused, &base);
            let mut store = world.open();
            let mut find = |edit: &Edit| store.recover(PROJECT, edit.binding(), &mut fuel());
            assert_eq!(find(winner), Ok(Some(winner.expected())));
            assert_eq!(find(loser), Ok(None));
        }
        let candidates = world.list("generations/00000000000000000008");
        assert_eq!(candidates.len(), 1, "operation {at}");
    }
}

#[test]
fn a_rival_can_commit_before_each_memory_operation() {
    preempt(World::mem, "rival");
}
#[cfg(unix)]
#[test]
fn a_rival_can_commit_before_each_file_operation() {
    preempt(World::fs, "rival");
}
#[test]
fn the_same_attempt_can_run_before_each_memory_operation() {
    preempt(World::mem, "first");
}
#[cfg(unix)]
#[test]
fn the_same_attempt_can_run_before_each_file_operation() {
    preempt(World::fs, "first");
}

const COMMITS: usize = 25;

/// Two writers and two readers, each with its own handle.
fn race(world: World) {
    world.create_at(7);
    let done = Arc::new(AtomicBool::new(false));
    let readers: Vec<_> = (0..2)
        .map(|_| {
            let (world, done) = (world.clone(), done.clone());
            thread::spawn(move || {
                let mut store = world.open();
                let mut seen = vec![pin(&mut store)];
                while !done.load(Ordering::Relaxed) {
                    let now = pin(&mut store);
                    let before = seen.last().unwrap();
                    assert!(now.generation() >= before.generation());
                    if now.generation() > before.generation() {
                        seen.push(now);
                    }
                }
                seen
            })
        })
        .collect();
    let writers: Vec<_> = (0..2)
        .map(|writer| {
            let world = world.clone();
            thread::spawn(move || {
                let mut store = world.open();
                let mut won = vec![];
                for n in 0.. {
                    if won.len() == COMMITS {
                        break;
                    }
                    let edit = Edit::new(&pin(&mut store), &format!("writer {writer} try {n}"));
                    let commit = edit.commit(&mut store).unwrap();
                    match commit.outcome {
                        Outcome::Published => won.push((edit, commit)),
                        Outcome::Refused(Refusal::StaleRead) => assert!(commit.staged.is_empty()),
                        outcome => panic!("{outcome:?}"),
                    }
                }
                won
            })
        })
        .collect();
    let won: Vec<_> = writers
        .into_iter()
        .flat_map(|w| w.join().unwrap())
        .collect();
    done.store(true, Ordering::Relaxed);

    let generations: BTreeSet<_> = won.iter().map(|(_, c)| c.visible_generation).collect();
    let last = 7 + 2 * COMMITS as u64;
    assert_eq!(generations, (8..=last).collect());
    assert_eq!(world.pin().generation(), last);
    let mut store = world.open();
    for (edit, commit) in &won {
        assert_eq!(commit, &edit.expected());
        let found = store.recover(PROJECT, edit.binding(), &mut fuel());
        assert_eq!(found.unwrap().as_ref(), Some(commit));
    }
    for reader in readers {
        let seen = reader.join().unwrap();
        assert!(seen.len() > 1);
        for s in &seen[1..] {
            let owner = won
                .iter()
                .find(|(_, c)| c.visible_generation == s.generation());
            owner.unwrap().0.assert_visible(s);
        }
    }
}

#[test]
fn readers_see_whole_generations_in_memory() {
    race(World::mem());
}
#[cfg(unix)]
#[test]
fn readers_see_whole_generations_on_disk() {
    race(World::fs());
}

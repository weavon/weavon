use crate::common::*;
use std::sync::{Arc, Mutex};
use weavon_base::{BudgetError, Fuel};
use weavon_change_set::*;

/// What a fault does to the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// One operation reports an error and the process continues.
    Error(When),
    /// The process stops here. Nothing after this point reaches the disk.
    Stop(When),
}
const FAULTS: [Fault; 4] = [
    Fault::Error(When::Before),
    Fault::Error(When::After),
    Fault::Stop(When::Before),
    Fault::Stop(When::After),
];

type Log = Arc<Mutex<Vec<String>>>;

/// A disk that records each operation.
fn recorded(world: &World) -> (Probe, Log) {
    let log = Log::default();
    let out = log.clone();
    let probe = world.probe(move |when, label| {
        if when == When::Before {
            out.lock().unwrap().push(label.into());
        }
        Act::Go
    });
    (probe, log)
}

/// A disk that applies `fault` at operation `at`.
fn faulty(world: &World, at: usize, fault: Fault) -> Probe {
    let (mut count, mut stopped) = (0, false);
    world.probe(move |when, _| {
        let here = count == at;
        // A fault before the operation also ends it.
        let ends = when == When::After || here && fault == Fault::Error(When::Before);
        count += usize::from(ends);
        match fault {
            Fault::Error(w) if here && w == when => Act::Fail,
            Fault::Stop(w) => {
                stopped |= here && w == when;
                if stopped { Act::Fail } else { Act::Go }
            }
            Fault::Error(_) => Act::Go,
        }
    })
}

fn base(world: &World) -> Edit {
    Edit::new(&pin(&mut world.create_at(7)), "edit")
}

/// Each disk operation of one undisturbed commit.
fn operations(world: &World) -> Vec<String> {
    let edit = base(world);
    let (probe, log) = recorded(world);
    let mut store = Managed::open(probe, &mut fuel()).unwrap();
    assert_eq!(edit.commit(&mut store), Ok(edit.expected()));
    log.lock().unwrap().split_off(OPEN)
}

/// The result that the contract gives to an error at one operation.
fn required(ops: &[String], at: usize, when: When) -> Result<&'static str, Error> {
    let op = ops[at].as_str();
    let position = |label: &str| ops.iter().position(|x| x == label).unwrap();
    let claim = position("make_dir generations/8");
    let relock = ops.iter().rposition(|x| x == "lock").unwrap();
    let swap = position("link heads/8");
    let released = ops.iter().position(|x| x == "unlock").unwrap();
    if at < claim {
        let sweep = ops[..released]
            .iter()
            .rposition(|x| x == "read heads/first")
            .unwrap();
        return if at >= sweep {
            Ok("published")
        } else {
            Err(Error::Io)
        };
    }
    if at < relock {
        for (i, name) in WRITES.iter().enumerate() {
            let file = format!("generations/8/candidate.0/files/{name}");
            if op == format!("create {file}")
                || op == format!("read {file}")
                    && at < position("create generations/8/candidate.0/files/deck.pptx")
            {
                return Ok(["stage 0", "stage 1", "stage 2"][i]);
            }
        }
        return Ok(if op.starts_with("make_dir") {
            "stage 0"
        } else {
            "swap"
        });
    }
    match (at.cmp(&swap), when) {
        (std::cmp::Ordering::Less, _) => Err(Error::Io),
        (std::cmp::Ordering::Equal, When::Before) => Ok("swap"),
        (std::cmp::Ordering::Equal, When::After) => Ok("published"),
        _ if at == swap + 1 => Err(Error::Indeterminate),
        _ => Ok("published"),
    }
}

fn describe(result: &R<Commit>) -> Result<&'static str, Error> {
    result.as_ref().map_err(|e| *e).map(|c| match c.outcome {
        Outcome::Published => "published",
        Outcome::SwapFailure => "swap",
        Outcome::StageFailure { .. } => ["stage 0", "stage 1", "stage 2"][c.staged.len()],
        Outcome::Refused(_) | Outcome::Unchanged => "refused",
    })
}

/// Everything that must hold after any interruption of `edit`.
fn assert_recovers(world: &World, edit: &Edit, result: &R<Commit>, context: &str) {
    let old = edit.base.snapshot();
    let now = world.pin();
    let published = now.generation() == 8;
    if published {
        edit.assert_visible(&now);
    } else {
        assert_eq!(&now, old, "{context}");
    }
    match result {
        Ok(c) => {
            assert_eq!(published, c.outcome == Outcome::Published, "{context}");
            assert_eq!(c.rechecked_tree, edit.base.digest());
            if published {
                assert_eq!(c, &edit.expected(), "{context}");
            } else {
                assert_kept(c, old);
                let complete = edit.expected().staged;
                assert_eq!(*c.staged, complete[..c.staged.len()], "{context}");
                match &c.outcome {
                    Outcome::StageFailure { failed_file } => {
                        assert_eq!(failed_file, WRITES[c.staged.len()], "{context}");
                    }
                    outcome => {
                        assert_eq!(outcome, &Outcome::SwapFailure, "{context}");
                        assert_eq!(c.staged.len(), WRITES.len(), "{context}");
                    }
                }
            }
        }
        Err(Error::Indeterminate) => {}
        Err(_) => assert!(!published, "{context}"),
    }
    let (probe, log) = recorded(world);
    let mut store = Managed::open(probe, &mut fuel()).unwrap();
    let found = store.recover(PROJECT, edit.binding(), &mut fuel()).unwrap();
    assert_eq!(found, published.then(|| edit.expected()), "{context}");
    assert_eq!(edit.commit(&mut store), Ok(edit.expected()), "{context}");
    let creates = log
        .lock()
        .unwrap()
        .iter()
        .filter(|x| x.starts_with("create"))
        .count();
    // Five files, the manifest and the pointer record, or nothing at all.
    assert_eq!(
        creates,
        if published { 0 } else { NAMES.len() + 2 },
        "{context}"
    );
    edit.assert_visible(&world.pin());
    if !published {
        assert_eq!(
            world.list("generations/00000000000000000008").len(),
            1,
            "{context}"
        );
    }
    assert_eq!(
        world.list("heads"),
        ["00000000000000000008", "first"],
        "{context}"
    );
}

#[test]
fn each_memory_operation_can_fail_or_be_the_last_one() {
    interrupt_each_operation(World::mem);
}
#[cfg(unix)]
#[test]
fn each_file_operation_can_fail_or_be_the_last_one() {
    interrupt_each_operation(World::fs);
}
fn interrupt_each_operation(make: fn() -> World) {
    let ops = operations(&make());
    assert_eq!(ops, operations(&World::model()));
    for at in 0..ops.len() {
        for fault in FAULTS {
            let world = make();
            let edit = base(&world);
            let probe = faulty(&world, OPEN + at, fault);
            let mut store = Managed::open(probe, &mut fuel()).unwrap();
            let result = edit.commit(&mut store);
            let context = format!("{fault:?} at {at} {}", ops[at]);
            if let Fault::Error(when) = fault {
                let required = required(&ops, at, when);
                assert_eq!(describe(&result), required, "{context}");
                println!("{at}\t{}\t{when:?}\t{required:?}", ops[at]);
            }
            assert_recovers(&world, &edit, &result, &context);
        }
    }
}

/// A small generator, so that each run cuts the power in the same places.
fn coin(mut seed: u64) -> impl FnMut() -> bool {
    move || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        seed >> 63 == 1
    }
}

fn cut_power(world: &World, seed: u64) {
    let World::Model(disk) = world else {
        unreachable!("only the model can lose power")
    };
    let mut disk = disk.lock().unwrap();
    match seed {
        0 => disk.power_loss(|| false),
        1 => disk.power_loss(|| true),
        _ => disk.power_loss(coin(seed)),
    }
}
const SEEDS: std::ops::Range<u64> = 0..34;

#[test]
fn power_can_fail_before_each_operation() {
    cut_power_at_each_operation(When::Before);
}
#[test]
fn power_can_fail_after_each_operation() {
    cut_power_at_each_operation(When::After);
}
fn cut_power_at_each_operation(when: When) {
    let ops = operations(&World::model());
    for (at, op) in ops.iter().enumerate() {
        for seed in SEEDS {
            let world = World::model();
            let edit = base(&world);
            let probe = faulty(&world, OPEN + at, Fault::Stop(when));
            let mut store = Managed::open(probe, &mut fuel()).unwrap();
            edit.commit(&mut store).ok();
            cut_power(&world, seed);
            let context = format!("power {when:?} {at} {op} seed {seed}");
            assert_recovers(&world, &edit, &Err(Error::Indeterminate), &context);
        }
    }
}

#[test]
fn a_reported_commit_and_a_pinned_generation_survive_power_loss() {
    let ops = operations(&World::model());
    let swap = ops.iter().position(|x| x == "link heads/8").unwrap();
    for seed in SEEDS {
        let world = World::model();
        let edit = base(&world);
        assert_eq!(edit.commit(&mut world.open()), Ok(edit.expected()));
        cut_power(&world, seed);
        assert_recovers(&world, &edit, &Ok(edit.expected()), "reported");

        let world = World::model();
        let edit = base(&world);
        let probe = faulty(&world, OPEN + swap, Fault::Stop(When::After));
        edit.commit(&mut Managed::open(probe, &mut fuel()).unwrap())
            .unwrap_err();
        let reader = world.pin();
        assert_eq!(reader.generation(), 8);
        cut_power(&world, seed);
        assert_eq!(world.pin(), reader);
    }
}

/// The known-bad control for the two tests above.
#[test]
fn the_power_model_notices_each_missing_flush() {
    let ops = operations(&World::model());
    let claim = ops.iter().position(|x| x.starts_with("make_dir")).unwrap();
    let swap = ops.iter().position(|x| x == "link heads/8").unwrap();
    let relock = ops.iter().rposition(|x| x == "lock").unwrap();
    let flushes: Vec<_> = (claim..swap + 2)
        .filter(|i| ops[*i].starts_with("flush") && !(relock..swap).contains(i))
        .collect();
    assert_eq!(flushes.len(), NAMES.len() + 8);
    for skipped in flushes {
        let world = World::model();
        let edit = base(&world);
        let mut count = 0;
        let probe = world.probe(move |when, _| {
            let here = count == OPEN + skipped;
            count += usize::from(when == When::After || here);
            if here { Act::Skip } else { Act::Go }
        });
        let mut store = Managed::open(probe, &mut fuel()).unwrap();
        assert_eq!(edit.commit(&mut store), Ok(edit.expected()));
        cut_power(&world, 0);
        let mut store = world.open();
        let pinned = store.pin(PROJECT, &["optional.tex"], &mut fuel());
        let found = store.recover(PROJECT, edit.binding(), &mut fuel());
        let intact =
            pinned.is_ok_and(|s| s.generation() == 8) && found == Ok(Some(edit.expected()));
        assert!(!intact, "nothing needs {}", ops[skipped]);
    }
}

#[test]
fn creation_finishes_after_each_interruption() {
    let (probe, log) = recorded(&World::model());
    create(probe, 7).unwrap();
    let ops = log.lock().unwrap().clone();
    for (at, op) in ops.iter().enumerate() {
        for fault in FAULTS {
            for make in WORLDS.into_iter().chain([World::model as fn() -> World]) {
                for seed in SEEDS {
                    let world = make();
                    create(faulty(&world, at, fault), 7).ok();
                    if let World::Model(_) = &world {
                        cut_power(&world, seed);
                    }
                    let context = format!("{fault:?} at {at} {op} seed {seed}");
                    match Managed::open(world.plain(), &mut fuel()) {
                        Ok(mut store) => assert_eq!(pin(&mut store).generation(), 7, "{context}"),
                        Err(e) => {
                            assert!(matches!(e, Error::Unmanaged | Error::Io), "{context} {e}")
                        }
                    }
                    let base = pin(&mut world.create_at(7));
                    assert_eq!(
                        base.bytes("paper.tex").unwrap(),
                        content("paper.tex", "base")
                    );
                    assert_eq!(world.list("heads"), ["first"], "{context}");
                    if !matches!(&world, World::Model(_)) {
                        break;
                    }
                }
            }
        }
    }
}

struct Verdict(Error);
impl Readback for Verdict {
    fn validate(&mut self, _: &Snapshot, _: &[Stage], _: &mut Fuel) -> R<()> {
        Err(self.0)
    }
}

#[test]
fn a_failed_readback_publishes_nothing() {
    for make in WORLDS {
        for (given, required) in [
            (Error::Invalid, Error::Reanalyze),
            (Error::Io, Error::Reanalyze),
            (Error::Indeterminate, Error::Reanalyze),
            (
                Error::Budget(BudgetError::StepsExhausted),
                Error::Budget(BudgetError::StepsExhausted),
            ),
        ] {
            let world = make();
            let edit = base(&world);
            let writes = edit.writes();
            let result =
                world
                    .open()
                    .commit(edit.attempt(&writes), &mut Verdict(given), &mut fuel());
            assert_eq!(result, Err(required));
            assert!(world.list("generations/00000000000000000008").is_empty());
            assert_eq!(world.list("quarantine").len(), 1);
            assert_recovers(&world, &edit, &result, "readback");
        }
    }
}

#[test]
fn a_budget_that_runs_out_never_hides_a_publication() {
    let world = World::mem();
    let edit = base(&world);
    let writes = edit.writes();
    let mut used = fuel();
    let (steps, bytes) = (used.steps_left(), used.bytes_left());
    let mut store = world.open();
    store
        .commit(edit.attempt(&writes), &mut no_check(), &mut used)
        .unwrap();
    let (steps, bytes) = (steps - used.steps_left(), bytes - used.bytes_left());
    let cuts = 400;
    for i in 0..=cuts {
        for f in [
            Fuel::new(1 << 30, steps * i / cuts, 32),
            Fuel::new(bytes * i / cuts, usize::MAX, 32),
        ] {
            let mut f = f;
            let world = World::mem();
            let edit = base(&world);
            let writes = edit.writes();
            let result = world
                .open()
                .commit(edit.attempt(&writes), &mut no_check(), &mut f);
            match &result {
                Ok(c) => assert_eq!((c, i), (&edit.expected(), cuts)),
                Err(e) => assert!(matches!(e, Error::Budget(_)), "{e}"),
            }
            assert_recovers(&world, &edit, &result, "budget");
        }
    }
}

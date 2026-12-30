//! Time one workload over a project of five files.
//!
//! `benchmark commit|recover|pin|memory ROUNDS DIRECTORY`. The directory must be
//! empty and `memory` ignores it. Each answer is compared with the expected one,
//! so a round without work fails.

use std::{fmt::Write as _, hint::black_box, time::Instant};
use weavon_base::{Fuel, hash::Sha256};
use weavon_change_set::*;

const PROJECT: &str = "project.benchmark";
const FILES: [(&str, usize); 5] = [
    ("data.xlsx", 80 << 10),
    ("deck.pptx", 2 << 20),
    ("paper.pdf", 400 << 10),
    ("paper.tex", 40 << 10),
    ("report.docx", 120 << 10),
];
const CHANGED: [usize; 3] = [0, 2, 3];

fn fuel() -> Fuel {
    Fuel::new(usize::MAX, usize::MAX, 32)
}

/// Bytes that differ in each file and round.
fn content(file: usize, round: usize) -> Vec<u8> {
    let mut x = ((file as u32 + 1) * 0x9e37_79b9) ^ round as u32;
    let next = |_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x.to_le_bytes()
    };
    (0..FILES[file].1 / 4).flat_map(next).collect()
}

fn read_set(s: &Snapshot) -> R<String> {
    let mut rows = String::new();
    for id in s.present() {
        let r = s.revision(id)?;
        let comma = if rows.is_empty() { "" } else { "," };
        write!(
            rows,
            r#"{comma}{{"analysis":{{"segmentation_version":"{}"}},"digest":"{}","source_id":"{id}"}}"#,
            r.segmentation_version, r.digest
        )
        .map_err(|_| Error::Invalid)?;
    }
    Ok(format!(
        r#"{{"absent":[],"project_id":"{PROJECT}","revisions":[{rows}]}}"#
    ))
}

struct Compare<'a>(&'a [(usize, Vec<u8>)]);
impl Readback for Compare<'_> {
    fn validate(&mut self, candidate: &Snapshot, _: &[Stage], _: &mut Fuel) -> R<()> {
        for (file, bytes) in self.0 {
            if candidate.bytes(FILES[*file].0)? != bytes {
                return Err(Error::Reanalyze);
            }
        }
        Ok(())
    }
}

/// The charges of the timed calls.
#[derive(Default)]
struct Cost {
    seconds: f64,
    steps: usize,
    bytes: usize,
}
impl Cost {
    fn time<X>(&mut self, work: impl FnOnce(&mut Fuel) -> R<X>) -> R<X> {
        let mut f = fuel();
        let start = Instant::now();
        let result = black_box(work(&mut f));
        self.seconds += start.elapsed().as_secs_f64();
        self.steps += usize::MAX - f.steps_left();
        self.bytes += usize::MAX - f.bytes_left();
        result
    }
}

fn create<T: Disk>(disk: T) -> R<Managed<T>> {
    let contents: Vec<_> = (0..FILES.len()).map(|i| content(i, 0)).collect();
    let sources: Vec<_> = contents
        .iter()
        .zip(&FILES)
        .map(|(bytes, (source_id, _))| Source {
            source_id,
            bytes,
            segmentation_version: "seg.1",
            fingerprint: None,
        })
        .collect();
    Managed::create(disk, PROJECT, "base", 0, &sources, &mut fuel())
}

/// Publish one generation and return its binding.
fn publish<T: Disk>(store: &mut Managed<T>, round: usize, cost: &mut Cost) -> R<D> {
    let f = &mut fuel();
    let base = store.pin(PROJECT, &[], f)?;
    let reads = base.bind(read_set(&base)?.as_bytes(), f)?;
    let outputs = CHANGED.map(|i| (i, content(i, round)));
    let mut writes = vec![];
    for (i, bytes) in &outputs {
        let source_id = FILES[*i].0;
        writes.push(Write {
            source_id,
            before: base.revision(source_id)?.digest,
            bytes,
            receipt: Sha256::digest(source_id.as_bytes()),
        });
    }
    let attempt = Attempt {
        base: &reads,
        writes: &writes,
        gate: Gate::Ready,
        plan_digest: Sha256::digest(b"plan"),
    };
    let binding = attempt.binding(f)?;
    let commit = cost.time(|f| store.commit(attempt, &mut Compare(&outputs), f))?;
    let published = commit.outcome == Outcome::Published;
    if !published || commit.visible_generation != round as u64 {
        return Err(Error::Invalid);
    }
    Ok(binding)
}

fn commits<T: Disk>(store: &mut Managed<T>, rounds: usize) -> R<Cost> {
    let mut cost = Cost::default();
    for round in 1..=rounds {
        publish(store, round, &mut cost)?;
    }
    Ok(cost)
}

fn run(workload: &str, rounds: usize, root: &str) -> Result<Cost, Box<dyn std::error::Error>> {
    if workload == "memory" {
        return Ok(commits(&mut create(MemDisk::default())?, rounds)?);
    }
    let mut store = create(FsDisk::new(root)?)?;
    if workload == "commit" {
        return Ok(commits(&mut store, rounds)?);
    }
    let mut setup = Cost::default();
    let mut bindings = vec![];
    for round in 1..=10 {
        bindings.push(publish(&mut store, round, &mut setup)?);
    }
    let mut cost = Cost::default();
    for round in 0..rounds {
        let i = round % bindings.len();
        let right = match workload {
            "recover" => cost
                .time(|f| store.recover(PROJECT, bindings[i], f))?
                .is_some_and(|c| c.visible_generation == i as u64 + 1 && c.staged.len() == 3),
            "pin" => cost.time(|f| store.pin(PROJECT, &[], f))?.generation() == 10,
            _ => false,
        };
        if !right {
            return Err("wrong answer or unknown workload".into());
        }
    }
    Ok(cost)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let [_, workload, rounds, root] = &args[..] else {
        return Err("usage: benchmark commit|recover|pin|memory ROUNDS DIRECTORY".into());
    };
    let rounds: usize = rounds.parse()?;
    let cost = run(workload, rounds, root)?;
    let staged: usize = CHANGED.iter().map(|i| FILES[*i].1).sum();
    let total: usize = FILES.iter().map(|x| x.1).sum();
    println!(
        "workload={workload} rounds={rounds} errors=0 staged_bytes={staged} pinned_bytes={} \
         ms={:.3} per_second={:.1} steps={} fuel_bytes={}",
        total - staged,
        cost.seconds * 1e3,
        rounds as f64 / cost.seconds,
        cost.steps / rounds,
        cost.bytes / rounds,
    );
    Ok(())
}

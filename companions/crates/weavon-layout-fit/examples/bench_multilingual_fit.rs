#[path = "../tests/common/mod.rs"]
pub mod common;
use common::*;
use std::time::Instant;
use weavon_layout_fit::*;

fn main() {
    let mut samples = Vec::new();
    let mut outputs = None;
    let jobs = [
        (Language::En, 2, 2),
        (Language::De, 1, 2),
        (Language::Ja, 2, 2),
        (Language::Ar, 1, 2),
        (Language::En, 2, 100),
    ];
    let inputs: Vec<_> = jobs
        .iter()
        .map(|&(lang, t, n)| spread(lang, t, n))
        .collect();
    let d = Domain::default();
    for round in 1..=5 {
        let mut stats = Stats::default();
        let mut timings = [0u128; 3];
        let mut frames = Vec::new();
        let start = Instant::now();
        for (idx, i) in inputs.iter().enumerate() {
            let mut f = fuel();
            let before = f.steps_left();
            let measure_start = Instant::now();
            let inv = measure_domain(i, &d, &mut Font, &mut labels(&mut Font, i.language), &mut f)
                .unwrap();
            let solve_start = Instant::now();
            let result = solve(inv, &mut f).unwrap();
            let replay_start = Instant::now();
            verify(i, &d, &result, &mut f).unwrap();
            timings[0] += solve_start.duration_since(measure_start).as_micros();
            timings[1] += replay_start.duration_since(solve_start).as_micros();
            timings[2] += replay_start.elapsed().as_micros();
            let frame = result.frame();
            assert_eq!(frame.selected.page_count, 2);
            assert_eq!(i.target == 1, result.infeasibility().is_some());
            assert_eq!(frame.selected.choices, [i.candidates[0].choice.clone()]);
            assert!(frame.pages.iter().all(|p| p.used <= p.capacity));
            if idx == 4 {
                assert_eq!(i.candidates.len(), 100);
                assert!(frame.rows.len() >= 100);
            }
            frames.push(Sha256::digest(&frame.bytes));
            let s = frame.stats;
            stats.shaped_clusters += s.shaped_clusters;
            stats.cache_hits += s.cache_hits;
            stats.transitions += s.transitions;
            stats.bound_evaluations += s.bound_evaluations;
            stats.max_frontier_width = stats.max_frontier_width.max(s.max_frontier_width);
            stats.fuel_steps += before - f.steps_left();
            stats.tuples += s.tuples;
        }
        let elapsed = start.elapsed().as_micros();
        samples.push(elapsed);
        assert_eq!(&frames, outputs.get_or_insert_with(|| frames.clone()));
        println!(
            "round={round} us={elapsed} measure_us={} solve_emit_us={} verify_us={} {stats:?} errors=0",
            timings[0], timings[1], timings[2]
        );
    }
    samples.sort_unstable();
    println!(
        "runs=5 median_us={} range_us={}..{} verified=25 errors=0",
        samples[2], samples[0], samples[4]
    );
}

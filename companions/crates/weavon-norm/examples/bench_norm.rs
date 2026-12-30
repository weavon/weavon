#[path = "support/corpus.rs"]
mod corpus;
mod support;
use std::{env, hint::black_box, path::PathBuf, time::Instant};
use support::*;
use weavon_base::hash::Sha256;
use weavon_norm::{Answer, Report, Status};

#[derive(Default, Debug)]
struct Totals {
    inputs: usize,
    bytes: usize,
    structural: usize,
    clauses: usize,
    formalized: usize,
    partial: usize,
    outside: usize,
    steps: usize,
    clashes: usize,
    certificates: usize,
    sat: usize,
    unreachable: usize,
    graphs: usize,
    analysis_ms: f64,
}

impl Totals {
    fn add(&mut self, report: &Report, steps: usize) {
        let inv = &report.inventory;
        let c = inv.coverage;
        assert_eq!(c.total, c.formalized + c.partial + c.out_of_fragment);
        assert_eq!(
            inv.clauses
                .iter()
                .filter(|x| x.status != Status::Structural)
                .count(),
            c.total
        );
        let mut blocks = inv
            .document
            .text()
            .split(['\r', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty());
        for clause in &inv.clauses {
            let text = inv.text(&clause.anchor).unwrap();
            assert_eq!(Sha256::digest(text.as_bytes()), clause.anchor.digest);
            if clause.anchor.source == 0 {
                assert_eq!(blocks.next(), Some(text));
            }
        }
        assert_eq!(blocks.next(), None);
        self.inputs += 1;
        self.bytes += inv.sources.iter().map(|s| s.text.len()).sum::<usize>();
        self.structural += inv.clauses.len() - c.total;
        self.clauses += c.total;
        self.formalized += c.formalized;
        self.partial += c.partial;
        self.outside += c.out_of_fragment;
        self.steps += steps;
        for answer in report.analysis.answers.iter() {
            match answer {
                Answer::Clash { bundle, .. } => {
                    self.clashes += 1;
                    self.certificates += usize::from(bundle.certificate.is_some());
                }
                Answer::Sat { .. } => self.sat += 1,
                Answer::Unreachable { .. } => self.unreachable += 1,
                Answer::Unknown { cause, .. } => panic!("{cause:?}"),
            }
        }
        assert!(report.analysis.graph.is_some());
        self.graphs += 1;
        black_box(report);
    }
    fn check(&mut self, r: &weavon_norm::Room) {
        let mut f = fuel();
        let start = f.steps_left();
        let t = Instant::now();
        let report = run(r, &mut f);
        self.analysis_ms += t.elapsed().as_secs_f64() * 1000.;
        self.add(&report, start - f.steps_left());
    }
}

fn main() {
    let cases = suite();
    let mut contracts = Totals::default();
    let start = Instant::now();
    for _ in 0..10 {
        for (_, r) in &cases {
            contracts.check(r);
        }
    }
    let suite_ms = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(
        (
            contracts.inputs,
            contracts.clashes,
            contracts.certificates,
            contracts.unreachable
        ),
        (110, 50, 30, 10)
    );
    println!("suite_ms={suite_ms:.3} {contracts:?}");
    if let Some(path) = env::args_os().nth(1) {
        let dir = PathBuf::from(path);
        let mut corpus = Totals::default();
        let start = Instant::now();
        corpus::sweep(&dir, |r| corpus.check(r));
        let corpus_ms = start.elapsed().as_secs_f64() * 1000.;
        assert_eq!((corpus.inputs, corpus.graphs), (566, 566));
        assert_eq!(
            (
                corpus.structural,
                corpus.clauses,
                corpus.formalized,
                corpus.partial,
                corpus.outside
            ),
            (3_144, 62_619, 0, 0, 62_619)
        );
        println!(
            "corpus_ms={corpus_ms:.3} total_ms={:.3} {corpus:?}",
            suite_ms + corpus_ms
        );
    }
}

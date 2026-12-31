#[path = "../fixtures/article.rs"]
mod article;
#[path = "../fixtures/page.rs"]
mod page;
use article::{Article, fuel, job, pair};
use std::{hint::black_box, time::Instant};
use weavon_tex_semantic::tap::{converge_job, run_pass};

fn main() {
    let job = job();
    let mut runner = Article { math: true };
    let reference = converge_job(&job, &mut runner, &mut fuel()).unwrap();
    let mut elapsed = [0; 2];
    let mut work = [0; 2];
    let mut full = 0;
    let mut steps = 0;
    let mut signature = None;
    let passes = 2500;
    let jobs = 250;
    for i in 0..passes {
        for side in [i % 2, 1 - i % 2] {
            let mut f = fuel();
            let start = Instant::now();
            let output = black_box(
                run_pass(&job, reference.auxiliary(), &mut runner, side == 1, &mut f).unwrap(),
            );
            elapsed[side] += start.elapsed().as_nanos();
            assert_eq!(output.pdf, reference.pdf());
            assert_eq!(f.depth(), 0);
            work[side] = fuel().steps_left() - f.steps_left();
        }
        if i % (passes / jobs) == 0 {
            let mut f = fuel();
            let start = Instant::now();
            let (run, _, result) = black_box(pair(true, &mut f).unwrap());
            full += start.elapsed().as_nanos();
            assert_eq!(run.pdf(), reference.pdf());
            assert_eq!(run.passes(), 2);
            assert_eq!(run.placements().len(), 20);
            assert!(run.auxiliary().files["article.bbl"].contains("Lovelace"));
            assert_eq!(
                result
                    .word_population
                    .iter()
                    .filter(|&&b| b == b',')
                    .count(),
                11
            );
            assert_eq!(result.projection.mathml.len(), 3);
            assert_eq!(
                result.formula_population,
                br#"["formula-15","formula-16","formula-17"]"#
            );
            let key = (result.manifest, result.words, result.formulas);
            if let Some(expected) = &signature {
                assert_eq!(expected, &key);
            } else {
                signature = Some(key);
            }
            assert_eq!(f.depth(), 0);
            steps = fuel().steps_left() - f.steps_left();
        }
    }
    println!(
        "single_per_side={passes} jobs={jobs} off_ns={} on_ns={} job_ns={} off_steps={} on_steps={} job_steps={steps} passes=2 words=12 formulas=3 marks=20 errors=0",
        elapsed[0] / passes as u128,
        elapsed[1] / passes as u128,
        full / jobs as u128,
        work[0],
        work[1]
    );
}

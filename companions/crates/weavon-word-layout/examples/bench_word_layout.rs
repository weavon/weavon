#[path = "../tests/common/mod.rs"]
pub mod common;
use common::*;
use std::{hint::black_box, time::Instant};
use weavon_base::hash::Sha256;
fn bench(name: &str, docs: &[Vec<u8>]) {
    let (mut pages, mut anchors, mut steps) = (0, 0, 0);
    let mut digest = Sha256::new();
    let start = Instant::now();
    for bytes in docs {
        let result = render(black_box(bytes));
        pages += result.replay.pages.len();
        anchors += result.replay.anchors.len();
        steps += result.replay.steps_executed;
        digest.update(result.page_atoms_digest.as_bytes());
        digest.update(&result.rfc13_json);
    }
    let duration = start.elapsed();
    println!(
        "{name} docs={} pages={pages} anchors={anchors} steps={steps} us={} sha256={:x}",
        docs.len(),
        duration.as_micros(),
        digest.finalize()
    );
}
fn main() {
    let cases: Vec<_> = (0..200).map(stress).collect();
    let tika: Vec<_> = controls::load().into_iter().map(|(_, b)| b).collect();
    bench("oscillation", &cases);
    if !tika.is_empty() {
        bench("tika", &tika);
    }
}

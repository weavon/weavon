#[path = "../tests/support/mod.rs"]
mod support;

use std::hint::black_box;
use weavon_base::{Fuel, hash::Sha256};
use weavon_safe_output::{
    AcceptResult, CanonicalAtomRef, GrammarId, PreservationVerdict, accept_recursive,
    verify_preservation,
};

fn main() {
    const ROUNDS: usize = 256;
    const N: usize = 10_000;
    const LIMIT: usize = 16_000_000;
    let files = support::fixtures();
    let names: Vec<_> = (0..N).map(|i| format!("atom-{i:05}")).collect();
    let original: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, k)| CanonicalAtomRef {
            page: (i / 100 + 1) as u32,
            atom_id: k,
            kind_code: 1,
            owner_id: "body",
            role_code: 1,
            paint_sha256: Sha256::digest(k.as_bytes()),
            semantics_sha256: Sha256::digest(b"word"),
        })
        .collect();
    let rebuilt = original.clone();
    let counts = [100; 100];
    let mut steps = 0;
    let mut bytes = 0;
    let mut replay = 0;
    let mut reserved = 0;
    for _ in 0..ROUNDS {
        let mut f = Fuel::new(LIMIT, LIMIT, 32);
        for (g, b) in &files {
            let Ok(AcceptResult::Accepted {
                consumed_bytes,
                nested_assets,
            }) = accept_recursive(*g, black_box(b), &mut f)
            else {
                panic!("unexpected refusal")
            };
            assert_eq!(consumed_bytes, b.len() as u64);
            assert_eq!(
                nested_assets.len(),
                match g {
                    GrammarId::SafePdfV1 => 2,
                    GrammarId::SafeDocxV1 => 1,
                    _ => 0,
                }
            );
            bytes += consumed_bytes;
        }
        let before = f.steps_left();
        let Ok(PreservationVerdict::Preserved {
            tiles,
            total,
            covered,
        }) = verify_preservation(
            black_box(&original),
            black_box(&rebuilt),
            &counts,
            &counts,
            &[],
            &mut f,
        )
        else {
            panic!("replay refused")
        };
        assert_eq!(total, N as u64);
        assert_eq!(covered, total);
        assert_eq!(black_box(tiles).len(), N);
        steps += LIMIT - f.steps_left();
        replay += before - f.steps_left();
        reserved += LIMIT - f.bytes_left();
    }
    println!(
        "rounds={ROUNDS} candidates={} atoms={} bytes={bytes} steps={steps} replay_steps={replay} reserved={reserved} errors=0",
        ROUNDS * files.len(),
        ROUNDS * N
    );
}

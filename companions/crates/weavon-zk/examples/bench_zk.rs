use std::time::Instant;
use weavon_zk::{Fuel, control};

use support::{TestCoins, multi::DOCS};
use weavon_zk::origin::{self, multipage};

fn observation(
    i: usize,
) -> (
    weavon_disclose::DisclosedOutputPin,
    Vec<weavon_disclose::ObservedStep<'static>>,
) {
    if i < CASES.len() {
        (output(), observed().to_vec())
    } else {
        let doc = DOCS[i - CASES.len()];
        (doc.output(), doc.steps())
    }
}
fn control_trial() {
    let n = 1usize << 20;
    let v: Vec<_> = (0..n)
        .map(|i| (197 * i + 37 * (i / 256) + 11) as u8)
        .collect();
    let mut f = Fuel::new(usize::MAX, usize::MAX, 16);
    let public = control::Public::new(&v, vec![0x77; n / 8], &mut f).unwrap();
    let mut rng = TestCoins(123);
    let before = f.steps_left();
    let now = Instant::now();
    let proof = control::prove_sha_chain(&public, &v, &mut rng, &mut f).unwrap();
    let prove = now.elapsed();
    let middle = f.steps_left();
    let now = Instant::now();
    control::verify_sha_chain(&public, &proof, &mut f).unwrap();
    let verify = now.elapsed();
    assert_eq!(proof.len(), 1_656_042);
    assert_eq!(f.depth(), 0);
    println!(
        "W12BF176 input={n} blocks={} frames={} bytes={} prove_us={} verify_us={} prove_steps={} verify_steps={} sha={:?}",
        public.blocks(),
        public.blocks().div_ceil(8190),
        proof.len(),
        prove.as_micros(),
        verify.as_micros(),
        before - middle,
        middle - f.steps_left(),
        weavon_base::hash::Sha256::digest(&proof)
    );
}

#[path = "../tests/support/mod.rs"]
pub mod support;
use support::{CASES, NONCE, Replay, fuel, observed, output};
use weavon_disclose::{ObservedRelease, Origin, verify_release};
use weavon_zk::laboratory;

fn private_trial() {
    for (i, case) in CASES.iter().copied().enumerate() {
        let path = case.tape_path();
        let projection = path.statement();
        let s = case.tape_statement(&path, &projection);
        let mut f = fuel();
        let mut rng = TestCoins(876);
        let mut tape = case.tape();
        let begin = f.steps_left();
        let now = Instant::now();
        let proof = laboratory::prove_tape(&s, &mut tape, &NONCE, &mut rng, &mut f).unwrap();
        let prove = now.elapsed();
        let mid = f.steps_left();
        let now = Instant::now();
        laboratory::verify_tape(&s, &proof, &mut f).unwrap();
        let verify = now.elapsed();
        let verified = f.steps_left();
        let frame = case.tape_frame(&proof);
        let observed = ObservedRelease {
            output: output(),
            steps: &observed(),
        };
        let mut verifier = Replay {
            case,
            tape: &mut tape,
        };
        let now = Instant::now();
        let actual = verify_release(
            &frame,
            &observed,
            projection,
            Origin::SignedBy {
                proof: &proof,
                verifier: &mut verifier,
            },
            &mut f,
        )
        .unwrap();
        let release = now.elapsed();
        assert_eq!(actual.statement(), projection);
        assert_eq!(proof.len(), laboratory::PROOF_BYTES);
        assert_eq!(f.depth(), 0);
        println!(
            "LAB{i} p=1 tiles={} bytes={} prove_us={} verify_us={} private_us={} prove_steps={} verify_steps={} private_steps={}",
            laboratory::TILES,
            proof.len(),
            prove.as_micros(),
            verify.as_micros(),
            release.as_micros(),
            begin - mid,
            mid - verified,
            verified - f.steps_left()
        );
    }
}
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("private") => private_trial(),
        Some("control") => control_trial(),
        Some("verify") => {
            let mut args = std::env::args().skip(2);
            let i: usize = args.next().unwrap().parse().unwrap();
            let file = args.next().unwrap();
            let proof = std::fs::read(&file).unwrap();
            let frame = std::fs::read(format!("{file}.frame")).unwrap();
            let mut f = fuel();
            let (output, steps) = observation(i);
            let path = weavon_disclose::check_path(
                &frame,
                &ObservedRelease {
                    output,
                    steps: &steps,
                },
                &mut f,
            )
            .unwrap();
            let projection = path.statement();
            let (s, verify) = if i < CASES.len() {
                (
                    CASES[i].origin_statement(&path, &projection),
                    origin::verify_constrained as Verify,
                )
            } else {
                (
                    DOCS[i - CASES.len()].statement(&path, &projection),
                    multipage::verify_constrained as Verify,
                )
            };
            let now = Instant::now();
            verify(&s, &proof, &mut f).unwrap();
            let verify = now.elapsed();
            assert_eq!(f.depth(), 0);
            println!(
                "VERIFY{i} bytes={} verify_us={} sha={:x}",
                proof.len(),
                verify.as_micros(),
                weavon_base::hash::Sha256::digest(&proof)
            );
        }
        Some("origin") => match std::env::args().nth(2) {
            Some(n) => origin_trial(n.parse().unwrap()),
            None => (0..4).for_each(origin_trial),
        },
        _ => {
            control_trial();
            private_trial()
        }
    }
}

type Verify = fn(&weavon_zk::Statement<'_>, &[u8], &mut Fuel) -> weavon_zk::Result<()>;

fn origin_trial(i: usize) {
    let multi = i >= CASES.len();
    let (path, mut tape) = if multi {
        let doc = DOCS[i - CASES.len()];
        (doc.path(), doc.tape())
    } else {
        let case = CASES[i];
        (case.origin_path(), case.tape())
    };
    let projection = path.statement();
    let s = if multi {
        DOCS[i - CASES.len()].statement(&path, &projection)
    } else {
        CASES[i].origin_statement(&path, &projection)
    };
    let prove = if multi {
        multipage::prove_constrained
    } else {
        origin::prove_constrained
    };
    let verify = if multi {
        multipage::verify_constrained
    } else {
        origin::verify_constrained
    };
    let mut rng = TestCoins(883 + i as u64);
    let mut f = fuel();
    let begin = f.steps_left();
    let now = Instant::now();
    let proof = prove(&s, &mut tape, &mut rng, &mut f).unwrap();
    let prove = now.elapsed();
    let mid = f.steps_left();
    assert_eq!(proof.len(), origin::PROOF_BYTES);
    drop(tape);
    let now = Instant::now();
    verify(&s, &proof, &mut f).unwrap();
    let verify = now.elapsed();
    let verified = f.steps_left();
    let frame = if multi {
        DOCS[i - CASES.len()].frame(&proof)
    } else {
        CASES[i].origin_frame(&proof)
    };
    let (output, steps) = observation(i);
    let observed = ObservedRelease {
        output,
        steps: &steps,
    };
    let mut single = origin::ExperimentalVerifier {
        key_der: s.key_der,
        policy: s.policy,
    };
    let mut pages = multipage::ExperimentalVerifier {
        key_der: s.key_der,
        policy: s.policy,
    };
    let verifier: &mut dyn weavon_disclose::ZkProofVerifier =
        if multi { &mut pages } else { &mut single };
    let now = Instant::now();
    let release = verify_release(
        &frame,
        &observed,
        projection,
        Origin::SignedBy {
            proof: &proof,
            verifier,
        },
        &mut f,
    )
    .unwrap();
    let replay = now.elapsed();
    assert_eq!(release.statement(), projection);
    if let Some(file) = std::env::args().nth(3) {
        std::fs::write(&file, &proof[..]).unwrap();
        std::fs::write(format!("{file}.frame"), &frame[..]).unwrap();
    }
    assert_eq!(f.depth(), 0);
    println!(
        "ORIGIN{i} bytes={} prove_us={} verify_us={} release_us={} prove_steps={} verify_steps={} release_steps={} sha={:x}",
        proof.len(),
        prove.as_micros(),
        verify.as_micros(),
        replay.as_micros(),
        begin - mid,
        mid - verified,
        verified - f.steps_left(),
        weavon_base::hash::Sha256::digest(&proof)
    );
}

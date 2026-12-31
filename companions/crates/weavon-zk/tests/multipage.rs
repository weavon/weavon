pub mod support;
use support::{
    CASES, TestCoins, fuel,
    multi::{DOCS, Document, MASKS},
};
use weavon_base::hash::Sha256;
use weavon_disclose::{
    CertificateInfo, MaskId, ObservedRelease, ObservedStep, Origin, check_path, emit_certificate,
    verify_release,
};
use weavon_proof_check::wire::{CheckerResult, replay_certificate};
use weavon_zk::{
    Bridge, Error, Fuel, Statement,
    origin::{self, multipage as multi},
};

fn after(data: &[u8], label: &[u8]) -> usize {
    data.windows(label.len()).position(|x| x == label).unwrap() + label.len()
}

#[test]
fn signed_pages_and_certificates() {
    let mut pairs = vec![];
    for (i, case) in DOCS.into_iter().enumerate() {
        let path = case.path();
        let projection = path.statement();
        let statement = case.statement(&path, &projection);
        let mut f = fuel();
        let mut rng = TestCoins(887 + i as u64);
        let mut proof =
            multi::prove_constrained(&statement, &mut case.tape(), &mut rng, &mut f).unwrap();
        assert_eq!(&proof[..8], b"WZOR3208");
        assert_eq!(proof.len(), multi::PROOF_BYTES);
        multi::verify_constrained(&statement, &proof, &mut f).unwrap();
        let frame = case.frame(&proof);
        let steps = case.steps();
        let observed = ObservedRelease {
            output: case.output(),
            steps: &steps,
        };
        let mut verifier = multi::ExperimentalVerifier {
            key_der: case.key,
            policy: case.policy,
        };
        let accepted = verify_release(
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
        assert_eq!(accepted.statement(), projection);
        let info = CertificateInfo {
            certificate_id: "cert_aabbccdd00112233",
            policy_version: "1.0.0",
            revision_id: "signed-pages-v1",
            producer_source_tree: Sha256::digest(b"multipage verifier"),
        };
        let certificate = emit_certificate(&accepted, info, &mut f).unwrap();
        assert_eq!(
            replay_certificate(&certificate, &mut f).unwrap(),
            CheckerResult::Verified
        );
        assert_eq!(
            weavon_disclose::replay_certificate(&certificate, &accepted, info, &mut f).unwrap(),
            CheckerResult::Verified
        );
        assert_eq!(f.depth(), 0);
        let hidden = case.first_mask.as_bytes();
        for data in [&proof[..], &frame[..]] {
            assert!(!data.windows(hidden.len()).any(|w| w == hidden));
        }
        if i == 1 || i == 9 {
            pairs.push((proof.len(), frame.len(), Sha256::digest(&proof)));
        }
        if i == 1 {
            let hash = include_str!("fixtures/multipage.sha256").trim();
            assert_eq!(
                Sha256::digest(&proof),
                weavon_zk::Digest32::from_hex(hash).unwrap()
            );
            reject_public_edits(case, &statement, &mut proof, &frame, &observed);
        }
        eprintln!(
            "case={i} pages={} bytes={} release and certificate passed",
            case.pages,
            proof.len()
        );
    }
    assert_ne!(DOCS[1].pdf, DOCS[9].pdf);
    assert_eq!(DOCS[1].key, DOCS[9].key);
    assert_eq!(DOCS[1].steps(), DOCS[9].steps());
    assert_eq!(pairs[0].0, pairs[1].0);
    assert_eq!(pairs[0].1, pairs[1].1);
    assert_ne!(pairs[0].2, pairs[1].2);
}

fn reject_public_edits(
    case: Document,
    s: &Statement<'_>,
    proof: &mut [u8],
    frame: &[u8],
    observed: &ObservedRelease<'_>,
) {
    let mut f = fuel();
    let old = CASES[0].origin_path();
    let old_projection = old.statement();
    let statement = CASES[0].origin_statement(&old, &old_projection);
    assert_eq!(
        origin::verify_constrained(&statement, proof, &mut f),
        Err(Error::Proof)
    );
    proof[..8].copy_from_slice(b"WZOR2208");
    assert!(matches!(
        origin::verify_constrained(&statement, proof, &mut f),
        Err(Error::Reduction(_))
    ));
    proof[..8].copy_from_slice(b"WZOR3208");
    assert_ne!(origin::parameters(), multi::parameters());
    assert_eq!(
        multi::verify_constrained(
            &Statement {
                params: origin::parameters(),
                ..*s
            },
            proof,
            &mut f
        ),
        Err(Error::Parameters)
    );
    assert!(weavon_zk::verify(s, proof, &mut f).is_err());
    let mut bridge = Bridge {
        key_der: case.key,
        policy: case.policy,
        params: s.params,
    };
    assert!(matches!(
        verify_release(
            frame,
            observed,
            s.path.statement(),
            Origin::SignedBy {
                proof,
                verifier: &mut bridge
            },
            &mut f
        ),
        Err(weavon_disclose::Error::Witness)
    ));
    for pos in [0, 8, 40, proof.len() / 2, proof.len() - 1] {
        proof[pos] ^= 1;
        assert!(multi::verify_constrained(s, proof, &mut f).is_err());
        proof[pos] ^= 1;
    }
    assert_eq!(
        multi::verify_constrained(s, &proof[..proof.len() - 1], &mut f),
        Err(Error::Proof)
    );
    for bad in [
        Statement {
            policy: DOCS[3].policy,
            ..*s
        },
        Statement {
            key_der: DOCS[3].key,
            ..*s
        },
        Statement {
            public_projection: &[0; 32],
            ..*s
        },
    ] {
        assert_eq!(
            multi::verify_constrained(&bad, proof, &mut f),
            Err(Error::Statement)
        );
    }
    let mut edited = frame.to_vec();
    let first = after(&edited, b"\"edges\":[");
    let edge = first + after(&edited[first..], b"\"to_node\":\"");
    edited[edge] = if edited[edge] == b'a' { b'b' } else { b'a' };
    assert!(matches!(
        check_path(&edited, observed, &mut f),
        Err(weavon_disclose::Error::Chain)
    ));
    let mut output = case.output();
    output.page_count = 2;
    let altered = case.frame_for(proof, &case.units(), &case.visible(), &MASKS, output);
    let new = check_path(
        &altered,
        &ObservedRelease {
            output,
            steps: observed.steps,
        },
        &mut f,
    )
    .unwrap();
    assert!(matches!(
        multi::verify_constrained(&case.statement(&new, &new.statement()), proof, &mut f),
        Err(Error::Reduction(_))
    ));
    let mut budget = Fuel::new(1000, 1000, 16);
    assert!(matches!(
        multi::verify_constrained(s, proof, &mut budget),
        Err(Error::Budget(_))
    ));
    assert_eq!(budget.depth(), 0);
    assert_eq!(f.depth(), 0);
}

#[test]
fn private_source_edits() {
    let case = DOCS[1];
    let units = case.units();
    let release =
        b"Record Azalea Sender\nAccount Orchid Amount # Region Linden Notes\nStatus Final";
    let output = weavon_disclose::DisclosedOutputPin {
        digest: Sha256::digest(release),
        page_count: 1,
        byte_size: release.len() as u64,
    };
    let frame = case.frame_for(&[], &units, &[0..7, 10..16], &[MaskId("m_1")], output);
    let mut steps: Vec<_> = units[..7]
        .iter()
        .copied()
        .map(ObservedStep::Visible)
        .collect();
    steps.push(ObservedStep::Mask(MaskId("m_1")));
    steps.extend(units[10..].iter().copied().map(ObservedStep::Visible));
    let path = check_path(
        &frame,
        &ObservedRelease {
            output,
            steps: &steps,
        },
        &mut fuel(),
    )
    .unwrap();
    let projection = path.statement();
    let s = case.statement(&path, &projection);
    let mut f = fuel();
    let proof =
        multi::prove_constrained(&s, &mut case.tape(), &mut TestCoins(385), &mut f).unwrap();
    multi::verify_constrained(&s, &proof, &mut f).unwrap();
    let reject = |tape: &mut support::Tape| {
        assert_eq!(
            multi::prove_constrained(&s, tape, &mut TestCoins(385), &mut fuel()),
            Err(Error::Constraint)
        );
    };
    let pdf = case.pdf;
    let token = after(pdf, b"/Contents <");
    let der_len =
        usize::from_str_radix(std::str::from_utf8(&pdf[token + 4..token + 8]).unwrap(), 16)
            .unwrap()
            + 4;
    for pos in [
        after(pdf, b"(Contact") - 1,
        after(pdf, b"(Copper") - 1,
        after(pdf, b"/Count "),
        after(pdf, b"/ByteRange [0 ") + 9,
        after(pdf, b"/Length "),
        after(pdf, b"\nxref\n"),
        after(pdf, b"trailer\n<< /Size "),
        token + 2 * der_len - 1,
        pdf.len(),
    ] {
        let mut tape = case.tape();
        tape.0[4 + pos] ^= 1;
        reject(&mut tape);
    }
    let mut order = case.tape();
    let kids = after(&order.0, b"/Kids [6 0 R ");
    let swapped = b"16 0 R 10 0 R 12 0 R 14 0 R 8 0 R";
    order.0[kids..kids + swapped.len()].copy_from_slice(swapped);
    reject(&mut order);
    let mut seed = case.tape();
    seed.0[multi::WITNESS_BYTES - 1] ^= 1;
    reject(&mut seed);
    let mut truncated = case.tape();
    truncated.0.pop();
    assert_eq!(
        multi::prove_constrained(&s, &mut truncated, &mut TestCoins(385), &mut f),
        Err(Error::Read)
    );
    let mut budget = Fuel::new(1_000_000, 1_000_000, 16);
    assert!(matches!(
        multi::prove_constrained(&s, &mut case.tape(), &mut TestCoins(1), &mut budget),
        Err(Error::Budget(_))
    ));
    assert_eq!(budget.depth(), 0);
    for n in [0, 7, 17, usize::MAX] {
        assert!(matches!(
            multi::FormCoins::multipage(&support::SEED, n, &mut f),
            Err(Error::Commitment)
        ));
    }
}

pub mod support;
use support::*;
use weavon_zk::*;
fn parity(s: &Statement<'_>, t: &mut Tape) -> Result<()> {
    let mut f = fuel();
    let a = check_witness(s, t, false, &mut f);
    let b = check_witness(s, t, true, &mut f);
    assert_eq!(a, b);
    assert_eq!(f.depth(), 0);
    a
}
#[test]
fn signed_forms() {
    for case in CASES {
        let p = case.path();
        parity(&case.statement(&p, &p.statement()), &mut case.tape()).unwrap();
    }
}
#[test]
fn signed_bytes_and_commitment() {
    for case in CASES {
        let p = case.path();
        let projection = p.statement();
        let s = case.statement(&p, &projection);
        for needle in [
            "%PDF",
            "/Record (",
            "Azalea",
            "Hyacinth",
            "A123",
            "/ByteRange [0 00000008",
            "/Contents <",
            "xref\n0",
            "%%EOF",
            "720 Td",
            "/Slot /code",
            "/Helvetica",
            "/Contents 5",
            "/Root 1",
        ] {
            if let Some(i) = case
                .pdf
                .windows(needle.len())
                .position(|x| x == needle.as_bytes())
            {
                let mut t = case.tape();
                t.0[4 + i + needle.len() - 1] ^= 1;
                assert!(parity(&s, &mut t).is_err(), "{needle}");
            }
        }
        let mut t = case.tape();
        t.0[4 + case.pdf.len()] = b'X';
        t.0[..4].copy_from_slice(&(case.pdf.len() as u32 + 1).to_be_bytes());
        assert!(parity(&s, &mut t).is_err());
        let mut t = case.tape();
        t.0[WITNESS_BYTES - 1] ^= 1;
        assert_eq!(parity(&s, &mut t), Err(Error::Commitment));
        let mut f = Fuel::new(1, 1, 1);
        assert!(matches!(
            check_witness(&s, &mut case.tape(), true, &mut f),
            Err(Error::Budget(_))
        ));
        assert_eq!(f.depth(), 0);
    }
}

#[test]
fn private_replay_and_public_boundary() {
    use weavon_disclose::{ObservedRelease, Origin, verify_release};
    let mut lengths = [0; 4];
    for (i, case) in CASES.into_iter().enumerate() {
        let p = case.tape_path();
        let projection = p.statement();
        let s = case.tape_statement(&p, &projection);
        let mut f = fuel();
        let mut coins = TreeCoins::new([51; 32]);
        let proof =
            laboratory::prove_tape(&s, &mut case.tape(), &NONCE, &mut coins, &mut f).unwrap();
        lengths[i] = proof.len();
        eprintln!(
            "case={i} proof={} hash={:x}",
            proof.len(),
            weavon_base::hash::Sha256::digest(&proof)
        );
        laboratory::verify_tape(&s, &proof, &mut f).unwrap();
        let frame = case.tape_frame(&proof);
        let observed = ObservedRelease {
            output: output(),
            steps: &observed(),
        };
        let mut tape = case.tape();
        let mut verifier = Replay {
            case,
            tape: &mut tape,
        };
        let path = verify_release(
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
        assert_eq!(path.statement(), projection);
        let mut bridge = Bridge {
            key_der: s.key_der,
            policy: s.policy,
            params: s.params,
        };
        assert!(
            verify_release(
                &frame,
                &observed,
                projection,
                Origin::SignedBy {
                    proof: &proof,
                    verifier: &mut bridge
                },
                &mut f
            )
            .is_err()
        );
        assert!(verify(&s, &proof, &mut f).is_err());
        assert_eq!(
            prove(&s, &mut case.tape(), &mut Tape(vec![]), &mut coins, &mut f),
            Err(Error::Statement)
        );
        assert_eq!(f.depth(), 0);
        if i == 0 {
            mutations(case, &s, proof.into_vec());
        }
    }
    assert_eq!(lengths, [686_592; 4]);
}
fn mutations(case: Fixture, s: &Statement<'_>, mut proof: Vec<u8>) {
    let mut f = fuel();
    let n = proof.len();
    let first = n - 288 * 1408;
    for i in [
        0,
        8,
        40,
        72,
        72 + 4 * 28,
        72 + 38 * 28,
        72 + 39 * 28,
        72 + 148 * 28,
        first - 1,
        first,
        first + 32,
        first + 896,
        first + 1088,
        n - 1,
    ] {
        proof[i] ^= 1;
        assert!(laboratory::verify_tape(s, &proof, &mut f).is_err(), "{i}");
        proof[i] ^= 1;
    }
    assert!(laboratory::verify_private(s, &mut case.tape(), &[1; 32], &proof, &mut f).is_err());
    assert!(laboratory::verify_tape(s, &proof[..n - 1], &mut f).is_err());
    let mut bad = proof.clone();
    bad.push(0);
    assert!(laboratory::verify_tape(s, &bad, &mut f).is_err());
    bad[..n].copy_from_slice(&proof);
    bad.copy_within(first..first + 1408, first + 1408);
    assert!(laboratory::verify_tape(s, &bad[..n], &mut f).is_err());
    proof[72..72 + 8 * 28].rotate_left(4 * 28);
    assert!(laboratory::verify_tape(s, &proof, &mut f).is_err());
    proof[72..72 + 8 * 28].rotate_right(4 * 28);
    let mut budget = Fuel::new(0, 100_000, 2);
    assert!(matches!(
        laboratory::verify_tape(s, &proof, &mut budget),
        Err(Error::Budget(_))
    ));
    assert_eq!(budget.depth(), 0);
    for wrong in [
        Statement {
            params: Digest32::from_bytes([1; 32]),
            ..*s
        },
        Statement {
            key_der: CASES[2].key,
            ..*s
        },
        Statement {
            policy: CASES[2].policy,
            ..*s
        },
        Statement {
            public_projection: &[0; 32],
            ..*s
        },
    ] {
        assert!(laboratory::verify_tape(&wrong, &proof, &mut f).is_err());
    }
    let other = CASES[1].tape_path();
    assert!(
        laboratory::verify_tape(
            &case.tape_statement(&other, &other.statement()),
            &proof,
            &mut f
        )
        .is_err()
    );
}

fn changed(x: u8) -> u8 {
    if x == b'0' { b'1' } else { b'0' }
}

#[test]
fn signed_data_mutations() {
    for case in CASES {
        let p = case.path();
        let projection = p.statement();
        let s = case.statement(&p, &projection);
        let pdf = std::str::from_utf8(case.pdf).unwrap();
        let base = pdf.find("/Contents <").unwrap() + "/Contents <".len();
        let hex = &pdf[base..base + 4096];
        let end = (usize::from_str_radix(&hex[4..8], 16).unwrap() + 4) * 2;
        let name = "466f726d205369676e6572";
        let alg = [
            "06032b6570",
            "06092a864886f70d01010b",
            "06092a864886f70d01010a",
        ][case.policy[4] as usize];
        for (i, error) in [
            (3, Error::Cms),
            (hex.find(name).unwrap(), Error::Cms),
            (hex.rfind(name).unwrap(), Error::Cms),
            (hex.find("06092a864886f70d010903").unwrap() - 8, Error::Cms),
            (hex.find("06092a864886f70d010904").unwrap() + 30, Error::Cms),
            (hex.rfind(alg).unwrap() + alg.len() - 1, Error::Cms),
            (end - 1, Error::Signature),
            (end + 1, Error::Cms),
        ] {
            let mut t = case.tape();
            t.0[4 + base + i] = changed(t.0[4 + base + i]);
            assert_eq!(parity(&s, &mut t), Err(error), "index {i}");
        }
        let wrong = Fixture {
            word: "other",
            ..case
        }
        .path();
        assert_eq!(
            parity(
                &case.statement(&wrong, &wrong.statement()),
                &mut case.tape()
            ),
            Err(Error::Commitment)
        );
    }
}

#[test]
fn path_mutations() {
    use weavon_disclose::{ObservedRelease, check_path};
    let frame = CASES[0].frame(&[]);
    let text = std::str::from_utf8(&frame).unwrap();
    let observed = ObservedRelease {
        output: output(),
        steps: &observed(),
    };
    for prefix in [
        "\"merkle_root\":\"",
        "\"start_node\":\"",
        "\"end_node\":\"",
        "\"salt\":\"",
        "\"filler_domain_tag\":\"0",
        "\"m_",
        "\"text\":\"Rec",
        "\"from_node\":\"",
        "\"to_node\":\"",
        "\"zero_knowledge_masked\":",
    ] {
        let i = text.find(prefix).unwrap_or_else(|| panic!("{prefix}")) + prefix.len();
        let mut bytes = frame.to_vec();
        bytes[i] = changed(bytes[i]);
        assert!(
            check_path(&bytes, &observed, &mut fuel()).is_err(),
            "{prefix}"
        );
    }
}

#[test]
fn constrained_signed_forms_and_certificates() {
    use weavon_disclose::{
        CertificateInfo, ObservedRelease, Origin, emit_certificate, verify_release,
    };
    use weavon_proof_check::wire::{CheckerResult, replay_certificate};
    let mut lengths = [0; 4];
    for (i, case) in CASES.into_iter().enumerate() {
        let initial = case.origin_path();
        let projection = initial.statement();
        let statement = case.origin_statement(&initial, &projection);
        let mut f = fuel();
        let mut rng = TestCoins(883 + i as u64);
        let mut proof =
            origin::prove_constrained(&statement, &mut case.tape(), &mut rng, &mut f).unwrap();
        lengths[i] = proof.len();
        assert_eq!(proof.len(), origin::PROOF_BYTES);
        assert_eq!(
            weavon_base::hash::Sha256::digest(&proof),
            Digest32::from_hex(
                include_str!("fixtures/origin.sha256")
                    .lines()
                    .nth(i)
                    .unwrap()
            )
            .unwrap()
        );
        origin::verify_constrained(&statement, &proof, &mut f).unwrap();
        let frame = case.origin_frame(&proof);
        let observed = ObservedRelease {
            output: output(),
            steps: &observed(),
        };
        let mut verifier = origin::ExperimentalVerifier {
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
        let info = CertificateInfo {
            certificate_id: "cert_aabbccdd00112233",
            policy_version: "1.0.0",
            revision_id: "signed-form-v1",
            producer_source_tree: weavon_base::hash::Sha256::digest(b"form verifier"),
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
        assert!(verify(&statement, &proof, &mut f).is_err());
        assert_eq!(f.depth(), 0);
        let private = case.word.as_bytes();
        assert!(!proof.windows(private.len()).any(|s| s == private));
        assert!(!frame.windows(private.len()).any(|s| s == private));
        if i == 0 {
            let multipage = support::multi::DOCS[1];
            let pages = multipage.path();
            let projection = pages.statement();
            let other = multipage.statement(&pages, &projection);
            assert_eq!(
                origin::multipage::verify_constrained(&other, &proof, &mut f),
                Err(Error::Proof)
            );
            proof[..8].copy_from_slice(b"WZOR3208");
            assert!(matches!(
                origin::multipage::verify_constrained(&other, &proof, &mut f),
                Err(Error::Reduction(_))
            ));
            proof[..8].copy_from_slice(b"WZOR2208");
            let n = proof.len();
            for pos in [0, 40, n - 1] {
                proof[pos] ^= 1;
                assert!(origin::verify_constrained(&statement, &proof, &mut f).is_err());
                proof[pos] ^= 1;
            }
            assert!(origin::verify_constrained(&statement, &proof[..n - 1], &mut f).is_err());
            let other = CASES[1].origin_path();
            let approval = other.statement();
            assert!(
                origin::verify_constrained(
                    &CASES[1].origin_statement(&other, &approval),
                    &proof,
                    &mut f
                )
                .is_err()
            );
        }
        eprintln!(
            "origin={i} bytes={} release and certificate passed",
            proof.len()
        );
    }
    assert_eq!(CASES[0].key, CASES[1].key);
    assert_ne!(CASES[0].pdf.len(), CASES[1].pdf.len());
    assert_eq!(lengths, [1_032_464; 4]);
}

#[test]
fn profiles_share_no_identity() {
    let relations = [
        (RELATION_ID, parameters()),
        (laboratory::RELATION_ID, laboratory::parameters()),
        (origin::RELATION_ID, origin::parameters()),
        (
            origin::multipage::RELATION_ID,
            origin::multipage::parameters(),
        ),
    ];
    for (i, a) in relations.iter().enumerate() {
        for b in &relations[..i] {
            assert_ne!(a.0, b.0);
            assert_ne!(a.1, b.1);
        }
    }
    assert_ne!(laboratory::POLICY_ID, POLICY_ID);
}

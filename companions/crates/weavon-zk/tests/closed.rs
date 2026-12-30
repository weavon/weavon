pub mod support;
use support::*;
use weavon_disclose::{ObservedRelease, Origin, check_path, verify_release};
use weavon_zk::*;

#[test]
fn proving_ends_in_refusal() {
    for case in CASES {
        let path = case.path();
        let projection = path.statement();
        let s = case.statement(&path, &projection);
        let mut f = fuel();
        let mut attempt = |s: &Statement<'_>, tape: &mut Tape| {
            prove(s, tape, &mut Tape(vec![]), &mut TestCoins(5), &mut f)
        };
        assert_eq!(attempt(&s, &mut case.tape()), Err(Error::UnprovedRelation));
        let mut seed = case.tape();
        seed.0[WITNESS_BYTES - 1] ^= 1;
        assert_eq!(attempt(&s, &mut seed), Err(Error::Commitment));
        assert_eq!(
            attempt(&s, &mut Tape(vec![0x61; WITNESS_BYTES])),
            Err(Error::Source)
        );
        let wrong = Statement {
            params: Digest32::from_bytes([1; 32]),
            ..s
        };
        assert_eq!(attempt(&wrong, &mut case.tape()), Err(Error::Parameters));
        assert_eq!(f.depth(), 0);
    }
}

#[test]
fn closed_profiles_with_matching_handles() {
    let case = CASES[0];
    let observed = ObservedRelease {
        output: output(),
        steps: &observed(),
    };
    let mut f = fuel();
    for (header, why) in [
        (b"W12BF176", Error::Proof),
        (b"WZLAB224", Error::Proof),
        (b"WZD2_001", Error::UnprovedRelation),
    ] {
        let mut proof = vec![0; PROOF_BYTES];
        proof[..8].copy_from_slice(header);
        let frame = case.frame(&proof);
        let path = check_path(&frame, &observed, &mut f).unwrap();
        let projection = path.statement();
        let s = case.statement(&path, &projection);
        assert_eq!(verify(&s, &proof, &mut f), Err(why));
        let mut verifier = Bridge {
            key_der: case.key,
            policy: case.policy,
            params: s.params,
        };
        assert!(matches!(
            verify_release(
                &frame,
                &observed,
                projection,
                Origin::SignedBy {
                    proof: &proof,
                    verifier: &mut verifier
                },
                &mut f
            ),
            Err(weavon_disclose::Error::Witness)
        ));
        assert_eq!(f.depth(), 0);
    }
}

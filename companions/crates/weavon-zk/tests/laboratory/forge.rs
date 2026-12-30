use super::*;
use crate::{TreeCoins, WITNESS_BYTES, codec::PRODUCTION, origin::support::*, relation::Private};
use weavon_disclose::{
    CertificateInfo, ObservedRelease, Origin, VerifiedPath, ZkProofVerifier, emit_certificate,
    verify_release,
};
use weavon_proof_check::wire::{CheckerResult, replay_certificate};

fn forge(s: &Statement<'_>, relation: &codec::Relation) -> Vec<u8> {
    let bytes = [0x61; WITNESS_BYTES];
    let mut f = fuel();
    let mut tape = Private(BoundedBuf::new());
    tape.0.extend_from_slice(&bytes, &mut f).unwrap();
    assert_eq!(
        relation::evaluate(s, &tape, false, &mut f),
        Err(Error::Source)
    );
    let ctx = codec::context(s, relation, &mut f).unwrap().into_bytes();
    let (rows, seal) = tiles::rows(ctx, [0x71; 32], &bytes);
    let c = tiles::instance(ctx, seal);
    let code = Code::new();
    let mut noise = Noise {
        rng: &mut TreeCoins::new([5; 32]),
        f: &mut f,
    };
    let commit = pcs::Commitment::build(&rows, &code, Mode::Honest, &mut noise).unwrap();
    let mut proof = [&MAGIC[..], &seal, &commit.root()].concat();
    let state = bind(&ctx, &seal, &commit.root());
    let (seed, point, wires) = sum::prove(state, &mut proof, &c, &rows, &commit).unwrap();
    commit
        .open(&mut proof, seed, &point, &wires, &code)
        .unwrap();
    assert_eq!(proof.len(), PROOF_BYTES);
    proof
}

struct Adapter {
    case: Fixture,
    params: crate::Digest32,
}
impl ZkProofVerifier for Adapter {
    fn verify(
        &mut self,
        path: &VerifiedPath,
        proof: &[u8],
        f: &mut Fuel,
    ) -> weavon_disclose::Result<()> {
        let projection = path.statement();
        let s = Statement {
            params: self.params,
            ..self.case.statement(path, &projection)
        };
        verify_tape(&s, proof, f).map_err(|_| weavon_disclose::Error::Witness)
    }
}

fn release(
    case: Fixture,
    frame: &[u8],
    proof: &[u8],
    params: crate::Digest32,
) -> weavon_disclose::Result<(CheckerResult, bool)> {
    let mut f = fuel();
    let accepted = verify_release(
        frame,
        &ObservedRelease {
            output: output(),
            steps: &observed(),
        },
        checked(frame).statement(),
        Origin::SignedBy {
            proof,
            verifier: &mut Adapter { case, params },
        },
        &mut f,
    )?;
    let info = CertificateInfo {
        certificate_id: "cert_aabbccdd00112233",
        policy_version: "1.0.0",
        revision_id: "forged-origin",
        producer_source_tree: weavon_base::hash::Sha256::digest(b"tape"),
    };
    let certificate = emit_certificate(&accepted, info, &mut f)?;
    let production = certificate
        .windows(crate::POLICY_ID.len())
        .any(|w| w == crate::POLICY_ID.as_bytes());
    Ok((replay_certificate(&certificate, &mut f)?, production))
}

#[test]
fn a4_forged_tape_cannot_carry_the_production_relation() {
    for case in CASES {
        let path = case.path();
        let projection = path.statement();
        let production = case.statement(&path, &projection);
        let proof = forge(&production, &PRODUCTION);
        for params in [crate::parameters(), parameters()] {
            let s = Statement {
                params,
                ..production
            };
            assert_eq!(verify_tape(&s, &proof, &mut fuel()), Err(Error::Statement));
        }
        let path = case.tape_path();
        let projection = path.statement();
        let own = case.tape_statement(&path, &projection);
        assert_eq!(verify_tape(&own, &forge(&own, &TAPE), &mut fuel()), Ok(()));
        assert_eq!(
            verify_tape(&own, &proof, &mut fuel()),
            Err(Error::Reduction("sumcheck"))
        );
    }
}

#[test]
fn a5_forged_tape_cannot_release_under_the_production_relation() {
    let case = CASES[0];
    let path = case.path();
    let proof = forge(&case.statement(&path, &path.statement()), &PRODUCTION);
    for params in [crate::parameters(), parameters()] {
        assert_eq!(
            release(case, &case.frame(&proof), &proof, params),
            Err(weavon_disclose::Error::Witness)
        );
    }
    let path = case.tape_path();
    let proof = forge(&case.tape_statement(&path, &path.statement()), &TAPE);
    assert_eq!(
        release(case, &case.tape_frame(&proof), &proof, parameters()),
        Ok((CheckerResult::Verified, false))
    );
}

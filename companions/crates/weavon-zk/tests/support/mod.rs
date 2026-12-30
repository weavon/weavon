use std::{vec, vec::Vec};
use weavon_base::hash::Sha256;
use weavon_disclose::{
    ApprovedPlan, Capacity, DisclosedOutputPin, DocumentHandle, MaskId, ObservedRelease,
    ObservedStep, Policy, ProofSystem, WitnessProofHandle, check_path, commit, encode_frame, open,
};
use weavon_zk::*;
pub struct Tape(pub Vec<u8>);
impl ReadAt for Tape {
    fn exact(&mut self, off: u64, dst: &mut [u8], f: &mut Fuel) -> Result<()> {
        f.step(dst.len())?;
        let a = usize::try_from(off).map_err(|_| Error::Read)?;
        dst.copy_from_slice(
            self.0
                .get(a..)
                .and_then(|p| p.get(..dst.len()))
                .ok_or(Error::Read)?,
        );
        Ok(())
    }
}
pub fn fuel() -> Fuel {
    Fuel::new(usize::MAX, usize::MAX, 16)
}
pub const SEED: [u8; 32] = [79; 32];
#[derive(Clone, Copy)]
pub struct Fixture {
    pub pdf: &'static [u8],
    pub key: &'static [u8],
    pub policy: &'static [u8],
    pub word: &'static str,
}
macro_rules! case {
    ($name:literal,$key:literal,$word:literal) => {
        Fixture {
            pdf: include_bytes!(concat!("../fixtures/", $name, ".pdf")),
            key: include_bytes!(concat!("../fixtures/", $key, ".der")),
            policy: include_bytes!(concat!("../fixtures/", $name, ".policy")),
            word: $word,
        }
    };
}
pub const CASES: [Fixture; 4] = [
    case!("ed", "ed", "Azalea"),
    case!("ed2", "ed", "Hyacinth"),
    case!("rsa", "rsa", "Azalea"),
    case!("pss", "pss", "Azalea"),
];
pub fn output() -> DisclosedOutputPin {
    DisclosedOutputPin {
        digest: Sha256::digest(b"Record [mask]\nA123"),
        page_count: 1,
        byte_size: 18,
    }
}
pub fn observed() -> [ObservedStep<'static>; 4] {
    let u = form_units("Record", "", "A123");
    [
        ObservedStep::Visible(u[0]),
        ObservedStep::Mask(MaskId("m_1")),
        ObservedStep::Visible(u[2]),
        ObservedStep::Visible(u[3]),
    ]
}
pub fn checked(frame: &[u8]) -> VerifiedPath {
    check_path(
        frame,
        &ObservedRelease {
            output: output(),
            steps: &observed(),
        },
        &mut fuel(),
    )
    .unwrap()
}
impl Fixture {
    pub fn tape(self) -> Tape {
        let mut v = vec![0; WITNESS_BYTES];
        v[..4].copy_from_slice(&(self.pdf.len() as u32).to_be_bytes());
        v[4..4 + self.pdf.len()].copy_from_slice(self.pdf);
        v[4 + SOURCE_BYTES..].copy_from_slice(&SEED);
        Tape(v)
    }
    pub fn frame(self, proof: &[u8]) -> BoundedBuf {
        self.frame_with(
            proof,
            PROOF_BYTES,
            [RELATION_ID, POLICY_ID],
            &mut TreeCoins::new(SEED),
        )
    }
    pub fn frame_with(
        self,
        proof: &[u8],
        size: usize,
        [relation, policy]: [&str; 2],
        coins: &mut dyn Entropy,
    ) -> BoundedBuf {
        let f = &mut fuel();
        let units = form_units("Record", self.word, "A123");
        let tree = commit(&units, Capacity::new(1, f).unwrap(), coins, f).unwrap();
        let handle = DocumentHandle::SignedBy {
            signer_key: Sha256::digest(self.key),
            signer_subject: SUBJECT.into(),
            policy: Policy {
                id: policy.into(),
                digest: Sha256::digest(self.policy),
                canonicalizer: CANONICALIZER.into(),
            },
            relation_id: relation.into(),
            proof_system: ProofSystem::BinaryFieldSumcheckV1,
            witness: WitnessProofHandle {
                proof_id: "zkp_7f17e48224346a76e15353656f6b142f".into(),
                proof_digest: Sha256::digest(proof),
                proof_bytes: size as u64,
            },
        };
        let path = open(
            &tree,
            &ApprovedPlan {
                visible: &[0..1, 2..4],
                masks: &[MaskId("m_1")],
                handle: &handle,
                output: output(),
            },
            f,
        )
        .unwrap();
        encode_frame(&path, f).unwrap()
    }
    pub fn path(self) -> VerifiedPath {
        checked(&self.frame(&[]))
    }
    pub fn statement<'a>(self, path: &'a VerifiedPath, projection: &'a Digest32) -> Statement<'a> {
        Statement {
            path,
            public_projection: projection.as_bytes(),
            key_der: self.key,
            policy: self.policy,
            params: parameters(),
        }
    }
}

impl Scratch for Tape {
    fn write_at(&mut self, _off: u64, _src: &[u8], _: &mut Fuel) -> Result<()> {
        Err(Error::Read)
    }
}

pub struct TestCoins(pub u64);
impl Entropy for TestCoins {
    fn fill(&mut self, b: &mut [u8], f: &mut Fuel) -> weavon_disclose::Result<()> {
        f.step(b.len())?;
        for part in b.chunks_mut(8) {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            part.copy_from_slice(&self.0.to_le_bytes()[..part.len()]);
        }
        Ok(())
    }
}

#[cfg(feature = "experimental-d2")]
mod experimental;
#[cfg(feature = "experimental-d2")]
pub mod multi;
#[cfg(feature = "experimental-d2")]
pub use experimental::{NONCE, Replay};

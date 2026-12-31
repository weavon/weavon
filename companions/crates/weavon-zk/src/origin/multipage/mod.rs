//! Experimental signed PDF origin relation with eight private page slots.
mod inventory;
mod pdf;
pub use super::{FormCoins, PROOF_BYTES};
use super::{
    Profile,
    grid::{Grid, Wiring},
};
use crate::{
    BoundedBuf, Digest32, Entropy, Fuel, ReadAt, Result, Statement, VerifiedPath,
    codec::{POLICY_ID, Relation},
};
use weavon_base::hash::Sha256;

pub const RELATION_ID: &str = "zk.multipage_origin_v1";
pub const SOURCE_BYTES: usize = 16_384;
pub const WITNESS_BYTES: usize = 4 + SOURCE_BYTES + 32;
pub const CAPACITY_PAGES: u32 = 8;
const UNITS: usize = 16;
pub(super) const PROFILE: Profile = Profile {
    magic: b"WZOR3208",
    relation: Relation {
        id: RELATION_ID,
        policy: POLICY_ID,
        parameters,
        proof_bytes: PROOF_BYTES,
        pages: CAPACITY_PAGES,
    },
    witness_bytes: WITNESS_BYTES,
    compile,
    domain: b"weavon.zk.multipage.208.v1\0",
};

pub fn parameters() -> Digest32 {
    Sha256::digest(b"weavon.zk.multipage.v1\0links=tensor256;p=1..8;source=16384;pairs=8;cell=40;word=1..24;radix3=524288;layers=9;shuffle=256x15;prefix=32;sha256;sha512;Ed25519;RSA2048;h=4096;W=65536;K=17920;N=65536;Q=288;B=16;F=16x13;P=201b")
}

fn compile(s: &Statement<'_>, data: Option<&[u8]>, f: &mut Fuel) -> Result<Grid> {
    let mut g = Grid::new(data.is_some(), Wiring::of(s)?);
    let blank = [0; WITNESS_BYTES];
    let form = g.pages(s, data.unwrap_or(&blank))?;
    g.page_inventory(s, form, f)?;
    Ok(g)
}

pub fn prove_constrained(
    s: &Statement<'_>,
    w: &mut dyn ReadAt,
    rng: &mut dyn Entropy,
    f: &mut Fuel,
) -> Result<BoundedBuf> {
    PROFILE.prove(s, w, rng, f)
}
pub fn verify_constrained(s: &Statement<'_>, proof: &[u8], f: &mut Fuel) -> Result<()> {
    PROFILE.verify(s, proof, f)
}
pub struct ExperimentalVerifier<'a> {
    pub key_der: &'a [u8],
    pub policy: &'a [u8],
}
impl weavon_disclose::ZkProofVerifier for ExperimentalVerifier<'_> {
    fn verify(
        &mut self,
        path: &VerifiedPath,
        proof: &[u8],
        f: &mut Fuel,
    ) -> weavon_disclose::Result<()> {
        PROFILE.release(path, self.key_der, self.policy, proof, f)
    }
}
#[cfg(test)]
#[path = "../../../tests/constrained/pages.rs"]
mod tests;

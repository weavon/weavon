//! Closed entry points for zero-knowledge proofs of signed disclosure paths (D2).
//!
//! [`prove`], [`verify`] and [`Bridge`] refuse every statement. No function in the default build
//! issues or accepts a D2 proof.
//!
//! The `experimental-d2` feature adds the unreviewed profiles for isolated tests. Each path below
//! resolves only with that feature.
//!
#![cfg_attr(not(feature = "experimental-d2"), doc = "```compile_fail,E0433")]
#![cfg_attr(feature = "experimental-d2", doc = "```")]
//! let prove = weavon_zk::origin::prove_constrained;
//! ```
//!
#![cfg_attr(not(feature = "experimental-d2"), doc = "```compile_fail,E0433")]
#![cfg_attr(feature = "experimental-d2", doc = "```")]
//! type Adapter<'a> = weavon_zk::origin::ExperimentalVerifier<'a>;
//! ```
//!
#![cfg_attr(not(feature = "experimental-d2"), doc = "```compile_fail,E0433")]
#![cfg_attr(feature = "experimental-d2", doc = "```")]
//! let prove = weavon_zk::origin::multipage::prove_constrained;
//! ```
//!
#![cfg_attr(not(feature = "experimental-d2"), doc = "```compile_fail,E0433")]
#![cfg_attr(feature = "experimental-d2", doc = "```")]
//! type Adapter<'a> = weavon_zk::origin::multipage::ExperimentalVerifier<'a>;
//! ```
//!
#![cfg_attr(not(feature = "experimental-d2"), doc = "```compile_fail,E0433")]
#![cfg_attr(feature = "experimental-d2", doc = "```")]
//! let verify = weavon_zk::laboratory::verify_tape;
//! ```
//!
#![cfg_attr(not(feature = "experimental-d2"), doc = "```compile_fail,E0433")]
#![cfg_attr(feature = "experimental-d2", doc = "```")]
//! let verify = weavon_zk::control::verify_sha_chain;
//! ```
//!
#![cfg_attr(not(feature = "experimental-d2"), doc = "```compile_fail,E0425")]
#![cfg_attr(feature = "experimental-d2", doc = "```")]
//! let check = weavon_zk::check_witness;
//! ```
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "experimental-d2")]
macro_rules! binary_protocol {
    () => {
        #[cfg(test)]
        mod reference {
            include!("../../tests/reference/mod.rs");
        }
        mod circuit {
            include!("../circuit.rs");
        }
        mod code {
            include!("../code.rs");
        }
        mod adjoint {
            include!("../adjoint.rs");
        }
        mod column {
            include!("../column.rs");
        }
        mod fri {
            include!("../fri.rs");
        }
        mod lanes {
            include!("../lanes.rs");
        }
        mod pcs {
            include!("../pcs.rs");
        }
        mod reduce {
            include!("../reduce.rs");
        }
        mod ring {
            include!("../mask.rs");
        }
        mod tree {
            include!("../tree.rs");
        }
        mod sum {
            include!("../sum.rs");
        }
    };
}

#[cfg(feature = "experimental-d2")]
pub mod control;
pub use weavon_base::{BoundedBuf, BudgetError, Fuel, hash::Digest32};
pub use weavon_disclose::{Entropy, VerifiedPath};

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Budget(BudgetError),
    Disclosure(weavon_disclose::Error),
    Control(&'static str),
    Read,
    Parameters,
    Statement,
    Source,
    Cms,
    Signature,
    Extraction,
    Commitment,
    Constraint,
    UnprovedRelation,
    Proof,
    Reduction(&'static str),
}

impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<weavon_disclose::Error> for Error {
    fn from(e: weavon_disclose::Error) -> Self {
        match e {
            weavon_disclose::Error::Budget(b) => Self::Budget(b),
            _ => Self::Disclosure(e),
        }
    }
}
fn scoped<T>(f: &mut Fuel, run: impl FnOnce(&mut Fuel) -> Result<T>) -> Result<T> {
    f.enter()?;
    let result = run(f);
    f.leave()?;
    result
}

pub trait ReadAt {
    fn exact(&mut self, off: u64, dst: &mut [u8], f: &mut Fuel) -> Result<()>;
}
pub trait Scratch: ReadAt {
    fn write_at(&mut self, off: u64, src: &[u8], f: &mut Fuel) -> Result<()>;
}

pub struct Statement<'a> {
    pub path: &'a VerifiedPath,
    pub public_projection: &'a [u8],
    pub key_der: &'a [u8],
    pub policy: &'a [u8],
    pub params: Digest32,
}

#[cfg(all(test, feature = "experimental-d2"))]
extern crate self as weavon_zk;
#[cfg(test)]
extern crate std;

mod cms;
mod codec;
mod relation;
mod trace;
pub use codec::{CANONICALIZER, POLICY_ID, PROOF_BYTES, RELATION_ID, SUBJECT, parameters};
pub use relation::{SOURCE_BYTES, TreeCoins, WITNESS_BYTES, form_units};

#[cfg(feature = "experimental-d2")]
mod binary16;
#[cfg(feature = "experimental-d2")]
pub mod laboratory;
#[cfg(feature = "experimental-d2")]
pub mod origin;
#[cfg(feature = "experimental-d2")]
mod sha;
#[cfg(feature = "experimental-d2")]
pub use relation::check_witness;

pub fn prove(
    s: &Statement<'_>,
    w: &mut dyn ReadAt,
    _tmp: &mut dyn Scratch,
    _rng: &mut dyn Entropy,
    f: &mut Fuel,
) -> Result<BoundedBuf> {
    relation::check_witness(s, w, true, f)?;
    Err(Error::UnprovedRelation)
}

pub fn verify(s: &Statement<'_>, proof: &[u8], f: &mut Fuel) -> Result<()> {
    scoped(f, |f| {
        codec::context(s, &codec::PRODUCTION, f)?;
        let weavon_disclose::DocumentHandle::SignedBy { witness, .. } = s.path.handle() else {
            return Err(Error::Statement);
        };
        if proof.len() != PROOF_BYTES || !proof.starts_with(b"WZD2_001") {
            return Err(Error::Proof);
        }
        f.step(proof.len())?;
        if weavon_base::hash::Sha256::digest(proof) != witness.proof_digest {
            return Err(Error::Proof);
        }
        Err(Error::UnprovedRelation)
    })
}

pub struct Bridge<'a> {
    pub key_der: &'a [u8],
    pub policy: &'a [u8],
    pub params: Digest32,
}
impl weavon_disclose::ZkProofVerifier for Bridge<'_> {
    fn verify(
        &mut self,
        path: &VerifiedPath,
        proof: &[u8],
        f: &mut Fuel,
    ) -> weavon_disclose::Result<()> {
        verify(
            &Statement {
                path,
                public_projection: path.statement().as_bytes(),
                key_der: self.key_der,
                policy: self.policy,
                params: self.params,
            },
            proof,
            f,
        )
        .map_err(|e| match e {
            Error::Budget(b) => weavon_disclose::Error::Budget(b),
            _ => weavon_disclose::Error::Witness,
        })
    }
}

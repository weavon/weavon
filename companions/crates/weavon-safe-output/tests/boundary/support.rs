#[path = "../support/mod.rs"]
pub mod shared;
pub use shared::*;

use weavon_base::hash::Sha256;
use weavon_safe_output::CanonicalAtomRef;

pub fn sample_atom(id: &'static str, owner: &'static str) -> CanonicalAtomRef<'static> {
    CanonicalAtomRef {
        page: 1,
        atom_id: id,
        kind_code: 1,
        owner_id: owner,
        role_code: 2,
        paint_sha256: Sha256::digest(b"paint"),
        semantics_sha256: Sha256::digest(id.as_bytes()),
    }
}

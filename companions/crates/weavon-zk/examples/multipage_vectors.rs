#[path = "../tests/support/mod.rs"]
pub mod support;

use support::{TestCoins, fuel, multi::DOCS};
use weavon_base::hash::{Digest32, Sha256};
use weavon_zk::origin::multipage as multi;

fn main() {
    let case = DOCS[1];
    let path = case.path();
    let projection = path.statement();
    let s = case.statement(&path, &projection);
    let proof =
        multi::prove_constrained(&s, &mut case.tape(), &mut TestCoins(888), &mut fuel()).unwrap();
    let expected =
        Digest32::from_hex(include_str!("../tests/fixtures/multipage.sha256").trim()).unwrap();
    assert_eq!(proof.len(), multi::PROOF_BYTES);
    assert_eq!(Sha256::digest(&proof), expected);
    multi::verify_constrained(&s, &proof, &mut fuel()).unwrap();
    #[cfg(target_arch = "wasm32")]
    {
        static VERIFIED: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        assert!(VERIFIED.set(proof.into_vec()).is_ok());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(file) = std::env::args().nth(1) {
            std::fs::write(file, &proof[..]).unwrap();
        }
        println!("WZOR3208 verified {} bytes {expected:x}", proof.len());
    }
}

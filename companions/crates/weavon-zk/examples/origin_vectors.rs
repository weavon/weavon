#[path = "../tests/support/mod.rs"]
pub mod support;

use support::{CASES, TestCoins, fuel};
use weavon_base::hash::{Digest32, Sha256};
use weavon_zk::origin;

fn main() {
    let mut pins = include_str!("../tests/fixtures/origin.sha256").lines();
    for (i, case) in CASES.into_iter().enumerate() {
        let path = case.origin_path();
        let projection = path.statement();
        let statement = case.origin_statement(&path, &projection);
        let mut coins = TestCoins(883 + i as u64);
        let proof =
            origin::prove_constrained(&statement, &mut case.tape(), &mut coins, &mut fuel())
                .unwrap();
        let expected = Digest32::from_hex(pins.next().unwrap()).unwrap();
        assert_eq!(proof.len(), origin::PROOF_BYTES);
        assert_eq!(Sha256::digest(&proof), expected);
        origin::verify_constrained(&statement, &proof, &mut fuel()).unwrap();
    }
    assert_eq!(pins.next(), None);
}

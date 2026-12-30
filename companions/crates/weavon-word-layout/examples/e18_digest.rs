#[path = "../tests/common/mod.rs"]
pub mod common;
use common::*;
use weavon_base::hash::Sha256;
use weavon_word_layout::*;

fn main() {
    let mut digest = Sha256::new();
    for i in 0..20_000 {
        let bytes = stress(i);
        let mut fuel = weavon_base::Fuel::new(8 << 20, 5_000_000, 96);
        let result = layout_docx(
            &bytes,
            &WordLayoutConfig::default(),
            &mut Metrics,
            &mut Shapes,
            &mut fuel,
        )
        .unwrap();
        assert_eq!(fuel.depth(), 0);
        assert_eq!(result.replay.anchors.len(), 1);
        digest.update(result.page_atoms_digest.as_bytes());
        digest.update(Sha256::digest(&result.rfc13_json).as_bytes());
    }
    let hex = format!("{:x}", digest.finalize());
    if let Some(expected) = option_env!("E18_EXPECTED") {
        assert_eq!(hex, expected);
    } else {
        #[cfg(target_arch = "wasm32")]
        panic!("missing native digest");
        #[cfg(not(target_arch = "wasm32"))]
        println!("{hex}");
    }
}

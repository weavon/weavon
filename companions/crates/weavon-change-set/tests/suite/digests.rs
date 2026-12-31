//! Digests that `tools/check_store.py --constants` computes from RFC 11 alone.
use crate::common::*;
use weavon_change_set::*;

#[test]
fn digests_match_the_independent_reader() {
    let files = files("base");
    let mut sources = sources(&files);
    sources[3].fingerprint = Some(sha(b"analysis"));
    let mut store = MemStore::create(
        MemDisk::default(),
        PROJECT,
        "growth",
        7,
        &sources,
        &mut fuel(),
    )
    .unwrap();
    let edit = Edit::new(&pin(&mut store), "edit");
    let hex = |d: D| d.to_string();
    assert_eq!(
        hex(edit.base.digest()),
        "037c9ccb48f62cee317fa059fceccaef7383c95a27b138c7adb253de9eaa2be8"
    );
    assert_eq!(
        hex(edit.binding()),
        "2d5fb97c8d624de91b04ce499b0f42c6a648b3a33f9464230f903d667ca040e5"
    );
    for (gate, binding) in [
        (
            Gate::ReviewRequired,
            "4b543eb66e3c040d7cc9ef1bd168c9b2766f23d48ddb890c8345fa7af867bf9a",
        ),
        (
            Gate::UnevaluatedFormula,
            "e1c9f70277a0c0dbc8dac51fee4e81370f73df13bd9c841cdcaaaa79fffce0fb",
        ),
    ] {
        let attempt = Attempt {
            gate,
            writes: &[],
            ..edit.attempt(&[])
        };
        assert_eq!(hex(attempt.binding(&mut fuel()).unwrap()), binding);
    }
}

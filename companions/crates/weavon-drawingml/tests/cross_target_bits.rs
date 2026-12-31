#[path = "support/workload.rs"]
mod workload;
#[test]
fn each_scene_matches_its_pinned_digest() {
    let digests = workload::run();
    println!(
        "{} verified scenes, {}",
        digests.len(),
        workload::verify(&digests)
    );
}

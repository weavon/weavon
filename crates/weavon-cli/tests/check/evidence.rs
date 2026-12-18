use super::Work;

#[test]
fn check_evidence_rejects_duplicate_members_and_oversized_archives() {
    let work = Work::new("evidence-limits");
    work.write_zip(
        "dup.zip",
        &[
            ("source/a.md", "a"),
            ("record.json", "{}"),
            ("record.json", "{}"),
        ],
    );
    assert_eq!(work.code(&["check", "--evidence=dup.zip"]), 1);
    std::fs::File::create(work.0.join("huge.zip"))
        .expect("file")
        .set_len(80 << 20)
        .expect("sparse file");
    let rejected = work.run(&["check", "--evidence=huge.zip"]);
    assert_ne!(rejected.status.code().expect("exit code"), 0);
    assert!(!rejected.stderr.is_empty());
}

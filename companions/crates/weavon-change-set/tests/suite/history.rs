use crate::common::*;
use weavon_change_set::*;

#[test]
fn pin_generation_and_history_preserve_earlier_generations() {
    for make in WORLDS {
        let world = make();
        let gen7 = pin(&mut world.create_at(7));
        let edit1 = Edit::new(&gen7, "edit1");
        let commit1 = edit1.commit(&mut world.open()).unwrap();
        assert_eq!(commit1.outcome, Outcome::Published);
        assert_eq!(commit1.visible_generation, 8);

        let gen8 = world.pin();
        let edit2 = Edit::new(&gen8, "edit2");
        let commit2 = edit2.commit(&mut world.open()).unwrap();
        assert_eq!(commit2.outcome, Outcome::Published);
        assert_eq!(commit2.visible_generation, 9);

        let mut store = world.open();
        let hist = store.history(PROJECT, &mut fuel()).unwrap();
        assert_eq!(hist.len(), 3);
        assert_eq!(hist[0].generation, 7);
        assert_eq!(hist[0].staged_files, 0);
        assert_eq!(hist[1].generation, 8);
        assert_eq!(hist[1].staged_files, commit1.staged.len());
        assert_eq!(hist[2].generation, 9);
        assert_eq!(hist[2].staged_files, commit2.staged.len());
        assert_ne!(hist[0].manifest_digest, hist[1].manifest_digest);
        assert_ne!(hist[1].manifest_digest, hist[2].manifest_digest);

        let pinned7 = store
            .pin_generation(PROJECT, 7, &["optional.tex"], &mut fuel())
            .unwrap();
        let pinned8 = store
            .pin_generation(PROJECT, 8, &["optional.tex"], &mut fuel())
            .unwrap();
        let pinned9 = store
            .pin_generation(PROJECT, 9, &["optional.tex"], &mut fuel())
            .unwrap();

        assert_eq!(pinned7, gen7);
        assert_eq!(pinned8, gen8);
        assert_eq!(pinned9, world.pin());
        assert_eq!(
            pinned7.bytes("paper.tex").unwrap(),
            content("paper.tex", "base")
        );
        assert_eq!(
            pinned8.bytes("paper.tex").unwrap(),
            content("paper.tex", "edit1")
        );
        assert_eq!(
            pinned9.bytes("paper.tex").unwrap(),
            content("paper.tex", "edit2")
        );

        assert_eq!(
            store.pin_generation(PROJECT, 6, &[], &mut fuel()),
            Err(Error::Invalid)
        );
        assert_eq!(
            store.pin_generation(PROJECT, 10, &[], &mut fuel()),
            Err(Error::Invalid)
        );
        assert_eq!(
            store.pin_generation("other", 7, &[], &mut fuel()),
            Err(Error::Unmanaged)
        );
        assert_eq!(store.history("other", &mut fuel()), Err(Error::Unmanaged));
        assert_eq!(
            store.pin_generation(PROJECT, 7, &["paper.tex"], &mut fuel()),
            Err(Error::Unmanaged)
        );
    }
}

#[test]
fn stale_workbook_gate_maps_to_stale_workbook_refusal() {
    for make in WORLDS {
        for stale in [false, true] {
            let world = make();
            let base = pin(&mut world.create_at(7));
            let edit = Edit::new(&base, "edit");
            if stale {
                let same = files("base");
                world
                    .open()
                    .admit(&base, "r2", &sources(&same), &mut fuel())
                    .unwrap();
            }
            let writes = edit.writes();
            let attempt = Attempt {
                gate: Gate::StaleWorkbook,
                ..edit.attempt(&writes)
            };
            let commit = world
                .open()
                .commit(attempt, &mut no_check(), &mut fuel())
                .unwrap();
            let expected = if stale {
                Outcome::Refused(Refusal::StaleRead)
            } else {
                Outcome::Refused(Refusal::StaleWorkbook)
            };
            assert_eq!(commit.outcome, expected);
            assert!(commit.staged.is_empty());
        }
    }
}

fn directory(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("change-set-{name}-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn fs_store_enforces_readonly_files_and_pin_generation() {
    let dir = directory("history");
    let initial = files("base");
    let mut store = FsStore::create(
        FsDisk::new(&dir).unwrap(),
        PROJECT,
        "initial",
        0,
        &sources(&initial),
        &mut fuel(),
    )
    .unwrap();
    let gen0 = store.pin(PROJECT, &[], &mut fuel()).unwrap();
    let edit = Edit::new(&gen0, "v1");
    let committed = edit.commit(&mut store).unwrap();
    assert_eq!(committed.outcome, Outcome::Published);

    let head_meta = std::fs::metadata(dir.join("heads/first")).unwrap();
    assert!(head_meta.permissions().readonly());

    let hist = store.history(PROJECT, &mut fuel()).unwrap();
    assert_eq!(hist.len(), 2);
    assert_eq!(hist[0].generation, 0);
    assert_eq!(hist[1].generation, 1);
    let old = store.pin_generation(PROJECT, 0, &[], &mut fuel()).unwrap();
    assert_eq!(
        old.bytes("paper.tex").unwrap(),
        content("paper.tex", "base")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_copied_pointer_cannot_replace_the_published_link() {
    let dir = directory("pointer");
    let mut store = create(FsDisk::new(&dir).unwrap(), 7).unwrap();
    let mut disk = FsDisk::new(&dir).unwrap();
    assert_eq!(pin(&mut store).generation(), 7);
    disk.rename("heads/first", "saved", &mut fuel()).unwrap();
    std::fs::copy(dir.join("saved"), dir.join("heads/first")).unwrap();
    assert_eq!(store.pin(PROJECT, &[], &mut fuel()), Err(Error::Unmanaged));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn equal_documents_must_have_independent_storage() {
    let dir = directory("alias");
    let files = [("a.md", b"same".to_vec()), ("b.md", b"same".to_vec())];
    let mut store = FsStore::create(
        FsDisk::new(&dir).unwrap(),
        PROJECT,
        "initial",
        0,
        &sources(&files),
        &mut fuel(),
    )
    .unwrap();
    let mut disk = FsDisk::new(&dir).unwrap();
    assert_eq!(pin(&mut store).generation(), 0);
    let parent = "generations/00000000000000000000";
    let candidates = disk.list(parent, 1, &mut fuel()).unwrap();
    let files = format!("{parent}/{}/files", candidates[0]);
    let b = format!("{files}/b.md");
    disk.rename(&b, "saved", &mut fuel()).unwrap();
    assert!(
        disk.link(&format!("{files}/a.md"), &b, &mut fuel())
            .unwrap()
    );
    assert_eq!(store.pin(PROJECT, &[], &mut fuel()), Err(Error::Alias));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn a_sharing_conflict_alone_cannot_identify_a_copy() {
    let dir = directory("sharing");
    let mut disk = FsDisk::new(&dir).unwrap();
    let f = &mut fuel();
    assert!(disk.create("a", b"pointer", f).unwrap());
    assert!(disk.link("a", "link", f).unwrap());
    std::fs::copy(dir.join("a"), dir.join("copy")).unwrap();
    let id = disk.read("a", f).unwrap().unwrap().id;
    assert!(disk.same_file(("a", id), ("link", id)).unwrap());
    assert!(!disk.same_file(("a", id), ("copy", id)).unwrap());
    let reader = std::fs::File::open(dir.join("copy")).unwrap();
    assert_eq!(disk.same_file(("a", id), ("copy", id)), Err(Error::Io));
    drop(reader);
    std::fs::remove_dir_all(dir).unwrap();
}

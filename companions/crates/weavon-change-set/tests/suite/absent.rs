use crate::common::*;
#[cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};
use weavon_base::Fuel;
use weavon_change_set::*;

/// Changes of the project that keep every byte that the attempt read.
#[derive(Debug, Clone, Copy)]
enum Change {
    /// `optional.tex` was absent and now exists.
    Appears,
    /// One analysis fingerprint differs.
    Fingerprint,
    /// A new generation has the same names, bytes and analysis.
    SameBytes,
    /// The pointer of the same generation names another revision.
    Replaced,
}
const CHANGES: [Change; 4] = [
    Change::Appears,
    Change::Fingerprint,
    Change::SameBytes,
    Change::Replaced,
];

fn change(world: &World, base: &Snapshot, how: Change) {
    let mut files = files("base");
    if let Change::Appears = how {
        files.push(("optional.tex", content("optional.tex", "new")));
    }
    let mut sources = sources(&files);
    match how {
        Change::Fingerprint => sources[3].fingerprint = Some(sha(b"new analysis")),
        Change::Replaced => return replace_head(world, 7, &sources),
        _ => {}
    }
    world
        .open()
        .admit(base, "host.2", &sources, &mut fuel())
        .unwrap();
}

/// The tree digest of RFC 11 for what a reader sees now.
fn observed_tree(world: &World) -> D {
    let mut store = world.open();
    let now = match store.pin(PROJECT, &["optional.tex"], &mut fuel()) {
        Err(Error::Unmanaged) => store.pin(PROJECT, &[], &mut fuel()).unwrap(),
        now => now.unwrap(),
    };
    let reads = read_set(&now);
    sha(format!(r#"["{}",{},{reads}]"#, now.revision_id(), now.generation()).as_bytes())
}

fn assert_stale(world: &World, edit: &Edit, commit: &Commit) {
    assert_eq!(commit.outcome, Outcome::Refused(Refusal::StaleRead));
    assert_eq!(commit.rechecked_tree, observed_tree(world));
    assert_ne!(commit.rechecked_tree, edit.base.digest());
    assert!(commit.staged.is_empty());
    assert_kept(commit, edit.base.snapshot());
}

#[test]
fn each_change_before_the_commit_is_stale() {
    for make in WORLDS {
        for how in CHANGES {
            let world = make();
            let base = pin(&mut world.create_at(7));
            let edit = Edit::new(&base, "edit");
            change(&world, &base, how);
            let after = observed_tree(&world);
            let commit = edit.commit(&mut world.open()).unwrap();
            assert_stale(&world, &edit, &commit);
            assert_eq!(observed_tree(&world), after);
            assert!(world.list("quarantine").is_empty(), "{how:?} staged a file");
            assert_eq!(
                base.bytes("paper.tex").unwrap(),
                content("paper.tex", "base")
            );
        }
    }
}

/// Changes the project after staging and before the last check.
struct Late<'a>(&'a World, &'a Snapshot, Change);
impl Readback for Late<'_> {
    fn validate(&mut self, candidate: &Snapshot, _: &[Stage], _: &mut Fuel) -> R<()> {
        assert_eq!(candidate.generation(), 8);
        change(self.0, self.1, self.2);
        Ok(())
    }
    fn reanalyze(&mut self, now: &Snapshot, _: &mut Fuel) -> R<String> {
        Ok(analysis(now))
    }
}

#[test]
fn each_change_during_the_commit_is_stale() {
    for make in WORLDS {
        for how in CHANGES {
            let world = make();
            let base = pin(&mut world.create_at(7));
            let edit = Edit::new(&base, "edit");
            let writes = edit.writes();
            let mut late = Late(&world, &base, how);
            let result = world
                .open()
                .commit(edit.attempt(&writes), &mut late, &mut fuel());
            assert_stale(&world, &edit, &result.unwrap());
            assert_eq!(world.list("quarantine").len(), 1, "{how:?}");
            let found = world.open().recover(PROJECT, edit.binding(), &mut fuel());
            assert_eq!(found, Ok(None));
        }
    }
}

#[test]
fn a_pin_checks_each_absent_name() {
    for make in WORLDS {
        let world = make();
        let mut store = world.create_at(7);
        let mut pin = |project: &str, absent: &[&str]| {
            let pinned = store.pin(project, absent, &mut fuel());
            pinned.map(|s| s.absent().to_vec())
        };
        assert_eq!(
            pin(PROJECT, &["z.tex", "a.tex"]).unwrap(),
            ["a.tex", "z.tex"]
        );
        assert_eq!(pin("project.other", &[]), Err(Error::Unmanaged));
        assert_eq!(pin(PROJECT, &["paper.tex"]), Err(Error::Unmanaged));
        assert_eq!(pin(PROJECT, &["Paper.TEX"]), Err(Error::Alias));
        assert_eq!(pin(PROJECT, &["a.tex", "A.tex"]), Err(Error::Alias));
        for path in [
            "", "../a.tex", "a/b.tex", "/a.tex", ".a.tex", "a.tex.", "a\0.tex", "é.tex",
        ] {
            assert_eq!(pin(PROJECT, &[path]), Err(Error::Unmanaged), "{path:?}");
        }
    }
}

#[test]
fn a_read_set_matches_its_snapshot_exactly() {
    let world = World::mem();
    let base = pin(&mut world.create_at(7));
    let reads = read_set(&base);
    let digest = |id: &str| base.revision(id).unwrap().digest.to_string();
    let row = |id: &str| revision_row(base.revision(id).unwrap());
    let bind = |text: &str| base.bind(text.as_bytes(), &mut fuel()).map(|r| r.digest());
    let edit = |from: &str, to: &str| {
        assert!(reads.contains(from), "{from}");
        bind(&reads.replacen(from, to, 1))
    };

    let expected = sha(format!(r#"["growth",7,{reads}]"#).as_bytes());
    assert_eq!(bind(&reads), Ok(expected));

    let first = format!("{},", row("data.xlsx"));
    let swapped = format!("{},{first}", row("deck.pptx"));
    let both = format!("{first}{},", row("deck.pptx"));
    let cases = [
        (
            edit(&digest("paper.tex"), &digest("paper.pdf")),
            Error::Reanalyze,
        ),
        (edit("seg.1", "seg.2"), Error::Reanalyze),
        (
            edit(
                r#""segmentation"#,
                &format!(r#""fingerprint":"{expected}","segmentation"#),
            ),
            Error::Reanalyze,
        ),
        (
            edit(r#""source_id":"deck.pptx""#, r#""source_id":"Deck.pptx""#),
            Error::Alias,
        ),
        (
            edit(r#""source_id":"deck.pptx""#, r#""source_id":"dock.pptx""#),
            Error::Unmanaged,
        ),
        (
            edit(r#""source_id":"deck.pptx""#, r#""source_id":"../a.pptx""#),
            Error::Unmanaged,
        ),
        (edit(&first, &format!("{first}{first}")), Error::Alias),
        (edit(&first, ""), Error::Invalid),
        (edit(&both, &swapped), Error::Invalid),
        (
            edit(r#"["optional.tex"]"#, r#"["paper.tex"]"#),
            Error::Unmanaged,
        ),
        (
            edit(r#"["optional.tex"]"#, r#"["PAPER.tex"]"#),
            Error::Alias,
        ),
        (edit(r#"["optional.tex"]"#, "[]"), Error::Invalid),
        (
            edit(r#"["optional.tex"]"#, r#"["other.tex"]"#),
            Error::Invalid,
        ),
        (
            edit(r#"["optional.tex"]"#, r#"["../a.tex"]"#),
            Error::Unmanaged,
        ),
        (
            edit(r#"["optional.tex"]"#, r#"["OPTIONAL.tex","optional.tex"]"#),
            Error::Alias,
        ),
        (edit("project.growth", "project.other"), Error::Unmanaged),
        (edit(r#"{"absent""#, r#"{ "absent""#), Error::Invalid),
        (edit("[]}", "[]}\n"), Error::Invalid),
        (
            edit(r#""text_inventory":[]"#, r#""absent":[]"#),
            Error::Invalid,
        ),
        (bind("[]"), Error::Invalid),
        (bind("{}"), Error::Invalid),
        (bind(""), Error::Invalid),
    ];
    for (i, (result, error)) in cases.into_iter().enumerate() {
        assert_eq!(result, Err(error), "case {i}");
    }
}

/// Text in the members that this crate does not interpret cannot stand in for
/// the reads.
#[test]
fn nested_reads_do_not_count() {
    let world = World::mem();
    let base = pin(&mut world.create_at(7));
    let decoy = r#"[{"absent":["a,b]}\"{"],"revisions":[]}]"#;
    let reads = read_set(&base).replace(
        r#""text_inventory":[]"#,
        &format!(r#""text_inventory":{decoy}"#),
    );
    let bound = base.bind(reads.as_bytes(), &mut fuel()).unwrap();
    assert_eq!(
        bound.digest(),
        sha(format!(r#"["growth",7,{reads}]"#).as_bytes())
    );
    let files = files("base");
    let mut store = world.open();
    store
        .admit(&base, "host.2", &sources(&files), &mut fuel())
        .unwrap();
    let attempt = Attempt {
        base: &bound,
        writes: &[],
        gate: Gate::Ready,
        plan_digest: sha(b"plan"),
    };
    let commit = store.commit(attempt, &mut no_check(), &mut fuel()).unwrap();
    assert_eq!(
        commit.rechecked_tree,
        sha(format!(r#"["host.2",8,{reads}]"#).as_bytes())
    );
}

#[test]
fn malformed_writes_are_refused_before_the_disk() {
    let world = World::mem();
    let mut files = files("base");
    files.push(("filing.xhtml", b"<html/>".to_vec()));
    let mut store = Managed::create(
        world.plain(),
        PROJECT,
        "growth",
        7,
        &sources(&files),
        &mut fuel(),
    )
    .unwrap();
    let base = pin(&mut store);
    let bound = bind(&base);
    let write = |source_id, bytes| Write {
        source_id,
        before: base.revision(source_id).map_or(sha(b""), |r| r.digest),
        bytes,
        receipt: sha(b"receipt"),
    };
    let tex = write("paper.tex", b"new");
    let wrong = Write {
        before: sha(b"old"),
        ..tex
    };
    let cases: [(&[Write<'_>], Error); 7] = [
        (&[tex, write("data.xlsx", b"new")], Error::Invalid),
        (&[tex, tex], Error::Invalid),
        (&[wrong], Error::Invalid),
        (&[write("filing.xhtml", b"new")], Error::Invalid),
        (&[write("optional.tex", b"new")], Error::Unmanaged),
        (&[write("../paper.tex", b"new")], Error::Unmanaged),
        (&[write("paper.tex", &files[3].1)], Error::Reanalyze),
    ];
    for (writes, error) in cases {
        let attempt = Attempt {
            base: &bound,
            writes,
            gate: Gate::Ready,
            plan_digest: sha(b"plan"),
        };
        assert_eq!(attempt.binding(&mut fuel()), Err(error));
        let result = store.commit(attempt, &mut no_check(), &mut fuel());
        assert_eq!(result, Err(error));
    }
    assert!(world.list("attempts").is_empty());
    assert_eq!(world.pin(), base);
}

#[test]
fn host_files_need_managed_names() {
    let sources = |names: &[&'static str]| {
        let source = |source_id: &&'static str| Source {
            source_id,
            bytes: b"x",
            segmentation_version: "seg.1",
            fingerprint: None,
        };
        names.iter().map(source).collect::<Vec<_>>()
    };
    let create = |files: &[Source<'_>]| {
        MemStore::create(MemDisk::default(), PROJECT, "r", 0, files, &mut fuel()).map(drop)
    };
    assert_eq!(create(&sources(&["b.tex", "a.tex"])), Ok(()));
    assert_eq!(create(&[]), Err(Error::Invalid));
    assert_eq!(create(&sources(&["a.tex", "A.tex"])), Err(Error::Alias));
    assert_eq!(create(&sources(&["a.tex", "a.tex"])), Err(Error::Alias));
    assert_eq!(create(&sources(&["../a.tex"])), Err(Error::Unmanaged));
    let mut version = sources(&["a.tex"]);
    version[0].segmentation_version = "a\"b";
    assert_eq!(create(&version), Err(Error::Invalid));
}

#[cfg(unix)]
fn files_dir(root: &TempRoot) -> PathBuf {
    let parent = root.0.join("generations/00000000000000000007");
    let candidate = fs::read_dir(parent).unwrap().next().unwrap().unwrap();
    candidate.path().join("files")
}

#[cfg(unix)]
#[test]
fn a_change_behind_the_store_is_found() {
    type Tamper = fn(&PathBuf);
    let cases: [(&str, Tamper, Option<Error>); 9] = [
        (
            "Finder metadata",
            |d| fs::write(d.join(".DS_Store"), "x").unwrap(),
            None,
        ),
        (
            "Word owner file",
            |d| fs::write(d.join("~$report.docx"), "x").unwrap(),
            None,
        ),
        (
            "extra file",
            |d| fs::write(d.join("optional.tex"), "x").unwrap(),
            Some(Error::Unmanaged),
        ),
        (
            "missing file",
            |d| fs::remove_file(d.join("paper.tex")).unwrap(),
            Some(Error::Unmanaged),
        ),
        (
            "changed bytes",
            |d| {
                let path = d.join("paper.tex");
                assert!(
                    fs::write(&path, "x").is_err(),
                    "a managed file is read-only"
                );
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
                fs::write(&path, "x").unwrap();
            },
            Some(Error::Unmanaged),
        ),
        (
            "hard link",
            |d| fs::hard_link(d.join("paper.tex"), d.join("../../../../outside")).unwrap(),
            Some(Error::Alias),
        ),
        (
            "symbolic link to a file",
            |d| {
                fs::rename(d.join("paper.tex"), d.join("../../../../outside")).unwrap();
                std::os::unix::fs::symlink("../../../../outside", d.join("paper.tex")).unwrap();
            },
            Some(Error::Alias),
        ),
        (
            "symbolic link to a directory",
            |d| {
                fs::rename(d, d.join("../../../../outside")).unwrap();
                std::os::unix::fs::symlink("../../../outside", d).unwrap();
            },
            Some(Error::Alias),
        ),
        (
            "directory in place of a file",
            |d| {
                fs::remove_file(d.join("paper.tex")).unwrap();
                fs::create_dir(d.join("paper.tex")).unwrap();
            },
            Some(Error::Unmanaged),
        ),
    ];
    for (name, tamper, error) in cases {
        let root = temp_root();
        let mut store = FsStore::create(
            FsDisk::new(&root.0).unwrap(),
            PROJECT,
            "growth",
            7,
            &sources(&files("base")),
            &mut fuel(),
        )
        .unwrap();
        let edit = Edit::new(&pin(&mut store), "edit");
        tamper(&files_dir(&root));
        let pinned = store.pin(PROJECT, &[], &mut fuel()).map(drop);
        assert_eq!(pinned.err(), error, "{name}");
        let commit = edit.commit(&mut store);
        assert_eq!(commit.as_ref().err(), error.as_ref(), "{name}");
        if error.is_none() {
            edit.assert_visible(&pin(&mut store));
        }
    }
}

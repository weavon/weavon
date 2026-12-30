//! Counts, budgets and number forms at the border of the store.
use crate::common::*;
use weavon_base::{BudgetError, Fuel};
use weavon_change_set::*;

const FILES: usize = 4096;

fn names(count: usize) -> Vec<String> {
    (0..count).map(|i| format!("file{i:05}")).collect()
}

fn small<'a>(names: &'a [String]) -> Vec<Source<'a>> {
    let source = |source_id: &'a String| Source {
        source_id,
        bytes: b"x",
        segmentation_version: "seg.1",
        fingerprint: None,
    };
    names.iter().map(source).collect()
}

/// Run a call that must fail as [`Error::Invalid`]. Returns its memory charge.
fn charged<X>(call: impl FnOnce(&mut Fuel) -> R<X>) -> usize {
    let mut f = fuel();
    let before = f.bytes_left();
    assert_eq!(call(&mut f).err(), Some(Error::Invalid));
    before - f.bytes_left()
}

#[test]
fn an_impossible_count_reserves_nothing() {
    let names = names(FILES + 1);
    let many = small(&names);
    let created = |f: &mut Fuel| MemStore::create(MemDisk::default(), PROJECT, "r", 0, &many, f);
    assert_eq!(charged(created), 0);

    let world = World::mem();
    let mut store = world.create_at(7);
    let base = pin(&mut store);
    assert_eq!(charged(|f| store.admit(&base, "r", &many, f)), 0);

    let edit = Edit::new(&base, "edit");
    let one = edit.writes()[0];
    let writes = vec![one; NAMES.len() + 1];
    assert_eq!(charged(|f| edit.attempt(&writes).binding(f)), 0);

    // The project has 5 files, so 4,092 absent names are one too many. The
    // store reads one manifest to know that and copies no name.
    let absent: Vec<_> = names.iter().map(String::as_str).collect();
    let limit = FILES - NAMES.len();
    let over = charged(|f| store.pin(PROJECT, &absent[..=limit], f));
    assert!(over < limit * size_of::<String>(), "{over}");
    let pinned = store.pin(PROJECT, &absent[..limit], &mut fuel()).unwrap();
    assert_eq!(pinned.absent().len(), limit);
    assert_eq!(charged(|f| store.pin(PROJECT, &absent[..FILES], f)), 0);
}

#[test]
fn a_full_project_works_and_one_more_read_does_not() {
    let names = names(FILES);
    let store = MemStore::create(
        MemDisk::default(),
        PROJECT,
        "r",
        0,
        &small(&names),
        &mut fuel(),
    );
    let mut store = store.unwrap();
    let base = store.pin(PROJECT, &[], &mut fuel()).unwrap();
    assert!(charged(|f| store.pin(PROJECT, &["more"], f).map(drop)) > 0);
    let reads = read_set(&base);
    assert!(base.bind(reads.as_bytes(), &mut fuel()).is_ok());
    let more = reads.replace(r#""absent":[]"#, r#""absent":["more"]"#);
    assert_eq!(
        base.bind(more.as_bytes(), &mut fuel()).err(),
        Some(Error::Invalid)
    );
}

/// Each number of RFC 11 is an integer. Another spelling would give the same
/// read set another digest.
#[test]
fn a_read_set_has_one_spelling_for_each_number() {
    let world = World::mem();
    let base = pin(&mut world.create_at(7));
    let bind = |value: &str| {
        let reads = read_set(&base).replace(
            r#""text_inventory":[]"#,
            &format!(r#""text_inventory":[{value}]"#),
        );
        base.bind(reads.as_bytes(), &mut fuel()).map(drop)
    };
    for good in [
        "0",
        "1",
        "-1",
        "10",
        "18446744073709551615",
        "9007199254740993",
        "123456789012345678901234567890",
        "true,false,null",
        r#"{"a":[1,{"b":-20}],"c":3}"#,
        r#""1.0","1e0","-0","01","a\",1.5,\"b","\\""#,
        r#"{"1.0":2}"#,
    ] {
        assert_eq!(bind(good), Ok(()), "{good}");
    }
    for bad in [
        "1.0",
        "1e0",
        "1E0",
        "1e+2",
        "1e-401",
        "-0",
        "-1.5",
        "0.0",
        "0e1",
        "1.00000000000000001",
        "9007199254740993.0",
        r#"{"a":[1,{"b":2.0}]}"#,
        r#""x",1.0"#,
        r#"["\\",1.0]"#,
    ] {
        assert_eq!(bind(bad), Err(Error::Invalid), "{bad}");
    }
}

/// Every operation of the memory disk that keeps something, with each budget
/// that is too small for it.
#[test]
fn the_memory_disk_charges_before_it_changes() {
    type Operation = fn(&mut MemDisk, &mut Fuel) -> R<()>;
    let name = "a-name-that-the-disk-keeps";
    let operations: [(&str, usize, Operation); 4] = [
        ("make_dir", 0, |d, f| {
            d.make_dir("a-name-that-the-disk-keeps", f).map(drop)
        }),
        ("link", 0, |d, f| {
            d.link("old/file", "a-name-that-the-disk-keeps", f)
                .map(drop)
        }),
        ("create", 100, |d, f| {
            d.create("a-name-that-the-disk-keeps", &[7; 100], f)
                .map(drop)
        }),
        ("rename", 0, |d, f| {
            d.rename("old", "a-name-that-the-disk-keeps", f)
        }),
    ];
    let prepared = || {
        let mut disk = MemDisk::default();
        disk.make_dir("old", &mut fuel()).unwrap();
        disk.create("old/file", b"x", &mut fuel()).unwrap();
        disk
    };
    for (label, content, run) in operations {
        let mut f = fuel();
        let all = f.bytes_left();
        run(&mut prepared(), &mut f).unwrap();
        let cost = all - f.bytes_left();
        assert!(
            cost >= content + name.len() + size_of::<String>(),
            "{label}"
        );
        for bytes in 0..=cost {
            let mut disk = prepared();
            let before = format!("{disk:?}");
            let result = run(&mut disk, &mut Fuel::new(bytes, usize::MAX, 0));
            match result {
                Ok(()) => assert_ne!(format!("{disk:?}"), before, "{label} {bytes}"),
                Err(e) => {
                    assert_eq!(e, Error::Budget(BudgetError::BytesExhausted));
                    assert_eq!(format!("{disk:?}"), before, "{label} {bytes}");
                }
            }
            assert!(bytes >= name.len() || result.is_err(), "{label} {bytes}");
        }
    }
}

/// The start of a lock file names its owner. Another program can leave a file of
/// any size there, or keep on writing to it.
#[cfg(unix)]
#[test]
fn a_growing_lock_file_has_one_owner() {
    use std::{fs::File, io::Write as _, thread, time::*};
    let world = World::fs();
    let edit = Edit::new(&pin(&mut world.create_at(7)), "edit");
    let World::Fs(root) = &world else {
        unreachable!()
    };
    let path = root.0.join("lock");
    let mut lock = File::create(&path).unwrap();
    lock.write_all(&[b'x'; 128]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    thread::scope(|s| {
        s.spawn(|| {
            while path.exists() && Instant::now() < deadline {
                lock.write_all(b"x").unwrap();
                thread::sleep(Duration::from_micros(100));
            }
        });
        assert_eq!(edit.commit(&mut world.open()), Ok(edit.expected()));
        assert!(Instant::now() < deadline);
    });
    assert!(!path.exists());
}

/// A pointer can name a manifest that no store wrote. The store counts the rows
/// of a list before it keeps the first one.
#[test]
fn a_forged_manifest_cannot_have_a_longer_list() {
    let zero = "0".repeat(64);
    let file = format!(
        r#"{{"analysis":{{"segmentation_version":"seg.1"}},"digest":"{zero}","source_id":"a"}}"#
    );
    let stage = format!(
        r#"{{"after_sha256":"{zero}","before_sha256":"{zero}","receipt_sha256":"{zero}","source_id":"a"}}"#
    );
    let long = |row: &str| vec![row; FILES + 1].join(",");
    let cost = |files: [&str; 2], stages: [&str; 2]| {
        let manifest = format!(
            r#"{{"attempt":null,"{}":[{}],"generation":0,"project_id":"p","revision_id":"r","{}":[{}]}}"#,
            files[0], files[1], stages[0], stages[1]
        );
        let digest = sha(manifest.as_bytes());
        let pointer = format!(
            r#"{{"generation":0,"manifest_sha256":"{digest}","revision_id":"r","slot":0,"version":1}}"#
        );
        let mut disk = MemDisk::default();
        let zero = "generations/00000000000000000000";
        let dir = format!("{zero}/{digest}.0");
        for path in ["heads", "generations", zero, &dir] {
            assert_eq!(disk.make_dir(path, &mut fuel()), Ok(true));
        }
        for (path, text) in [
            (format!("{dir}/manifest.json"), manifest),
            ("heads/first".into(), pointer),
        ] {
            assert_eq!(disk.create(&path, text.as_bytes(), &mut fuel()), Ok(true));
        }
        let mut f = fuel();
        let before = f.bytes_left();
        let opened = Managed::open(disk, &mut f).err();
        assert_eq!(opened, Some(Error::Unmanaged));
        before - f.bytes_left()
    };
    let (files, stages) = (long(&file), long(&stage));
    // Without its key, a list costs only the read.
    assert_eq!(
        cost(["files", &files], ["stages", ""]),
        cost(["filez", &files], ["stages", ""])
    );
    assert_eq!(
        cost(["files", &file], ["stages", &stages]),
        cost(["files", &file], ["stagez", &stages])
    );
}

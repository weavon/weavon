use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use super::super::NativeHost;
use super::super::Principal;
use super::tests::{during_swaps, exchange, scratch, text};
use super::*;

#[cfg(target_os = "macos")]
fn let_write(path: &Path, id: u32) {
    let user = nix::unistd::User::from_uid(id.into()).unwrap().unwrap();
    let status = std::process::Command::new("/bin/chmod")
        .args(["+a", &format!("user:{} allow write", user.name)])
        .arg(path)
        .status();
    assert!(status.unwrap().success());
}

#[cfg(target_os = "linux")]
fn let_write(path: &Path, id: u32) {
    const ANY: u32 = u32::MAX;
    let mode = std::fs::metadata(path).unwrap().permissions().mode();
    let bits = |shift: u32| u16::try_from(mode >> shift & 7).unwrap();
    let mut list = 2u32.to_le_bytes().to_vec();
    for (tag, bits, id) in [
        (0x01u16, bits(6), ANY),
        (0x02, 6, id),
        (0x04, bits(3), ANY),
        (0x10, 7, ANY),
        (0x20, bits(0), ANY),
    ] {
        list.extend(tag.to_le_bytes());
        list.extend(bits.to_le_bytes());
        list.extend(id.to_le_bytes());
    }
    let flags = rustix::fs::XattrFlags::empty();
    rustix::fs::setxattr(path, "system.posix_acl_access", &list, flags).unwrap();
}

fn host(root: &Path) -> PolicyHost<NativeHost> {
    let policy = CapabilityPolicy::deny_all().allow_read_root(text(root));
    PolicyHost::new(NativeHost, policy)
}

type Facts = std::result::Result<EntryAccess, String>;

fn facts(host: &mut dyn Host, path: &Path) -> Facts {
    host.entry_access(&[&text(path)])
        .map(|mut facts| facts.remove(0))
        .map_err(|error| error.to_string())
}

fn writers(facts: &EntryAccess) -> &[Principal] {
    match facts {
        EntryAccess::Unix(entry) => &entry.acl_writers,
        EntryAccess::Windows(_) => &[],
    }
}

fn read_during_swaps<H: Host + Send>(
    hosts: [H; 4],
    path: &Path,
    swap: impl Fn() + Sync,
) -> Vec<Facts> {
    let read_for_one_second = |mut host: H| {
        let start = Instant::now();
        let mut found = Vec::new();
        while start.elapsed() < Duration::from_secs(1) {
            found.push(facts(&mut host, path));
        }
        found
    };
    let mut found = Vec::new();
    during_swaps(swap, || {
        std::thread::scope(|scope| {
            let readers = hosts.map(|host| scope.spawn(move || read_for_one_second(host)));
            for reader in readers {
                found.extend(reader.join().unwrap());
            }
        });
    });
    found
}

#[test]
fn a_swap_gives_no_access_control_list_of_an_outside_file_with_the_same_owner_and_mode() {
    let dir = scratch("acl-race");
    let (above, other) = (dir.join("above"), dir.join("other"));
    for (folder, id) in [(&above, 1), (&other, 4)] {
        std::fs::create_dir_all(folder.join("root")).unwrap();
        std::fs::write(folder.join("root/a.md"), "a").unwrap();
        let_write(&folder.join("root/a.md"), id);
    }
    let file = above.join("root/a.md");
    let inside = facts(&mut NativeHost, &file).unwrap();
    let outside = facts(&mut NativeHost, &other.join("root/a.md")).unwrap();
    assert_eq!((writers(&inside).len(), writers(&outside).len()), (1, 1));
    assert_ne!(writers(&inside), writers(&outside));
    let without_list = |facts: &EntryAccess| match facts.clone() {
        EntryAccess::Unix(mut entry) => {
            entry.acl_writers.clear();
            EntryAccess::Unix(entry)
        }
        windows @ EntryAccess::Windows(_) => windows,
    };
    assert_eq!(without_list(&inside), without_list(&outside));

    let hosts = [(); 4].map(|()| host(&above.join("root")));
    let results = read_during_swaps(hosts, &file, || exchange(&above, &other));
    let found: Vec<_> = results.into_iter().flatten().collect();
    let wrong = found.iter().filter(|&facts| *facts == outside).count();
    println!("{} results, {wrong} of the outside file", found.len());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!found.is_empty());
    assert_eq!(wrong, 0, "results of the outside file");
    assert!(found.iter().all(|facts| *facts == inside));
}

#[cfg(target_os = "linux")]
#[test]
fn a_swap_of_an_entry_gives_the_native_host_the_facts_of_one_entry() {
    let dir = scratch("native-acl-race");
    let [file, target, link] = ["file", "target", "link"].map(|name| dir.join(name));
    for (path, mode, id) in [(&file, 0o644, 1), (&target, 0o600, 4)] {
        std::fs::write(path, "a").unwrap();
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
        let_write(path, id);
    }
    std::os::unix::fs::symlink("target", &link).unwrap();
    let Ok(EntryAccess::Unix(link_facts)) = facts(&mut NativeHost, &link) else {
        panic!("the link has facts");
    };
    assert_eq!(link_facts.kind, PathKind::SymbolicLink);
    assert_eq!(link_facts.acl_writers, []);
    let mut failures = Vec::new();
    for other in [&link, &target] {
        let entries = [&file, other].map(|path| facts(&mut NativeHost, path));
        assert!(
            entries.iter().all(std::result::Result::is_ok),
            "{entries:?}"
        );
        assert_ne!(entries[0], entries[1]);
        let hosts = [(); 4].map(|()| NativeHost);
        let found = read_during_swaps(hosts, &file, || exchange(&file, other));
        let wrong: Vec<_> = found.iter().filter(|&f| !entries.contains(f)).collect();
        println!(
            "{}: {} results, {} wrong",
            other.display(),
            found.len(),
            wrong.len()
        );
        assert!(entries.iter().all(|entry| found.contains(entry)));
        failures.extend(wrong.first().map(|&facts| facts.clone()));
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_folder_that_took_the_name_of_a_different_folder_is_not_the_same_folder() {
    let dir = scratch("same-folder");
    let (one, other) = (dir.join("one"), dir.join("other"));
    std::fs::create_dir(&one).unwrap();
    std::fs::create_dir(&other).unwrap();
    let folder = crate::OpenFolder::open(&dir).unwrap();
    let before = folder.entry("one".as_ref()).unwrap().unwrap();
    let is_same = || {
        folder
            .open_unchanged_folder("one".as_ref(), before)
            .unwrap()
            .is_some()
    };
    let is_same_before = is_same();
    exchange(&one, &other);
    let is_same_after = is_same();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!((is_same_before, is_same_after), (true, false));
}

#[test]
fn a_policy_gives_the_facts_of_the_native_host_for_each_type_and_mode_of_an_entry() {
    let dir = scratch("acl-parity");
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let mut paths = vec![root.clone()];
    for mode in [0o000, 0o111, 0o444, 0o644, 0o1777] {
        let (file, folder) = (
            root.join(format!("file-{mode:o}")),
            root.join(format!("folder-{mode:o}")),
        );
        std::fs::write(&file, "a").unwrap();
        std::fs::create_dir(&folder).unwrap();
        for path in [file, folder] {
            std::fs::set_permissions(&path, PermissionsExt::from_mode(mode)).unwrap();
            let_write(&path, 1);
            paths.push(path);
        }
    }
    let pipe = root.join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let_write(&pipe, 1);
    std::fs::write(root.join("plain"), "a").unwrap();
    std::os::unix::fs::symlink("file-644", root.join("link")).unwrap();
    paths.extend([pipe, root.join("plain"), root.join("link")]);

    let compare = |host: &mut dyn Host, path: &Path| {
        let native = facts(&mut NativeHost, path);
        (facts(host, path) != native).then(|| (path.to_path_buf(), native, facts(host, path)))
    };
    let mut below = host(&root);
    let mut failures: Vec<_> = paths
        .iter()
        .filter_map(|path| compare(&mut below, path))
        .collect();
    let with_a_list =
        |path: &&PathBuf| facts(&mut below, path).is_ok_and(|facts| !writers(&facts).is_empty());
    let lists = paths.iter().filter(with_a_list).count();
    let mut system = host(Path::new("/"));
    failures.extend(
        ["/", "/dev", "/dev/null", "/usr", "/usr/bin/env"]
            .iter()
            .filter_map(|path| compare(&mut system, Path::new(path))),
    );
    for path in &paths {
        let _ = std::fs::set_permissions(path, PermissionsExt::from_mode(0o700));
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    assert_eq!(lists, 11, "entries with a writer");
}

#[cfg(target_os = "macos")]
#[test]
fn a_policy_gives_each_account_that_a_list_lets_change_the_entry() {
    let dir = scratch("acl-writers");
    let daemon = || Principal::User("daemon".into());
    let group = |name: &str| Principal::Group(name.into());
    let cases = [
        ("none.md", vec![], vec![]),
        ("read.md", vec!["daemon allow read"], vec![]),
        ("execute.md", vec!["daemon allow execute"], vec![]),
        ("readattr.md", vec!["daemon allow readattr"], vec![]),
        ("readextattr.md", vec!["daemon allow readextattr"], vec![]),
        ("readsecurity.md", vec!["daemon allow readsecurity"], vec![]),
        ("write.md", vec!["daemon allow write"], vec![daemon()]),
        ("append.md", vec!["daemon allow append"], vec![daemon()]),
        ("delete.md", vec!["daemon allow delete"], vec![daemon()]),
        (
            "writeattr.md",
            vec!["daemon allow writeattr"],
            vec![daemon()],
        ),
        (
            "writeextattr.md",
            vec!["daemon allow writeextattr"],
            vec![daemon()],
        ),
        (
            "writesecurity.md",
            vec!["daemon allow writesecurity"],
            vec![daemon()],
        ),
        ("chown.md", vec!["daemon allow chown"], vec![daemon()]),
        ("deny.md", vec!["daemon deny write"], vec![]),
        (
            "more.md",
            vec![
                "daemon allow write",
                "daemon deny append",
                "group:staff allow append",
            ],
            vec![group("staff"), daemon()],
        ),
        (
            "add",
            vec!["everyone allow add_file"],
            vec![group("everyone")],
        ),
        (
            "delete-child",
            vec!["everyone allow delete_child"],
            vec![group("everyone")],
        ),
        (
            "inherit",
            vec!["everyone allow add_file,only_inherit,directory_inherit"],
            vec![],
        ),
    ];
    let mut below = host(&dir);
    let mut failures = Vec::new();
    for (name, list, expected) in cases {
        let path = dir.join(name);
        if name.ends_with(".md") {
            std::fs::write(&path, "a").unwrap();
        } else {
            std::fs::create_dir(&path).unwrap();
        }
        for entry in list {
            let chmod = std::process::Command::new("/bin/chmod")
                .args(["+a", entry])
                .arg(&path)
                .status();
            assert!(chmod.unwrap().success(), "{entry}");
        }
        let native = facts(&mut NativeHost, &path).unwrap();
        let policy = facts(&mut below, &path).unwrap();
        if writers(&policy) != expected || policy != native {
            failures.push((name, expected, policy, native));
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
}

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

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

fn facts(host: &mut dyn Host, path: &Path) -> std::result::Result<EntryAccess, String> {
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

    let read_for_one_second = |mut host: PolicyHost<NativeHost>| {
        let start = Instant::now();
        let mut found = Vec::new();
        while start.elapsed() < Duration::from_secs(1) {
            found.extend(facts(&mut host, &file));
        }
        found
    };
    let hosts = [(); 4].map(|()| host(&above.join("root")));
    let mut found = Vec::new();
    during_swaps(
        || exchange(&above, &other),
        || {
            std::thread::scope(|scope| {
                let readers = hosts.map(|host| scope.spawn(move || read_for_one_second(host)));
                found.extend(
                    readers
                        .into_iter()
                        .flat_map(|reader| reader.join().unwrap()),
                );
            });
        },
    );
    let wrong = found.iter().filter(|&facts| *facts == outside).count();
    println!("{} results, {wrong} of the outside file", found.len());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!found.is_empty());
    assert_eq!(wrong, 0, "results of the outside file");
    assert!(found.iter().all(|facts| *facts == inside));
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

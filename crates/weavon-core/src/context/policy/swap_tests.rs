use super::super::NativeHost;
use super::tests::{during_swaps, exchange, scratch, text};
use super::*;
use std::time::{Duration, Instant};

const ROUNDS: usize = 300;
const MAX_WAIT_FOR_FIRST_ACCESS: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Inside,
    Outside,
    Refused,
}

type Attempt = fn(&mut dyn Host, &Path) -> Side;

struct Folders {
    dir: PathBuf,
}

impl Folders {
    fn new(name: &str) -> Self {
        let dir = scratch(name);
        for (folder, side) in [("above", "inside"), ("other", "outside")] {
            let root = dir.join(folder).join("root");
            std::fs::create_dir_all(root.join("sub/full")).unwrap();
            std::fs::create_dir_all(root.join("empty")).unwrap();
            for file in ["a.md", "sub/full/a.md", "old.md"] {
                std::fs::write(root.join(file), side).unwrap();
            }
            std::fs::write(root.join(format!("{side}.txt")), side).unwrap();
            std::os::unix::fs::symlink("a.md", root.join(format!("{side}-link"))).unwrap();
        }
        std::os::unix::fs::symlink("other", dir.join("link")).unwrap();
        std::fs::create_dir(dir.join("copies")).unwrap();
        Folders { dir }
    }

    fn root(&self) -> PathBuf {
        self.dir.join("above/root")
    }

    fn host<H: Host>(&self, inner: H) -> PolicyHost<H> {
        let policy = CapabilityPolicy::deny_all()
            .allow_read_root(text(&self.root()))
            .allow_write_root(text(&self.root()))
            .allow_read_root(text(&self.dir.join("copies")))
            .allow_write_root(text(&self.dir.join("copies")));
        PolicyHost::new(inner, policy)
    }

    fn outside(&self) -> Vec<(PathBuf, String)> {
        fn walk(folder: &Path, all: &mut Vec<(PathBuf, String)>) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                all.push((
                    path.clone(),
                    std::fs::read_to_string(&path).unwrap_or_default(),
                ));
                if path.is_dir() {
                    walk(&path, all);
                }
            }
        }
        let mut all = Vec::new();
        walk(&self.dir.join("other"), &mut all);
        all.sort();
        all
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn wrote<T>(result: io::Result<T>) -> Side {
    match result {
        Ok(_) => Side::Inside,
        Err(_) => Side::Refused,
    }
}

fn found(mut access: impl FnMut(&str) -> bool) -> Side {
    if access("outside") {
        Side::Outside
    } else if access("inside") {
        Side::Inside
    } else {
        Side::Refused
    }
}

const READS: &[(&str, Attempt)] = &[
    ("list_directory", |host, root| {
        let names = host.list_directory(&text(root)).unwrap_or_default();
        found(|side| names.iter().any(|name| name.starts_with(side)))
    }),
    ("path_kind", |host, root| {
        found(|side| {
            let path = root.join(format!("{side}.txt"));
            host.path_kind(&text(&path), true).ok() == Some(PathKind::File)
        })
    }),
    ("path_kind of a link", |host, root| {
        found(|side| {
            let path = root.join(format!("{side}-link"));
            host.path_kind(&text(&path), false).ok() == Some(PathKind::SymbolicLink)
        })
    }),
    ("is_regular_file", |host, root| {
        found(|side| {
            let path = root.join(format!("{side}.txt"));
            host.is_regular_file(&text(&path)).unwrap_or(false)
        })
    }),
    ("file_exists", |host, root| {
        found(|side| host.file_exists(&text(&root.join(format!("{side}.txt")))))
    }),
    ("path_times", |host, root| {
        found(|side| {
            let path = root.join(format!("{side}.txt"));
            host.path_times(&text(&path)).is_ok()
        })
    }),
    ("canonical_path", |host, root| {
        found(|side| {
            let path = root.join(format!("{side}.txt"));
            host.canonical_path(&text(&path)).is_ok()
        })
    }),
    ("read_link", |host, root| {
        found(|side| {
            let path = root.join(format!("{side}-link"));
            host.read_link(&text(&path)).is_ok()
        })
    }),
    ("entry_access", |host, root| {
        found(|side| {
            let path = root.join(format!("{side}.txt"));
            host.entry_access(&[&text(&path)]).is_ok()
        })
    }),
    ("copy_file", |host, root| {
        let copies = root.ancestors().nth(2).unwrap().join("copies");
        let copy = copies.join("a.md");
        let copied = host.copy_file(&text(&root.join("a.md")), &text(&copy));
        let only_the_copy = std::fs::read_dir(&copies)
            .unwrap()
            .all(|entry| entry.unwrap().path() == copy);
        assert!(only_the_copy, "a temporary file stays");
        if copied.is_err() {
            return Side::Refused;
        }
        let bytes = std::fs::read_to_string(copy).unwrap();
        found(|side| bytes == side)
    }),
];

const WRITES: &[(&str, Attempt)] = &[
    ("write_file", |host, root| {
        wrote(host.write_file(&text(&root.join("new.md")), b"n"))
    }),
    ("write_file of a file", |host, root| {
        wrote(host.write_file(&text(&root.join("a.md")), b"n"))
    }),
    ("write_media_file", |host, root| {
        wrote(host.write_media_file(&text(root), "media/deep/p.png", b"p"))
    }),
    ("copy_file", |host, root| {
        let from = root.ancestors().nth(2).unwrap().join("copies/from.md");
        std::fs::write(&from, "n").unwrap();
        wrote(host.copy_file(&text(&from), &text(&root.join("copy.md"))))
    }),
    ("create_directory", |host, root| {
        wrote(host.create_directory(&text(&root.join("made/deep")), true))
    }),
    ("create_temporary_directory", |host, root| {
        wrote(host.create_temporary_directory(&text(root), "t"))
    }),
    ("rename", |host, root| {
        let (old, new) = (text(&root.join("old.md")), text(&root.join("renamed.md")));
        let _ = host.rename(&new, &old);
        wrote(host.rename(&old, &new))
    }),
    ("remove_file", |host, root| {
        let file = text(&root.join("old.md"));
        let _ = host.write_file(&file, b"inside");
        wrote(host.remove_file(&file))
    }),
    ("remove_directory", |host, root| {
        let folder = text(&root.join("empty"));
        let _ = host.create_directory(&folder, false);
        wrote(host.remove_directory(&folder, false))
    }),
    ("remove_directory with its files", |host, root| {
        let _ = host.create_directory(&text(&root.join("sub/full")), true);
        let _ = host.write_file(&text(&root.join("sub/full/a.md")), b"inside");
        wrote(host.remove_directory(&text(&root.join("sub")), true))
    }),
];

#[test]
fn an_access_during_a_swap_above_the_root_touches_nothing_outside_the_root() {
    let mut failures = Vec::new();
    for (name, attempt) in READS.iter().chain(WRITES) {
        for other in ["link", "other"] {
            let folders = Folders::new("each-access");
            let (above, other_path) = (folders.dir.join("above"), folders.dir.join(other));
            let before = folders.outside();
            let mut host = folders.host(NativeHost.boxed());
            let root = folders.root();
            let mut sides = Vec::new();
            during_swaps(
                || exchange(&above, &other_path),
                || {
                    let start = Instant::now();
                    let mut has_worked = false;
                    while sides.len() < ROUNDS
                        || !has_worked && start.elapsed() < MAX_WAIT_FOR_FIRST_ACCESS
                    {
                        let side = attempt(&mut host, &root);
                        has_worked |= side == Side::Inside;
                        sides.push(side);
                    }
                },
            );
            let count = |side| sides.iter().filter(|&&found| found == side).count();
            let (inside, outside) = (count(Side::Inside), count(Side::Outside));
            let is_changed = folders.outside() != before;
            println!("{name}, {other}: {inside} inside, {outside} outside, changed: {is_changed}");
            if inside == 0 || outside > 0 || is_changed {
                failures.push((name, other, inside, outside, is_changed));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn each_access_refuses_a_folder_that_took_the_place_of_the_folder_above_the_root() {
    type NewHost = fn(&Folders) -> Box<dyn Host>;
    let hosts: [NewHost; 2] = [
        |folders| Box::new(folders.host(NativeHost)),
        |folders| Box::new(folders.host(NativeHost.boxed())),
    ];
    let mut failures = Vec::new();
    for (name, attempt) in READS.iter().chain(WRITES) {
        for (other, host) in ["link", "other"]
            .into_iter()
            .flat_map(|other| hosts.map(|host| (other, host)))
        {
            let folders = Folders::new("each-refusal");
            let (above, other_path) = (folders.dir.join("above"), folders.dir.join(other));
            let before = folders.outside();
            let mut host = host(&folders);
            let root = folders.root();
            assert_eq!(attempt(&mut host, &root), Side::Inside, "{name}");
            exchange(&above, &other_path);
            let side = attempt(&mut host, &root);
            exchange(&above, &other_path);
            if side != Side::Refused || folders.outside() != before {
                failures.push((name, other, side));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

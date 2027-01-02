use std::fmt::Debug;
use std::os::unix::fs::PermissionsExt;

use super::super::NativeHost;
use super::tests::{scratch, text};
use super::*;

type Call = fn(&mut dyn Host, &dyn Fn(&str) -> String) -> String;

fn show<T: Debug>(result: io::Result<T>) -> String {
    format!("{:?}", result.map_err(|error| error.kind()))
}

const FILE_TIME: std::time::Duration = std::time::Duration::new(1_700_000_000, 123_000_000);

fn file_time(times: PathTimes) -> Option<crate::Timestamp> {
    let is_file = times.modified.unix_seconds == FILE_TIME.as_secs().cast_signed();
    is_file.then_some(times.modified)
}

fn sorted(result: io::Result<Vec<Text>>) -> io::Result<Vec<Text>> {
    result.map(|mut names| {
        names.sort();
        names
    })
}

fn kinds(host: &mut dyn Host, at: &dyn Fn(&str) -> String) -> String {
    let paths = [
        "",
        "/",
        "/.",
        "/a.md",
        "/A.md",
        "/link",
        "/sub",
        "/sub/",
        "/sub/.",
        "/sub/..",
        "/folder-link",
        "/folder-link/",
        "/folder-link/b.md",
        "/none",
        "/none/b.md",
        "/a.md/b.md",
        "/pipe",
    ];
    let mut all = String::new();
    for path in paths {
        let path = at(path);
        all += &format!(
            "{path}: {} {} {} {} {} {} {}\n",
            show(host.path_kind(&path, true)),
            show(host.path_kind(&path, false)),
            show(host.is_regular_file(&path)),
            host.file_exists(&path),
            show(host.canonical_path(&path)),
            show(host.path_times(&path).map(file_time)),
            show(sorted(host.list_directory(&path))),
        );
    }
    all
}

const CALLS: &[(&str, Call)] = &[
    ("kinds", kinds),
    ("read_link", |host, at| {
        ["/link", "/a.md", "/sub", "/none"]
            .map(|path| show(host.read_link(&at(path))))
            .join(" ")
    }),
    ("entry_access", |host, at| {
        show(host.entry_access(&[&at("/a.md"), &at("/link"), &at("/sub"), &at("")]))
    }),
    ("entry_access of a missing file", |host, at| {
        show(host.entry_access(&[&at("/none")]))
    }),
    ("write_file", |host, at| {
        [
            "/a.md",
            "/new.md",
            "/link",
            "/sub",
            "/none/b.md",
            "/a.md/b.md",
        ]
        .map(|path| show(host.write_file(&at(path), b"new")))
        .join(" ")
    }),
    ("write_file of a read-only file", |host, at| {
        show(host.write_file(&at("/locked.md"), b"new"))
    }),
    ("write_media_file", |host, at| {
        [
            ("", "m/n/p.png"),
            ("/new/root", "q.png"),
            ("", "a.md"),
            ("/sub/", "b.md"),
        ]
        .map(|(root, path)| show(host.write_media_file(&at(root), path, b"p")))
        .join(" ")
    }),
    ("write_media_file through a link", |host, at| {
        [("/folder-link", "p.png"), ("", "folder-link/p.png")]
            .map(|(root, path)| {
                host.write_media_file(&at(root), path, b"p")
                    .is_ok()
                    .to_string()
            })
            .join(" ")
    }),
    ("create_directory", |host, at| {
        [
            ("/one", false),
            ("/one", false),
            ("/x/y", false),
            ("/x/y", true),
            ("/x/y", true),
            ("/a.md", true),
            ("/a.md/z", true),
            ("/folder-link", true),
            ("/folder-link/n", false),
            ("", true),
        ]
        .map(|(path, parents)| show(host.create_directory(&at(path), parents)))
        .join(" ")
    }),
    ("create_temporary_directory", |host, at| {
        let mut all = String::new();
        for parent in ["", "/", "/folder-link"] {
            let made = host.create_temporary_directory(&at(parent), "t").unwrap();
            let mode = std::fs::metadata(made.as_str())
                .unwrap()
                .permissions()
                .mode();
            let (start, end) = made.rsplit_once('-').unwrap();
            all += &format!("{start} {} {mode:o}\n", end.len());
            host.remove_directory(&made, false).unwrap();
        }
        all + &show(host.create_temporary_directory(&at("/none"), "t"))
    }),
    ("remove_file", |host, at| {
        ["/link", "/link", "/a.md", "/folder-link/b.md", "/none"]
            .map(|path| show(host.remove_file(&at(path))))
            .join(" ")
    }),
    ("remove_directory", |host, at| {
        ["/sub", "/folder-link", "/a.md", "/empty", "/none"]
            .map(|path| show(host.remove_directory(&at(path), false)))
            .join(" ")
    }),
    ("remove_directory with its files", |host, at| {
        ["/folder-link", "/tree", "/none"]
            .map(|path| show(host.remove_directory(&at(path), true)))
            .join(" ")
    }),
    ("rename", |host, at| {
        [
            ("/link", "/moved-link"),
            ("/locked.md", "/moved-link"),
            ("/a.md", "/sub/b.md"),
            ("/sub", "/tree/sub"),
            ("/none", "/x"),
            ("/empty", "/pipe"),
            ("/tree", "/none/tree"),
        ]
        .map(|(from, to)| show(host.rename(&at(from), &at(to))))
        .join(" ")
    }),
    ("copy_file", |host, at| {
        [
            ("/a.md", "/copy.md"),
            ("/link", "/sub/b.md"),
            ("/locked.md", "/locked-copy.md"),
            ("/none", "/x"),
            ("/a.md", "/a.md"),
            ("/a.md", "/none/x"),
            ("/sub", "/x"),
        ]
        .map(|(from, to)| show(host.copy_file(&at(from), &at(to))))
        .join(" ")
    }),
];

fn files(name: &str) -> PathBuf {
    let root = scratch(name);
    for folder in ["sub", "empty", "tree/deep/er"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
    }
    for file in [
        "a.md",
        "sub/b.md",
        "locked.md",
        "tree/c.md",
        "tree/deep/er/d.md",
    ] {
        std::fs::write(root.join(file), file).unwrap();
        let time = std::time::UNIX_EPOCH + FILE_TIME;
        let file = std::fs::File::options()
            .write(true)
            .open(root.join(file))
            .unwrap();
        file.set_modified(time).unwrap();
    }
    for (target, link) in [
        ("a.md", "link"),
        ("sub", "folder-link"),
        ("../sub", "tree/deep/up"),
    ] {
        std::os::unix::fs::symlink(target, root.join(link)).unwrap();
    }
    let mode = PermissionsExt::from_mode(0o444);
    std::fs::set_permissions(root.join("locked.md"), mode).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(root.join("pipe"))
        .status();
    assert!(made.unwrap().success());
    root
}

fn tree(root: &Path, folder: &Path, all: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        let data = if meta.is_symlink() {
            text(&std::fs::read_link(&path).unwrap())
        } else if meta.is_file() {
            std::fs::read_to_string(&path).unwrap()
        } else {
            String::new()
        };
        let name = path.strip_prefix(root).unwrap();
        all.push(format!(
            "{} {:o} {data}",
            name.display(),
            meta.permissions().mode()
        ));
        if meta.is_dir() {
            tree(root, &path, all);
        }
    }
    all.sort();
}

#[test]
fn a_native_host_gives_the_same_results_with_and_without_a_policy() {
    let mut failures = Vec::new();
    for (name, call) in CALLS {
        let [native, policy] = [false, true].map(|has_policy| {
            let root = files("parity");
            let at = |path: &str| text(&root) + path;
            let result = if has_policy {
                let policy = CapabilityPolicy::deny_all()
                    .allow_read_root(text(&root))
                    .allow_write_root(text(&root));
                call(&mut PolicyHost::new(NativeHost, policy), &at)
            } else {
                call(&mut NativeHost, &at)
            };
            let mut all = Vec::new();
            tree(&root, &root, &mut all);
            let result = result.replace(&text(&root), "ROOT");
            std::fs::remove_dir_all(&root).unwrap();
            format!("{result}\n{}", all.join("\n"))
        });
        let differ = |(native, policy): &(&str, &str)| native != policy;
        let lines = native.lines().zip(policy.lines()).filter(differ);
        failures.extend(lines.map(|(native, policy)| format!("{name}\n  {native}\n  {policy}")));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_permitted_file_answers_to_each_name_that_the_file_system_accepts() {
    let folder = scratch("letter-case");
    for (name, other_name) in [("a.md", "A.md"), ("É.md", "é.md"), ("ü.md", "u\u{308}.md")] {
        let file = folder.join(name);
        std::fs::write(&file, name).unwrap();
        let policy = CapabilityPolicy::deny_all().allow_read_file(text(&file));
        let mut host = PolicyHost::new(NativeHost, policy);
        for path in [file, folder.join(other_name)] {
            if !path.exists() {
                continue;
            }
            let path = text(&path);
            assert!(host.is_regular_file(&path).unwrap(), "{path}");
            assert_eq!(host.path_kind(&path, false).unwrap(), PathKind::File);
            assert_eq!(host.read_file(&path).unwrap(), name.as_bytes());
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}
